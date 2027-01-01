//! Going from one zone to another on a fight's stage (M3 W4): the load under a wipe, the swap between two
//! steps, and the hub's prefetch after.
//!
//! A trip starts from a replay's due entry ([`Combat::due_zone_entry`]) or from the game asking
//! ([`Fight::take_exit`]), and goes through [`TripPhase`]'s phases, one frame or more each:
//!
//! 1. **Covering.** The next zone is asked for, hurried, and the simulation holds: no tick runs from here
//!    until the swap, so how long the load takes reaches nothing the fixed step reads. A wipe drawn over the
//!    stage says when it covers the screen ([`FightShow::say_trip_wipe`]); with none, the swap comes at once.
//! 2. **Swapping.** When the zone is ready, its pack mounted, its pipelines built and the meshes around
//!    where the traveller arrives on the renderer (`Scene::zone_load`), the simulation enters it
//!    ([`Combat::enter_zone`]), the stage arrives in it (`Scene::arrive_in_zone`), which gives back what the
//!    last zone held, and the fighters stand where the simulation put them, the camera cut there.
//! 3. **Arriving.** Until the new zone's first cells are placed and the renderer's mesh pool has given back
//!    the room the last zone held, down to its floor (M5 D9: `Scene::zone_arrived`). Then the zone's own
//!    `prefetch` exits come in behind it, which is what makes it a hub.
//! 4. **Uncovering.** Steps run again, and the trip's over when the wipe says the screen's clear.
//!
//! A quality tier change on its way holds a wiped trip in Arriving until it lands
//! ([`FightShow::hold_trip_for_tier`]): a tier changes only while the show holds still, and its renderer, built
//! before the trip, is always stale after it, since the new zone's pipelines came to the live renderer. So the
//! wipe stays down while it's built again, however long that takes, rather than lifting first and leaving the
//! change to the next wipe or pause.
//!
//! The enemy, who a zone entry leaves behind, is drawn nowhere after one. The zone arrived in brings its look
//! (M5 M6): its day, light rigs, probe grid, sky, wind, weather and fog, which came in with its prefetch, or the
//! stage's own for what it names none of.
//!
//! A game's restart after a trip ([`Fight::start_run`]) starts the new run in its own zone, where the stage
//! no longer is: a trip home takes the stage back there, its simulation held at its first tick until the
//! stage has arrived. That trip is the stage's alone: the simulation is already there. A run stood in the
//! town's square can't be taken back to it, since a zone's arrival leaves the town.
//!
//! [`Combat::due_zone_entry`]: crate::combat::Combat::due_zone_entry
//! [`Combat::enter_zone`]: crate::combat::Combat::enter_zone

use std::time::Duration;

use sapphire_assets::{AssetId, UnmountReport};
use sapphire_colliders::ColliderSet;
use sapphire_core::Name;
use sapphire_gameplay::Simulation;
use sapphire_gameplay::zone::{ZoneId, zone_statics};
use sapphire_physics::PhysicsWorld;
use sapphire_stage::content::Content;
use sapphire_stage::scene::{Scene, ZoneLoad, ZoneTarget};
use sapphire_time::Stopwatch;
use sapphire_world::streaming::StreamSettings;
use sapphire_zone::SurfaceMap;

use super::{Fight, FightShow};
use crate::LOG_TARGET;

/// Where a trip has got: see the [module docs](self).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TripPhase {
    Covering,
    Swapping,
    Arriving,
    Uncovering,
}

impl TripPhase {
    /// Whether the simulation waits.
    #[must_use]
    pub fn holds_simulation(self) -> bool {
        self != Self::Uncovering
    }
}

/// What a trip came to, as the log says it: the load's cost, cold or warm, for Z1's budgets.
#[derive(Clone, Debug)]
pub struct TripReport {
    pub zone: AssetId,
    /// The zone was in, ready to arrive in, before anyone went: a hub had it coming.
    pub warm: bool,
    /// From asking to the zone being ready to arrive in: its pack mounted, its pipelines built, it and the
    /// meshes around where it's arrived at loaded. Nothing for a warm one.
    pub load: Duration,
    /// Frames drawn while it loaded.
    pub frames: u32,
    /// From asking to the swap, which also waits for the wipe to cover.
    pub swapped_after: Duration,
    /// From the swap to the first cells placed.
    pub settle: Duration,
    /// What the last zone gave back.
    pub left: Option<UnmountReport>,
    /// What went wrong, if anything did: the stage kept the last zone, or the replay's zone isn't its own.
    pub error: Option<String>,
}

/// A trip under way.
struct Trip {
    /// Where it goes. One a replay's entry starts has no pack named yet: see [`Self::entered`].
    target: ZoneTarget,
    /// The simulation's zone a replay's entry started it for, until its first frame names the target's pack
    /// from that zone's ground: a fixed step allocates nothing, and a pack's name is a `String`.
    entered: Option<ZoneId>,
    phase: TripPhase,
    /// It's been asked of the stage.
    asked: bool,
    /// It goes to the zone already on stage, as a replay played again over a stage does: the stage only
    /// stands the travellers anew.
    same: bool,
    /// Only the stage goes: a restarted run is already in the zone, which the simulation doesn't enter.
    stage_only: bool,
    warm: bool,
    started: Stopwatch,
    frames: u32,
    /// When it was ready, from asking.
    ready: Option<Duration>,
    load: Duration,
    swapped: Option<Stopwatch>,
    left: Option<UnmountReport>,
    error: Option<String>,
}

/// What a fight's stage knows of trips: the one under way, and what a wipe over it says.
#[derive(Default)]
pub(super) struct Trips {
    trip: Option<Trip>,
    /// A wipe is drawn over the stage, and says when it covers and when it's clear. With none, a trip doesn't
    /// wait for either.
    wiped: bool,
    covered: bool,
    clear: bool,
    /// A quality tier change is on its way, and a wiped trip's arrival waits under the wipe until it lands.
    tier_waits: bool,
    /// How a zone streams on this stage's tier.
    pub(super) settings: Option<StreamSettings>,
    /// The real time given to the camera during a trip since the wipe last took it.
    pending: f32,
    last: Option<TripReport>,
    /// Where a run of this fight starts on the stage, as [`Fight::stand_prepared`] stood it.
    pub(super) home: Option<Home>,
}

/// Where a run of a fight starts on its stage: what a restart's trip home goes back to.
#[derive(Clone, Debug)]
pub(super) enum Home {
    /// A zone, arrived at as its first run stood.
    Zone(ZoneTarget),
    /// The town's square, and the zone the stage streamed there, which no trip comes back to.
    Town(Option<AssetId>),
}

impl Trips {
    pub(super) fn holds_simulation(&self) -> bool {
        self.trip.as_ref().is_some_and(|trip| trip.phase.holds_simulation())
    }

    /// Whether `simulation` is in `zone`, the one on stage, so that where it has things is where they're drawn. It's
    /// elsewhere from a restart until the trip home, and after a trip whose zone couldn't be brought in. Where nobody
    /// says what it started in, it's here.
    pub(super) fn shows(&self, simulation: &Simulation, zone: Option<AssetId>) -> bool {
        let entered = simulation.current_zone().and_then(|id| simulation.zone_ground(id));
        match (entered, &self.home) {
            (Some(row), _) => Some(row.asset()) == zone,
            (None, Some(Home::Zone(home))) => Some(home.zone) == zone,
            (None, Some(Home::Town(streamed))) => *streamed == zone,
            (None, None) => true,
        }
    }

    pub(super) fn add_time(&mut self, dt: f32) {
        if self.wiped && self.trip.is_some() {
            self.pending += dt;
        }
    }

    /// Starts a trip to `target`, unless one to the same spawner, of the same kind, is under way. `entered` is
    /// the simulation's zone a replay's entry names, whose pack `target` doesn't have yet.
    fn begin(&mut self, target: ZoneTarget, stage_only: bool, entered: Option<ZoneId>) {
        let same = |trip: &Trip| {
            (trip.target.zone, trip.target.arrive, trip.stage_only)
                == (target.zone, target.arrive, stage_only)
        };
        if self.trip.as_ref().is_some_and(|trip| same(trip) && trip.phase.holds_simulation()) {
            return;
        }
        self.trip = Some(Trip {
            target,
            entered,
            phase: TripPhase::Covering,
            asked: false,
            same: false,
            stage_only,
            warm: false,
            started: Stopwatch::start(),
            frames: 0,
            ready: None,
            load: Duration::ZERO,
            swapped: None,
            left: None,
            error: None,
        });
    }
}

impl FightShow {
    /// Where the trip under way has got, if there is one.
    #[must_use]
    pub fn trip_phase(&self) -> Option<TripPhase> {
        self.trips.trip.as_ref().map(|trip| trip.phase)
    }

    /// Whether the trip under way waits on its load, as of the last frame: its zone coming in, or, once it's
    /// arrived, the zone's first cells, the mesh pool's give-back and a tier change on its way. Those come on the
    /// asset server's, the GPU's and the warm-up's time, where the rest of a trip goes by its wipe, on the steps'.
    /// A capture through a trip draws frames and takes no step while this holds, so the steps a trip holds are
    /// the same however long its load took (the sandbox's `--capture-through-trips`).
    #[must_use]
    pub fn trip_loading(&self, scene: &Scene, content: &Content) -> bool {
        let Some(trip) = &self.trips.trip else { return false };
        match trip.phase {
            TripPhase::Covering | TripPhase::Uncovering => false,
            TripPhase::Swapping => !trip.same && scene.zone_load(trip.target.zone) == ZoneLoad::Waiting,
            TripPhase::Arriving => {
                (self.trips.wiped && self.trips.tier_waits)
                    || (trip.error.is_none() && !scene.zone_arrived(content))
            }
        }
    }

    /// What the last trip came to.
    #[must_use]
    pub fn last_trip(&self) -> Option<&TripReport> {
        self.trips.last.as_ref()
    }

    /// How a zone streams on this stage's tier, for the zones a trip brings in: what [`Fight::stand_part`] and
    /// [`FightShow::stand_in_zone`] set.
    pub fn set_zone_streaming(&mut self, settings: StreamSettings) {
        if self.trips.settings != Some(settings)
            && let Some(trip) = &mut self.trips.trip
            && matches!(trip.phase, TripPhase::Covering | TripPhase::Swapping)
        {
            // The destination may already have been ready under the previous tier. Ask again before swapping.
            trip.asked = false;
            trip.ready = None;
        }
        self.trips.settings = Some(settings);
    }

    /// Says a wipe is drawn over this stage from now on, and trips wait for it to cover and to clear.
    pub fn take_trip_wipe(&mut self) {
        self.trips.wiped = true;
    }

    /// The real time the camera's been given since the last call: what a wipe's clock runs on, which in a
    /// capture is the steps' time, so a frame at a tick shows the same wipe every run.
    pub fn take_trip_time(&mut self) -> f32 {
        std::mem::take(&mut self.trips.pending)
    }

    /// Says whether the wipe covers the screen, and whether it's clear, as of its last frame.
    pub fn say_trip_wipe(&mut self, covered: bool, clear: bool) {
        self.trips.covered = covered;
        self.trips.clear = clear;
    }

    /// Says whether a quality tier change is on its way (`Stage::tier_change_coming`), once a frame: while it is,
    /// a trip under a wipe stays in [`TripPhase::Arriving`], so the change lands while the wipe covers rather
    /// than after it lifts (see the [module docs](self)). With no wipe, nothing waits.
    pub fn hold_trip_for_tier(&mut self, coming: bool) {
        self.trips.tier_waits = coming;
    }
}

impl Fight {
    /// Whether this step of the simulation waits: a timeline, a trip or an open conversation holds it. A
    /// replay's zone entry due before the step starts a trip, which holds it. Every loop that steps a fight
    /// asks this first. Allocates nothing: the trip's first frame names the zone's pack.
    pub fn holds_step(&mut self) -> bool {
        if !self.show.trips.holds_simulation()
            && let Some(combat) = &mut self.combat
            && let Some(entry) = combat.due_zone_entry()
        {
            let simulation = combat.simulation();
            let target = simulation.zone_ground(entry.zone).and_then(|zone| {
                let arrive = zone.spawner_id(entry.spawner)?;
                Some(ZoneTarget { zone: zone.asset(), pack: String::new(), arrive })
            });
            match target {
                Some(target) => self.begin_trip(target, false, Some(entry.zone)),
                // A crafted file: the step enters it, or refuses, as a headless run does.
                None => tracing::error!(target: LOG_TARGET, ?entry, "a zone entry names no zone"),
            }
        }
        let holds = self.show.holds_simulation() || self.dialogue.is_open();
        if holds {
            self.show.draw_latest();
        }
        holds
    }

    /// Whether this fight goes between zones: its simulation has a zone on its shelf, as a replay of the
    /// `zone-trip` scenario does. What decides whether a stage loads a wipe.
    #[must_use]
    pub fn travels(&self) -> bool {
        self.combat
            .as_ref()
            .is_some_and(|combat| combat.simulation().zone_ground(ZoneId::from_raw(0)).is_some())
    }

    /// Goes through the zone on stage's exit `name`, as the game's flow asks (G1): a trip to where it leads.
    /// A replay takes its own, and nothing else.
    pub fn take_exit(&mut self, scene: &Scene, content: &mut Content, name: &str) -> Result<(), String> {
        let target = scene
            .zone_exit(Name::new(name).as_u64(), content)
            .ok_or_else(|| format!("the zone on stage has no exit `{name}`"))?;
        self.request_exit(target)
    }

    fn request_exit(&mut self, target: ZoneTarget) -> Result<(), String> {
        if let Some(combat) = &self.combat {
            combat.check_destination(target.zone, target.arrive)?;
        }
        // A trip under cover owns its urgent prefetch. Repeating it is harmless.
        if let Some(trip) = &self.show.trips.trip
            && trip.phase.holds_simulation()
            && (trip.stage_only || trip.target != target)
        {
            return Err("another zone entry is already under way".to_owned());
        }
        self.begin_trip(target, false, None);
        Ok(())
    }

    fn begin_trip(&mut self, target: ZoneTarget, stage_only: bool, entered: Option<ZoneId>) {
        self.show.trips.begin(target, stage_only, entered);
        self.show.draws_latest = true;
    }

    /// Takes the stage back to where a run of this fight starts, for the run just attached, whose simulation is
    /// there and hasn't stepped ([`Fight::start_run`]). A trip under way is the last run's, and goes no
    /// further. One home starts from the latest checkpoint the run stands at, or where its first run stood.
    /// Nothing if the stage is there already, or nothing's known of where that is.
    pub(super) fn go_home(&mut self, scene: &Scene) {
        if self.show.trips.trip.take().is_some() {
            self.show.draws_latest = self.show.holds_simulation();
        }
        let on_stage = scene.zone_on_stage();
        match self.show.trips.home.clone() {
            None => {}
            Some(Home::Zone(home)) if on_stage == Some(home.zone) => {}
            Some(Home::Zone(mut home)) => {
                let checkpoint = self
                    .combat
                    .as_ref()
                    .and_then(crate::combat::Combat::zone_start)
                    .and_then(|start| start.checkpoint);
                if let Some(name) = checkpoint {
                    home.arrive = Name::new(&name).as_u64();
                }
                tracing::info!(target: LOG_TARGET, zone = %home.zone, "a restart takes the stage home");
                self.begin_trip(home, true, None);
            }
            Some(Home::Town(zone)) if on_stage == zone => {}
            Some(Home::Town(_)) => tracing::warn!(
                target: LOG_TARGET,
                "a run in the town's square restarts on the stage a trip took it from: the town doesn't come back"
            ),
        }
    }

    /// A frame of the trip under way, after the content's update and before the zone streams.
    pub(super) fn advance_trip(&mut self, scene: &mut Scene, content: &mut Content) {
        let trips = &mut self.show.trips;
        let Some(trip) = &mut trips.trip else { return };
        let settings = trips.settings.unwrap_or(StreamSettings::DESKTOP);
        if !trip.asked {
            trip.asked = true;
            let simulation = self.combat.as_ref().map(crate::combat::Combat::simulation);
            if let Some(entered) = trip.entered.take()
                && let Some(zone) = simulation.and_then(|simulation| simulation.zone_ground(entered))
            {
                zone.pack().clone_into(&mut trip.target.pack);
            }
            trip.same = scene.zone_on_stage() == Some(trip.target.zone);
            if !trip.same {
                scene.select_zone(trip.target.clone(), settings, content);
            }
            trip.warm =
                trip.same || (trip.frames == 0 && scene.zone_load(trip.target.zone) == ZoneLoad::Ready);
        }
        if trip.ready.is_none() && trip.phase.holds_simulation() {
            if trip.same || scene.zone_load(trip.target.zone) == ZoneLoad::Ready {
                trip.ready = Some(trip.started.elapsed());
            } else {
                trip.frames += 1;
            }
        }
        let mut swap = false;
        match trip.phase {
            TripPhase::Covering => {
                if !trips.wiped || trips.covered {
                    trip.phase = TripPhase::Swapping;
                }
            }
            TripPhase::Swapping if trip.same => swap = true,
            TripPhase::Swapping => match scene.zone_load(trip.target.zone) {
                ZoneLoad::Waiting => {}
                ZoneLoad::Ready => swap = true,
                ZoneLoad::Failed(error) => {
                    // The simulation goes all the same, so a replay stays on its track: the stage keeps
                    // what it had.
                    trip.error = Some(error);
                    swap = true;
                }
            },
            // The wipe stays down for a tier change on its way, which lands only while it covers.
            TripPhase::Arriving if trips.wiped && trips.tier_waits => {}
            TripPhase::Arriving => {
                if scene.zone_arrived(content) || trip.error.is_some() {
                    scene.end_arrival(content);
                    scene.prefetch_exits(content, settings);
                    trip.phase = TripPhase::Uncovering;
                    let report = TripReport {
                        zone: trip.target.zone,
                        warm: trip.warm,
                        load: if trip.warm { Duration::ZERO } else { trip.ready.unwrap_or(trip.load) },
                        frames: trip.frames,
                        swapped_after: trip.load,
                        settle: trip.swapped.as_ref().map_or(Duration::ZERO, Stopwatch::elapsed),
                        left: trip.left.take(),
                        error: trip.error.take(),
                    };
                    match &report.error {
                        None => tracing::info!(target: LOG_TARGET, ?report, "arrived in a zone"),
                        Some(error) => {
                            tracing::error!(target: LOG_TARGET, error, ?report, "a trip went wrong")
                        }
                    }
                    trips.last = Some(report);
                }
            }
            TripPhase::Uncovering => {
                if !trips.wiped || trips.clear {
                    trips.trip = None;
                    self.show.draws_latest = self.show.holds_simulation();
                }
            }
        }
        if swap {
            self.swap(scene, content);
        }
    }

    /// The swap, between two steps: see the [module docs](self).
    fn swap(&mut self, scene: &mut Scene, content: &mut Content) {
        let Some(trip) = &mut self.show.trips.trip else { return };
        trip.load = trip.started.elapsed();
        trip.swapped = Some(Stopwatch::start());
        trip.phase = TripPhase::Arriving;
        let target = trip.target.clone();
        // Validate presentation ground before moving a live run. A replay must still take its
        // recorded entry when the destination pack or ground failed to load.
        let prepared = if trip.error.is_some() {
            None
        } else {
            match zone_ground(content, target.zone) {
                Ok(ground) => Some(ground),
                Err(error) => {
                    trip.error = Some(error);
                    None
                }
            }
        };
        if !trip.stage_only
            && let Some(combat) = &mut self.combat
        {
            if trip.error.is_some() && !combat.is_replay() {
                return;
            }
            match combat
                .enter_for_stage(target.zone, &target.pack, target.arrive, |id| content.cooked_bytes(id))
            {
                Err(error) => {
                    trip.error.get_or_insert(error);
                    return;
                }
                Ok(Some(error)) => {
                    trip.error.get_or_insert(error);
                }
                Ok(None) => {}
            }
        }
        let Some((ground, surfaces)) = prepared else { return };
        if !trip.same {
            let Some(arrived) = scene.arrive_in_zone(target.zone, content) else {
                trip.error.get_or_insert_with(|| format!("the stage could not enter zone {}", target.zone));
                return;
            };
            // Nobody holds anybody there yet.
            self.show.greeting.forget_hold();
            self.show.holding.forget();
            trip.left = arrived.left.and_then(|left| match left {
                Ok(report) => Some(report),
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, "the last zone's pack stays mounted");
                    None
                }
            });
        }
        scene.stand_on(&ground);
        // The layers its footsteps read, built on a job before the zone was ready to arrive in (M6 W13c): the swap
        // builds none. A trip to the zone on stage keeps its own.
        let layers = scene.ground_layers();
        let show = &mut self.show;
        if let Some(combat) = &self.combat {
            // Whoever stayed behind leaves the stage as a defeated warrior does, then everyone left stands
            // where they came in.
            show.follow_roster(scene, combat.simulation(), combat.cast());
            if let Some(arena) = &mut show.arena {
                arena.arrive(combat.simulation(), combat.cast(), surfaces, layers);
            }
        }
        // Every ragdoll stands up (M6 A11).
        show.falls.arrive(scene.ragdoll_slots_mut());
        if let Some(cutins) = &mut show.cutins {
            cutins.cut(scene);
        }
        if let Some(cues) = &mut show.cues {
            scene.with_screen_effects(|stack, _| cues.start_over(stack));
        }
        scene.cut_view();
    }
}

/// What [`zone_ground`] finds: the world and its surfaces.
type Arrived = (PhysicsWorld, SurfaceMap);

/// What the stage stands on in zone `zone`: its colliders, its terrain and its ice, as the simulation's are, or none.
/// The zone's collision as presentation stands on it, and the kinds of ground its `surfaces` name there (M6 A6),
/// resolved against the same collider set, so a trip's fight hears its zone's ground as a loaded one does. The layers
/// its terrain's tiles paint, where those name a layer's kind (M6 W13b), aren't read here: the zone built them on a
/// job as it came (M6 W13c, `Scene::ground_layers`).
fn zone_ground(content: &Content, zone: AssetId) -> Result<Arrived, String> {
    let bytes = content.cooked_bytes(zone).ok_or_else(|| format!("zone {zone} isn't loaded"))?;
    let read = sapphire_zone::Zone::read(bytes).map_err(|error| error.to_string())?;
    let set = match read.simulation.colliders.as_ref().copied() {
        Some(id) => {
            let bytes =
                content.cooked_bytes(id).ok_or_else(|| format!("zone {zone}'s colliders aren't loaded"))?;
            Some(ColliderSet::read(bytes).map_err(|error| error.to_string())?)
        }
        None => None,
    };
    let surfaces = match (read.presentation.surfaces.as_ref(), set) {
        (Some(surfaces), Some(set)) => {
            SurfaceMap::new(surfaces, set.colliders.iter().map(|collider| collider.name.as_str()))
        }
        // No collider set: every ID is the terrain's, so only its kind can be named.
        (Some(surfaces), None) => SurfaceMap::new(surfaces, std::iter::empty()),
        (None, _) => SurfaceMap::default(),
    };
    // What its props are made of, in a zone that names no ground too (M7 D3b).
    let surfaces = surfaces.with_props(&read.presentation.props);
    let simulation = &read.simulation;
    // Past the set and the terrain's cells, the ice reads no kind (M6 V6b).
    let surfaces =
        surfaces.with_terrain_cells(simulation.terrain.as_ref().map_or(0, |field| field.cells.len()));
    let statics = zone_statics(set, simulation.terrain.as_ref(), &simulation.water)
        .map_err(|error| error.to_string())?;
    let world = PhysicsWorld::new(statics, 0).map_err(|error| error.to_string())?;
    Ok((world, surfaces))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::combat::{Combat, CombatOption, no_bindings};

    #[test]
    fn a_tier_change_under_the_wipe_rechecks_the_selected_entrance_before_swapping() {
        let mut fight = Fight::default();
        let target = ZoneTarget { zone: AssetId::from_bytes([1; 16]), pack: "home".into(), arrive: 42 };
        fight.show.set_zone_streaming(StreamSettings::DESKTOP);
        fight.show.trips.begin(target.clone(), false, None);
        for phase in [TripPhase::Covering, TripPhase::Swapping, TripPhase::Arriving] {
            let trip = fight.show.trips.trip.as_mut().expect("under way");
            trip.phase = phase;
            trip.asked = true;
            trip.ready = Some(Duration::ZERO);
            fight.show.set_zone_streaming(StreamSettings::MOBILE);
            let trip = fight.show.trips.trip.as_ref().expect("under way");
            assert_eq!(trip.target, target);
            assert_eq!(trip.asked, phase == TripPhase::Arriving);
            assert_eq!(trip.ready.is_some(), trip.asked);
            fight.show.set_zone_streaming(StreamSettings::DESKTOP);
        }
    }

    /// A replay's zone entry starts a trip inside the fixed step, and the step allocates nothing for it (M3
    /// Z1): the trip's first frame names the zone's pack from the simulation's ground.
    #[test]
    fn a_replays_trip_starts_in_a_step_with_no_allocation() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/zone-trip.sreplay");
        let combat = Combat::new(&CombatOption::Replay { path, to_end: true }).expect("reads");
        let mut fight = Fight::default();
        fight.attach_combat(Some(combat));
        assert!(sapphire_core::alloc::is_installed(), "this regression requires counting");
        loop {
            let scope = sapphire_core::alloc::AllocScope::begin();
            let held = fight.holds_step();
            let counts = scope.counts();
            if held {
                if sapphire_core::alloc::PER_THREAD_COUNTS {
                    assert_eq!((counts.allocations, counts.bytes), (0, 0), "starting a trip");
                }
                break;
            }
            let combat = fight.combat.as_mut().expect("attached");
            assert!(combat.ticks_left() != Some(0), "the replay took no trip");
            combat.step(&mut no_bindings);
        }
        let trip = fight.show.trips.trip.as_mut().expect("under way");
        assert_eq!(trip.phase, TripPhase::Covering);
        assert!(trip.target.pack.is_empty(), "named on its first frame");
        let entered = trip.entered.take().expect("a replay's entry");
        let simulation = fight.combat.as_ref().expect("attached").simulation();
        let pack = simulation.zone_ground(entered).expect("on the shelf").pack().to_owned();
        assert!(pack.starts_with("zone_"), "{pack}");

        // A missing presentation cook is an error after entry. The replay still crossed the door.
        let combat = fight.combat.as_mut().unwrap();
        let warning = combat.enter_for_stage(trip.target.zone, &pack, trip.target.arrive, |_| None).unwrap();
        assert!(warning.is_some());
        assert_eq!(combat.simulation().current_zone(), Some(entered));
    }

    #[test]
    fn a_recorded_exit_needs_a_shelved_zone_and_an_arrival_on_it() {
        let door = |stem, spawner| ZoneTarget {
            zone: sapphire_gameplay::replay::baked_zone(stem).unwrap().asset,
            pack: sapphire_zone::pack_name(stem),
            arrive: Name::new(spawner).as_u64(),
        };
        let hub = door("proving_hub", "from_ground");
        let ground = door("proving_ground", "player_start");
        for scenario in ["square-run", "ground-trip"] {
            let mut fight = Fight::default();
            let mut combat = Combat::new(&CombatOption::Run {
                scenario: scenario.to_owned(),
                start: Default::default(),
                script: None,
                keep: None,
            })
            .unwrap();
            combat.enter_zone(hub.zone, &hub.pack, hub.arrive, |_| None).unwrap();
            let before = combat.simulation().checksum();
            fight.attach_combat(Some(combat));
            assert!(fight.request_exit(door("proving_hub", "missing")).is_err());
            assert!(!fight.holds_step());
            if scenario == "square-run" {
                assert!(fight.request_exit(ground.clone()).is_err());
                assert!(!fight.holds_step());
                assert_eq!(fight.combat.as_ref().unwrap().simulation().checksum(), before);
                continue;
            }
            fight.request_exit(ground.clone()).unwrap();
            fight.request_exit(ground.clone()).unwrap();
            assert!(fight.request_exit(hub.clone()).is_err());
            assert_eq!(fight.show.trips.trip.as_ref().unwrap().target, ground);
            let combat = fight.combat.as_mut().unwrap();
            combat.enter_zone(ground.zone, &ground.pack, ground.arrive, |_| None).unwrap();
            let player = combat.simulation().actor(combat.cast()[0]).unwrap();
            assert_eq!(player.position.to_array(), [1., 0., 1.]);
        }
    }

    /// A cut-in playing as a trip swaps zones was the last one's: it doesn't go on over the next.
    #[cfg(feature = "dev")]
    #[test]
    fn a_trips_swap_cuts_the_cut_in_playing() {
        let id = AssetId::from_bytes([1; 16]);
        let zone = sapphire_zone::ZoneDocument::from_ron(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (
                grid: (cell_size: 16.0),
                spawners: [(name: "start", position: (1.0, 0.0, 1.0), spawns: "player")]))"#,
        )
        .expect("parses")
        .cook(sapphire_zone::ZoneGeometry::default())
        .expect("cooks");
        let mut content = crate::fight::content_tests::mounted_with_zone(id, &zone);
        let mut scene =
            Scene::with_character(sapphire_render::MeshHandle::from_raw(0), [[-1.; 3], [1.; 3]], false);
        let mut fight = Fight::default();
        fight.show.cutins = Some(Box::new(crate::cutin::tests::playing(0.1)));
        fight.begin_trip(ZoneTarget { zone: id, pack: String::new(), arrive: 1 }, false, None);
        let trip = fight.show.trips.trip.as_mut().unwrap();
        (trip.asked, trip.same, trip.phase) = (true, true, TripPhase::Swapping);
        fight.advance_trip(&mut scene, &mut content);
        let trip = fight.show.trips.trip.as_ref().unwrap();
        assert_eq!((trip.phase, trip.error.as_deref()), (TripPhase::Arriving, None));
        let cutins = fight.show.cutins().unwrap();
        assert_eq!((cutins.seconds(), cutins.stats().cut), (None, 1));
    }

    #[cfg(feature = "dev")]
    #[test]
    fn an_uncovered_trip_preserves_a_cutscenes_hold_on_the_latest_pose() {
        let mut content = crate::fight::content_tests::mounted();
        let mut scene =
            Scene::with_character(sapphire_render::MeshHandle::from_raw(0), [[-1.; 3], [1.; 3]], false);
        let mut fight = Fight::default();
        for held in [false, true] {
            let target = ZoneTarget { zone: AssetId::from_bytes([1; 16]), pack: String::new(), arrive: 1 };
            fight.begin_trip(target, false, None);
            assert!(fight.show.cue_sounds().held, "under a trip's wipe the fight's loops wait");
            let trip = fight.show.trips.trip.as_mut().unwrap();
            trip.asked = true;
            trip.phase = TripPhase::Uncovering;
            if held {
                let text = include_str!("../../../../content/sequences/square_look.timeline.ron");
                let timeline = sapphire_timeline::TimelineDocument::from_ron(text).unwrap().cook().unwrap();
                fight
                    .show
                    .play_timeline(std::sync::Arc::new(timeline), sapphire_sequencer::Origin::default());
            }
            fight.advance_trip(&mut scene, &mut content);
            assert_eq!(fight.show.holds_simulation(), held);
            assert_eq!(fight.show.alpha_of_fighters(0.25), if held { 1.0 } else { 0.25 });
            assert_eq!(fight.show.cue_sounds().held, held);
            assert_eq!(fight.show.trip_phase(), None);
        }
    }
}
