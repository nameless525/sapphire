//! Where a cue's mark stands, and the cue that says a perfect dodge is open (M4 A5, "cues by shape").
//!
//! A fight's warnings are marks over a fighter's head, each a shape of its own, so they read whatever
//! colours a player sees (m4-plan §3, "Colour"): the table's rows place them at [`EffectPlace::Crown`],
//! which [`Stand`] gives. One comes from the simulation's own cues, `telegraph` as a heavy's wind-up
//! starts. [`CueMarks`] fires the other two on the actor they're about, as cues of their own that no
//! document has to name:
//!
//! - [`DODGE_WINDOW`], read from the moves themselves, when a dodge pressed now would meet a foe's next
//!   strike inside the player's perfect window;
//! - [`NAMED_PHASE`], when an enemy says one of its named phases' names as a hit crosses it, so a new
//!   boss's phases are marked with no row of their own: its documents stay under `content/` alone (exit
//!   test 2). A row for the phase's own name still fires as well, for anything else it should show.
//!
//! One more is a blow's rather than a mark: [`ULTIMATE_LAND`], where the player's ultimate lands, on the step its
//! hit does, so what its row plays opens inside that hit's own hitstop (M6 N15).
//!
//! Everything here reads the simulation and changes nothing in it, so no checksum moves.
//!
//! [`EffectPlace::Crown`]: crate::EffectPlace::Crown

use sapphire_core::Name;
use sapphire_gameplay::{About, ActorId, CueEvent, CueFrom, GroundMode, Simulation};
use sapphire_math::Vec3;
use sapphire_moves::Shape;
use sapphire_vfx::Placement;

use crate::{CueDispatcher, CueStep, Side};

/// The cue [`CueMarks`] fires on the foe whose strike a dodge pressed now would perfectly meet.
pub const DODGE_WINDOW: &str = "dodge_window";

/// The cue [`CueMarks`] fires on an enemy whose named phase a hit just crossed.
pub const NAMED_PHASE: &str = "named_phase";

/// The cue [`CueMarks`] fires where a blow of the player's ultimate lands, carrying the blow's hit (M6 N15): once a
/// step, however many it lands on. An ultimate is a move with a `cinematic`, so a new one's landing is dressed with
/// no row of its own, and no move's document, whose bytes a recording is bound to, has to name this.
pub const ULTIMATE_LAND: &str = "ultimate_land";

/// How far over the top of its body a fighter's crown mark stands, in metres: clear of a raised blade
/// or arm, and close enough to read as its.
pub const CROWN_CLEARANCE: f32 = 0.45;

/// Where a fighter stands, for a cue's effects: its feet, the top of its body, which way it faces, the ground
/// under it, and when its running move next strikes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    pub feet: Vec3,
    /// Over its feet, as high as its highest hurtbox reaches as it stands.
    pub crown: Vec3,
    /// Radians about +Y from facing +Z, as the simulation turns it (M5 L5, `EffectPlace::Facing`).
    pub yaw: f32,
    /// The ground's normal under its feet, as its controller last read it: +Y where it has none (M5 L7,
    /// `EffectPlace::Ground`).
    pub ground: Vec3,
    /// Seconds on its own clock from the start of the step just taken until its running move's next strike
    /// lands, if one is still to come: what an effect spawned on its clock after that step lives until, since
    /// that step's time is the first the effect ages by (M5 L7, a telegraph's decal).
    pub strike: Option<f32>,
    /// The height of the ground under its feet while its controller stands or slides on it, and `None` while
    /// it's in the air: the floor a cue's colliding particles land on (M6 N2). The simulation keeps no height
    /// for the ground under an airborne actor, so a jumping or launched one gives none.
    pub floor: Option<f32>,
    /// What the effects its cues play draw their coloured layers in (M6 N15, [`VfxWorld::set_tint`]): its element, a
    /// linear colour, which the game says ([`Self::tinted`]), as the simulation knows none. White otherwise.
    ///
    /// [`VfxWorld::set_tint`]: sapphire_vfx::VfxWorld::set_tint
    pub tint: Vec3,
    /// How high over its feet the top of its hair is, for a character whose face a blow mustn't cover (M6 N15,
    /// [`Self::with_face`]): `None`, as for a foe, leaves a blow's effects where it lands.
    pub face: Option<f32>,
    /// Whose side it's on (M6 W27, [`Self::on_side`]), which chooses among a cue's rows. The simulation's factions say
    /// who may strike whom and not which the player's is, so the game says it: `None` in a fight with no sides, where
    /// a cue's rows with no side fire.
    pub side: Option<Side>,
}

/// How far down from the top of a character's hair its chin is, in metres, and how far over the hair a blow that
/// landed between them draws ([`Stand::clear_of_the_face`]).
const FACE: f32 = 0.34;
const OVER_THE_HAIR: f32 = 0.08;

/// How far under its chin a blow's effects still reach a face, and how far off the body, toward who struck, a blow
/// that landed there draws.
const UNDER_THE_CHIN: f32 = 0.3;
const OFF_THE_BODY: f32 = 0.22;

impl Stand {
    /// Where the simulation has `actor`: its feet at its position, its crown over them as high as the
    /// highest of its fighter's hurtboxes reaches. With no fighter, its crown is its feet.
    #[must_use]
    pub fn of(sim: &Simulation, actor: ActorId) -> Option<Self> {
        let view = sim.actor(actor)?;
        let library = sim.move_library();
        let set = view.moves.set.and_then(|set| library.current(set));
        let hurtboxes =
            set.and_then(|set| set.fighter()).map(|fighter| &fighter.hurtboxes[..]).unwrap_or_default();
        let top = hurtboxes
            .iter()
            .map(|hurtbox| hurtbox.local.translation[1] + reach(hurtbox.shape))
            .fold(0.0, f32::max);
        // The next strike as `DodgeWindows` finds it, on the actor's own clock.
        let strike = view.moves.current.and_then(|current| {
            let mv = library.get(current.at)?;
            let strikes = mv.hitboxes.iter().filter(|hitbox| hitbox.attack.is_some());
            let next =
                strikes.map(|hitbox| hitbox.span.start()).filter(|&start| start > current.elapsed).min()?;
            Some((next - current.elapsed).as_secs_f32() + view.clock_delta.as_secs_f32())
        });
        let state = view.controller.state;
        let floor = (state.mode != GroundMode::Airborne).then_some(view.position.y);
        let ground = state.ground_normal;
        let ground =
            if ground.is_finite() && ground.length_squared() > 1e-6 { ground.normalize() } else { Vec3::Y };
        Some(Self {
            feet: view.position,
            crown: view.position + Vec3::Y * top,
            yaw: view.yaw,
            ground,
            strike,
            floor,
            tint: Vec3::ONE,
            face: None,
            side: None,
        })
    }

    /// The same stand, its effects in `tint` (M6 N15).
    #[must_use]
    pub fn tinted(self, tint: Vec3) -> Self {
        Self { tint, ..self }
    }

    /// The same stand with a face to keep clear, the top of its hair `top` over its feet (M6 N15).
    #[must_use]
    pub fn with_face(self, top: f32) -> Self {
        Self { face: Some(top), ..self }
    }

    /// The same stand, on `side` (M6 W27).
    #[must_use]
    pub fn on_side(self, side: Option<Side>) -> Self {
        Self { side, ..self }
    }

    /// Where a blow placed at `at`, its +Y the blow's normal, draws on this one (M6 N15): there, but for a face to
    /// keep clear. A blow on the face draws over the hair above it and opens upward, and one just under the chin a
    /// little off the body, toward who struck and at its own height, whatever way the surface it landed on leans: a
    /// star, its rays and its ring frame the face and never cross it.
    pub(crate) fn clear_of_the_face(&self, at: Placement) -> Placement {
        let Some(top) = self.face.map(|top| self.feet.y + top) else { return at };
        let (chin, height) = (top - FACE, at.position.y);
        if (chin..=top + OVER_THE_HAIR).contains(&height) {
            Placement::at(Vec3::new(at.position.x, top + OVER_THE_HAIR, at.position.z))
        } else if (chin - UNDER_THE_CHIN..chin).contains(&height) {
            let out = (at.rotation * Vec3::Y).with_y(0.0).normalize_or_zero();
            Placement { position: at.position + out * OFF_THE_BODY, ..at }
        } else {
            at
        }
    }

    /// Standing at `feet` facing `yaw` on flat ground, its crown as high as `height`, with no strike to come:
    /// what a stage with no simulation behind it stands its effects on.
    #[must_use]
    pub fn standing(feet: Vec3, height: f32, yaw: f32) -> Self {
        Self {
            feet,
            crown: feet + Vec3::Y * height,
            yaw,
            ground: Vec3::Y,
            strike: None,
            floor: Some(feet.y),
            tint: Vec3::ONE,
            face: None,
            side: None,
        }
    }

    /// The same stand moved to `feet`, its crown as high over them, facing as it did on the same ground, its
    /// floor under them if it had one.
    #[must_use]
    pub fn moved_to(self, feet: Vec3) -> Self {
        let floor = self.floor.map(|_| feet.y);
        Self { feet, crown: feet + (self.crown - self.feet), floor, ..self }
    }
}

/// How far a shape reaches from its centre, whichever way it's turned.
fn reach(shape: Shape) -> f32 {
    match shape {
        Shape::Sphere { radius } => radius,
        Shape::Capsule { radius, length } => 0.5 * length + radius,
        Shape::Box { half_extents } => Vec3::from(half_extents).length(),
    }
}

/// Fires the cues no document names (`dodge_window`, `named_phase` and `ultimate_land`) through a
/// [`CueDispatcher`]'s table, after each step. Allocates nothing once [`Self::reserve_actors`] made room.
#[derive(Clone, Debug, Default)]
pub struct CueMarks {
    windows: DodgeWindows,
}

impl CueMarks {
    /// Reserves room for the simulation's whole actor pool, so no step allocates.
    pub fn reserve_actors(&mut self, capacity: usize) {
        self.windows.reserve_actors(capacity);
    }

    /// Forgets what it announced: a fight began again.
    pub fn start_over(&mut self) {
        self.windows.start_over();
    }

    /// After a step, and after the dispatcher read its cues: fires [`NAMED_PHASE`] on each enemy that said
    /// a named phase in it, and [`DODGE_WINDOW`] on each foe of `player` whose strike just came within a
    /// perfect dodge's reach; and [`ULTIMATE_LAND`] where the player's ultimate landed in it (M6 N15). Without a
    /// player, the phases alone.
    pub fn read_step(
        &mut self,
        sim: &Simulation,
        player: Option<ActorId>,
        dispatcher: &mut CueDispatcher,
        step: &mut CueStep<'_>,
    ) {
        self.read(sim, player, |cue, actor| dispatcher.fire_on_actor(cue, actor, step));
        if let Some(landing) = player.and_then(|player| ultimate_landing(sim, player)) {
            dispatcher.fire(&landing, step);
        }
    }

    /// [`Self::read_step`], calling `fire` with each cue and its actor instead of a dispatcher.
    pub fn read(&mut self, sim: &Simulation, player: Option<ActorId>, mut fire: impl FnMut(Name, ActorId)) {
        for actor in named_phases(sim) {
            fire(Name::new(NAMED_PHASE), actor);
        }
        if let Some(player) = player {
            self.windows.read_step(sim, player, |foe| fire(Name::new(DODGE_WINDOW), foe));
        }
    }
}

/// The first hit `player` landed in the latest step with a move that has a cinematic, its ultimate, as
/// [`ULTIMATE_LAND`].
pub fn ultimate_landing(sim: &Simulation, player: ActorId) -> Option<CueEvent> {
    let current = sim.actor(player)?.moves.current?;
    sim.move_library().get(current.at)?.cinematic()?;
    let hit = sim.cues().find(|cue| cue.from == CueFrom::Actor(player) && cue.about.landed().is_some())?;
    Some(CueEvent { cue: Name::new(ULTIMATE_LAND), ..hit })
}

/// The actors whose cues in the latest step name one of their own named phases: what resolve says as a hit
/// crosses one. A move's timed cue of the same name counts too, so a phase's name is best its own.
pub fn named_phases(sim: &Simulation) -> impl Iterator<Item = ActorId> + '_ {
    let library = sim.move_library();
    let is_phase = move |actor: ActorId, cue: Name| {
        let set = sim.actor(actor).and_then(|view| view.moves.set);
        let mind = set.and_then(|set| library.mind(set));
        mind.is_some_and(|mind| mind.phases().iter().any(|phase| phase.name() == Some(cue)))
    };
    sim.cues().filter_map(move |cue| {
        let CueFrom::Actor(actor) = cue.from;
        (cue.about == About::Nothing && is_phase(actor, cue.cue)).then_some(actor)
    })
}

/// Fires [`DODGE_WINDOW`] on each foe of the player as its next strike comes within reach of a perfect
/// dodge: as early as a dodge pressed then would still meet the strike's first tick inside the player's
/// perfect-dodge window, which is that window's end on the player's set (the latest of its moves').
/// Once per strike, so a frozen or slowed foe isn't announced again.
///
/// It reads the windows the simulation runs on, so a run whose timing assist widens the player's (M4 A6)
/// moves the cue with them, and a player with no perfect dodge gets none.
#[derive(Clone, Debug, Default)]
struct DodgeWindows {
    /// Each foe announced, with the move's serial and its strike's start in sub-ticks.
    told: Vec<(ActorId, u32, u64)>,
}

impl DodgeWindows {
    /// Reserves room for the simulation's whole actor pool, so no step allocates.
    pub fn reserve_actors(&mut self, capacity: usize) {
        self.told.reserve(capacity.saturating_sub(self.told.len()));
    }

    /// Forgets what it announced: a fight began again.
    pub fn start_over(&mut self) {
        self.told.clear();
    }

    /// After a step: calls `fire` with each foe of `player` whose next strike just came within reach.
    /// Allocates nothing once [`Self::reserve_actors`] made room.
    pub fn read_step(&mut self, sim: &Simulation, player: ActorId, mut fire: impl FnMut(ActorId)) {
        self.told.retain(|&(actor, ..)| sim.actor(actor).is_some());
        let Some(player) = sim.actor(player) else { return };
        let library = sim.move_library();
        let widen = sim.assist_widths(player.id).dodge;
        let Some(lead) = player.moves.set.and_then(|set| perfect_reach(library.current(set)?, widen)) else {
            return;
        };
        let faction = player.fighter.faction();
        for foe in sim.actors() {
            if foe.id == player.id
                || foe.fighter.is_defeated()
                || !foe.fighter.faction().is_hostile_to(faction)
            {
                continue;
            }
            let Some(current) = foe.moves.current else { continue };
            let Some(mv) = library.get(current.at) else { continue };
            let now = current.elapsed.as_subticks();
            let strikes = mv.hitboxes.iter().filter(|hitbox| hitbox.attack.is_some());
            let next =
                strikes.map(|hitbox| hitbox.span.start().as_subticks()).filter(|&start| start > now).min();
            let Some(start) = next.filter(|&start| start - now <= lead) else { continue };
            let strike = (foe.id, current.serial, start);
            match self.told.iter().position(|(actor, ..)| *actor == foe.id) {
                Some(index) if self.told[index] == strike => continue,
                Some(index) => self.told[index] = strike,
                // At most one record per live foe. Reserving the pool avoids growth here.
                None => self.told.push(strike),
            }
            fire(foe.id);
        }
    }
}

/// How far ahead of a strike a dodge can start and still meet it in a perfect window, in sub-ticks: the
/// latest end of any perfect-dodge window of `set` that can fire, as the timing assist widens it by `widen`
/// ticks. `None` if none can.
fn perfect_reach(set: &sapphire_moves::MoveSet, widen: u32) -> Option<u64> {
    let windows = set.moves().iter().flat_map(|mv| mv.perfect_dodge.iter().map(move |window| (mv, window)));
    let firing = windows.filter(|(_, window)| window.volume.is_some());
    firing.map(|(mv, window)| mv.widened_dodge(window, widen).end().as_subticks()).max()
}
