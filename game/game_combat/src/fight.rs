//! A fight on a scene: what carries a simulation to the frame.
//!
//! [`FightShow`] holds what a fight has on the stage: the arena's actors, its warriors and the blades, who the
//! party has on the field, the cues firing and the world clock's share of a fight's slow motion. All of it is
//! ordinary entities in the scene's world, placed from what the simulation says of its actors, so the scene
//! itself knows nothing of a fight (`sapphire_stage::SceneShow`).
//!
//! [`Fight`] is that beside the simulation it follows, as a stage runs them: one step of each, in spec §4.5's
//! order.

mod falls;
mod greeting;
mod holding;
mod listing;
#[cfg(feature = "dev")]
mod live_terrain;
#[cfg(feature = "dev")]
pub use live_terrain::LiveTerrainStats;
mod overhead_profile;
mod posing;
mod reading;
mod stock_arena;

use crate::dialogue::DialogueRunner;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use sapphire_anim::{AnimStats, FaceOrder, Skeleton};
use sapphire_assets::mesh::Mesh;
use sapphire_assets::ragdoll::CookedRagdoll;
use sapphire_assets::{AssetId, Handle};
#[cfg(feature = "dev")]
use sapphire_camera::CameraTuning;
use sapphire_colliders::ColliderSet;
use sapphire_cues::RumbleSink;
use sapphire_dialogue::DialogueView;
use sapphire_ecs::prelude::*;
use sapphire_gameplay::body::{BodySample, HeadAuthority};
use sapphire_gameplay::replay::{KindOfEnemy, LiveMoves};
use sapphire_gameplay::{RunKey, Simulation};
use sapphire_ground::{GroundProp, PropNumber, Weight};
use sapphire_math::{Mat4, Vec2, Vec3};
use sapphire_moves::Enemy;
use sapphire_platform::AppInitError;
use sapphire_render::quality::TierId;
use sapphire_render::{
    CharacterDetail, DepthFade, EffectScale, Focus, MeshHandle, PipelineInventory, PostParams, Renderer,
    UiDrawList, VfxFrame,
};
use sapphire_rhi::GpuContext;
use sapphire_sequencer::{FocusFollow, Origin, Playing, TimelinePlayer};
use sapphire_stage::cutin::CutInShot;
use sapphire_stage::ragdolls::{MeshBody, RagdollSlots, ragdoll_cap};
use sapphire_time::{
    SUBTICKS_PER_TICK, ScaleHandle, ScaleSource, ScaledClock, Stopwatch, TICK_HZ, TimeScale,
};
use sapphire_timeline::Timeline;
use sapphire_vfx::VfxBudget;
use sapphire_world::cutin::CutInLibrary;
use sapphire_world::fade::ProximityFade;
use sapphire_world::light_rig::{CharacterLightRig, LightRigId};
#[cfg(feature = "dev")]
use sapphire_world::screen_effects::EffectLibrary;
use sapphire_world::streaming::StreamSettings;
use sapphire_world::weather::lightning::ScreenRule;
use sapphire_zone::{SurfaceMap, TerrainTile};

use crate::LOG_TARGET;
use crate::arena::{
    ArenaActors, ArenaEnemy, ArenaGround, ArenaShot, COLLIDERS, FightPlace, FighterKind, PLAYER_EYES,
    RosterChange, StagedKind,
};
use crate::blade::HeldBlade;
#[cfg(feature = "dev")]
use crate::combat::SessionRecorder;
use crate::combat::{Combat, CombatOption, no_bindings};
use crate::combat_views::{CombatViews, Facade, VisiblePose};
use crate::cues::{CueShow, CueStage};
use crate::cutin::CutIns;
use crate::elements::Elements;
use crate::enemy::{self, EnemyMeshes, Look};
use crate::playable::{self, PartyKinds};
#[cfg(feature = "dev")]
use sapphire_gameplay::replay::document_file_name;
use sapphire_stage::anim_graph::ClipTable;
use sapphire_stage::animate::{SpringKey, SpringRole};
use sapphire_stage::audio::{CueSounds, Heard, Said};
use sapphire_stage::bodies::{Finished, FixedBodyRenderer, GraphDriver, List, Posing};
use sapphire_stage::content::{Content, GraphKey};
use sapphire_stage::{FrameLaps, HeldWeapon, PlayableLook, StageDesc, lookdev, vfx};
use sapphire_stage::{RenderMesh, RenderPose, RenderTransform};

use crate::documents::FightDocuments;
use crate::faces::DialogueFaces;
use crate::party_looks::{self, Drawn, PartyLooks};
use crate::timeline::{self, TimelineShow};
use sapphire_stage::scene::{
    Breathless, CharacterLevels, DEFAULT_TIME_OF_DAY, Fade, Figure, Footfall, Grip, HeldItem, LookDev,
    NearFade, Scene, ZoneShow, ZoneStanding, ZoneTarget, stream_settings,
};
use sapphire_stage::turntable::Turntable;
use sapphire_stage::{ContentChanges, Placing, SceneShow};

/// Whose graph is the enemy's: the warrior's, and numbered for each other kind of enemy with a graph or a
/// skeleton of its own ([`FightShow::load_kinds`]).
pub const ENEMY_GRAPH: GraphKey = GraphKey::new("enemy");

/// The most kinds of enemy one fight draws, the warrior among them.
pub const MAX_KINDS: usize = 8;

/// How a fight's enemies fade as the camera nears them (M4 C7), measured from a capsule as wide as each is
/// framed ([`NearFade::Reach`]): whole two metres out, gone half a metre out, easing between, so a fighter
/// the eye comes within a pace of dithers away as the reference games' near-camera fade does. A fighter, a
/// boss's cloth or a held lance that near the eye covers a quarter of a 10° field and more, and swept across
/// the view whole it flashes (WCAG 2.3.1): the ward's court, where an enemy's red lance crossed the view half
/// a metre from the eye after an ultimate, and its terrace, where the boss's red cloth moved under it. The
/// player fades by the scene's own range from its body, only as the camera clips into it; what anyone holds
/// fades with them.
pub const FIGHTER_FADE: ProximityFade = ProximityFade { start: 2.0, end: 0.5 };

/// How a fight's view fades the leaves the camera backs into, a tree's crown having nothing to stop it: whole four metres
/// before the eye, gone a metre and a half before it. One of the ward's leaf cards is up to 0.75 m across and covers a
/// quarter of a 10° field from about four metres in, so a crown the eye passes through flashes with every leaf (WCAG
/// 2.3.1) and hides the fight. From 2 m to 0.5 m stopped the flashes but left the fight behind the leaves.
pub const FOLIAGE_FADE: DepthFade = DepthFade { whole: 4.0, gone: 1.5 };

/// How it fades the posts, lintels, walls and roofs the camera passes: whole 1.6 metres before the eye, gone 0.4 m
/// before it. A gate's post half a metre off covers a quarter of a 10° field and more, and a camera that turns by it
/// while the fight moves flashes (WCAG 2.3.1): the ward's garden and its market in the rain, seven transitions a
/// second each where the limit is six. From 0.8 m to 0.3 m the market still did.
pub const SOLID_FADE: DepthFade = DepthFade { whole: 1.6, gone: 0.4 };

/// What the arena (`--arena`) stands on and how it's framed, around what the look-dev stage draws,
/// and the enemy who fights there.
pub struct Arena {
    pub enemy: EnemyMeshes,
    pub held: enemy::Held,
    pub shot: ArenaShot,
    pub look: LookDev,
    pub ground: ArenaGround,
}

/// How far ahead of a timeline's cuts, in seconds, the zone streams for where they land: time for the cells
/// there to load and be placed on a phone's budget, which a 64 m cell's few hundred entities take a few
/// frames of (M3 Q3).
const CUT_LOOKAHEAD: f32 = 1.5;

/// What a fight's stand needs of its scenario, and nothing of its run: the scenario checked, where it stands,
/// the playable kind its player stands as (whose look the stand reads from the content), and its kinds of
/// enemy. Reading the documents they come from is a
/// third of a stand on the frame's thread, so a boot reads them on a worker while its renderer builds (M4
/// H4).
pub struct StandPlan {
    place: FightPlace,
    playable: playable::PartyMember,
    /// The kind each of its party's members draws as, if it has a party (M5 C8).
    party: Option<PartyKinds>,
    kinds: Vec<KindOfEnemy>,
}

impl StandPlan {
    /// The plan for the scenario named `scenario`, with a party if `party`.
    ///
    /// # Errors
    ///
    /// If the scenario can't stand here ([`crate::arena::check_scenario`]), or its documents don't read.
    pub fn of(scenario: &str, party: bool) -> Result<Self, String> {
        crate::arena::check_scenario_named(scenario, party)?;
        let place = FightPlace::of(scenario).map_err(|error| error.to_string())?;
        let playable = playable::player_of_scenario(scenario)?;
        let party = playable::party_of_scenario(scenario)?;
        let kinds = crate::combat::kinds_of_enemy_in(scenario)?;
        Ok(Self { place, playable, party, kinds })
    }

    /// The plan for `combat`'s scenario.
    ///
    /// # Errors
    ///
    /// As [`Self::of`].
    pub fn of_combat(combat: &Combat) -> Result<Self, String> {
        Self::of(combat.scenario(), combat.simulation().party().is_formed())
    }

    /// The zone it stands in, by its stem: the town's for a fight on the arena's colliders.
    #[must_use]
    pub fn zone_stem(&self) -> &'static str {
        self.place.zone.map_or(lookdev::TOWN_STEM, |(stem, _)| stem)
    }
}

/// A fight standing a part a frame ([`Fight::stand_part`], M4 H4): the ground and the enemy's meshes; the
/// arena's town (M4 Z3e), or the zone's day and light rigs, then its probe grid (M4 H8), then its cells; what
/// those cells place in the scene (M4 H8); the timelines, the dialogue and the graphs; and the fighters, once the
/// character's clearance is fitted on the warm-up pool. No part is more than a frame of a boot's screen can hold.
pub struct FightStand {
    combat: Option<Combat>,
    plan: StandPlan,
    tier: TierId,
    /// Whether the clearance is fitted off the frame, as a boot's is: a stand in one go fits it in place.
    off_frame: bool,
    fit: Option<lookdev::ClearanceFit>,
    part: StandPart,
}

impl FightStand {
    /// `combat`, prepared, to stand as `plan` says on `tier`, in one go.
    fn new(combat: Combat, plan: StandPlan, tier: TierId) -> Self {
        Self { combat: Some(combat), plan, tier, off_frame: false, fit: None, part: StandPart::Place }
    }

    /// `combat`, prepared, to stand as `plan` says on `tier`, a part a frame, its fit off the frame.
    #[must_use]
    pub fn over_frames(combat: Combat, plan: StandPlan, tier: TierId) -> Self {
        Self { off_frame: true, ..Self::new(combat, plan, tier) }
    }

    /// The part [`Fight::stand_part`] stands next, by name: for a boot's log of what each frame stood (M4 H8).
    #[must_use]
    pub const fn next_part(&self) -> &'static str {
        match self.part {
            StandPart::Place => "place",
            StandPart::InTown(..) => "town",
            StandPart::TownZone => "town zone",
            StandPart::TownCells(_) => "town cells",
            StandPart::InZone(..) => "zone",
            StandPart::ZoneLit(..) => "zone's grid",
            StandPart::Zone(..) => "zone cells",
            StandPart::Placed => "placed",
            StandPart::Timelines => "timelines",
            StandPart::Fighters => "fighters",
            StandPart::Failed => "failed",
            StandPart::Complete => "complete",
        }
    }
}

/// What the warm-up pool made of a [`NextRun`].
enum PreparedRun {
    /// Set up and checked.
    Ready(Box<Combat>),
    /// One to prepare on the frame, with the content: the stock arena's fight before its bodies are loaded.
    OnTheFrame,
    /// Why it can't stand.
    Failed(String),
}

/// A run starting over off the frame (M4 H4, M6 J2), from [`Fight::prepare_run_off_frame`]: set up and checked on
/// the warm-up pool, while the frames go on (a game's under its restart's wipe, a bench's after its fight's end),
/// and taken by [`Self::poll`] on the first frame it's ready, or waited for ([`Self::wait`]). What's left on that
/// frame is standing it, which is the caller's. It answers once, with the run or why there's none, and is spent
/// after; dropping it before then lets go of the run the pool's preparing.
pub struct NextRun {
    prepared: mpsc::Receiver<PreparedRun>,
    option: CombatOption,
    /// Whether the run is checked for the arena ([`crate::arena::check_scenario`]), as its first stand was.
    on_the_arena: bool,
    /// Whether [`Self::poll`] or [`Self::wait`] has answered, after which it's spent.
    answered: bool,
}

impl NextRun {
    /// The run once it's ready, `Ok(None)` while the pool's still at it: a frame's whole share of the preparation,
    /// which allocates nothing until it's ready. The stock arena's fight before its bodies are loaded (each
    /// [`Fight`]'s first) is prepared here, on the frame, with what `content` gives.
    ///
    /// # Errors
    ///
    /// Why it can't stand, that its preparation panicked, or that it has already answered.
    pub fn poll<'a>(
        &mut self,
        fight: &mut Fight,
        content: impl FnOnce() -> Result<&'a mut Content, AppInitError>,
    ) -> Result<Option<Box<Combat>>, String> {
        let received = self.prepared.try_recv();
        self.answer(fight, content, received)
    }

    /// The run, waiting on this thread until the pool has prepared it: for a caller whose frames mustn't follow how
    /// long the preparation takes, a counting walk's (M6 line 50), which counts a fight's restart as one frame
    /// whatever the machine's load. As [`Self::poll`] otherwise. It's the one wait of a frame on the warm-up pool,
    /// the exception `sapphire_jobs`' docs name: never for a timed or shipped frame.
    ///
    /// # Errors
    ///
    /// As [`Self::poll`]'s.
    pub fn wait<'a>(
        &mut self,
        fight: &mut Fight,
        content: impl FnOnce() -> Result<&'a mut Content, AppInitError>,
    ) -> Result<Box<Combat>, String> {
        // A spent one answers that it's spent, rather than wait on a pool that has sent all it will.
        let received = if self.answered {
            Err(mpsc::TryRecvError::Disconnected)
        } else {
            self.prepared.recv().map_err(|_| mpsc::TryRecvError::Disconnected)
        };
        self.answer(fight, content, received)?
            .ok_or_else(|| "the run's preparation answered nothing".to_owned())
    }

    /// What the pool sent, `received`, as the run, `Ok(None)` while there's nothing yet.
    fn answer<'a>(
        &mut self,
        fight: &mut Fight,
        content: impl FnOnce() -> Result<&'a mut Content, AppInitError>,
        received: Result<PreparedRun, mpsc::TryRecvError>,
    ) -> Result<Option<Box<Combat>>, String> {
        if self.answered {
            return Err("the run was already taken or refused".to_owned());
        }
        self.answered = !matches!(received, Err(mpsc::TryRecvError::Empty));
        let combat = match received {
            Ok(PreparedRun::Ready(combat)) => return Ok(Some(combat)),
            Ok(PreparedRun::OnTheFrame) => {
                fight.prepare_stock_combat_with(&self.option, content).map_err(|error| error.to_string())?
            }
            Ok(PreparedRun::Failed(error)) => return Err(error),
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => return Err("the run's preparation panicked".to_owned()),
        };
        if self.on_the_arena {
            crate::arena::check_scenario(&combat, combat.simulation().party().is_formed())?;
        }
        Ok(Some(Box::new(combat)))
    }
}

/// The part of a [`FightStand`] that's next.
enum StandPart {
    Place,
    /// The arena's town, for a fight on its colliders, then its zone and its cells.
    InTown(RenderPose, Figure, ZoneArena),
    TownZone,
    TownCells(ZoneStanding),
    InZone(RenderPose, Figure, ZoneArena),
    /// The zone's pipelines and probe grid, on a frame of their own since M4 H8.
    ZoneLit(ZoneStanding, ZoneArena),
    Zone(ZoneStanding, ZoneArena),
    /// The cells the zone's load screen brought in, placed in the scene: the title's first frame did it all, at
    /// once, until M4 H8.
    Placed,
    Timelines,
    Fighters,
    Failed,
    Complete,
}

/// What [`FightShow::spawn_zone_arena`] stands in a zone: the arena's, but the town.
pub struct ZoneArena {
    pub enemy: EnemyMeshes,
    pub held: enemy::Held,
    pub shot: ArenaShot,
    pub ground: ArenaGround,
}

/// The characters playing a graph, with everything that follows their skeletons.
type GraphPlayers = QueryState<(
    Entity,
    &'static mut GraphDriver,
    &'static mut RenderPose,
    &'static mut Figure,
    &'static mut CharacterLightRig,
    &'static RenderTransform,
    Option<&'static mut CharacterLevels>,
)>;

/// A kind of enemy as a fight has loaded it: its cooked document, and what its look names, held for as long
/// as this is.
struct KindAssets {
    /// Its document's ID.
    id: AssetId,
    _document: Handle<Enemy>,
    /// What draws it, read from that.
    look: Look,
    /// Its model, and what it holds, if that's a mesh of its own.
    mesh: Handle<Mesh>,
    _held: Option<Handle<Mesh>>,
    /// The skeleton its model's skin names, and that skeleton's ID.
    skeleton: Option<Handle<Skeleton>>,
    skeleton_id: Option<AssetId>,
    /// That skeleton's cooked ragdoll profile (M6 A13), if the cook made one: a kind with none plays its authored
    /// defeat.
    ragdoll: Option<Handle<CookedRagdoll>>,
    /// Its model's body, whose limits hold its falls' joints.
    body: MeshBody,
    /// The versions of those two that its falls were last made from.
    fall_versions: (u32, u32),
    /// Its meshes on the renderer.
    meshes: EnemyMeshes,
    /// The versions of its mesh and skeleton last seen ([`FightShow::take_kind_changed`]).
    versions: (u32, u32),
    /// The number of the graph it plays ([`ENEMY_GRAPH`]): the place of the first kind with its graph and its
    /// skeleton, so kinds that draw alike share one.
    graph_slot: usize,
    /// A new version of it landed that its other parts don't fit yet ([`FightShow::replace_kind`]).
    waits: bool,
}

/// What loading has given a fight, which stays loaded for as long as this does.
#[derive(Default)]
struct FightAssets {
    /// The kinds of enemy (`--look-dev enemy`, `--arena`): the warrior first, which a fight always has
    /// ([`FightShow::load_enemy`]), then those the fight names ([`FightShow::load_kinds`]).
    kinds: Vec<KindAssets>,
    /// The weapon the character's playable kind holds (`--blade on`).
    blade: Option<Handle<Mesh>>,
    /// The weapons a party's other kinds hold (M5 C8), which a swap to one of them draws.
    party_weapons: Vec<Handle<Mesh>>,
    /// The arena's colliders (`--arena`'s).
    colliders: Option<Handle<ColliderSet>>,
}

/// What a step of a fight did that an interface drawn over it has to hear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Followed {
    /// Someone else came in for the player, and for the foe the player has.
    pub came_in: [bool; 2],
    /// A new fight began, and everything stands somewhere else.
    pub started_over: bool,
}

const HERO_HEAD: HeadAuthority = HeadAuthority {
    movement: sapphire_core::Name::new("light_3"),
    retained: 1.0,
    source_ticks: [7.0, 11.0, 16.0, 22.0],
};

struct FixedFighter {
    renderer: FixedBodyRenderer,
    actor: sapphire_gameplay::ActorId,
}

struct ImpactPair {
    actors: [sapphire_gameplay::ActorId; 2],
    samples: [BodySample; 2],
    held: Option<[sapphire_anim::GraphStepStamp; 2]>,
    presented: [bool; 2],
    release: Option<ImpactRelease>,
}

struct ImpactRelease {
    origins: [BodySample; 2],
    start: Option<[sapphire_anim::GraphStepStamp; 2]>,
}

impl ImpactRelease {
    fn valid(&self, current: [Option<sapphire_anim::GraphStepStamp>; 2]) -> bool {
        self.start.is_some_and(|start| {
            start.into_iter().zip(current).all(|(origin, now)| {
                now.is_some_and(|now| {
                    now.step >= origin.step
                        && now.generation == origin.generation
                        && now.owner_now >= origin.owner_now
                })
            })
        })
    }
}

impl ImpactPair {
    fn is_held(&self, simulation: &Simulation) -> bool {
        self.held
            .is_some_and(|held| Self::retains(held, self.actors.map(|actor| simulation.body_stamp(actor))))
    }

    fn retains(
        held: [sapphire_anim::GraphStepStamp; 2],
        current: [Option<sapphire_anim::GraphStepStamp>; 2],
    ) -> bool {
        held.into_iter().zip(current).all(|(contact, current)| {
            current.is_some_and(|current| {
                current.step >= contact.step
                    && current.generation == contact.generation
                    && current.owner_now == contact.owner_now
            })
        })
    }

    fn follow(&mut self, simulation: &Simulation, cut: bool) {
        if cut {
            self.held = None;
            self.presented = [false; 2];
            if let Some(release) = &mut self.release {
                release.start = None;
            }
            return;
        }
        let stamps = self.actors.map(|actor| simulation.body_stamp(actor));
        if self.held.is_some_and(|held| Self::retains(held, stamps)) {
            return;
        }
        let stopped = self.held.take();
        let presented = std::mem::take(&mut self.presented);
        if let Some(release) = &mut self.release {
            if let Some(stopped) = stopped
                && presented.into_iter().all(|shown| shown)
            {
                let paired = self.actors.into_iter().zip(&mut release.origins).zip(stopped).all(
                    |((actor, origin), held)| {
                        simulation.read_body(actor, 0.0, origin)
                            && origin.span().is_some_and(|span| {
                                span.before.generation == held.generation
                                    && span.after.generation == held.generation
                                    && span.before.owner_now == held.owner_now
                            })
                    },
                );
                release.start = paired.then_some(stopped);
            }
            if let Some(start) = release.start {
                let expired = self.actors.into_iter().zip(start).all(|(actor, start)| {
                    simulation.actor(actor).is_some_and(|view| {
                        view.clock_now
                            .as_subticks()
                            .saturating_sub(view.clock_delta.as_subticks())
                            .saturating_sub(start.owner_now.as_subticks())
                            >= FixedBodyRenderer::IMPACT_RELEASE_TICKS * SUBTICKS_PER_TICK as u64
                    })
                });
                let interrupted = simulation
                    .hits()
                    .events()
                    .iter()
                    .any(|hit| self.actors.contains(&hit.attacker) || self.actors.contains(&hit.target));
                if expired || interrupted || !release.valid(stamps) {
                    release.start = None;
                }
            }
        }
        let Some(hit) = simulation.applied_overhead_contact() else { return };
        if hit.pair_stop_ticks == 0 || [hit.event.target, hit.event.attacker] != self.actors {
            return;
        }
        let spans = [hit.witness.target, hit.witness.attacker];
        let paired =
            self.actors.into_iter().zip(&mut self.samples).zip(spans).all(|((actor, buffer), span)| {
                simulation.read_body(actor, hit.witness.witnessed_fraction, buffer)
                    && buffer.span() == Some(span)
            });
        if paired {
            self.held = Some(spans.map(|span| span.after));
        }
    }
}

/// What stands another warrior of a kind on the stage, as a simulation asks for one.
struct WarriorStock {
    meshes: EnemyMeshes,
    held: enemy::Held,
    /// What it plays, in a fight whose fighters play graphs: never itself played.
    driver: Option<GraphDriver>,
}

/// The entities that draw one warrior: its body and its blade, if its kind holds one, and which kind it is,
/// by that kind's place in the fight's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Warrior {
    body: Entity,
    blade: Option<Entity>,
    kind: usize,
    /// Whether its blade was put away, as its hand is somebody else's to take.
    is_unarmed: bool,
}

/// What a fight has on the scene. Empty, it plays nothing and costs a few branches a frame.
#[derive(Default)]
pub struct FightShow {
    assets: FightAssets,
    /// The warriors and their blades: one with `--look-dev enemy`, and with `--arena` as many as the fight
    /// has actors for.
    warriors: Vec<Warrior>,
    /// What stands the next of each kind, with `--arena`, in the kinds' order: the warrior's first.
    stocks: Vec<WarriorStock>,
    /// Warriors with no [`RenderMesh`], so nothing draws them and nothing poses them, who have what they need
    /// to come on as their kind: those whose actors have gone, and those a zone's encounters will want
    /// ([`Self::follow_volumes`]). A warrior who comes on from here allocates nothing.
    spares: Vec<Warrior>,
    /// The fight's encounters as the stage follows them (M3 W5).
    volumes: volumes::Volumes,
    /// The character's blade, with `--blade on`.
    blade: Option<HeldBlade>,
    /// The arena's actors, with `--arena`.
    arena: Option<Box<ArenaActors>>,
    /// A fight's slow motion on the scene's world clock, while it runs: how slow, and its scale there.
    slow_motion: [Option<(TimeScale, ScaleHandle)>; ScaledClock::SCALE_CAPACITY],
    /// Whether the arena's fighters play graphs ([`Self::play_fighters`]).
    fighters_posed: bool,
    fixed_fighters: [Option<FixedFighter>; 2],
    impact: Option<ImpactPair>,
    /// Which party member the character draws as, with `--party`.
    party_looks: Option<Drawn>,
    /// The kind each of the party's members draws as, once [`Self::load_party`] has loaded them (M5 C8).
    party_kinds: Option<PartyKinds>,
    /// Key of the first cast member's name, for their element in a fight without a party.
    player_name: Option<String>,
    /// A fight's cues, fired (`--cues`, M2 E3).
    cues: Option<CueShow>,
    /// The timeline playing (M3 Q1), in place rather than boxed: a run the simulation starts starts this in a
    /// fixed step, which allocates nothing (M3 Q3).
    timeline: Option<TimelineShow>,
    /// What plays beside each of the simulation's timelines, by its ID (M3 Q3): what a run the simulation
    /// starts shows, found by its asset ID ([`Self::hold_timelines`]).
    timelines: Vec<Arc<Timeline>>,
    /// How many of the simulation's runs presentation has followed, so it starts each once.
    timelines_followed: u64,
    /// The ticks of real time cutscenes have held the simulation for this run, which the fighters' graphs
    /// add to its clock so that a track's rows blend in and out while it stands still (M3 Q3).
    held_ticks: f64,
    /// The zone's frames with a place in reach still to come when the timeline playing first presented, so
    /// that its end can say how many it added (M3 Q3).
    timeline_unready: Option<u64>,
    /// Follows the playing timeline's focus keys (M5 L8): a role's head as it moves, and the fade with the
    /// camera's blend back once it ends. A new one for each timeline shown.
    focus: FocusFollow,
    /// This frame's focus, for post.
    frame_focus: Focus,
    /// Fighters draw on the latest step, not between it and the one before: something has held the
    /// simulation, and the next step hasn't come. Past that, a frame can't draw earlier than this one did.
    /// The fight's loops wait for that step too ([`Self::cue_sounds`]).
    draws_latest: bool,
    /// Made once: a query made each frame would allocate.
    graph_players: Option<GraphPlayers>,
    /// What poses each fighter this frame, by its place in the roster ([`listing`]), and what listing them came to.
    roster: Vec<listing::Fighter>,
    posing_stats: AnimStats,
    /// The sound of a cut-in stood as this frame was posed, to play once it's read.
    cutin_sound: Option<AssetId>,
    /// The frame's fighters as it poses them, and their work, kept empty between frames so a frame's lists
    /// allocate nothing (M5 C1, [`posing`]).
    posing: Vec<posing::Gathered<'static>>,
    /// The ragdolls its enemies fall as when their defeats land (M6 A11), a few for each kind.
    falls: falls::Falls,
    fighter_jobs: Vec<posing::FighterJob<'static>>,
    /// The hand that one of a zone's people offers the player.
    greeting: greeting::Greeting,
    /// Whom the timeline playing has hold each other.
    holding: holding::Holding,
    /// The run last followed.
    followed_run: Option<RunKey>,
    /// The run whose props were placed last, and how many runs have had some placed: see [`Self::number_run`].
    placed_run: Option<RunKey>,
    placed_runs: u64,
    /// How long the last frame's camera took: the arena's director or plain follow.
    camera_time: Duration,
    /// Zone trips (M3 W4).
    trips: trip::Trips,
    /// The player's shake setting (M4 A2), 0 to 1, for every shake and rumble the fight's cues fire: none
    /// plays them as authored.
    shake: Option<f32>,
    /// Real seconds since the fighters' faces last moved, held by a pause and nothing else (M5 C5).
    face_dt: f32,
    /// How many timelines the stage has shown: what tells one run's face keys, rows and holds from another's (M5 C5).
    timeline_generation: u32,
    /// The faces the open conversation's lines have set (M5 C5).
    dialogue_faces: DialogueFaces,
    /// The expression photo mode holds on the player's face over every other (M6 W18).
    held_face: crate::faces::HeldFace,
    /// What the audio said this frame: a conversation's voice and its mouth (M5 C6).
    said: Option<Said>,
    /// How much of the screen effects shows, as the player's flashes and camera motion say (M4 A2).
    effect_scale: EffectScale,
    /// The cues' ground decals aren't drawn (`--decals off`, M5 L7): what keeps an older golden's frame as it
    /// was. They still play, unseen, as they take no random numbers.
    decals_off: bool,
    /// The cues' bends aren't drawn (`--distortion off`, M5 L6): what keeps an older golden's frame as it was.
    /// They still play, unseen, as they take no random numbers.
    distortion_off: bool,
    /// The lights the cues' effects cast aren't drawn (M6 N13, a dev build's `--vfx-lights off`): the
    /// `effect-lights` probe's off arm. They still play, unseen.
    effect_lights_off: bool,
    /// The particles' bends the cues' effects draw aren't drawn (M6 N13, a dev build's `--vfx-bends off`): the
    /// `sprite-bends` probe's off arm. They still play, unseen.
    effect_bends_off: bool,
    /// The cut-ins a fight's cues ask for (M5 L10), with its cues.
    cutins: Option<Box<CutIns>>,
    /// True with `--cutins off`, which the cut-ins it plays from then on keep to.
    cutins_off: bool,
    /// True with `--cutins full`: the cues' cut-ins drawn across the whole frame, from the next cues played.
    cutins_full_frame: bool,
    /// A library the next cues played take their cut-ins from instead of the shipped one (`--cutin-library`).
    cutin_library: Option<CutInLibrary>,
}

impl FightShow {
    /// Loads until the warrior's kind is resident, and the meshes its look names, the enemy and its blade,
    /// are on `renderer`, with their materials and the maps they name, and the warrior's skeleton is
    /// resident, and returns their meshes: the load screen of `--look-dev enemy` and `--arena`. They stay
    /// loaded from then on. On a new renderer, every kind loaded so far goes to it again, as each kind's
    /// meshes ([`Self::set_enemy_meshes`]).
    pub fn load_enemy(
        &mut self,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<EnemyMeshes, AppInitError> {
        if self.assets.kinds.is_empty() {
            let warrior = load_kind(enemy::KIND, &[], content, renderer, gpu)?;
            self.assets.kinds.push(warrior);
        } else {
            for place in 0..self.assets.kinds.len() {
                let id = self.assets.kinds[place].id;
                let again = load_kind(id, &self.assets.kinds[..place], content, renderer, gpu)?;
                self.assets.kinds[place] = again;
            }
        }
        Ok(self.assets.kinds[0].meshes)
    }

    /// Loads each of `kinds` the fight hasn't, as [`Self::load_enemy`] does the warrior, with its held pose,
    /// and in a fight whose fighters play graphs its graph and a driver over it, and has the arena draw each
    /// fighter on a kind's set as that kind (M3 B3b). Kinds that draw with the same assets share them: a mesh
    /// or a clip is uploaded once. Call it with a fight's kinds once the arena stands
    /// ([`Self::spawn_arena`]) and its fighters play ([`Self::play_fighters`]), before the fight's first
    /// step, so a warrior of every kind comes on with nothing to load. Each gets as many falls as `tier` holds
    /// ragdolls. Nothing without the arena.
    pub fn load_kinds(
        &mut self,
        kinds: &[KindOfEnemy],
        tier: TierId,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        if self.arena.is_none() {
            return Ok(());
        }
        self.falls.hold(ragdoll_cap(tier) as usize);
        if self.assets.kinds.is_empty() || self.stocks.len() != self.assets.kinds.len() {
            return Err(AppInitError::msg("the warrior stands before any other kind of enemy can"));
        }
        let graphs = self.plays_graphs();
        let mut table = Vec::with_capacity(kinds.len());
        for kind in kinds {
            let place = match self.assets.kinds.iter().position(|loaded| loaded.id == kind.kind) {
                Some(place) => place,
                None if self.assets.kinds.len() == MAX_KINDS => {
                    let error = format!("a fight draws up to {MAX_KINDS} kinds of enemy, and this has more");
                    return Err(AppInitError::msg(error));
                }
                None => self.stand_by_kind(kind.kind, graphs, content, renderer, gpu)?,
            };
            table.push(StagedKind { set: kind.set, place, name: kind.name.clone(), boss: kind.boss });
        }
        for place in 0..self.assets.kinds.len() {
            if !self.falls.has_kind(place) {
                self.stock_falls(place, content, None);
            }
        }
        if let Some(arena) = &mut self.arena {
            arena.set_kinds(table);
        }
        Ok(())
    }

    /// Makes the falls of the kind at `place` (M6 A11), in a fight whose fighters play graphs, in place of
    /// any it had, which give their slots back to `slots`. A kind that can't fall (a reload included) has
    /// none, so it plays its authored defeat and never lends a fall made for other joints.
    fn stock_falls(&mut self, place: usize, content: &Content, slots: Option<&mut RagdollSlots>) {
        let made = match self.falls_mold(place, content) {
            Ok(mold) => self.falls.stock(place, mold, slots),
            Err(error) => self.falls.stock(place, None, slots).and(Err(error)),
        };
        if let Err(error) = made
            && self.fighters_posed
        {
            let what = if self.falls.has_kind(place) {
                falls::FEWER_FALLS
            } else {
                "a kind of enemy plays its defeat and doesn't fall"
            };
            tracing::warn!(target: LOG_TARGET, %error, "{what}");
        }
    }

    /// What the falls of the kind at `place` are made from, or why it has none.
    fn falls_mold(&self, place: usize, content: &Content) -> Result<Option<falls::Mold>, String> {
        if !self.plays_graphs() {
            return Err("its fighters don't play graphs".to_owned());
        }
        let kind = self.kind_assets(place).map_err(|error| error.to_string())?;
        let skin = content.mesh_copy(kind.look.mesh).and_then(|mesh| mesh.skin.as_ref());
        let skeleton = kind.skeleton.as_ref().and_then(|handle| Some((handle, content.read(handle)?)));
        let (Some(skin), Some((handle, skeleton))) = (skin, skeleton) else {
            return Err("its skin or skeleton isn't loaded".to_owned());
        };
        let cooked = kind.ragdoll.as_ref().ok_or("its skeleton cooked no ragdoll profile")?;
        let cooked = content.read(cooked).ok_or("its ragdoll profile isn't loaded")?;
        let failed = |error| format!("enemy {}: {error}", kind.id);
        let Some((profile, pose)) = enemy::falls(skin, skeleton, cooked).map_err(failed)? else {
            return Ok(None);
        };
        let limits = kind.body.limits(handle, content).map_err(failed)?;
        Ok(limits.map(|limits| falls::Mold { profile, limits, pose }))
    }

    /// Whether the ragdoll profile or the body of the kind at `place` has a new version since its falls were last
    /// made (M6 A13): they are made again from it. Allocates nothing.
    fn take_ragdoll_changed(&mut self, place: usize, content: &Content) -> bool {
        let Some(kind) = self.assets.kinds.get_mut(place) else { return false };
        if kind.ragdoll.is_none() {
            return false;
        }
        let versions = fall_versions_of(&kind.ragdoll, &kind.body, content);
        std::mem::replace(&mut kind.fall_versions, versions) != versions
    }

    /// Asks every enemy standing that neither holds a fall nor lies as one fell to fall as a ragdoll at the
    /// first frame on or past each of the simulation's `ticks`, defeated or not, each once a run
    /// (`--defeat-burst`, M6 A11): a dev tool, what fills a tier's ragdoll cap in a fight with too few
    /// defeats to, and what falls once those have come to rest. Empty stops it.
    pub fn set_defeat_burst(&mut self, ticks: &[u64]) {
        self.falls.set_burst(ticks);
    }

    /// Holds enemies' heavy-hit reactions on powered ragdolls (M6 A12, on by default), or, off, plays them
    /// as their graphs have them, A8's path to the bit (`--powered-reactions`, a dev flag).
    pub fn set_powered_reactions(&mut self, on: bool) {
        self.falls.set_powered(on);
    }

    /// Whether an arena stands with fighters who play graphs.
    fn plays_graphs(&self) -> bool {
        self.fighters_posed && self.arena.is_some()
    }

    /// Loads the kind of enemy `id` and makes what stands its warriors, with a driver if `graphs`, and returns its
    /// place.
    fn stand_by_kind(
        &mut self,
        id: AssetId,
        graphs: bool,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<usize, AppInitError> {
        let kind = load_kind(id, &self.assets.kinds, content, renderer, gpu)?;
        let place = self.assets.kinds.len();
        let (meshes, owns_graph) = (kind.meshes, kind.graph_slot == place);
        self.assets.kinds.push(kind);
        let held = self.held_of(place, content)?;
        if graphs && owns_graph {
            self.load_graph_of(place, content, renderer, gpu)?;
        }
        let driver = graphs.then(|| self.driver_of(place, content)).transpose()?;
        self.stocks.push(WarriorStock { meshes, held, driver });
        Ok(place)
    }

    /// The kind of enemy at `place`, once [`Self::load_enemy`] or [`Self::load_kinds`] has loaded it.
    fn kind_assets(&self, place: usize) -> Result<&KindAssets, AppInitError> {
        self.assets.kinds.get(place).ok_or_else(|| AppInitError::msg("the enemy isn't loaded"))
    }

    /// The number of the graph the kind at `place` plays: the warrior's with no kinds loaded.
    fn graph_slot(&self, place: usize) -> usize {
        self.assets.kinds.get(place).map_or(0, |kind| kind.graph_slot)
    }

    /// Whose graph the kind at `place` plays.
    fn graph_key(&self, place: usize) -> GraphKey {
        ENEMY_GRAPH.numbered(self.graph_slot(place) as u16)
    }

    /// Whether the mesh or skeleton of the kind at `place` has a new version since the last call or since it
    /// loaded, whichever way it came; they may land frames apart. Allocates nothing.
    fn take_kind_changed(&mut self, place: usize, content: &Content) -> bool {
        let Some(kind) = self.assets.kinds.get_mut(place) else { return false };
        let versions = versions_of(kind, content);
        std::mem::replace(&mut kind.versions, versions) != versions
    }

    /// The versions the warrior's mesh and skeleton are at, once it's loaded: the first kind's, which the
    /// fight's own bodies pose.
    pub(crate) fn enemy_versions(&self, content: &Content) -> Option<(u32, u32)> {
        self.assets.kinds.first().map(|kind| versions_of(kind, content))
    }

    /// The enemy's held pose, from what [`Self::load_enemy`] loaded.
    pub fn held_enemy(&self, content: &Content) -> Result<enemy::Held, AppInitError> {
        self.held_of(0, content)
    }

    /// The held pose of the kind at `place`.
    fn held_of(&self, place: usize, content: &Content) -> Result<enemy::Held, AppInitError> {
        let kind = self.kind_assets(place)?;
        let skin = content.mesh_copy(kind.look.mesh).and_then(|mesh| mesh.skin.as_ref());
        let skeleton = kind.skeleton.as_ref().and_then(|skeleton| content.read(skeleton));
        let (Some(skin), Some(skeleton)) = (skin, skeleton) else {
            return Err(AppInitError::msg("the enemy isn't loaded"));
        };
        enemy::held(skin, skeleton, &kind.look).map_err(AppInitError::msg)
    }

    /// Loads the enemy's graph as `Content::load_graph` does the character's.
    pub fn load_enemy_graph(
        &mut self,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        self.load_graph_of(0, content, renderer, gpu)
    }

    /// Loads the graph of the kind at `place`, as its own number.
    fn load_graph_of(
        &self,
        place: usize,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let kind = self.kind_assets(place)?;
        content.load_graph_of(self.graph_key(place), kind.skeleton.clone(), kind.look.graph, renderer, gpu)
    }

    /// A graph driver for the enemy, from what [`Self::load_enemy`] and [`Self::load_enemy_graph`] loaded.
    pub fn enemy_driver(&self, content: &Content) -> Result<GraphDriver, AppInitError> {
        self.driver_of(0, content)
    }

    /// A graph driver for the kind at `place`.
    fn driver_of(&self, place: usize, content: &Content) -> Result<GraphDriver, AppInitError> {
        let binding = self.binding(place, content)?;
        let kind = self.kind_assets(place)?;
        let skin = content.mesh_copy(kind.look.mesh).and_then(|mesh| mesh.skin.as_ref());
        let skeleton = kind.skeleton.as_ref().and_then(|skeleton| content.read(skeleton));
        let (Some(skin), Some(skeleton)) = (skin, skeleton) else {
            return Err(AppInitError::msg("the enemy isn't loaded"));
        };
        let (motion, body) = (content.character_motion(), content.body_tuning());
        let mesh_body = kind.skeleton.as_ref().map_or(Ok(None), |skeleton| kind.body.body(skeleton, content));
        mesh_body
            .and_then(|mesh_body| {
                let driver = enemy::driver(skin, skeleton, kind.look.shape, Arc::new(binding), motion, body)?;
                Ok(driver.with_mesh_body(mesh_body))
            })
            .map_err(|error| AppInitError::msg(format!("enemy {}: {error}", kind.id)))
    }

    /// The graph of the kind at `place` as it stands, bound to that kind: the one live tuning took, or the
    /// cooked one.
    fn binding(&self, place: usize, content: &Content) -> Result<sapphire_anim::GraphBinding, AppInitError> {
        let graph = content.graph_program_of(self.graph_key(place)).map_err(AppInitError::msg)?;
        self.binding_of(place, content, &graph).map_err(AppInitError::msg)
    }

    /// [`Self::binding`], for `graph` rather than the one it holds.
    fn binding_of(
        &self,
        place: usize,
        content: &Content,
        graph: &sapphire_anim::GraphProgram,
    ) -> Result<sapphire_anim::GraphBinding, String> {
        let kind = self.assets.kinds.get(place);
        let skeleton = kind.and_then(|kind| content.read(kind.skeleton.as_ref()?));
        let skeleton = skeleton.ok_or("the enemy's skeleton isn't loaded")?;
        let clips = content.graph_clips_of(self.graph_key(place));
        // Its humanoid bones, for an impact (M6 A8), found by the warrior's joint names (all of them, the legs'
        // too, as its IK finds them): a kind whose skeleton lacks one can't bind a graph with an impact, and
        // says which joint and which kind rather than failing later on `GraphBindError::NoImpactBone`.
        let rig = match graph.impact {
            Some(_) => Some(enemy::humanoid_rig(skeleton).map_err(|error| {
                let id = kind.map(|kind| kind.id.to_string()).unwrap_or_default();
                format!("the enemy {id}'s graph has an impact, but {error}")
            })?),
            None => None,
        };
        sapphire_anim::GraphBinding::from_program(
            graph,
            skeleton,
            rig.as_ref().map(|rig| rig.view()),
            0,
            &clips,
        )
        .map_err(|error| error.to_string())
    }

    /// Loads until the weapon the playable kind `look` holds is on `renderer`, with its material and the maps
    /// it names, and returns its mesh: the load screen of `--blade on`. It stays loaded from then on.
    pub fn load_sword(
        &mut self,
        look: &PlayableLook,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<MeshHandle, AppInitError> {
        let held = weapon_of(look).map_err(AppInitError::msg)?;
        let blade = content
            .hold(held.mesh, renderer, gpu)
            .map_err(|error| AppInitError::msg(format!("the blade didn't load: {error}")))?;
        self.assets.blade = Some(blade);
        Ok(content.mesh_on_renderer(held.mesh).expect("a ready mesh was uploaded here"))
    }

    /// Loads the arena's colliders until they're resident, and builds what the stage stands on from
    /// them: CPU data, which nothing uploads. Fails if the cook's colliders leave a spawn point in
    /// the air or in a wall ([`ArenaGround::new`]).
    pub fn load_arena_ground(
        &mut self,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<ArenaGround, AppInitError> {
        let handle: Handle<ColliderSet> = content
            .hold(COLLIDERS, renderer, gpu)
            .map_err(|error| AppInitError::msg(format!("the arena's colliders didn't load: {error}")))?;
        let set = content
            .read(&handle)
            .ok_or_else(|| AppInitError::msg("the arena's colliders aren't resident"))?;
        let ground = ArenaGround::new(set).map_err(AppInitError::msg)?;
        self.assets.colliders = Some(handle);
        Ok(ground)
    }

    /// As [`Self::load_arena_ground`], for a fight at `place` (M3 Q3): in a zone, its ground is the colliders
    /// the zone names, found through the zone by its stem, with the zone's terrain beside them (M6 W12b), and
    /// held to the ground the simulation stands on.
    pub fn load_fight_ground(
        &mut self,
        place: &FightPlace,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<ArenaGround, AppInitError> {
        let Some((stem, _)) = place.zone else { return self.load_arena_ground(content, renderer, gpu) };
        let zone = content.find_zone(stem)?;
        let id = content
            .read(&zone)
            .and_then(|zone| zone.simulation.colliders.as_ref().copied())
            .ok_or_else(|| AppInitError::msg(format!("zone {stem} names no colliders to fight on")))?;
        let handle: Handle<ColliderSet> = content
            .hold(id, renderer, gpu)
            .map_err(|error| AppInitError::msg(format!("zone {stem}'s colliders didn't load: {error}")))?;
        let set = content
            .read(&handle)
            .ok_or_else(|| AppInitError::msg(format!("zone {stem}'s colliders aren't resident")))?;
        // Its terrain, if it has one, stands beside the set, and its ice past them, as the simulation stands them
        // (M6 W12b, V6b).
        let simulation = content.read(&zone).map(|zone| &zone.simulation);
        let terrain = simulation.and_then(|simulation| simulation.terrain.as_ref());
        let water = simulation.map_or(&[][..], |simulation| simulation.water.as_slice());
        let ground = ArenaGround::at(set, terrain, water, place).map_err(AppInitError::msg)?;
        // The kinds of ground its colliders are (M6 A6), by name against the set the world stands, so a footstep
        // hears grass over the lawn: presentation's half of the zone, read once here.
        let presentation = content.read(&zone).map(|zone| &zone.presentation);
        let surfaces = presentation.and_then(|presentation| presentation.surfaces.as_ref());
        let names = set.colliders.iter().map(|collider| collider.name.as_str());
        // Past the set and the terrain's cells, the ice reads no kind (M6 V6b).
        let cells = terrain.map_or(0, |field| field.cells.len());
        let map = surfaces.map_or_else(SurfaceMap::default, |surfaces| {
            SurfaceMap::new(surfaces, names).with_terrain_cells(cells)
        });
        // What its props are made of, in a zone that names no ground too (M7 D3b).
        let ground = ground.with_surfaces(map.with_props(presentation.map_or(&[], |zone| &zone.props)));
        // The layers its terrain's tiles paint, where its surfaces name a layer's kind (M6 W13b), so a foot on the
        // rock hears rock: its tiles held until they're in and read once here, none for a zone naming none.
        let tiles = content
            .read(&zone)
            .map(|zone| crate::arena::layered_tiles(&zone.presentation))
            .unwrap_or_default();
        let held = tiles
            .iter()
            .map(|&tile| content.hold::<TerrainTile>(tile, renderer, gpu))
            .collect::<Result<Vec<_>, _>>()?;
        let layers = crate::arena::ground_layers(&tiles, |id| content.cooked_bytes(id))
            .map_err(|error| AppInitError::msg(format!("zone {stem}'s terrain: {error}")))?;
        drop(held);
        let ground = ground.with_layers(layers);
        self.assets.colliders = Some(handle);
        Ok(ground)
    }

    /// Builds the arena (`--arena`, [`crate::arena`]): the look-dev stage's town, day and light rigs
    /// where the town stands, with the character at the player's spawn point and the enemy
    /// ([`crate::enemy`]) and its blade at the enemy's. Unlike the look-dev stage, the town stays still
    /// and they move, so none of them has a turntable: [`Self::follow_simulation`] carries each actor's
    /// root here.
    pub fn spawn_arena(&mut self, scene: &mut Scene, arena: Arena) {
        let Arena { enemy, held, shot, look, ground } = arena;
        scene.spawn_town(Vec3::ZERO, look);
        self.spawn_fighters(scene, enemy, held, shot, ground);
    }

    /// As [`Self::spawn_arena`], for a fight in a zone the scene already stands in ([`Scene::stand_in_zone`],
    /// M3 Q3): its day, light rigs and ground are the zone's, and nothing of the town is spawned.
    pub fn spawn_zone_arena(&mut self, scene: &mut Scene, arena: ZoneArena) {
        let ZoneArena { enemy, held, shot, ground } = arena;
        self.spawn_fighters(scene, enemy, held, shot, ground);
    }

    /// Stands a fight in a zone in one go (M6 T16b): the scene in the zone at the spawner `zone` names
    /// ([`Scene::stand_in_zone`]: its day, light rigs and probe grid, and the cells around it loaded and placed by
    /// the next frame), its crowd standing there too ([`Scene::finish_ambient`]), and `arena`'s fighters in it
    /// ([`Self::spawn_zone_arena`]). So its first frame draws what a later one does, whenever a read finishes. The
    /// one route a fight in a zone stands by at once: the sandbox's `--arena` on a zone's scenario, and
    /// [`Fight::stand_prepared`], which the game's captures and tests and the editor's viewport stand by. A boot
    /// stands the same zone over frames ([`Fight::stand_part`]).
    pub fn stand_in_zone(
        &mut self,
        scene: &mut Scene,
        zone: ZoneShow<'_>,
        arena: ZoneArena,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        // The zones a trip brings in stream as this one does, far proxies too (M6 J7b), as a boot's stand says.
        self.set_zone_streaming(zone.settings);
        scene.stand_in_zone(zone, content, renderer, gpu)?;
        scene.finish_ambient(content, renderer, gpu);
        self.spawn_zone_arena(scene, arena);
        Ok(())
    }

    fn spawn_fighters(
        &mut self,
        scene: &mut Scene,
        enemy: EnemyMeshes,
        held: enemy::Held,
        shot: ArenaShot,
        ground: ArenaGround,
    ) {
        scene.world_mut().insert_resource(shot.camera(ground.spawns().player.position()));
        // The layers its load read for footsteps are the zone on stage's, which the stage counts (M6 W13c).
        scene.hold_ground_layers(ground.layers());
        // Fighters near the eye fade (M4 C7): the player as the camera clips into it, the others by
        // `FIGHTER_FADE`, which `spawn_warrior` gives them.
        scene.set_fade(Fade::Proximity(ProximityFade::default()));
        // And so do the leaves it backs into.
        scene.set_foliage_fade(FOLIAGE_FADE);
        // And the posts and walls it passes.
        scene.set_solid_fade(SOLID_FADE);
        let character = scene.character();
        scene.world_mut().entity_mut(character).remove::<Turntable>();
        let stock = WarriorStock { meshes: enemy, held: held.clone(), driver: None };
        self.spawn_enemy(scene, enemy, held);
        let enemy = arena_enemy(self.warriors[0], &stock);
        self.stocks = vec![stock];
        let place = ground.stand(scene);
        self.arena = Some(Box::new(ArenaActors::new(character, enemy, shot, place)));
    }

    /// Poses the arena's fighters by these graphs from now on, from what the simulation says of them
    /// ([`crate::arena`]). They hold what they have until a fight steps. Nothing without `--arena`.
    pub fn play_fighters(&mut self, scene: &mut Scene, player: GraphDriver, enemy: GraphDriver) {
        let Some(arena) = &self.arena else { return };
        let warrior = arena.entity(1);
        let player = player
            .with_ground_turn()
            // The two-handed finisher spots through its rising hilt before its arms descend.
            .with_authored_head_look(HERO_HEAD.movement, HERO_HEAD.retained, HERO_HEAD.source_ticks);
        scene.pose_character_by_graph(player);
        let world = scene.world_mut();
        world.entity_mut(warrior).insert(enemy.clone());
        if let Some(stock) = self.stocks.first_mut() {
            stock.driver = Some(enemy);
        }
        self.graph_players = Some(world.query());
        self.fighters_posed = true;
    }

    fn follow_combat(&mut self, scene: &mut Scene, combat: &Combat) -> Followed {
        if let Some(arena) = &mut self.arena {
            arena.set_lock_on_level(combat.lock_on_level());
        }
        self.follow_simulation(scene, combat.simulation(), combat.cast())
    }

    /// Takes the arena's actors from `simulation`, after a step of it: nothing without `--arena`.
    /// `cast` is its scenario's, the player first. Whatever the stage, the scene's world clock takes up
    /// the fight's slow motion, as the simulation's does from its next step.
    pub fn follow_simulation(
        &mut self,
        scene: &mut Scene,
        simulation: &Simulation,
        cast: &[sapphire_gameplay::ActorId],
    ) -> Followed {
        let run = simulation.run();
        let started_over = self.followed_run.replace(run).is_some_and(|followed| followed != run);
        if started_over {
            // The last run's prints, weather and characters' soaking and breath aren't this one's, though they're in
            // the same zone (M6 V7, after M6 Z3's review).
            scene.start_run_over();
            self.forget_hands();
        }
        self.follow_slow_motion(scene, simulation);
        if let Some(cues) = &mut self.cues {
            cues.prepare(simulation);
        }
        self.follow_timelines(simulation, started_over);
        self.draws_latest = self.holds_simulation();
        if let Some(show) = &mut self.timeline {
            show.follow(simulation);
        }
        self.follow_roster(scene, simulation, cast);
        let mut followed = Followed { started_over, ..Followed::default() };
        if let Some(arena) = &mut self.arena {
            arena.hold(self.held_ticks);
            followed.came_in = arena.follow(simulation, cast);
            for (index, fixed) in self.fixed_fighters.iter_mut().enumerate() {
                if let Some(fixed) = fixed
                    && (started_over || (index == 0 && followed.came_in[0]))
                {
                    fixed.renderer.discontinuity();
                }
            }
        }
        if let Some(impact) = &mut self.impact {
            impact.follow(simulation, started_over || followed.came_in.into_iter().any(|came_in| came_in));
        }
        if started_over {
            scene.cut_view();
            if let Some(cutins) = &mut self.cutins {
                cutins.cut(scene);
            }
            if let Some(cues) = &mut self.cues {
                scene.with_screen_effects(|stack, _| cues.start_over(stack));
            }
        }
        if let Some(mesh) = self.party_looks.as_mut().and_then(|drawn| drawn.follow(simulation.party())) {
            scene.set_character_mesh(mesh);
        }
        self.greet(scene, simulation, cast);
        followed
    }

    /// Has whoever of the zone's people greets offer the player a hand ([`greeting`]), if the player plays a graph.
    fn greet(&mut self, scene: &Scene, simulation: &Simulation, cast: &[sapphire_gameplay::ActorId]) {
        let player = cast.first().filter(|_| self.fighters_posed && self.arena.is_some());
        let player = player.and_then(|&player| simulation.actor(simulation.party().on_field(player)));
        let Some(player) = player else { return };
        let guest = greeting::Guest::of(&player, self.timeline.is_some());
        self.greeting.follow(&guest, scene);
    }

    /// Stands a warrior for each actor `simulation` has that needs one, and takes off those whose actors
    /// have gone. It costs a walk of the actors a step, and what it allocates only when someone comes.
    fn follow_roster(
        &mut self,
        scene: &mut Scene,
        simulation: &Simulation,
        cast: &[sapphire_gameplay::ActorId],
    ) {
        let Some(arena) = &mut self.arena else { return };
        let stood_before = self.warriors.len() + self.spares.len();
        let world = scene.world_mut();
        while let Some(change) = arena.next_change(simulation, cast) {
            match change {
                RosterChange::Left { warrior } => {
                    let place = self.warriors.iter().position(|standing| standing.body == warrior);
                    let warrior = self.warriors.remove(place.expect("it stood here"));
                    undraw(world, warrior);
                    self.spares.push(warrior);
                }
                RosterChange::Arrived(id) => {
                    let actor = simulation.actor(id).expect("it just arrived");
                    let kind = arena.kind_of(&actor);
                    let stock = self.stocks.get(kind).expect("an arena has what stands its warriors");
                    let warrior = match self.spares.iter().rposition(|spare| spare.kind == kind) {
                        Some(place) => {
                            let warrior = self.spares.swap_remove(place);
                            draw(world, warrior, stock.meshes);
                            warrior
                        }
                        None => {
                            self.volumes.missed();
                            stand_warrior(world, stock, kind)
                        }
                    };
                    self.warriors.push(warrior);
                    arena.stand(arena_enemy(warrior, stock), actor);
                }
            }
        }
        // Before a fight's first step, what's near stands at once; after it, a frame at a time.
        if self.volumes.unseen(simulation) {
            self.warm_volumes(scene, simulation, cast, volumes::Pace::AtOnce);
        }
        self.room_to_pose(scene, stood_before);
    }

    /// Room in the posing lists for everyone who's here or standing by, when more stand than
    /// `stood_before`, so a wave that comes on from the spares allocates nothing there either (M5 C1).
    fn room_to_pose(&mut self, scene: &mut Scene, stood_before: usize) {
        let stood = self.warriors.len() + self.spares.len();
        if stood > stood_before {
            scene.make_room_to_list(1 + stood);
            self.roster.reserve(1 + stood);
            self.posing.reserve(1 + stood);
            self.fighter_jobs.reserve(1 + stood);
        }
    }

    /// Keeps the scene's world clock with a fight's slow motion (M2 G4) and a timeline's time scale (M3 Q1),
    /// the scales a simulation puts on its world, so what the scene's clock times (screen effects, time of
    /// day, the wind and everything else on `FramePacket::time_seconds`) stays with the fighters and the
    /// effects on theirs.
    fn follow_slow_motion(&mut self, scene: &mut Scene, simulation: &Simulation) {
        let clock = &simulation.world().resource::<WorldClock>().0;
        let slowed = || {
            clock
                .scales()
                .filter(|scale| matches!(scale.source, ScaleSource::PerfectDodge | ScaleSource::Cinematic))
        };
        if slowed().eq(self.slow_motion.iter().flatten().map(|(scale, _)| *scale)) {
            return;
        }
        // Keep each factor so the clock carries fractional sub-ticks. Try the whole
        // replacement on a copy in case the scene's own scales leave too little room.
        let mut next = scene.world().resource::<WorldClock>().0.clone();
        for (_, handle) in self.slow_motion.iter().flatten() {
            next.pop_scale(*handle);
        }
        let mut handles = [None; ScaledClock::SCALE_CAPACITY];
        for (slot, scale) in handles.iter_mut().zip(slowed()) {
            match next.push_scale(scale.source, scale.per_mille) {
                Ok(handle) => *slot = Some((scale, handle)),
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, "the scene cannot take all the fight's scales");
                    return;
                }
            }
        }
        scene.world_clock_mut().0 = next;
        self.slow_motion = handles;
    }

    /// Takes the fight's scales off the scene's world clock and the world's sounds, until a step is next followed.
    fn let_go_of_slow_motion(&mut self, scene: &mut Scene) {
        for (_, handle) in std::mem::take(&mut self.slow_motion).into_iter().flatten() {
            scene.world_clock_mut().0.pop_scale(handle);
        }
        if let Some(cues) = &mut self.cues {
            cues.let_go_of_slow_motion();
        }
    }

    /// Gives the character each party member's mesh (`--party`): at startup, and after GPU device loss or
    /// a tier change, when whoever's on the field stays there.
    pub fn set_party_meshes(
        &mut self,
        scene: &mut Scene,
        meshes: [MeshHandle; sapphire_gameplay::PARTY_SLOTS],
    ) {
        let kinds = self
            .party_kinds
            .as_ref()
            .map_or([playable::KIND; sapphire_gameplay::PARTY_SLOTS], PartyKinds::kinds);
        let drawn =
            self.party_looks.map_or_else(|| Drawn::new(meshes, kinds), |drawn| drawn.on_new_renderer(meshes));
        self.party_looks = Some(drawn);
        scene.set_character_mesh(drawn.mesh());
    }

    /// After the kind on the field put on another look, or its own again (M6 W19, the wardrobe): each member
    /// drawn as its kind's own mesh draws what its kind now wears, so a swap away and back keeps the look; a member
    /// drawn as a recolor keeps its recolor. This is the one place a party takes a worn look: [`Self::party_meshes`]
    /// gives each member its kind's own. `base` is the character's own mesh, which the party's recolors are of.
    /// Nothing without a party.
    pub fn follow_look(&mut self, scene: &mut Scene, content: &Content, base: MeshHandle) {
        let Some(drawn) = self.party_looks else { return };
        let Some(meshes) = self.party_meshes(content, base) else { return };
        let kinds = drawn.kinds();
        let own = kinds.map(|kind| own_mesh(content, kind));
        let worn = |kind| content.worn(kind).and_then(|_| content.playable_mesh_on_renderer(kind));
        self.set_party_meshes(scene, party_looks::wear_looks(meshes, kinds, own, worn));
    }

    /// Each party member's mesh, given the character's, with `--party` and once the character has loaded:
    /// the recolor of its slot for a member of the character's kind, and its kind's own for one of another
    /// ([`Self::load_party`], M5 C8). Never what a kind wears: [`Self::follow_look`] puts that on.
    pub fn party_meshes(
        &self,
        content: &Content,
        character: MeshHandle,
    ) -> Option<[MeshHandle; sapphire_gameplay::PARTY_SLOTS]> {
        Self::party_meshes_of(self.party_kinds.as_ref(), content, character)
    }

    /// Finish pending uploads for a renderer replacement before publishing any of its handles.
    /// The playable documents and their mesh references survived the rebuild, but the uploads
    /// can still be queued after the main character has reached the new renderer.
    pub fn reload_party_meshes(
        &self,
        content: &mut Content,
        character: MeshHandle,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Option<[MeshHandle; sapphire_gameplay::PARTY_SLOTS]>, AppInitError> {
        if let Some(party) = self.party_kinds.as_ref().filter(|party| party.is_mixed()) {
            for kind in party.kinds() {
                let look = content.playable(kind).ok_or_else(|| AppInitError::msg(NO_KIND))?;
                let meshes = [Some(look.mesh), look.held.as_ref().map(|weapon| weapon.mesh)];
                for mesh in meshes.into_iter().flatten() {
                    if content.mesh_on_renderer(mesh).is_none() {
                        content.hold::<Mesh>(mesh, renderer, gpu)?;
                    }
                }
            }
        }
        let meshes = self.party_meshes(content, character);
        if self.party_looks.is_some() && meshes.is_none() {
            return Err(AppInitError::msg("the rebuilt renderer is missing a party mesh"));
        }
        Ok(meshes)
    }

    /// [`Self::party_meshes`] for a party whose members are `party`'s kinds, or the character's kind three
    /// times: for a caller whose show hasn't loaded them yet. With no recolors watching the uploads, every
    /// member of the character's kind draws as the character.
    pub fn party_meshes_of(
        party: Option<&PartyKinds>,
        content: &Content,
        character: MeshHandle,
    ) -> Option<[MeshHandle; sapphire_gameplay::PARTY_SLOTS]> {
        let looks = match content.upload_watcher::<PartyLooks>() {
            Some(looks) => looks.meshes(character)?,
            None => {
                party?;
                [character; sapphire_gameplay::PARTY_SLOTS]
            }
        };
        let Some(party) = party.filter(|party| party.is_mixed()) else { return Some(looks) };
        let own = party.kinds().map(|kind| own_mesh(content, kind));
        let [first, second, third] = own;
        Some(party_looks::of_kinds(looks, [first?, second?, third?], character))
    }

    /// Loads each playable kind `party`'s members draw as beside the character's (M5 C8): its document, its
    /// mesh, rig and skeleton, its graph and the weapon it holds, until they're on `renderer`, so a swap draws
    /// each member as itself. They stay loaded from then on. Nothing more for a party of the character's kind
    /// alone, nor without one.
    pub fn load_party(
        &mut self,
        party: Option<&PartyKinds>,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        self.party_kinds = party.cloned();
        let Some(party) = party else { return Ok(()) };
        for kind in party.kinds() {
            if content.playable(kind).is_some() {
                continue;
            }
            let look = playable::look(content, kind).map_err(AppInitError::msg)?;
            lookdev::load(content, &look, renderer, gpu)?;
            content.load_graph(kind, renderer, gpu)?;
            if let Some(held) = &look.held {
                let weapon = content.hold(held.mesh, renderer, gpu).map_err(|error| {
                    AppInitError::msg(format!("the playable kind {kind}'s weapon didn't load: {error}"))
                })?;
                self.assets.party_weapons.push(weapon);
            }
        }
        Ok(())
    }

    /// The keys of the names of the character and of each of its party's members, in the game's words, as
    /// their kinds name them (M5 C8): the member on the field's, and each slot's. None for a fight whose
    /// scenario names no kinds, whose HUD says what it always has.
    #[must_use]
    pub fn party_names(&self) -> Option<(&str, [Option<&str>; sapphire_gameplay::PARTY_SLOTS])> {
        let party = self.party_kinds.as_ref().filter(|party| party.is_mixed())?;
        let slots =
            party.slots().each_ref().map(|member| member.as_ref().and_then(|member| member.name.as_deref()));
        let drawn = self.party_looks?.kind();
        let on_field = party.slots().iter().flatten().find(|member| member.kind == drawn)?.name.as_deref()?;
        Some((on_field, slots))
    }

    /// A party's swap to a member of another kind (M5 C8): the character draws as that kind from here, with
    /// its mesh and the weapon it holds, and the scene poses it anew from where the last one stood
    /// (`Scene::follow_content`). Nothing while the member on the field is the kind it draws as.
    fn follow_party_kind(&mut self, scene: &mut Scene, content: &mut Content) {
        let mixed = self.party_kinds.as_ref().is_some_and(PartyKinds::is_mixed);
        let Some(drawn) = self.party_looks.filter(|_| mixed) else { return };
        let kind = drawn.kind();
        if content.character_kind() == Some(kind) {
            return;
        }
        if let Err(error) = content.draw_character_as(kind) {
            tracing::warn!(target: LOG_TARGET, error, "the character keeps the kind it draws as");
            return;
        }
        scene.set_character_mesh(drawn.mesh());
        self.hold_blade_of(scene, content, kind);
    }

    /// Puts the weapon the playable kind `kind` holds in the character's hand, where its socket has it, or
    /// takes the blade out of what's drawn while it holds none (M5 C8).
    fn hold_blade_of(&mut self, scene: &mut Scene, content: &Content, kind: AssetId) {
        if self.blade.is_none() {
            return;
        }
        let weapon = content.playable(kind).and_then(|look| look.held.as_ref()).and_then(|weapon| {
            let mesh = content.mesh_on_renderer(weapon.mesh)?;
            let hand = lookdev::held_hand(content, kind).ok()?;
            Some((mesh, hand, weapon.socket))
        });
        self.equip_blade(scene, weapon);
    }

    fn reserve_blade(&mut self, scene: &mut Scene, mesh: MeshHandle) {
        self.hold_blade(scene, mesh, Mat4::IDENTITY, Mat4::IDENTITY);
        self.equip_blade(scene, None);
    }

    fn equip_blade(&mut self, scene: &mut Scene, weapon: Option<(MeshHandle, Mat4, Mat4)>) {
        let Some(held) = &mut self.blade else { return };
        held.mesh = weapon.map(|(mesh, ..)| mesh);
        if let Some((_, hand, socket)) = weapon {
            held.socket = socket;
            held.held_hand = hand;
        }
        self.draw_blade(scene);
    }

    /// Puts the player's blade away, or takes it in hand again.
    fn put_blade_away(&mut self, scene: &mut Scene, away: bool) {
        if let Some(held) = self.blade.as_mut().filter(|held| held.away != away) {
            held.away = away;
            self.draw_blade(scene);
        }
    }

    /// Has the scene draw the blade as it's held now, or not at all.
    fn draw_blade(&self, scene: &mut Scene) {
        let Some(held) = &self.blade else { return };
        let mut blade = scene.world_mut().entity_mut(held.entity);
        if let Some(mesh) = held.shown() {
            blade.insert(RenderMesh(mesh));
        } else {
            blade.remove::<RenderMesh>();
        }
    }

    /// Gives the arena's camera director this much real time and input for its next frame, if one's
    /// on, and says whether it took them.
    pub fn drive_camera(&mut self, dt: f32, look: Vec2, zoom: f32) -> bool {
        self.trips.add_time(dt);
        if dt > 0.0 && dt.is_finite() {
            self.face_dt += dt;
        }
        if let Some(show) = &mut self.timeline {
            show.drive(dt);
        }
        self.arena.as_mut().is_some_and(|arena| arena.drive_camera(dt, look, zoom))
    }

    /// Plays a timeline's presentation from the next frame (M3 Q1), in place of any it was playing: its
    /// shots through the director, if this stage has one, its post on each frame, its cues through the
    /// fight's table. The simulation's half is the simulation's: see [`Simulation::play_timeline`].
    pub fn play_timeline(&mut self, timeline: Arc<Timeline>, origin: Origin) {
        self.show_timeline(TimelineShow::new(timeline, origin));
    }

    fn show_timeline(&mut self, show: TimelineShow) {
        // A camera of the new one's then comes in over the last one's shot, on its own blend.
        if let Some(previous) = &self.timeline
            && let Some(director) = self.arena.as_mut().and_then(|arena| arena.director_mut())
        {
            previous.set_shot(director, None);
        }
        self.timeline_generation = self.timeline_generation.wrapping_add(1);
        self.draws_latest = show.holds_simulation() || self.trips.holds_simulation();
        // Its first shot lands on its own focus: the plane the last timeline held is no shot of this one's to
        // ease from. Not a cut of the player's, which would also snap the camera's blend in and drop temporal
        // AA's history. With no camera it has no shot, and the last focus fades with the view's blend back.
        if show.player().camera_terms().is_some() {
            self.focus = FocusFollow::default();
        }
        self.timeline = Some(show);
        self.timeline_unready = None;
    }

    /// Holds each timeline by asset and verifies its gameplay digest. From then on a run the simulation
    /// starts, whoever started it (a replay's command, a recording's script, the fight itself), plays on the
    /// stage between the two steps it came between. Loads nothing for a simulation with none.
    pub fn hold_timelines(
        &mut self,
        simulation: &Simulation,
        zone: Option<&str>,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let requests: Vec<_> = simulation.timeline_presentations().collect();
        self.timelines = content.resolve_timelines(&requests, zone, renderer, gpu)?;
        // A replay can apply its first play command before the stage attaches.
        let fresh = simulation.timeline().is_some_and(|progress| progress.tick == 0);
        self.timelines_followed = simulation.timelines_played().saturating_sub(u64::from(fresh));
        Ok(())
    }

    /// Starts on the stage a run the simulation has started since the last step followed. A run starts
    /// between two steps, so the step it came after is the one just followed, and it hasn't taken a step.
    fn follow_timelines(&mut self, simulation: &Simulation, started_over: bool) {
        if started_over {
            self.timelines_followed = 0;
            self.held_ticks = 0.0;
            self.timeline = None;
            self.focus = FocusFollow::default();
            self.frame_focus = Focus::default();
        }
        let played = simulation.timelines_played();
        if played <= self.timelines_followed {
            return;
        }
        self.timelines_followed = played;
        let Some(progress) = simulation.timeline().filter(|progress| progress.tick == 0) else { return };
        let Some(timeline) = self.timelines.get(progress.id.raw() as usize).map(Arc::clone) else { return };
        tracing::info!(target: LOG_TARGET, id = progress.id.raw(), tick = simulation.tick(), "a timeline started");
        // A move's cinematic plays in its owner's space, as they stand on its first step, whatever the arena or
        // zone, and can't be skipped (M3 Q3b). Any other run is in the space of the fight's own content.
        match progress.owner.and_then(|owner| simulation.actor(owner)) {
            Some(owner) => self.show_timeline(TimelineShow::of_move(
                timeline,
                Origin { position: owner.position, yaw: owner.yaw },
            )),
            None => self.play_timeline(timeline, Origin::default()),
        }
    }

    /// Follows the open conversation's faces (M5 C5): a line's faces for the roles it names, held until a
    /// later line sets them again or the conversation ends. Allocates nothing.
    pub fn follow_dialogue(&mut self, view: Option<&DialogueView<'_>>, lines_shown: u64) {
        self.dialogue_faces.follow(view, lines_shown);
    }

    /// What the audio heard this frame, after its update and before [`Self::end_cue_frame`]: the conversation's
    /// voice (M5 C6), whose mouth the role its line names takes as the fighters are next animated, and the fight's
    /// lines it started, which the captions last by (M6 U14). [`Heard::NOTHING`], as with no audio device, shuts
    /// every mouth and leaves each caption up for a line nobody hears.
    pub fn hear(&mut self, heard: Heard<'_>) {
        self.said = heard.said;
        if let Some(cues) = &mut self.cues {
            cues.hear_lines(heard.lines);
        }
    }

    /// Lets go of the timeline playing, and says how far it had got, in milliseconds, for a replay to record.
    /// The camera blends back from its next frame.
    /// A move's cinematic says no: `None`, as with nothing playing.
    pub fn skip_timeline(&mut self) -> Option<u32> {
        self.timeline.as_mut().filter(|show| show.skippable()).map(|show| show.player_mut().skip())
    }

    /// The timeline playing, for what it says at the playhead: its subtitle above all, which the HUD draws.
    #[must_use]
    pub fn timeline_player(&self) -> Option<&TimelinePlayer> {
        self.timeline.as_ref().map(TimelineShow::player)
    }

    /// Whether a cutscene plays: a timeline that holds the fight, as a move's cinematic doesn't. The fight's
    /// HUD steps aside for it, leaving its subtitles and its way out.
    #[must_use]
    pub fn plays_cutscene(&self) -> bool {
        self.timeline.as_ref().is_some_and(TimelineShow::holds_simulation)
    }

    /// Whether a timeline or a zone trip holds the simulation, so that a loop of its own runs the fight no
    /// steps: a cutscene, until it ends or is skipped, or a load under a wipe ([`trip`]). The scene's own step
    /// goes on, and the wind and clouds with it. [`Fight::holds_step`] starts a replay's trips too.
    #[must_use]
    pub fn holds_simulation(&self) -> bool {
        self.timeline.as_ref().is_some_and(TimelineShow::holds_simulation) || self.trips.holds_simulation()
    }

    /// Moves the timeline to `alpha`, and the fighters its tracks place: as a frame lists them, and again as it's
    /// presented, for a stage's steps that draw nothing.
    fn sample_timeline(&mut self, alpha: f32) {
        if let Some(show) = &mut self.timeline {
            show.sample(alpha);
        }
        if let Some(arena) = &mut self.arena {
            for fighter in 0..arena.fighter_count() {
                let mark = self
                    .timeline
                    .as_ref()
                    .and_then(|show| show.cue_of_fighter(fighter, arena))
                    .and_then(|cue| cue.placed);
                arena.stage_at(fighter, mark, alpha);
                if let Some(Some(fixed)) = self.fixed_fighters.get_mut(fighter) {
                    fixed.renderer.stage_at(mark.map(|_| arena.drawn(fighter, alpha)));
                }
            }
        }
    }

    /// Moves the timeline to this frame and gives the director its shot, ahead of the director's own frame.
    /// A timeline over is gone from here: every post track ended on nothing, and the director's blend out
    /// goes on by itself.
    fn present_timeline(&mut self, scene: &mut Scene, alpha: f32) {
        self.sample_timeline(alpha);
        // No step comes to end a slow motion the cutscene began in, which would slow the wind and the sounds
        // all through it.
        if self.plays_cutscene() {
            self.let_go_of_slow_motion(scene);
        }
        let weight = self.arena.as_deref().map_or(0.0, ArenaActors::takeover_weight);
        let Some(show) = &mut self.timeline else {
            // A shot's focus fades with the blend back to the gameplay camera.
            self.frame_focus = self.focus.follow(None, weight, 0.0, |_| None);
            scene.stream_ahead([]);
            scene.keep_textures_whole([]);
            scene.set_close_up(false);
            return;
        };
        let shown = show.present(alpha, self.arena.as_mut().and_then(|arena| arena.director_mut()));
        // A shot of a cutscene or a move's cinematic is a close-up: everyone draws whole (M5 D5).
        scene.set_close_up(show.player().shot().is_some());
        // Its focus (M5 L8), on a role's head where the fighters are drawn this frame.
        let drawn_at = if self.draws_latest { 1.0 } else { alpha };
        let arena = self.arena.as_deref();
        let head_of = |role| {
            let arena = arena?;
            Some(arena.head(timeline::fighter_of_role(role, arena)?, drawn_at))
        };
        self.frame_focus = self.focus.follow(show.player().shot().as_ref(), weight, shown.dt, head_of);
        let unready = scene.stream_stats().map_or(0, |stats| stats.unready_frames);
        let unready_before = *self.timeline_unready.get_or_insert(unready);
        // Where its camera cuts to soon, streamed for ahead of the cut (M3 Q3).
        scene.stream_ahead(show.player().cuts_ahead(CUT_LOOKAHEAD));
        // And the warriors' textures held whole through a cut's lookahead, so the shot it frames opens sharp
        // rather than sharpening as the streamer sees it (M5 M5). The party's draw the character's textures,
        // which the stage always holds whole.
        let cut_ahead = show.player().cuts_ahead(CUT_LOOKAHEAD).next().is_some();
        let stocks = if cut_ahead { &self.stocks[..] } else { &[] };
        let warriors =
            stocks.iter().flat_map(|stock| std::iter::once(stock.meshes.warrior).chain(stock.meshes.blade));
        scene.keep_textures_whole(warriors);
        if shown.cut {
            scene.cut_view();
        }
        if let Some(cues) = &mut self.cues {
            let director = self.arena.as_mut().and_then(|arena| arena.director_mut());
            let fired = show.player().fired();
            scene.with_screen_effects(|stack, presets| cues.fire_placed(fired, stack, presets, director));
            if show.holds_simulation() {
                cues.advance_held(shown.dt);
            }
        }
        if show.holds_simulation() {
            self.held_ticks += f64::from(shown.dt) * f64::from(TICK_HZ);
        }
        let state = show.player().state();
        if state != Playing::Yes {
            // What a run's log, or a test, reads of how it went: misses are the zone's frames that ended with
            // a place in reach still to come, while it played.
            let misses = unready.saturating_sub(unready_before);
            tracing::info!(target: LOG_TARGET, ?state, stream_misses = misses, "a timeline ended");
            self.timeline = None;
        }
    }

    /// Draws the fighters and what's on their clocks on the latest step until the next one follows, and has the
    /// fight's loops wait for it: for whoever holds a step, since the frames' alphas go round through held steps as
    /// through any others.
    pub fn draw_latest(&mut self) {
        self.draws_latest = true;
    }

    /// Where a frame at `alpha` draws the fighters: on the latest step while the simulation's held
    /// ([`Self::draw_latest`]).
    #[must_use]
    pub fn alpha_of_fighters(&self, alpha: f32) -> f32 {
        if self.draws_latest { 1.0 } else { alpha }
    }

    /// Where the view looks across the ground, as an actor's yaw: what the next tick's stick turns by.
    pub fn camera_heading(&self, scene: &Scene) -> f32 {
        self.arena.as_deref().and_then(ArenaActors::heading).unwrap_or_else(|| scene.camera().heading())
    }

    /// Stands the enemy on the look-dev stage (`--look-dev enemy`, [`crate::enemy`]): the warrior
    /// held in its pose beside the character, and its blade at its hand. Neither moves, so they are
    /// extracted once. Call after `Scene::spawn_look_dev`, whose light rigs they take.
    pub fn spawn_enemy(&mut self, scene: &mut Scene, meshes: EnemyMeshes, held: enemy::Held) {
        scene.extract_poses();
        let warrior = spawn_warrior(scene.world_mut(), meshes, &held, 0);
        self.warriors.push(warrior);
    }

    /// Sets the meshes the warriors draw again, after GPU device loss: `meshes` for the warrior, and for each
    /// other kind those [`Self::load_enemy`] uploaded again.
    pub fn set_enemy_meshes(&mut self, scene: &mut Scene, meshes: EnemyMeshes) {
        let kinds = &self.assets.kinds;
        let meshes_of = |kind: usize| match kind {
            0 => meshes,
            kind => kinds.get(kind).map_or(meshes, |loaded| loaded.meshes),
        };
        for (kind, stock) in self.stocks.iter_mut().enumerate() {
            stock.meshes = meshes_of(kind);
        }
        for &warrior in &self.warriors {
            let meshes = meshes_of(warrior.kind);
            scene.world_mut().entity_mut(warrior.body).insert(RenderMesh(meshes.warrior));
            if let (Some(blade), Some(mesh)) = (warrior.blade, meshes.blade) {
                scene.world_mut().entity_mut(blade).insert(RenderMesh(mesh));
            }
        }
    }

    /// Puts the weapon the character's playable kind holds, drawn by `mesh` ([`Self::load_sword`]), in the
    /// character's right hand (`--blade on`, M2 O3), where the kind's socket has it. It follows the hand each
    /// frame ([`Self::follow_hand`]).
    pub fn spawn_blade(
        &mut self,
        scene: &mut Scene,
        mesh: MeshHandle,
        content: &Content,
    ) -> Result<(), String> {
        let socket = weapon_of(content.character_look().ok_or(NO_KIND)?)?.socket;
        let held_hand = lookdev::held_hand(content, content.character_kind().ok_or(NO_KIND)?)?;
        self.hold_blade(scene, mesh, held_hand, socket);
        Ok(())
    }

    /// Puts a blade drawn by `mesh` in the character's right hand at `socket`, in the hand's space:
    /// `held_hand` is where the character's held pose has that hand, for when no clip plays.
    fn hold_blade(&mut self, scene: &mut Scene, mesh: MeshHandle, held_hand: Mat4, socket: Mat4) {
        let held = scene.spawn_held(mesh, Grip::RightHand, held_hand, socket);
        let mesh = Some(mesh);
        self.blade = Some(HeldBlade { entity: held.entity, held_hand, socket, mesh, away: false });
    }

    /// Sets the mesh the blade draws again: after GPU device loss. Not for a kind that holds none.
    pub fn set_blade_mesh(&mut self, scene: &mut Scene, mesh: MeshHandle) {
        if let Some(held) = self.blade.as_mut().filter(|held| held.mesh.is_some()) {
            held.mesh = Some(mesh);
            self.draw_blade(scene);
        }
    }

    /// Moves the blade to where the character's hand is this frame: after whatever poses and places
    /// the character, and before extraction.
    fn follow_hand(&mut self, scene: &mut Scene) {
        let Some(held) = self.blade.filter(|held| held.shown().is_some()) else { return };
        let grip = Grip::RightHand;
        scene.place_held(&HeldItem { entity: held.entity, grip, rest: held.held_hand, socket: held.socket });
    }

    /// Tells a fight's sword trails where this frame draws the blades, once they're placed: what a trail
    /// reads is what's drawn.
    fn follow_blades(&mut self, scene: &mut Scene, alpha: f32) {
        let Some(cues) = self.cues.as_mut().filter(|cues| cues.trails_are_running()) else { return };
        let world = scene.world();
        let drawn = |entity| world.get::<RenderTransform>(entity).map(|transform| transform.0);
        let player = self.blade.filter(|held| held.shown().is_some()).and_then(|held| drawn(held.entity));
        let warriors = self.arena.iter().flat_map(|arena| arena.blades().skip(1));
        let blades = std::iter::once(player).chain(warriors.map(|blade| blade.and_then(drawn)));
        cues.follow_blades(blades, alpha);
    }

    /// Fires a fight's cues from now on (`--cues`, M2 E3), within `budget`, and has the scene prewarm
    /// what they draw through. An error names what its table can't find.
    pub fn play_cues(&mut self, scene: &mut Scene, budget: VfxBudget) -> Result<(), String> {
        self.play_cues_with(scene, budget, None)
    }

    /// [`Self::play_cues`], firing a game's own `effects` if it has them. An error names a row of the table
    /// they don't have.
    pub fn play_cues_with(
        &mut self,
        scene: &mut Scene,
        budget: VfxBudget,
        effects: Option<sapphire_vfx::EffectLibrary>,
    ) -> Result<(), String> {
        let (show, variants) = scene.with_screen_effects(|_, presets| {
            let show = match effects {
                Some(effects) => CueShow::with_effects(effects, budget, presets),
                None => CueShow::new(budget, presets),
            }
            .map_err(|error| error.to_string())?;
            let variants = show.post_variants(presets);
            Ok::<_, String>((show, variants))
        })?;
        let library = self.cutin_library.take().unwrap_or_else(CutInLibrary::default_cutins);
        let library = if self.cutins_full_frame { library.full_frame() } else { library };
        let mut cutins = CutIns::new(library, show.cutin_names())?;
        cutins.set_on(!self.cutins_off);
        scene.will_push_effects(variants);
        self.cues = Some(show);
        self.cutins = Some(Box::new(cutins));
        Ok(())
    }

    /// What's firing a fight's cues, if anything is.
    pub fn cue_show(&self) -> Option<&CueShow> {
        self.cues.as_ref()
    }

    /// Fires what `sim`'s latest step published (`--cues`), and does nothing without that flag. Call it
    /// after each of the simulation's steps: the next one clears them. Allocates nothing once warmed.
    pub fn show_cues(&mut self, scene: &mut Scene, sim: &Simulation) {
        let Some(cues) = &mut self.cues else { return };
        let camera = scene.camera().camera_data(scene.view_aspect());
        let view_projection = camera.proj * camera.view;
        let place = scene.world().get::<RenderTransform>(scene.character());
        let stand = place.map_or(Vec3::ZERO, |place| place.0.w_axis.truncate());
        let (posed, player_blade) =
            (self.fighters_posed, self.blade.is_some_and(|blade| blade.shown().is_some()));
        let here = self.trips.shows(sim, scene.zone_on_stage());
        let stage = match &mut self.arena {
            Some(arena) => {
                let (director, fighters, kinds, surfaces) = arena.cue_stage();
                let player = fighters.first().and_then(Option::as_ref).map(|actor| actor.id);
                let elements = Elements {
                    kinds,
                    party: self.party_kinds.as_ref(),
                    player: player.zip(self.player_name.as_deref()),
                };
                let fighters = if posed { fighters } else { &[] };
                CueStage::Actors {
                    director,
                    fighters,
                    player_blade,
                    elements,
                    props: here.then_some(surfaces),
                }
            }
            None => CueStage::OneCharacter { stand },
        };
        let actors = matches!(stage, CueStage::Actors { .. });
        scene.with_screen_effects(|stack, presets| cues.step(sim, stack, presets, view_projection, stage));
        // Where each blow of the step landed, among the actors where the simulation stands them (M6 G5): one in a
        // shedding tree shakes its leaves loose.
        if actors {
            for hit in sim.cues().filter_map(|cue| cue.about.landed()) {
                scene.blow_canopy(hit.point);
            }
        }
    }

    /// The fight's voice lines whose captions are up (M4 A2), oldest first, `CAPTION_LINES` at most (M4 A8):
    /// what the HUD's subtitles show when no cutscene has them.
    pub fn captions(&self) -> impl Iterator<Item = crate::cues::Captioned<'_>> {
        self.cues.iter().flat_map(CueShow::captions)
    }

    /// What a fight's cues ask of the audio system this frame. While something holds the simulation its loops wait where
    /// they are.
    pub fn cue_sounds(&self) -> CueSounds<'_> {
        let sounds = self.cues.as_ref().map_or(CueSounds::NONE, CueShow::sounds);
        CueSounds { held: self.draws_latest, ..sounds }
    }

    /// A number for `run` that no other run this shows ever has. A simulation counts its own restarts, and one that's put
    /// in its place counts from 0 again, so its count wouldn't do.
    fn number_run(&mut self, run: RunKey) -> u64 {
        if self.placed_run.replace(run) != Some(run) {
            self.placed_runs += 1;
        }
        self.placed_runs
    }

    /// Ends a frame's steps of a fight's cues, `dt` real seconds after the last frame's, for a frame drawn
    /// at `alpha`, after the audio system took [`Self::cue_sounds`]: tells `rumble` what changed, and
    /// shakes the camera for the frame to come by `view_dt`, what the frame gave the view.
    pub fn end_cue_frame(
        &mut self,
        scene: &mut Scene,
        dt: f32,
        view_dt: f32,
        alpha: f32,
        rumble: &mut dyn RumbleSink,
    ) {
        let Some(cues) = &mut self.cues else { return };
        // The weather's lightning flashes over the whole frame under the cues' flash limiter, as one ordinary flash a
        // strike, and under the flash threshold at reduced flashes (M6 Z3: the strike's flash had bypassed the
        // limiter).
        let rule = ScreenRule { reduced: self.effect_scale.flash_swing < 1.0 };
        scene.rule_lightning(rule, |seconds| cues.admit_flash(seconds));
        if let Some(cutins) = &mut self.cutins {
            // Asked for by this frame's steps, before the frame's end clears them, then moved on by the view's time.
            // A party or a zone needn't have a fixed pair. Only the actor still on the field
            // when this frame draws can request its player's panel.
            let player = match &self.arena {
                Some(arena) => arena.player_seen().map(|player| player.id),
                None => self.fixed_fighters[0].as_ref().map(|fixed| fixed.actor),
            };
            let mut shown: Option<f32> = None;
            for request in cues.cutin_requests() {
                if let Some(seconds) = cutins.ask(request.name, request.actor, player) {
                    shown = Some(shown.map_or(seconds, |longest| longest.max(seconds)));
                }
            }
            // Its panel is a full-screen change too, and the ultimate's flash (M6 N15): the chop within its second
            // is held.
            if let Some(seconds) = shown {
                cues.note_cutin(seconds);
            }
            cutins.advance(view_dt);
        }
        if let Some(shake) = self.shake {
            cues.set_shake(shake);
            if let Some(director) = self.arena.as_mut().and_then(|arena| arena.director()) {
                director.set_shake_setting(shake);
            }
        }
        let (turn, offset) = cues.end_frame(dt, view_dt, alpha, rumble);
        // With a director on, its own frame has the shakes, and a turn its roll.
        if self.arena.as_mut().is_none_or(|arena| arena.director().is_none()) {
            scene.camera_mut().set_shake(turn, offset);
        }
    }

    /// How much of the fight's screen effects shows from the next frame (M4 A2, A3): the player's flashes and
    /// camera motion, through [`PostEffects::scaled`](sapphire_render::PostEffects::scaled), after a
    /// timeline's post. [`EffectScale::FULL`], where it starts, draws them as authored; the cues let one
    /// full-screen flash a second through at every setting.
    pub fn set_effect_scale(&mut self, scale: EffectScale) {
        self.effect_scale = scale;
    }

    /// Whether the cues' ground decals draw (M5 L7): on where it starts. Off, they play unseen and the renderer
    /// builds nothing of them, which keeps a frame that predates them as it was.
    pub fn set_decals(&mut self, on: bool) {
        self.decals_off = !on;
    }

    /// Whether the cues' bends draw (M5 L6): on where it starts. Off, they play unseen and the renderer builds
    /// nothing of them, which keeps a frame that predates them as it was. On, they bend by the camera motion
    /// setting's share ([`EffectScale::motion`], as the zoom blur does), and none at 0: a bend is the picture
    /// moving, which a player who turned motion off asked not to see.
    pub fn set_distortion(&mut self, on: bool) {
        self.distortion_off = !on;
    }

    /// Lays the shipped lit effect on one more of the first fighters than the tier's cap on effects' lights holds,
    /// laid again as each burns out, and draws their lights or takes them out of the frame (M6 N13, a dev build's
    /// `--vfx-lights on|off`): the `effect-lights` probe's load, its arms differing in the lights alone. Nothing
    /// without cues.
    #[cfg(feature = "dev")]
    pub fn set_lit_effects(&mut self, lights: bool) {
        self.effect_lights_off = !lights;
        if let Some(cues) = &mut self.cues {
            cues.set_lit(true);
        }
    }

    /// Lays the shipped bending effect on one more of the first fighters than the tier's cap on particles' bends has
    /// room for, and draws their bends or takes them out of the frame (M6 N13, a dev build's `--vfx-bends on|off`): the
    /// `sprite-bends` probe's load, its arms differing in the bends alone. Nothing without cues.
    #[cfg(feature = "dev")]
    pub fn set_bending_effects(&mut self, bends: bool) {
        self.effect_bends_off = !bends;
        if let Some(cues) = &mut self.cues {
            cues.set_hazy(true);
        }
    }

    /// Lays the cues' library's combat and magic presets (M6 N11) on every fighter each step until three quarters
    /// of any of combat's caps is taken, or none (M6 N10, a dev build's `--effects-heavy on`): its effects,
    /// particles and events near their caps, `fight-effects-heavy`'s load. Nothing without cues.
    #[cfg(feature = "dev")]
    pub fn set_heavy_effects(&mut self, on: bool) {
        if let Some(cues) = &mut self.cues {
            cues.set_heavy(on);
        }
    }

    /// Lays the shipped strips on the first fighters, as many as the tier holds, or stops them (M6 N6, a dev build's
    /// `--vfx-ribbons on`): a ribbon swirling at each one's middle and an arc to the next one's, the `ribbons-beams`
    /// probe's load. Nothing without cues.
    #[cfg(feature = "dev")]
    pub fn set_ribbon_effects(&mut self, on: bool) {
        if let Some(cues) = &mut self.cues {
            cues.set_ribbons(on);
        }
    }

    /// Lays the shipped mesh particles on the first fighters, as many as the tier's cap holds, or stops them (M6 N7, a
    /// dev build's `--vfx-mesh-particles on`): ice bursting at each one's middle and petals rising at its feet, the
    /// `mesh-particles` probe's load. Nothing without cues.
    #[cfg(feature = "dev")]
    pub fn set_mesh_particle_effects(&mut self, on: bool) {
        if let Some(cues) = &mut self.cues {
            cues.set_mesh_particles(on);
        }
    }

    /// Shows `sheets` on the cues' effects (M6 N4b): their library's atlas as `Content::load_effect_atlas` loaded
    /// it, each painted sheet's ID and where the atlas holds it. Nothing without cues.
    pub fn set_effect_sheets(&mut self, sheets: &[(AssetId, sapphire_render::VfxSheet)]) {
        if let Some(cues) = &mut self.cues {
            cues.set_sheets(sheets);
        }
    }

    /// The screen effects' scale, as [`Self::set_effect_scale`] last said.
    #[must_use]
    pub const fn effect_scale(&self) -> EffectScale {
        self.effect_scale
    }

    /// The player's shake setting (M4 A2), 0 (none) to 1 (as authored): how much of each shake the cues fire
    /// moves the camera, whichever plays it, and how hard each rumble shakes the pad. It holds for every fight
    /// and camera from here on, and reaches what's playing at the next [`Self::end_cue_frame`].
    pub fn set_shake(&mut self, share: f32) {
        self.shake = Some(share);
    }

    /// Stops a fight's rumble at once: the app lost focus or the foreground.
    pub fn stop_rumble(&mut self, rumble: &mut dyn RumbleSink) {
        if let Some(cues) = &mut self.cues {
            cues.stop_rumble(rumble);
        }
    }

    /// What the HUD shows of the fighters, once a fight has stepped, and how long it's gone on.
    pub fn hud_values(&self) -> Option<(sapphire_ui::HudValues, Duration)> {
        let arena = self.arena.as_deref()?;
        Some((arena.hud_values()?, arena.fight_time()))
    }

    /// The player's current and maximum health in points, once a fight has stepped.
    #[must_use]
    pub fn player_health(&self) -> Option<(u32, u32)> {
        self.arena.as_deref()?.player_health()
    }

    /// The key of the name of the foe the HUD shows, as its kind of enemy names it (M4 X2), a boss's on its
    /// bar: what `game_ui`'s `HudModel::follow_fight` takes. Nobody's before [`Self::load_kinds`] has stood
    /// its kind by.
    pub fn foe_name(&self) -> Option<&str> {
        self.arena.as_deref()?.foe_name()
    }

    pub fn arena_mut(&mut self) -> Option<&mut ArenaActors> {
        self.arena.as_deref_mut()
    }

    /// Where a frame at `alpha` draws the player's head ([`Self::alpha_of_fighters`]): what photo mode's camera
    /// turns round (M6 W18). `None` with no arena.
    #[must_use]
    pub fn player_head(&self, alpha: f32) -> Option<Vec3> {
        let arena = self.arena.as_deref()?;
        (arena.fighter_count() > 0).then(|| arena.head(0, self.alpha_of_fighters(alpha)))
    }

    /// Where the player's feet are, this frame, at `alpha`: her drawn root, under [`Self::player_head`]. What
    /// photo mode keeps its camera over (M6 W18).
    #[must_use]
    pub fn player_feet(&self, alpha: f32) -> Option<Vec3> {
        let arena = self.arena.as_deref()?;
        let alpha = self.alpha_of_fighters(alpha);
        (arena.fighter_count() > 0).then(|| arena.drawn(0, alpha).w_axis.truncate())
    }

    /// Holds `expression` at `weight` on the player's face, at once, over a timeline's face and a conversation's,
    /// or lets them through again with `None`, at once too (photo mode stands in a pause, where faces don't
    /// blend): photo mode's (M6 W18). Presentation alone: a face is never the simulation's.
    pub fn hold_player_face(&mut self, expression: Option<(sapphire_core::Name, f32)>) {
        // Its own key, past those of timelines and conversations, so a new expression starts a new blend.
        const HELD: u64 = 1 << 61;
        use crate::faces::HeldFace;
        self.held_face = match expression {
            Some((expression, weight)) => HeldFace::Hold(FaceOrder {
                key: HELD | (expression.as_u64() >> 3),
                expression,
                weight,
                blend: 0.0,
                since: 0.0,
            }),
            None if matches!(self.held_face, HeldFace::None) => HeldFace::None,
            None => HeldFace::Release,
        };
    }

    /// Where the head is, this frame, of the fighter a timeline's `role` names (M6 T16b): what a camera key's focus on
    /// that role aims at, for the editor's marks. `None` with no arena or nobody in that role.
    #[must_use]
    pub fn role_head(&self, role: &str) -> Option<Vec3> {
        let arena = self.arena.as_deref()?;
        let fighter = timeline::fighter_of_role(sapphire_core::Name::new(role), arena)?;
        Some(arena.head(fighter, 1.0))
    }

    /// How long the last frame's camera took (rule R9): nothing without the arena.
    pub fn camera_time(&self) -> Duration {
        self.camera_time
    }

    /// The clips `Self::hold_graph_clips` has to keep for `entity`'s player.
    fn hold_graph_clips(
        &self,
        scene: &Scene,
        content: &mut Content,
    ) -> Result<(), sapphire_assets::LoadError> {
        let character = scene.clips_in_use(Some(scene.character()));
        let warriors: Vec<(GraphKey, Vec<AssetId>)> = self
            .graph_slots()
            .map(|slot| (ENEMY_GRAPH.numbered(slot as u16), self.warrior_clips_in_use(scene, slot)))
            .collect();
        let mut graphs: Vec<(GraphKey, &[AssetId])> =
            warriors.iter().map(|(key, clips)| (*key, clips.as_slice())).collect();
        if let Some(kind) = content.character_kind() {
            graphs.push((GraphKey::playable(kind), &character));
        }
        content.hold_graph_clips(&graphs)
    }

    /// The numbers of the graphs the kinds of enemy play, each once: the warrior's alone with none loaded.
    fn graph_slots(&self) -> impl Iterator<Item = usize> + '_ {
        let kinds = self.assets.kinds.iter().enumerate();
        std::iter::once(0)
            .chain(kinds.skip(1).filter(|(place, kind)| kind.graph_slot == *place).map(|(place, _)| place))
    }

    /// The clips the player of any warrior on graph `slot` may still read. Allocates, so only as a graph
    /// changes.
    fn warrior_clips_in_use(&self, scene: &Scene, slot: usize) -> Vec<AssetId> {
        let mut clips = Vec::new();
        let on_slot = |warrior: &&Warrior| self.graph_slot(warrior.kind) == slot;
        for warrior in self.warriors.iter().chain(&self.spares).filter(on_slot) {
            for clip in scene.clips_in_use(Some(warrior.body)) {
                if !clips.contains(&clip) {
                    clips.push(clip);
                }
            }
        }
        clips
    }

    /// What a warrior of each kind on graph `slot` who comes on from here plays: the graph as it stands. What
    /// can't bind leaves what it had, with those already standing.
    fn renew_stock_drivers(&mut self, content: &Content, slot: usize) {
        if !self.plays_graphs() {
            return;
        }
        for kind in 0..self.stocks.len() {
            if self.graph_slot(kind) != slot {
                continue;
            }
            match self.driver_of(kind, content) {
                Ok(driver) => self.stocks[kind].driver = Some(driver),
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, "the next warrior plays the graph the last one did")
                }
            }
        }
    }

    /// Takes in a new version of the mesh or skeleton of the kind of enemy at `place`, whose joints may be
    /// others: for each of its warriors the pose it holds, the hand its blade follows, what lights them, and
    /// in a fight a driver that starts now from where its old one was, as the character's does
    /// (`Scene::replace_graph`). Those can land frames apart and its clips later still, so until all of it
    /// fits it keeps everything it has, and tries again as each part lands.
    fn replace_kind(&mut self, scene: &mut Scene, content: &mut Content, place: usize) {
        // Its stock may be the only copy until the first wave comes within warming distance.
        if let Err(error) = self.hold_graph_clips(scene, content) {
            tracing::warn!(target: LOG_TARGET, %error, "a fighter's graph lost a clip");
        }
        let graphs = self.plays_graphs();
        let fitted = self.held_of(place, content).and_then(|held| {
            let driver = graphs.then(|| self.driver_of(place, content)).transpose()?;
            Ok((held, driver))
        });
        let waits = fitted.is_err();
        if let Some(kind) = self.assets.kinds.get_mut(place) {
            kind.waits = waits;
        }
        let (held, driver) = match fitted {
            Ok(fitted) => fitted,
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "the enemy keeps its pose until the rest of it lands");
                return;
            }
        };
        let carried = enemy::blade_figure(&held);
        let world = scene.world_mut();
        for warrior in self.warriors.iter().chain(&self.spares).filter(|warrior| warrior.kind == place) {
            let body = warrior.body;
            let place = world.get::<RenderTransform>(body).map_or(Mat4::IDENTITY, |transform| transform.0);
            let mut character = world.entity_mut(body);
            if let (Some(mut playing), Some(driver)) = (character.get_mut::<GraphDriver>(), &driver) {
                let mut driver = driver.clone();
                driver.continue_from(&playing);
                *playing = driver;
            }
            if let Some(mut rig) = character.get_mut::<CharacterLightRig>() {
                rig.head = held.figure.head;
            }
            character.insert((held.pose.clone(), held.figure));
            if let (Some(blade), Some(carried), Some(grip)) = (warrior.blade, carried, held.grip) {
                let mut item = world.entity_mut(blade);
                if let Some(mut rig) = item.get_mut::<CharacterLightRig>() {
                    rig.head = carried.head;
                }
                item.insert((carried, RenderTransform(place * grip.at)));
            }
        }
        if let Some(arena) = &mut self.arena {
            arena.follow_new_kind(place, held.grip);
        }
        if let Some(stock) = self.stocks.get_mut(place) {
            stock.held = held;
            if driver.is_some() {
                stock.driver = driver;
            }
        }
        // Its falls on its new joints, the old ones' slots given back: none if the new version can't fall,
        // and again if an old one couldn't. Those lying as they fell lie in the old pose no longer, so they
        // play their graph's defeat end.
        self.stock_falls(place, content, Some(scene.ragdoll_slots_mut()));
        if let Some(arena) = &mut self.arena {
            arena.stand_kind_up(place);
        }
    }

    /// Whether any kind of enemy on graph `slot` waits for the rest of a new version of itself.
    fn slot_waits(&self, slot: usize) -> bool {
        self.assets.kinds.iter().any(|kind| kind.graph_slot == slot && kind.waits)
    }

    /// Gives every warrior on graph `slot` `binding`, from its next state's start (`GraphPlayer::replace`).
    fn replace_warriors_graph(
        &self,
        scene: &mut Scene,
        slot: usize,
        binding: &Arc<sapphire_anim::GraphBinding>,
    ) {
        let world = scene.world_mut();
        for warrior in self.warriors.iter().chain(&self.spares) {
            if self.graph_slot(warrior.kind) != slot {
                continue;
            }
            if let Some(mut playing) = world.get_mut::<GraphDriver>(warrior.body) {
                playing.replace_graph(Arc::clone(binding));
            }
        }
    }

    /// [`SceneShow::list`], with what the fight's `simulation` solved for its own pair, if one runs.
    fn list_with_simulation(
        &mut self,
        scene: &mut Scene,
        list: &mut List,
        (content, simulation): (&Content, Option<&Simulation>),
        alpha: f32,
    ) {
        // The waves' time for the whole frame, before posing or the timeline's focus reads a swimmer's place (M6 A19).
        // On the zone's water as the renderer draws it (M6 H1a).
        if let Some(arena) = self.arena.as_mut() {
            arena.read_wave_clock(scene.world(), alpha);
            arena.follow_water(scene.water_twin());
        }
        let alpha = self.alpha_of_fighters(alpha);
        // Before anyone's listed: a timeline says where some of them stand.
        self.sample_timeline(alpha);
        if self.fighters_posed {
            let (player, enemies) = (content.character_clips(), self.enemy_clips(content));
            self.list_fighters(scene, list, (&player, &enemies), alpha, Some((content, simulation)));
        } else {
            self.list_roots(list, alpha);
        }
    }

    /// [`SceneShow::pose`], with the fight's `simulation`, whose moves say where feet are planted.
    fn pose_with_simulation(
        &mut self,
        scene: &mut Scene,
        listed: &mut Posing,
        (content, simulation): (&Content, Option<&Simulation>),
        alpha: f32,
    ) {
        if self.fighters_posed {
            let alpha = self.alpha_of_fighters(alpha);
            let (player, enemies) = (content.character_clips(), self.enemy_clips(content));
            let moves = simulation.map(Simulation::move_library);
            self.pose_fighters(scene, listed, (&player, &enemies), alpha, moves);
        }
        if let Some(cutins) = &mut self.cutins {
            cutins.set_still(self.effect_scale.flash_swing < 1.0);
            self.cutin_sound = cutins.animate(scene, content);
        }
    }

    /// The clips of each graph a kind of enemy plays, by its slot (M3 B3b): the first kind's always.
    fn enemy_clips<'c>(&self, content: &'c Content) -> [ClipTable<'c>; MAX_KINDS] {
        let kinds = &self.assets.kinds;
        std::array::from_fn(|slot| {
            let played = slot == 0 || kinds.get(slot).is_some_and(|kind| kind.graph_slot == slot);
            match played {
                true => content.graph_clips_of(ENEMY_GRAPH.numbered(slot as u16)),
                false => ClipTable::new(0, std::iter::empty()),
            }
        })
    }

    /// Draws a playing cut-in's panel for a target of `size` pixels into `list`, under its quads from `under` on:
    /// what was drawn after the game's view, its HUD (M5 L10). A show draws its HUD, then calls this with the
    /// number of quads before it.
    pub fn draw_cutin(&mut self, size: (u32, u32), list: &mut UiDrawList, under: u32) {
        if let Some(cutins) = &mut self.cutins {
            cutins.draw(size, list, under);
        }
    }

    /// Plays the cut-ins a fight's cues ask for, or not (`--cutins off`, which old goldens pin): off from the
    /// next frame.
    pub fn set_cutins(&mut self, on: bool) {
        self.cutins_off = !on;
        if let Some(cutins) = &mut self.cutins {
            cutins.set_on(on);
        }
    }

    /// Draws every cut-in the cues play from then on across the whole frame (`--cutins full`), to look at
    /// that shape with the entries there are.
    pub fn set_cutins_full_frame(&mut self, full: bool) {
        self.cutins_full_frame = full;
    }

    /// The library the next cues played take their cut-ins from (`--cutin-library`), or the shipped one for
    /// `None`.
    pub fn set_cutin_library(&mut self, library: Option<CutInLibrary>) {
        self.cutin_library = library;
    }

    /// A fight's cut-ins, while its cues play.
    pub fn cutins(&self) -> Option<&CutIns> {
        self.cutins.as_deref()
    }

    /// Takes new screen effect presets (live tuning, `dev` builds), if the table firing a fight's cues finds
    /// its names there, and says what they draw through. Presets that lose one a fight's cues push are
    /// refused.
    #[cfg(feature = "dev")]
    pub fn set_effect_library(&mut self, scene: &mut Scene, library: EffectLibrary) -> Result<(), String> {
        if let Some(cues) = &mut self.cues {
            cues.take_presets(&library).map_err(|error| error.to_string())?;
            scene.will_push_effects(cues.post_variants(&library));
        }
        scene.set_effect_library(library);
        Ok(())
    }

    /// Replaces the effects a fight's cues and sword trails play (live tuning, `dev` builds), if the table
    /// firing them finds its names there. With nothing firing cues, it says so.
    #[cfg(feature = "dev")]
    pub fn set_vfx_effects(
        &mut self,
        scene: &mut Scene,
        effects: sapphire_vfx::EffectLibrary,
    ) -> Result<(), String> {
        let Some(cues) = &mut self.cues else {
            return Err("nothing plays a fight's effects here: `--cues` does".to_owned());
        };
        scene
            .with_screen_effects(|_, presets| cues.take_effects(effects, presets))
            .map_err(|error| error.to_string())
    }

    /// Replaces the table a fight's cues fire through (live tuning, `dev` builds), if its names are all
    /// there. With nothing firing cues, it says so.
    #[cfg(feature = "dev")]
    pub fn set_cue_table(&mut self, scene: &mut Scene, table: sapphire_cues::CueTable) -> Result<(), String> {
        let Some(cues) = &mut self.cues else {
            return Err("nothing fires a fight's cues here: `--cues` does".to_owned());
        };
        if table.effect_library() != cues.table().effect_library() {
            return Err(
                "the cue table changed effect_library: restart the fight with the recooked library".into()
            );
        }
        let cutins = self.cutins.as_mut().expect("playing cues installs their cut-in player");
        cutins.check_table(&table)?;
        let variants = scene.with_screen_effects(|_, presets| {
            cues.take_table(table, presets).map_err(|error| error.to_string())?;
            cutins.take_names(cues.cutin_names());
            Ok::<_, String>(cues.post_variants(presets))
        })?;
        scene.will_push_effects(variants);
        Ok(())
    }

    /// Gives new camera tuning to what plays it (M2 T2): the arena's director and a fight's cues, whose
    /// shake IDs are places in the tuning's list and so are resolved again. All of them take it or none
    /// does: a value out of range, or a shake the cue table names and the tuning has lost, keeps everything
    /// as it was.
    #[cfg(feature = "dev")]
    pub fn set_camera_tuning(&mut self, scene: &mut Scene, tuning: CameraTuning) -> Result<(), String> {
        tuning.validate().map_err(|error| error.to_string())?;
        let director = self.arena.as_deref().is_some_and(ArenaActors::has_director);
        if !director && self.cues.is_none() {
            return Err(match self.arena {
                Some(_) => "this shot has no camera director: `--arena-shot director` has one",
                None => {
                    "no camera director runs here, and nothing fires a fight's shakes: `--arena` has one, \
                         and `--cues` does the other"
                }
            }
            .to_owned());
        }
        if let Some(cues) = &mut self.cues {
            scene
                .with_screen_effects(|_, presets| cues.take_camera_tuning(tuning.clone(), presets))
                .map_err(|error| error.to_string())?;
        }
        match self.arena.as_mut().filter(|arena| arena.has_director()) {
            Some(arena) => arena.set_camera_tuning(tuning),
            None => Ok(()),
        }
    }

    /// Takes an edited graph (M2 T2), compiled as the cook compiles it (`Target::COOKED`): its clips
    /// loaded, bound against `owner`, and from then on what binds
    /// it, until a pack brings another. It takes effect at the next state's start
    /// (`GraphPlayer::replace`). What fails leaves what's playing alone, and an edit that comes while
    /// `owner` waits for the rest of a new version, whose pose has joints a binding may not, either ends
    /// the wait or waits with it (`Content::end_wait_on`).
    #[cfg(feature = "dev")]
    pub fn replace_graph_program(
        &mut self,
        scene: &mut Scene,
        owner: GraphKey,
        graph: sapphire_anim::GraphProgram,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), String> {
        if content.stock_inputs_locked() {
            return Err("editing a bound stock graph requires an unconfigured fight".to_owned());
        }
        if let Some(kind) = owner.kind() {
            if content.character_kind() != Some(kind) {
                return Err(format!("no character here draws as the playable kind {kind}"));
            }
            return scene.replace_graph_program(graph, content, renderer, gpu);
        }
        let slot = self.graph_slots().find(|&slot| ENEMY_GRAPH.numbered(slot as u16) == owner);
        let on_slot = |warrior: &&Warrior| slot.is_some_and(|slot| self.graph_slot(warrior.kind) == slot);
        let first = self.warriors.iter().find(on_slot).map(|warrior| warrior.body);
        let playing =
            first.filter(|&entity| self.fighters_posed && scene.world().get::<GraphDriver>(entity).is_some());
        let (Some(slot), Some(_)) = (slot, playing) else {
            return Err("no enemy here plays a graph: `--arena --fight` has one".to_owned());
        };
        content.hold_clips_of(owner, &graph, &self.warrior_clips_in_use(scene, slot), renderer, gpu)?;
        let binding = self.binding_of(slot, content, &graph);
        if self.slot_waits(slot) {
            return content.end_wait_on(owner, graph, binding.map(drop), |content| {
                for kind in 0..self.assets.kinds.len() {
                    if self.graph_slot(kind) == slot && self.assets.kinds[kind].waits {
                        self.replace_kind(scene, content, kind);
                    }
                }
                self.slot_waits(slot)
            });
        }
        let binding = Arc::new(binding?);
        content.set_live_graph(owner, Some(graph));
        self.replace_warriors_graph(scene, slot, &binding);
        self.renew_stock_drivers(content, slot);
        Ok(())
    }

    /// Whether `entity` is one of the arena's fighters the fixed step poses ([`FixedBodyRenderer`]): its own graph
    /// player plays nothing, so it has no live state to show (M6 A9, T17b).
    #[must_use]
    pub fn posed_by_fixed_step(&self, entity: Entity) -> bool {
        self.fixed_actor(entity).is_some()
    }

    /// The simulation's actor whose fixed step poses `entity`, one of the arena's fighters.
    fn fixed_actor(&self, entity: Entity) -> Option<sapphire_gameplay::ActorId> {
        let fixed = self.fixed_fighters.each_ref().map(|fixed| fixed.as_ref().map(|fixed| fixed.actor));
        Self::posed(self.arena.as_deref(), fixed, entity)
    }

    /// Of the arena's two fighters (the player's first) and the actor the fixed step poses each as, if it does,
    /// `entity`'s: A9's routing and T17b's live state share it.
    fn posed<T: Copy>(arena: Option<&ArenaActors>, fixed: [Option<T>; 2], entity: Entity) -> Option<T> {
        arena?.fighters().zip(fixed).find_map(|((at, _), fixed)| fixed.filter(|_| at == entity))
    }

    /// The characters playing `owner`'s graph here, as live link's graph trace and overrides reach them (M6
    /// A9), the player's or the first warrior's first, each with whether the fixed step poses it.
    /// `character_kind` is the playable kind the character draws as (`Content::character_kind`). A fighter
    /// whose body the simulation poses ([`FixedBodyRenderer`]) plays its graph in the fixed step, which reads
    /// every parameter, and its own graph player plays nothing, so it takes no override and has no trace.
    #[cfg(feature = "dev")]
    pub fn graph_characters(
        &self,
        scene: &Scene,
        character_kind: Option<AssetId>,
        owner: GraphKey,
    ) -> Result<Vec<(Entity, bool)>, String> {
        let fixed = self.fixed_fighters.each_ref().map(Option::is_some);
        self.graph_characters_posed(scene, character_kind, owner, fixed)
    }

    /// [`Self::graph_characters`], with whether the fixed step poses each of the arena's two fighters (the
    /// player's first) given: a test's way to a configured fight's routing without a cooked overhead pair.
    #[cfg(feature = "dev")]
    pub(crate) fn graph_characters_posed(
        &self,
        scene: &Scene,
        character_kind: Option<AssetId>,
        owner: GraphKey,
        fixed_fighters: [bool; 2],
    ) -> Result<Vec<(Entity, bool)>, String> {
        let fixed = |entity: Entity| {
            Self::posed(self.arena.as_deref(), fixed_fighters.map(|fixed| fixed.then_some(())), entity)
                .is_some()
        };
        if let Some(kind) = owner.kind() {
            if character_kind != Some(kind) {
                return Err(format!("no character here draws as the playable kind {kind}"));
            }
            let character = scene.graph_character().ok_or(
                "no character here plays a graph: `--look-dev <shot> --graph <script>` and `--arena --fight` have one",
            )?;
            return Ok(vec![(character, fixed(character))]);
        }
        let slot = self.graph_slots().find(|&slot| ENEMY_GRAPH.numbered(slot as u16) == owner);
        let playing = self
            .warriors
            .iter()
            .filter(|warrior| slot.is_some_and(|slot| self.graph_slot(warrior.kind) == slot))
            .map(|warrior| warrior.body)
            .filter(|&body| self.fighters_posed && scene.world().get::<GraphDriver>(body).is_some())
            .map(|body| (body, fixed(body)))
            .collect::<Vec<_>>();
        if playing.is_empty() {
            return Err("no enemy here plays a graph: `--arena --fight` has one".to_owned());
        }
        Ok(playing)
    }
}

/// The versions of what a kind's falls are made from: its ragdoll profile's and its body's.
fn fall_versions_of(
    ragdoll: &Option<Handle<CookedRagdoll>>,
    body: &MeshBody,
    content: &Content,
) -> (u32, u32) {
    (ragdoll.as_ref().map_or(0, |ragdoll| content.version_of(ragdoll)), body.version(content))
}

/// Loads the kind of enemy `id` until its document is resident, and the meshes its look names are on
/// `renderer`, with their materials and the maps they name, and its skeleton is resident. `before` are the
/// kinds loaded before it, whose graph it plays if one has its graph and its skeleton.
fn load_kind(
    id: AssetId,
    before: &[KindAssets],
    content: &mut Content,
    renderer: &mut Renderer,
    gpu: &GpuContext,
) -> Result<KindAssets, AppInitError> {
    let failed = |error: AppInitError| AppInitError::msg(format!("the enemy {id} didn't load: {error}"));
    let document: Handle<Enemy> = content.hold(id, renderer, gpu).map_err(failed)?;
    let look = content.read(&document).ok_or_else(|| failed(AppInitError::msg("its kind isn't resident")))?;
    let look = Look::for_kind(id, &look.look()).map_err(AppInitError::msg)?;
    content.keep_mesh_copy(look.mesh);
    let mesh = content.hold(look.mesh, renderer, gpu).map_err(failed)?;
    let held =
        look.held.as_ref().map(|held| content.hold(held.mesh, renderer, gpu)).transpose().map_err(failed)?;
    let skeleton_id: Option<AssetId> =
        content.mesh_copy(look.mesh).and_then(|mesh| mesh.skin.as_ref()?.skeleton);
    let skeleton = skeleton_id.map(|id| content.hold(id, renderer, gpu)).transpose().map_err(failed)?;
    // Its skeleton's ragdoll profile, CPU data, where the cook made one (M6 A13).
    let ragdoll: Option<Handle<CookedRagdoll>> = skeleton_id
        .map(CookedRagdoll::id)
        .filter(|&id| content.contains(id))
        .map(|id| content.hold(id, renderer, gpu))
        .transpose()
        .map_err(failed)?;
    let body = MeshBody::load(look.mesh, content, renderer, gpu).map_err(failed)?;
    let fall_versions = fall_versions_of(&ragdoll, &body, content);
    let on_renderer = |id| content.mesh_on_renderer(id).expect("a ready mesh was uploaded here");
    let meshes = EnemyMeshes {
        warrior: on_renderer(look.mesh),
        blade: look.held.as_ref().map(|held| on_renderer(held.mesh)),
    };
    let same_graph = |kind: &KindAssets| kind.look.graph == look.graph && kind.skeleton_id == skeleton_id;
    let graph_slot =
        before.iter().position(same_graph).map_or(before.len(), |place| before[place].graph_slot);
    let mut kind = KindAssets {
        id,
        _document: document,
        look,
        mesh,
        _held: held,
        skeleton,
        skeleton_id,
        ragdoll,
        body,
        fall_versions,
        meshes,
        versions: (0, 0),
        graph_slot,
        waits: false,
    };
    kind.versions = versions_of(&kind, content);
    Ok(kind)
}

/// Where the fighter at `index` on the roster, drawn as `kind`, stands in the frame's rotation of who
/// steps their springs (M5 C2): the scene's character on field leads, any other playable is the party's,
/// and warriors take turns by their place on the roster.
fn spring_key(index: usize, kind: FighterKind) -> SpringKey {
    let place = u32::try_from(index).unwrap_or(u32::MAX);
    match kind {
        FighterKind::Playable if index == 0 => SpringKey::LEAD,
        FighterKind::Playable => SpringKey::new(SpringRole::Party, place),
        FighterKind::Enemy(_) => SpringKey::new(SpringRole::Enemy, place),
    }
}

/// The versions `kind`'s mesh and skeleton are at.
fn versions_of(kind: &KindAssets, content: &Content) -> (u32, u32) {
    let skeleton = kind.skeleton.as_ref().map_or(0, |skeleton| content.version_of(skeleton));
    (content.version_of(&kind.mesh), skeleton)
}

/// What the arena draws `warrior` as, from what stands its kind.
fn arena_enemy(warrior: Warrior, stock: &WarriorStock) -> ArenaEnemy {
    let blade = warrior.blade.zip(stock.held.grip);
    ArenaEnemy { warrior: warrior.body, blade, kind: warrior.kind, sizes: stock.held.sizes }
}

/// Stands a warrior of the kind at `kind` and its blade, if it holds one, as `held` has them, on the
/// look-dev stage's spot until something places them: its light rigs are those the stage has.
fn spawn_warrior(world: &mut World, meshes: EnemyMeshes, held: &enemy::Held, kind: usize) -> Warrior {
    let place = enemy::place(held.sizes.scale);
    let rig = LightRigId::DEFAULT;
    let body = world
        .spawn((
            RenderMesh(meshes.warrior),
            RenderTransform(place),
            CharacterLightRig { rig, head: held.figure.head },
            held.figure,
            held.pose.clone(),
            NearFade::Reach { radius: held.sizes.framed_radius, range: FIGHTER_FADE },
            // An enemy draws as coarse as its size on screen allows, until something names it (M5 D5).
            CharacterLevels(CharacterDetail::ByError),
        ))
        .id();
    // A kind that never breathes puffs nothing in the cold (M6 Y9).
    if !held.breathes {
        world.entity_mut(body).insert(Breathless);
    }
    let carried = meshes.blade.zip(held.grip).zip(enemy::blade_figure(held));
    let blade = carried.map(|((mesh, grip), figure)| {
        world
            .spawn((
                RenderMesh(mesh),
                RenderTransform(place * grip.at),
                CharacterLightRig { rig, head: figure.head },
                figure,
                NearFade::With(body),
            ))
            .id()
    });
    Warrior { body, blade, kind, is_unarmed: false }
}

/// A warrior of the kind at `kind` and its blade, ready to come on: what [`FightShow::follow_volumes`] does
/// ahead of time.
fn stand_warrior(world: &mut World, stock: &WarriorStock, kind: usize) -> Warrior {
    let warrior = spawn_warrior(world, stock.meshes, &stock.held, kind);
    if let Some(driver) = &stock.driver {
        world.entity_mut(warrior.body).insert(driver.clone());
    }
    warrior
}

/// Takes a warrior and its blade out of what's drawn: a spare.
fn undraw(world: &mut World, warrior: Warrior) {
    world.entity_mut(warrior.body).remove::<RenderMesh>();
    if let Some(blade) = warrior.blade {
        world.entity_mut(blade).remove::<RenderMesh>();
    }
}

/// Puts a spare back in what's drawn. Allocates nothing once [`FightShow::follow_volumes`] has warmed it.
fn draw(world: &mut World, warrior: Warrior, meshes: EnemyMeshes) {
    world.entity_mut(warrior.body).insert(RenderMesh(meshes.warrior));
    if let (Some(blade), Some(mesh)) = (warrior.blade, meshes.blade) {
        world.entity_mut(blade).insert(RenderMesh(mesh));
    }
}

impl SceneShow for FightShow {
    fn declare_pipelines(&self, inventory: &mut PipelineInventory) {
        inventory.effects |= self.cues.is_some();
        // From the effects the cues can play, never the whole library (M6 N11): its rows', its trails' and a dev
        // load's that's on, so a family no row plays (the presets' banded light, say) is never built, and a show that
        // plays nothing declares none.
        if let Some(playable) = self.cues.as_ref().and_then(CueShow::playable) {
            inventory.effect_meshes |= playable.has_meshes();
            inventory.effect_sheets |= playable.has_sheets();
            inventory.effect_bands |= playable.has_banded();
            inventory.effect_mesh_bands |= playable.has_banded_meshes();
            inventory.effect_strip_bands |= playable.has_banded_strips();
            inventory.stateless_effects |= playable.has_stateless();
            inventory.decals |= !self.decals_off && playable.has_decals();
            inventory.distortion |= !self.distortion_off && playable.has_distortion();
        }
        // Depth of field's passes, where a timeline it may play keys focus (M5 L8).
        inventory.focus |= self.timelines.iter().any(|timeline| timeline.has_focus());
        // A cut-in's picture draws through the inset path and its panel is a quad of the interface's list, so its first
        // draws build nothing (M5 L10), with a HUD over the fight or none (M6 line 56: Z2's `hud-look` probe found the
        // interface built at a HUD-less fight's first cut-in).
        let cutins = self.cutins.as_ref().is_some_and(|cutins| cutins.can_play());
        inventory.insets |= cutins;
        inventory.ui |= cutins;
    }

    fn draw_interface(&mut self, size: (u32, u32), list: &mut UiDrawList) {
        let under = list.quads.len() as u32;
        self.draw_cutin(size, list, under);
    }

    fn cutin_shot(&self) -> Option<CutInShot<'_>> {
        self.cutins.as_ref().and_then(|cutins| cutins.shot())
    }

    fn tier_changed(&mut self, _scene: &mut Scene, tier: TierId, streaming: StreamSettings) {
        if let Some(cues) = &mut self.cues {
            cues.set_budget(vfx::budget(tier));
        }
        self.falls.hold(ragdoll_cap(tier) as usize);
        // The zones a trip brings stream as the new tier's do, its proxies where it draws them (M6 Z3; they kept the
        // old tier's way).
        self.set_zone_streaming(streaming);
    }

    fn follow_content(&mut self, scene: &mut Scene, content: &mut Content, changes: ContentChanges) {
        self.follow_hands(scene);
        // A recooked terrain's layers, for the arena's footsteps.
        #[cfg(feature = "dev")]
        if let Some(arena) = self.arena.as_mut().filter(|_| changes.ground) {
            arena.take_ground_layers(scene.ground_layers());
        }
        if let Some(party) = &mut self.party_looks {
            party.replace_looks(content.replaced_looks());
        }
        self.follow_party_kind(scene, content);
        for kind in 0..self.assets.kinds.len() {
            let waits = self.assets.kinds[kind].waits;
            if self.take_kind_changed(kind, content) || (waits && changes.graphs) {
                self.replace_kind(scene, content, kind);
                // Its falls were made again, from the profile resident now.
                let _ = self.take_ragdoll_changed(kind, content);
            } else if !waits && self.take_ragdoll_changed(kind, content) {
                // Its falls made again from the new profile, as a new version of its skeleton makes them, and
                // those falling or lying as they fell stood up to their graph's defeat end. Not while it waits
                // for the rest of a new version: its fighters pose the old joints, a fall made from the
                // resident skeleton would be for others, and `replace_kind` restocks once it fits.
                self.stock_falls(kind, content, Some(scene.ragdoll_slots_mut()));
                if let Some(arena) = &mut self.arena {
                    arena.stand_kind_up(kind);
                }
            }
        }
        if !self.fighters_posed || !(changes.character || changes.graphs) {
            return;
        }
        if let Err(error) = self.hold_graph_clips(scene, content) {
            tracing::warn!(target: LOG_TARGET, %error, "a fighter's graph lost a clip");
        }
        // A new character is the scene's character's alone, and may have come in the same frame as a new
        // graph. An enemy waiting for the rest of it has the joints it had, which a new binding's aren't.
        if !changes.graphs {
            return;
        }
        for slot in self.graph_slots().collect::<Vec<_>>() {
            if self.slot_waits(slot) {
                continue;
            }
            match self.binding(slot, content) {
                Ok(binding) => {
                    self.replace_warriors_graph(scene, slot, &Arc::new(binding));
                    self.renew_stock_drivers(content, slot);
                }
                Err(error) => tracing::warn!(target: LOG_TARGET, %error, "the enemy keeps the graph it has"),
            }
        }
    }

    fn place_props(&mut self, _: f32, _: Option<AssetId>, _: &mut Placing<'_>) -> bool {
        false
    }

    fn list(&mut self, scene: &mut Scene, list: &mut List, content: &Content, alpha: f32) {
        self.list_with_simulation(scene, list, (content, None), alpha);
    }

    fn pose(&mut self, scene: &mut Scene, listed: &mut Posing, content: &Content, alpha: f32) {
        self.pose_with_simulation(scene, listed, (content, None), alpha);
    }

    fn posed(&mut self, scene: &mut Scene, frame: &Finished) {
        if self.fighters_posed {
            self.read_fighters(scene, frame);
        }
        // The sound of a cut-in stood this frame (M5 L10, [`crate::cutin`]), after the footsteps'.
        if let (Some(sound), Some(cues)) = (self.cutin_sound.take(), &mut self.cues) {
            cues.queue_flat_sound(sound);
        }
    }

    fn present(&mut self, scene: &mut Scene, alpha: f32, aspect: Option<f32>) {
        self.present_timeline(scene, alpha);
        let alpha = self.alpha_of_fighters(alpha);
        if let Some(arena) = &mut self.arena {
            let started = Stopwatch::start();
            arena.present(scene.to_present(), alpha, aspect);
            self.camera_time = started.elapsed();
            // The last shot's focus fades with the view, whose share for this frame the director has only now: one
            // it cut home from would leave its blur a frame behind.
            if self.timeline.as_ref().is_none_or(|show| show.player().shot().is_none()) {
                self.frame_focus = self.focus.follow(None, arena.takeover_weight(), 0.0, |_| None);
            }
            // What the swimmers did on the water since the last presented frame: rings, a wake, splashes (M6 W5).
            arena.mark_water(scene, alpha);
        }
        self.follow_hand(scene);
        self.follow_blades(scene, alpha);
        // The frame's eye, once the arena has placed the camera: what combat's levels by distance measure from (M6
        // N10).
        if let Some(cues) = &mut self.cues {
            cues.set_eye(scene.camera().eye());
        }
    }

    fn write_effects(&mut self, frame: &mut VfxFrame, alpha: f32) {
        // With the fighters they're on, as the trails' samples were taken.
        let alpha = self.alpha_of_fighters(alpha);
        if let Some(cues) = &mut self.cues {
            cues.write(frame, alpha);
        }
    }

    /// The player's effect settings over the whole frame, combat's effects and the world's (M6 N9).
    fn filter_effects(&mut self, frame: &mut VfxFrame) {
        if self.decals_off {
            frame.decals.clear();
        }
        if self.effect_lights_off {
            frame.lights.clear();
        }
        if self.effect_bends_off {
            frame.sprite_bends.clear();
        }
        shown_bends(frame, !self.distortion_off, self.effect_scale.motion);
    }

    fn camera_motion(&self) -> f32 {
        // A share that isn't a number is none, as the bends take it.
        let motion = self.effect_scale.motion;
        if motion > 0.0 { motion.min(1.0) } else { 0.0 }
    }

    fn adjust_post(&mut self, post: &mut PostParams) {
        if let Some(show) = &self.timeline {
            show.player().apply_post(post);
        }
        post.focus = self.frame_focus;
        if self.effect_scale != EffectScale::FULL {
            post.effects = post.effects.scaled(self.effect_scale);
        }
    }

    fn draw_debug(&mut self, scene: &Scene) {
        if let Some(arena) = &self.arena
            && CombatViews::current().colliders
        {
            arena.draw_colliders(scene.ground(), &mut Facade);
        }
    }

    fn end_steps(&mut self, scene: &mut Scene, dt: f32) {
        // A stage's step is a frame's worth, drawn or not: a capture draws only its last few, and a cutscene
        // has to get through the rest. A frame drawn after it finds nothing more to advance.
        self.present_timeline(scene, 1.0);
        self.end_cue_frame(scene, dt, dt, 1.0, &mut ());
    }
}

/// Where a restart's trip takes a fight stood in the zone `stem` back to: its spawner `at`, in the zone on stage.
fn zone_home(scene: &Scene, stem: &str, at: &str) -> Option<trip::Home> {
    scene.zone_on_stage().map(|zone| {
        let (pack, arrive) = (sapphire_zone::pack_name(stem), sapphire_core::Name::new(at).as_u64());
        trip::Home::Zone(ZoneTarget { zone, pack, arrive })
    })
}

/// `desc`, as [`Fight::stand`] asks of a stage: the town's sky, the playable kind a player stands as when
/// its scenario names none ([`playable::KIND`]), whose mesh the content loads first, the copy of that mesh its
/// held pose comes from, and the packs' pipelines built before anything's uploaded.
pub fn fight_stage(desc: StageDesc) -> StageDesc {
    StageDesc {
        character: playable::KIND,
        sky: lookdev::SKY,
        keep_character_mesh: true,
        prewarm_packs: true,
        ..desc
    }
}

/// What's said when the character draws as no playable kind.
const NO_KIND: &str = "the character draws as no playable kind";

/// The weapon the playable kind `look` holds.
fn weapon_of(look: &PlayableLook) -> Result<HeldWeapon, String> {
    look.held.clone().ok_or_else(|| format!("playable kind {} holds no weapon", look.kind))
}

/// A fight beside the simulation it follows.
#[derive(Default)]
pub struct Fight {
    /// A simulation that takes a tick with each fixed step.
    pub combat: Option<Combat>,
    /// What it has on the scene.
    pub show: FightShow,
    /// The stock arena's bodies, loaded by this `Fight`'s first stock fight's setup and kept for every one after,
    /// on the frame or off it ([`Self::prepare_run_off_frame`]). A boot's remake after an update builds a new
    /// `Fight`, which loads them again.
    stock_arena: Option<Arc<stock_arena::StockArenaAssets>>,
    /// The numbers [`Self::stand`] stands it on: Sapphire's, unless a game's said otherwise.
    pub documents: FightDocuments,
    /// The steps [`Self::step_alone`] ran no tick for, while a timeline held the simulation (M3 Q3).
    held_steps: u64,
    /// The conversations the run holds, and the one that's open (M3 Q2b).
    pub dialogue: DialogueRunner,
    /// A run [`Self::end_run`] ended, still writing its file off the frame (M4 H8): says when it's done.
    ending: Option<mpsc::Receiver<()>>,
    /// What it has taken of the stage's live terrain (M6 W14d).
    #[cfg(feature = "dev")]
    live_terrain: live_terrain::LiveTerrain,
}

impl Fight {
    /// Sets up ordinary combat using the mounted CPU content before any renderer upload.
    /// Historical replays with matching unconfigured tables never load the stock profile.
    pub fn prepare_stock_combat(
        &mut self,
        option: &CombatOption,
        content: &mut Content,
    ) -> Result<Combat, AppInitError> {
        self.prepare_stock_combat_with(option, move || Ok(content))
    }

    /// Requests CPU content only when the fight needs the stock setup.
    pub fn prepare_stock_combat_with<'a>(
        &mut self,
        option: &CombatOption,
        content: impl FnOnce() -> Result<&'a mut Content, AppInitError>,
    ) -> Result<Combat, AppInitError> {
        self.prepare_stock(option, None, content)
    }

    /// Sets up `option`'s fight as [`Self::prepare_stock_combat`] does, from `moves` rather than what the build
    /// compiled in: what a build with those edits in its documents would fight. Only a fight can.
    pub fn prepare_stock_fight_on(
        &mut self,
        option: &CombatOption,
        moves: LiveMoves,
        content: &mut Content,
    ) -> Result<Combat, AppInitError> {
        self.prepare_stock(option, Some(moves), move || Ok(content))
    }

    fn prepare_stock<'a>(
        &mut self,
        option: &CombatOption,
        moves: Option<LiveMoves>,
        content: impl FnOnce() -> Result<&'a mut Content, AppInitError>,
    ) -> Result<Combat, AppInitError> {
        #[cfg(feature = "dev")]
        let mut bound_content = None;
        let live = self.documents.live();
        let combat = Combat::from_live_with_setup(option, &live, moves, |scenario, simulation, cast| {
            if scenario.name != crate::arena::FIGHT_SCENARIO {
                return Ok(());
            }
            let content = content().map_err(|error| error.to_string())?;
            if self.stock_arena.is_none() {
                let look = playable::look(content, playable::of_scenario(scenario.name)?)?;
                self.stock_arena = Some(Arc::new(stock_arena::StockArenaAssets::load(content, &look)?));
            }
            self.stock_arena
                .as_ref()
                .expect("the checked stock package was loaded")
                .install(simulation, cast)?;
            #[cfg(feature = "dev")]
            {
                bound_content = Some(content);
            }
            Ok(())
        })
        .map_err(AppInitError::msg)?;
        #[cfg(feature = "dev")]
        if let Some(content) = bound_content {
            content.lock_stock_inputs();
        }
        Ok(combat)
    }

    /// Starts a debug-overlay recording between frames, using the retained package if this arena
    /// was already bound to the ordinary stock bodies.
    #[cfg(feature = "dev")]
    pub fn start_recording_session(
        &mut self,
        scene: &mut Scene,
        content: &Content,
        recorder: &mut SessionRecorder,
        scenario: &str,
        live: &LiveMoves,
    ) {
        let stock = self.combat.is_none() && scenario == crate::arena::FIGHT_SCENARIO;
        let Some(assets) = self.stock_arena.as_ref().filter(|_| stock) else {
            recorder.start_tuned(&mut self.combat, scenario, live);
            return;
        };
        let mut recording = None;
        recorder.start_tuned_with_setup(&mut recording, scenario, live, |scenario, simulation, cast| {
            if scenario.documents.iter().any(|path| live.latest(document_file_name(path)).is_some()) {
                return Err("Live move edits require an unconfigured recording.".into());
            }
            assets.install(simulation, cast)
        });
        if let Some(combat) = recording {
            match self.attach_prepared_combat(combat, scene, content) {
                Ok(()) => {
                    self.follow_step(scene, &mut FrameLaps::default());
                }
                Err(error) => {
                    self.combat = None;
                    self.clear_recording_presentation(scene);
                    recorder.note_error(error.to_string());
                }
            }
        }
    }

    /// Ends an overlay recording and retires its renderer state in the same operation. A failed
    /// save that continues recording also keeps its body source.
    #[cfg(feature = "dev")]
    pub fn finish_recording_session(
        &mut self,
        scene: &mut Scene,
        recorder: &mut SessionRecorder,
        save: bool,
    ) {
        let running = self.combat.is_some();
        if save {
            recorder.save(&mut self.combat);
        } else {
            recorder.discard(&mut self.combat);
        }
        if running && self.combat.is_none() {
            self.clear_recording_presentation(scene);
        }
    }

    #[cfg(feature = "dev")]
    fn clear_recording_presentation(&mut self, scene: &mut Scene) {
        self.show.volumes.detach(scene);
        if let Some(arena) = &self.show.arena {
            for fighter in 0..arena.fighter_count() {
                if let Some(mut driver) = scene.world_mut().get_mut::<GraphDriver>(arena.entity(fighter)) {
                    driver.leave_solved_body();
                }
            }
        }
        self.show.fixed_fighters = [None, None];
        self.retire_run(scene);
    }

    fn retire_run(&mut self, scene: &mut Scene) {
        self.show.impact = None;
        self.show.let_go_of_slow_motion(scene);
    }

    fn prepare_impact_presentation(
        simulation: &Simulation,
        actors: [sapphire_gameplay::ActorId; 2],
    ) -> Result<ImpactPair, AppInitError> {
        let buffers = || {
            let [Some(hero), Some(warrior)] = actors.map(|actor| simulation.body_sample_buffer(actor)) else {
                return Err(AppInitError::msg("impact presentation needs both body bindings"));
            };
            Ok([hero, warrior])
        };
        Ok(ImpactPair {
            actors,
            samples: buffers()?,
            held: None,
            presented: [false; 2],
            release: Some(ImpactRelease { origins: buffers()?, start: None }),
        })
    }

    /// What the graph of `entity`, a fighter the fixed step poses, is doing as of the last fixed step, into `out`:
    /// its fixed history's current player, read only and allocating nothing (M6 T17b's graph pane; such a
    /// fighter's presentation player plays nothing). `false` for any other entity, or before the first step.
    pub fn fixed_graph_snapshot(&self, entity: Entity, out: &mut sapphire_anim::GraphSnapshot) -> bool {
        let Some(actor) = self.show.fixed_actor(entity) else { return false };
        self.combat.as_ref().is_some_and(|combat| combat.simulation().body_graph_snapshot(actor, out))
    }

    /// Attaches a combat after the show is built, preparing its actor-owned cue storage without following it.
    pub fn attach_combat(&mut self, combat: Option<Combat>) {
        if let (Some(cues), Some(combat)) = (&mut self.show.cues, &combat) {
            cues.prepare(combat.simulation());
        }
        self.combat = combat;
    }

    /// Attaches a checked ordinary fight after the cooked scene and graphs are ready.
    /// A configured fight uses only the simulation's existing body buffers for presentation.
    pub fn attach_prepared_combat(
        &mut self,
        combat: Combat,
        scene: &mut Scene,
        content: &Content,
    ) -> Result<(), AppInitError> {
        let simulation = combat.simulation();
        let Some(actors) = simulation.overhead_presentation_pair() else {
            if self.show.fixed_fighters.iter().any(Option::is_some) {
                return Err(AppInitError::msg("changing body authority requires a fresh arena scene"));
            }
            self.attach_combat(Some(combat));
            return Ok(());
        };
        if combat.cast() != actors.as_slice() {
            return Err(AppInitError::msg("the prepared body actors differ from the arena cast"));
        }
        let arena =
            self.show.arena.as_ref().ok_or_else(|| AppInitError::msg("the body pair needs an arena"))?;
        let mut fighters = arena.fighters().map(|(entity, _)| entity);
        let (Some(hero), Some(warrior)) = (fighters.next(), fighters.next()) else {
            return Err(AppInitError::msg("the body pair needs a warrior on the stage"));
        };
        drop(fighters);
        let warrior_versions = self.show.enemy_versions(content).map(|(mesh, skeleton)| (mesh, 0, skeleton));
        let hero_versions = content.character_kind().and_then(|kind| content.playable_versions(kind));
        let sources = [
            (hero, content.character_clips(), hero_versions),
            (warrior, content.graph_clips_of(ENEMY_GRAPH), warrior_versions),
        ];
        // Binding changes the pose's layout identity. Bind both candidates away from the scene so a
        // refusal on the second cannot leave the first unable to publish its original sample.
        let bind = |index: usize| -> Result<_, AppInitError> {
            let (entity, clips, versions) = &sources[index];
            let actor = actors[index];
            let sample = simulation
                .body_sample_buffer(actor)
                .ok_or_else(|| AppInitError::msg("the prepared simulation lacks its body buffer"))?;
            let mut driver = scene
                .world()
                .get::<GraphDriver>(*entity)
                .cloned()
                .ok_or_else(|| AppInitError::msg("the prepared body's render graph is missing"))?;
            let mut renderer =
                driver.simulation_body_renderer(clips, *versions, sample).map_err(AppInitError::msg)?;
            renderer.discontinuity();
            Ok((*entity, driver, FixedFighter { renderer, actor }))
        };
        let candidates = [bind(0)?, bind(1)?];
        let impact = Self::prepare_impact_presentation(simulation, actors)?;
        self.show.fixed_fighters = candidates.map(|(entity, driver, fixed)| {
            *scene.world_mut().get_mut::<GraphDriver>(entity).expect("checked above") = driver;
            Some(fixed)
        });
        self.show.impact = Some(impact);
        self.attach_combat(Some(combat));
        Ok(())
    }

    /// Follow the candidate only after all fallible presentation checks have passed.
    fn replace_and_follow(
        &mut self,
        combat: Combat,
        scene: &mut Scene,
        content: &Content,
    ) -> Result<Followed, String> {
        self.attach_prepared_combat(combat, scene, content).map_err(|error| error.to_string())?;
        let combat = self.combat.as_ref().expect("just attached");
        Ok(self.show.follow_combat(scene, combat))
    }

    /// Skips the timeline playing, between frames (M3 Q3): the stage lets it go and blends back to the
    /// fight's camera, and a recording records how far in it was. Says whether it let one go: a move's
    /// cinematic it never does.
    pub fn skip_timeline(&mut self) -> bool {
        let Some(at_ms) = self.show.skip_timeline() else { return false };
        if let Some(combat) = &mut self.combat {
            combat.skip_timeline(at_ms);
        }
        true
    }

    /// What the fight asks of an app's audio this frame: its cues' sounds ([`FightShow::cue_sounds`]), the
    /// open conversation's voice (M5 C6), `held` while a pause holds it, as the mix's pause snapshot then holds
    /// the world's sounds (M6 U2), and `scene`'s ground for occlusion's rays (M6 U6), none with no fight.
    #[must_use]
    pub fn cue_sounds<'a>(&'a self, held: bool, scene: &'a Scene) -> CueSounds<'a> {
        CueSounds {
            speech: self.dialogue.speech(held),
            paused: held,
            ground: self.combat.is_some().then(|| scene.ground()),
            ..self.show.cue_sounds()
        }
    }

    /// Tells the fight what the audio heard this frame, after the audio took [`Self::cue_sounds`]: the voice's
    /// mouth, for the role its line names (M5 C6), and the lines it started, for their captions (M6 U14).
    pub fn hear(&mut self, heard: Heard<'_>) {
        self.show.hear(heard);
    }

    /// How many of [`Self::step_alone`]'s steps a timeline or a zone trip has held, running no tick: the frames a capture of
    /// a replay's end adds to reach it.
    #[must_use]
    pub fn held_steps(&self) -> u64 {
        self.held_steps
    }

    /// Whether the next step is the first a move's cinematic holds the player's input for. The steps beneath one
    /// read nothing, so to the step after them a button held all through is a press: a loop with someone playing
    /// lets go of what's down here (`sapphire_controls`' `CombatControls::let_go`).
    #[must_use]
    pub fn starts_holding_input(&self) -> bool {
        let Some(sim) = self.combat.as_ref().map(Combat::simulation) else { return false };
        sim.timeline_steps_held() > 0 && sim.timeline().is_some_and(|playing| playing.tick == 0)
    }

    /// One step of the fight with no one playing it, after the scene's: the simulation, then what follows
    /// it. What's frame-rate here is the director's: a step of time is what a frame shows.
    pub fn step_alone(&mut self, scene: &mut Scene, laps: &mut FrameLaps) -> Followed {
        let mut stopwatch = Stopwatch::start();
        self.show.drive_camera(1.0 / TICK_HZ as f32, Vec2::ZERO, 0.0);
        laps.scene_step += stopwatch.lap();
        if self.holds_step() {
            self.held_steps += 1;
            return Followed::default();
        }
        let Some(combat) = &mut self.combat else { return Followed::default() };
        combat.step(&mut no_bindings);
        laps.simulation += stopwatch.lap();
        self.follow_step(scene, laps)
    }

    /// What follows a step the simulation just took, on the scene: its fighters and its cues.
    pub fn follow_step(&mut self, scene: &mut Scene, laps: &mut FrameLaps) -> Followed {
        let Some(combat) = &self.combat else { return Followed::default() };
        let mut stopwatch = Stopwatch::start();
        laps.physics += combat.simulation().stats().controllers_last;
        let followed = self.show.follow_combat(scene, combat);
        self.show.show_cues(scene, combat.simulation());
        laps.cues += stopwatch.lap();
        followed
    }

    /// The stage already uploaded the mesh. Only a retained stock package can install the body here.
    /// A replay asks for it only if its recorded tables require the configured simulation.
    fn prepare_on_stage(
        &mut self,
        option: &CombatOption,
        content: &mut Content,
    ) -> Result<Combat, AppInitError> {
        let ready = self.stock_arena.is_some();
        self.prepare_stock_combat_with(option, || {
            ready.then_some(content).ok_or_else(|| AppInitError::msg(
                "prepare the stock fight with Fight::prepare_stock_combat before uploading the character, then use Fight::stand_prepared",
            ))
        })
    }

    /// Stands `option`'s fight on a stage made from [`fight_stage`]: the arena in the director's view, both
    /// fighters on their graphs, the blade in the player's hand, the day and the cues, each for a device of
    /// `tier`. What's stood, its fighters where the simulation starts them, draws from the first frame; a bad
    /// scenario says why before anything's loaded. The caller prewarms, once it holds all it plays
    /// ([`Scene::prewarm`]). For a first stock fight, call [`Self::prepare_stock_combat`] before the
    /// stage uploads the character, then [`Self::stand_prepared`].
    pub fn stand(
        &mut self,
        option: &CombatOption,
        scene: &mut Scene,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
        tier: TierId,
    ) -> Result<Followed, AppInitError> {
        let combat = self.prepare_on_stage(option, content)?;
        let party = matches!(option, CombatOption::Fight { party: true, .. });
        crate::arena::check_scenario(&combat, party).map_err(AppInitError::msg)?;
        self.stand_prepared(combat, scene, content, renderer, gpu, tier)
    }

    /// Stands a checked combat whose CPU bootstrap already finished.
    pub fn stand_prepared(
        &mut self,
        combat: Combat,
        scene: &mut Scene,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
        tier: TierId,
    ) -> Result<Followed, AppInitError> {
        let plan = StandPlan::of_combat(&combat).map_err(AppInitError::msg)?;
        let mut stand = FightStand::new(combat, plan, tier);
        loop {
            if let Some(followed) = self.stand_part(&mut stand, scene, content, renderer, gpu)? {
                return Ok(followed);
            }
        }
    }

    /// Takes `stand` its next part on: [`Self::stand_prepared`] over frames (M4 H4). Returns what the show
    /// follows once it's stood, and `None` until then, when it may be waiting for its fit off the frame.
    /// An error or a completed stand is terminal. Start over with a fresh stand and scene.
    pub fn stand_part(
        &mut self,
        stand: &mut FightStand,
        scene: &mut Scene,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Option<Followed>, AppInitError> {
        let tier = stand.tier;
        // Leave every early error terminal, including errors after partial scene setup.
        match std::mem::replace(&mut stand.part, StandPart::Failed) {
            StandPart::Place => {
                content.set_character_motion(self.documents.motion.clone());
                content.set_body_tuning(self.documents.body);
                scene.set_holds(self.documents.holds.clone());
                let show = &mut self.show;
                let place = &stand.plan.place;
                let kind = stand.plan.playable.kind;
                let look = playable::look(content, kind).map_err(AppInitError::msg)?;
                let (pose, figure) = lookdev::hold(content, &look, renderer, gpu)?;
                if stand.off_frame {
                    stand.fit = Some(lookdev::ClearanceFit::start(content, kind).map_err(AppInitError::msg)?);
                }
                let ground = show.load_fight_ground(place, content, renderer, gpu)?;
                let enemy = show.load_enemy(content, renderer, gpu)?;
                let held = show.held_enemy(content)?;
                let arena = ZoneArena { shot: ArenaShot::Director, ground, enemy, held };
                stand.part = if place.zone.is_some() {
                    StandPart::InZone(pose, figure, arena)
                } else {
                    StandPart::InTown(pose, figure, arena)
                };
                Ok(None)
            }
            StandPart::InTown(pose, figure, arena) => {
                // The town, then its zone, then its cells, each a frame of its own (M4 Z3e): with the first part's
                // they held a boot's frame 45 ms on an M5, the zone and its cells alone about 29.
                let ZoneArena { shot, ground, enemy, held } = arena;
                let town = content.town(renderer, gpu)?;
                let fog_cards = Some(content.fog_cards(renderer, gpu)?);
                let look = LookDev { town, fog_cards, pose, figure };
                self.show.spawn_arena(scene, Arena { shot, look, ground, enemy, held });
                stand.part = StandPart::TownZone;
                Ok(None)
            }
            StandPart::TownZone => {
                let standing = scene.begin_town_zone(
                    content,
                    stream_settings(tier, renderer.settings()),
                    renderer,
                    gpu,
                )?;
                stand.part = StandPart::TownCells(standing);
                Ok(None)
            }
            StandPart::TownCells(standing) => {
                scene.finish_town_zone(standing, content, renderer, gpu)?;
                self.show.trips.home = Some(trip::Home::Town(scene.zone_on_stage()));
                stand.part = StandPart::Placed;
                Ok(None)
            }
            StandPart::InZone(pose, figure, arena) => {
                let (stem, at) = stand.plan.place.zone.expect("a zone's part stands in a zone");
                let settings = stream_settings(tier, renderer.settings());
                let zone = ZoneShow { stem, at, walk: None, settings, pose, figure };
                // In one go, by the one route a fight in a zone stands by at once (M6 T16b); a boot's over frames.
                if !stand.off_frame {
                    let show = &mut self.show;
                    show.stand_in_zone(scene, zone, arena, content, renderer, gpu)?;
                    show.trips.home = zone_home(scene, stem, at);
                    stand.part = StandPart::Placed;
                    return Ok(None);
                }
                let standing = scene.begin_stand_in_zone(zone, content)?;
                stand.part = StandPart::ZoneLit(standing, arena);
                Ok(None)
            }
            StandPart::ZoneLit(standing, arena) => {
                let standing = scene.light_zone(standing, content, renderer, gpu)?;
                stand.part = StandPart::Zone(standing, arena);
                Ok(None)
            }
            StandPart::Zone(standing, arena) => {
                let (stem, at) = stand.plan.place.zone.expect("a zone's part stands in a zone");
                scene.finish_stand_in_zone(standing, content, renderer, gpu)?;
                let show = &mut self.show;
                show.spawn_zone_arena(scene, arena);
                show.trips.home = zone_home(scene, stem, at);
                stand.part = StandPart::Placed;
                Ok(None)
            }
            StandPart::Placed => {
                scene.place_zone(content);
                stand.part = StandPart::Timelines;
                Ok(None)
            }
            StandPart::Timelines => {
                let combat = stand.combat.as_ref().expect("a stand has its combat until it's attached");
                let stem = stand.plan.place.zone.map(|(stem, _)| stem);
                let show = &mut self.show;
                show.hold_timelines(combat.simulation(), stem, content, renderer, gpu)?;
                self.dialogue = DialogueRunner::hold(combat.simulation(), stem, content, renderer, gpu)?;
                self.show.dialogue_faces.prepare(self.dialogue.dialogues());
                self.dialogue.bind(combat);
                let show = &mut self.show;
                show.set_zone_streaming(stream_settings(tier, renderer.settings()));
                content.load_graph(stand.plan.playable.kind, renderer, gpu)?;
                show.player_name = stand.plan.playable.name.take();
                show.load_party(stand.plan.party.as_ref(), content, renderer, gpu)?;
                show.load_enemy_graph(content, renderer, gpu)?;
                stand.part = StandPart::Fighters;
                Ok(None)
            }
            StandPart::Fighters => {
                // The fit takes a few frames on the warm-up pool: this frame waits for none of it.
                if stand.fit.as_mut().is_some_and(|fit| !fit.is_fitted()) {
                    stand.part = StandPart::Fighters;
                    return Ok(None);
                }
                let combat = stand.combat.take().expect("a stand has its combat until it's attached");
                let show = &mut self.show;
                let kind = stand.plan.playable.kind;
                let player = lookdev::graph_driver_fitted(content, kind, stand.fit.take())
                    .map_err(AppInitError::msg)?;
                let solver = scene.ik_on(None, content, player.pose_to_fit()).map_err(AppInitError::msg)?;
                let enemy = show.enemy_driver(content)?;
                show.play_fighters(scene, player.with_ik(solver), enemy);
                show.load_kinds(&stand.plan.kinds, tier, content, renderer, gpu)?;
                scene.set_motion_tier(tier);

                let look = content.playable(kind).cloned().ok_or_else(|| AppInitError::msg(NO_KIND))?;
                if look.held.is_some() {
                    let blade = show.load_sword(&look, content, renderer, gpu)?;
                    show.spawn_blade(scene, blade, content).map_err(AppInitError::msg)?;
                } else if let Some(party) = &show.party_kinds
                    && let Some(weapon) = party
                        .slots()
                        .iter()
                        .flatten()
                        .find_map(|member| content.playable(member.kind)?.held.as_ref())
                {
                    // The party shares one attachment, even when its first member carries nothing.
                    let mesh = content
                        .mesh_on_renderer(weapon.mesh)
                        .ok_or_else(|| AppInitError::msg("the party's weapon wasn't uploaded"))?;
                    show.reserve_blade(scene, mesh);
                }
                // A party of several kinds draws each member with its own mesh (M5 C8).
                let character = scene.world().get::<RenderMesh>(scene.character()).map(|mesh| mesh.0);
                if let Some(meshes) = character.and_then(|character| show.party_meshes(content, character)) {
                    show.set_party_meshes(scene, meshes);
                }
                scene.set_day(DEFAULT_TIME_OF_DAY, None);
                // The library the cue table names, cooked (M6 N1), or the compiled-in one where it names none.
                let effects = CueShow::load_effects(content)?;
                show.play_cues_with(scene, vfx::budget(tier), Some(effects)).map_err(AppInitError::msg)?;
                let followed = show.follow_combat(scene, &combat);
                self.attach_prepared_combat(combat, scene, content)?;
                scene.warm_fixed_step();
                stand.part = StandPart::Complete;
                Ok(Some(followed))
            }
            StandPart::Failed => Err(AppInitError::msg("this fight stand has already failed")),
            StandPart::Complete => {
                stand.part = StandPart::Complete;
                Err(AppInitError::msg("this fight stand is already complete"))
            }
        }
    }

    /// Starts what's stood over, as `option`'s fight from `moves`, with nothing uploaded: see
    /// [`Self::prepare_stock_fight_on`]. What can't be set up leaves what's playing as it was, and says why.
    pub fn start_on(
        &mut self,
        option: &CombatOption,
        moves: LiveMoves,
        scene: &mut Scene,
        content: &mut Content,
    ) -> Result<Followed, String> {
        let combat =
            self.prepare_stock_fight_on(option, moves, content).map_err(|error| error.to_string())?;
        let party = matches!(option, CombatOption::Fight { party: true, .. });
        crate::arena::check_scenario(&combat, party)?;
        self.replace_and_follow(combat, scene, content)
    }

    /// Has the stage draw each of the fight's kinds of enemy as itself ([`FightShow::load_kinds`]): for a
    /// caller that stood the arena and its fighters itself, once it has [`Self::combat`]. Nothing without one.
    pub fn load_kinds(
        &mut self,
        tier: TierId,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let Some(combat) = &self.combat else { return Ok(()) };
        let kinds = combat.kinds_of_enemy().map_err(AppInitError::msg)?;
        self.show.load_kinds(&kinds, tier, content, renderer, gpu)
    }

    /// Stands `combat`, prepared, on what's stood, in place of the run that's there, which ends, writing its
    /// file if it keeps one: a game's restart under its wipe (M3 G1). It stands in the place the last one
    /// did: if a trip took the stage elsewhere, a trip home takes it back, the run held at its first tick
    /// until it's there (see [`trip`]). A refused replacement leaves the current fight standing.
    pub fn start_run(
        &mut self,
        combat: Combat,
        scene: &mut Scene,
        content: &Content,
    ) -> Result<Followed, String> {
        crate::arena::check_scenario(&combat, combat.simulation().party().is_formed())?;
        let previous = self.combat.take();
        match self.start_checked_run(combat, scene, content) {
            Ok(followed) => {
                if let Some(ended) = previous {
                    self.finish_off_frame(ended);
                }
                Ok(followed)
            }
            Err(error) => {
                self.combat = previous;
                Err(error)
            }
        }
    }

    /// Ends the run that's there, writing its file if it keeps one. A game's restart takes a frame of
    /// its own for this (M4 H4). The run ends off the frame (M4 H8): `--record`'s
    /// file is encoded and written there, and the run let go, where they held the restart's wipe. A run ended
    /// before it is waited for first, so the files land in the order the runs ended, and [`Self::finish`]
    /// waits for it too, so a quit leaves every file whole.
    pub fn end_run(&mut self, scene: &mut Scene) {
        let Some(ended) = self.combat.take() else { return };
        self.retire_run(scene);
        self.finish_off_frame(ended);
    }

    fn finish_off_frame(&mut self, ended: Combat) {
        self.wait_for_ending();
        let (done, ending) = mpsc::channel();
        sapphire_jobs::spawn_async(move || {
            if let Err(error) = ended.finish() {
                tracing::warn!(target: LOG_TARGET, %error, "the run that ended didn't end well");
            }
            let _ = done.send(());
        });
        self.ending = Some(ending);
    }

    /// Waits until the run [`Self::end_run`] last ended is done with its file. One that panicked is done.
    fn wait_for_ending(&mut self) {
        if let Some(ending) = self.ending.take() {
            let _ = ending.recv();
        }
    }

    /// [`Self::start_run`] for a combat whose scenario is checked, after [`Self::end_run`].
    pub fn start_checked_run(
        &mut self,
        combat: Combat,
        scene: &mut Scene,
        content: &Content,
    ) -> Result<Followed, String> {
        // A game's runs are its one scenario's, which loads the same dialogues each time: the runner starts
        // over on them, with nothing open and no trigger counted.
        let mut dialogue = self.dialogue.restarted(combat.simulation())?;
        dialogue.bind(&combat);
        let followed = self.replace_and_follow(combat, scene, content)?;
        self.dialogue = dialogue;
        self.show.dialogue_faces.prepare(self.dialogue.dialogues());
        self.go_home(scene);
        Ok(followed)
    }

    /// Prepares `option`'s run on the warm-up pool, its scenario checked for the arena where `on_the_arena` (a game's
    /// run always is; a bench's is where it stood its first with `--arena`), for a restart under a fade (M4 H4, M6 J2):
    /// the simulation's setup and the scenario's documents are a restart's whole cost, 8 to 9 ms of a frame on an
    /// M5 for the district's fight, and none of it is left on a frame. The stock arena's fight installs the bodies
    /// [`Self::prepare_stock_combat`] loaded, which it keeps; before they're loaded (this `Fight`'s first stock
    /// fight) it's prepared on the frame ([`NextRun::poll`]), since loading them reads content.
    #[must_use]
    pub fn prepare_run_off_frame(&self, option: &CombatOption, on_the_arena: bool) -> NextRun {
        let (asked, live, stock) = (option.clone(), self.documents.live(), self.stock_arena.clone());
        let (sender, prepared) = mpsc::channel();
        sapphire_jobs::spawn_warm_up(move || {
            let mut on_the_frame = false;
            let combat = Combat::from_live_with_setup(&asked, &live, None, |scenario, simulation, cast| {
                if scenario.name != crate::arena::FIGHT_SCENARIO {
                    return Ok(());
                }
                let Some(stock) = &stock else {
                    on_the_frame = true;
                    return Err("the stock arena's bodies aren't loaded".to_owned());
                };
                stock.install(simulation, cast)
            });
            let checked = combat.and_then(|combat| {
                if on_the_arena {
                    crate::arena::check_scenario(&combat, combat.simulation().party().is_formed())?;
                }
                Ok(combat)
            });
            let _ = sender.send(match checked {
                Ok(combat) => PreparedRun::Ready(Box::new(combat)),
                Err(_) if on_the_frame => PreparedRun::OnTheFrame,
                Err(error) => PreparedRun::Failed(error),
            });
        });
        NextRun { prepared, option: option.clone(), on_the_arena, answered: false }
    }

    /// An error if a replay has left its recorded checksums so far.
    pub fn check(&self) -> Result<(), String> {
        self.combat.as_ref().map_or(Ok(()), Combat::check)
    }

    /// Ends the replay or recording, if there is one: see [`Combat::finish`].
    pub fn finish(&mut self) -> Result<(), String> {
        if let Some(cues) = self.show.cue_show() {
            tracing::info!(target: LOG_TARGET, stats = ?cues.stats(), "fired a fight's cues");
        }
        let volumes = self.show.volume_stats();
        if volumes.encounters > 0 {
            tracing::info!(target: LOG_TARGET, stats = ?volumes, "warmed a fight's encounters");
        }
        self.wait_for_ending();
        self.combat.take().map_or(Ok(()), Combat::finish)
    }
}

/// The visible blade sockets, after the same placement the sword trails read.
struct DrawnBlades<'a> {
    show: &'a FightShow,
    scene: &'a Scene,
}

impl VisiblePose for DrawnBlades<'_> {
    fn path_position(&self, actor: sapphire_gameplay::ActorId, path: sapphire_core::Name) -> Option<Vec3> {
        if !self.show.fighters_posed || path != crate::trails::BLADE {
            return None;
        }
        let arena = self.show.arena.as_ref()?;
        let blade = match arena.place_of(actor)? {
            0 => self.show.blade.filter(|held| held.shown().is_some())?.entity,
            place => self.show.warriors.get(place - 1)?.blade?,
        };
        let world = self.scene.world();
        world.get::<RenderMesh>(blade)?;
        Some(world.get::<RenderTransform>(blade)?.0.w_axis.truncate())
    }
}

impl SceneShow for Fight {
    fn declare_pipelines(&self, inventory: &mut PipelineInventory) {
        self.show.declare_pipelines(inventory);
    }

    fn tier_changed(&mut self, scene: &mut Scene, tier: TierId, streaming: StreamSettings) {
        scene.set_motion_tier(tier);
        self.show.tier_changed(scene, tier, streaming);
    }

    fn step(&mut self, scene: &mut Scene, laps: &mut FrameLaps) {
        self.step_alone(scene, laps);
    }

    fn end_steps(&mut self, scene: &mut Scene, dt: f32) {
        self.show.end_steps(scene, dt);
    }

    fn follow_content(&mut self, scene: &mut Scene, content: &mut Content, changes: ContentChanges) {
        self.show.follow_content(scene, content, changes);
        self.advance_trip(scene, content);
        // A timeline that holds the fight from before its first step has its people all the same, as the fight begins.
        if self.show.followed_run.is_none()
            && self.show.plays_cutscene()
            && let Some(combat) = &self.combat
        {
            self.show.follow_combat(scene, combat);
        }
        #[cfg(feature = "dev")]
        {
            let zone = self.combat.as_ref().and_then(|combat| {
                let simulation = combat.simulation();
                simulation.zone_ground(simulation.current_zone()?).map(|zone| zone.asset())
            });
            content.pin_water(zone);
            self.follow_live_terrain(scene, content);
        }
        if let Some(combat) = &self.combat {
            self.show.follow_volumes(scene, combat.simulation(), combat.cast());
            // The story's weather (M6 Y6): a beat of the zone's weather plan whose flag a script, a conversation or
            // a save set.
            scene.follow_flags(combat.simulation().flags());
        }
    }

    fn place_props(&mut self, alpha: f32, zone: Option<AssetId>, props: &mut Placing<'_>) -> bool {
        let simulation = self.combat.as_ref().map(Combat::simulation);
        let Some(here) = simulation.filter(|simulation| self.show.trips.shows(simulation, zone)) else {
            return self.show.place_props(alpha, zone, props);
        };
        // As whoever stands on them is drawn.
        let alpha = self.show.alpha_of_fighters(alpha);
        // Another run has them where they were added, and they didn't move there.
        let run = self.show.number_run(here.run()) << 32;
        for prop in here.props() {
            // The ground counts those it refuses.
            let _ = props.put(&GroundProp {
                number: PropNumber(run | u64::from(prop.id.serial())),
                named: prop.name.map(sapphire_core::Name::as_u64),
                shape: prop.shape,
                pose: prop.drawn(alpha),
                velocity: prop.velocity,
                spin: prop.spin,
                weight: if prop.light { Weight::Light } else { Weight::Heavy },
            });
        }
        true
    }

    fn list(&mut self, scene: &mut Scene, list: &mut List, content: &Content, alpha: f32) {
        self.show.dialogue_faces.begin(self.dialogue.first_line());
        self.show.follow_dialogue(self.dialogue.view().as_ref(), self.dialogue.lines_shown());
        let simulation = self.combat.as_ref().map(Combat::simulation);
        self.show.list_with_simulation(scene, list, (content, simulation), alpha);
    }

    fn pose(&mut self, scene: &mut Scene, listed: &mut Posing, content: &Content, alpha: f32) {
        let simulation = self.combat.as_ref().map(Combat::simulation);
        self.show.pose_with_simulation(scene, listed, (content, simulation), alpha);
    }

    fn posed(&mut self, scene: &mut Scene, frame: &Finished) {
        self.show.posed(scene, frame);
    }

    fn present(&mut self, scene: &mut Scene, alpha: f32, aspect: Option<f32>) {
        // No step comes to end a slow motion a conversation opened in, which would last as long as the player reads.
        if self.dialogue.is_open() {
            self.show.let_go_of_slow_motion(scene);
        }
        self.show.present(scene, alpha, aspect);
        if let Some(combat) = &self.combat {
            combat.draw_views_with(&DrawnBlades { show: &self.show, scene });
        }
    }

    fn write_effects(&mut self, frame: &mut VfxFrame, alpha: f32) {
        self.show.write_effects(frame, alpha);
    }

    fn filter_effects(&mut self, frame: &mut VfxFrame) {
        self.show.filter_effects(frame);
    }

    fn camera_motion(&self) -> f32 {
        self.show.camera_motion()
    }

    fn adjust_post(&mut self, post: &mut PostParams) {
        self.show.adjust_post(post);
    }

    fn draw_interface(&mut self, size: (u32, u32), list: &mut UiDrawList) {
        self.show.draw_interface(size, list);
    }

    fn cutin_shot(&self) -> Option<CutInShot<'_>> {
        self.show.cutin_shot()
    }

    fn draw_debug(&mut self, scene: &Scene) {
        self.show.draw_debug(scene);
    }
}

pub mod trip;
pub mod volumes;

/// What of the cues' bends draw (M5 L6): none while `on` is false, else each at the camera motion setting's share
/// of its strength, `motion` as [`EffectScale::motion`] says, and none at 0 (or a share that isn't a number).
fn shown_bends(frame: &mut VfxFrame, on: bool, motion: f32) {
    if !on || motion.is_nan() || motion <= 0.0 {
        frame.distortions.clear();
        frame.sprite_bends.clear();
    } else if motion < 1.0 {
        for bend in &mut frame.distortions {
            bend.strength *= motion;
        }
        // Particles' bends (M6 N13) are the picture moving too.
        for bend in &mut frame.sprite_bends {
            bend.strength *= motion;
        }
    }
}

/// The playable kind `kind`'s own mesh on the renderer, whatever look it wears, once it's loaded and there.
fn own_mesh(content: &Content, kind: AssetId) -> Option<MeshHandle> {
    content.playable(kind).and_then(|look| content.mesh_on_renderer(look.mesh))
}

/// The prints `contacts` leave (M6 V7): each foot's contact this frame on ground whose kind takes one, where the
/// foot landed, turned its way, on the ground's normal there. A clip's own event (no foot) and ground with no print
/// leave none.
fn footfalls(contacts: &[sapphire_cues::Contact]) -> impl Iterator<Item = Footfall> + '_ {
    contacts
        .iter()
        .filter(|contact| contact.foot.is_some())
        .filter_map(|contact| Footfall::on(contact.ground.as_ref(), contact.at, contact.yaw, contact.normal))
}

#[cfg(test)]
mod bend_tests {
    use sapphire_math::{Quat, Vec2, Vec3};
    use sapphire_render::{VfxBend, VfxDistortion, VfxFrame, VfxMesh, VfxMeshShape, VfxPattern};

    use super::shown_bends;

    fn frame(strengths: &[f32]) -> VfxFrame {
        let mesh = VfxMesh {
            shape: VfxMeshShape::Ring,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            color: Vec3::ZERO,
            alpha: 1.0,
            additive: 1.0,
            soft: 0.1,
            fog: 1.0,
            pattern: VfxPattern::Solid,
            tiling: Vec2::ONE,
            scroll: Vec2::ZERO,
            erosion: None,
            flipbook: None,
        };
        let bend = |strength| VfxDistortion { mesh, bend: VfxBend::Outward, strength };
        VfxFrame { distortions: strengths.iter().copied().map(bend).collect(), ..VfxFrame::default() }
    }

    fn strengths(frame: &VfxFrame) -> Vec<f32> {
        frame.distortions.iter().map(|bend| bend.strength).collect()
    }

    /// Bends draw in full at full motion, at its share when it's reduced, and not at all when it's off, when
    /// the share isn't a number, or when `--distortion off` says so.
    #[test]
    fn bends_follow_the_camera_motion_setting_and_the_switch() {
        let mut full = frame(&[0.02, 0.004]);
        shown_bends(&mut full, true, 1.0);
        assert_eq!(strengths(&full), [0.02, 0.004]);
        let mut half = frame(&[0.02, 0.004]);
        shown_bends(&mut half, true, 0.5);
        assert_eq!(strengths(&half), [0.01, 0.002]);
        for (on, motion) in [(true, 0.0), (true, f32::NAN), (true, -1.0), (false, 1.0)] {
            let mut none = frame(&[0.02]);
            shown_bends(&mut none, on, motion);
            assert!(none.distortions.is_empty(), "{on} at {motion}");
        }
    }
}

#[cfg(test)]
mod impact_tests {
    use super::ImpactPair;
    use sapphire_anim::GraphStepStamp;
    use sapphire_time::SimTime;

    #[test]
    fn impact_pair_retains_both_clocks_and_expires_on_resume_cut_or_rewind() {
        let contact = |owner_now| GraphStepStamp {
            step: 54,
            owner_now: SimTime::from_subticks(owner_now),
            generation: 2,
        };
        let held = [contact(17_750), contact(53_000)];
        for step in 54..=64 {
            let current = held.map(|stamp| Some(GraphStepStamp { step, ..stamp }));
            assert!(ImpactPair::retains(held, current));
            assert!(ImpactPair::retains(held, current));
        }
        let [hero, warrior] = held;
        let warrior = GraphStepStamp { step: 65, ..warrior };
        let fractional_resume =
            GraphStepStamp { step: 65, owner_now: SimTime::from_subticks(18_000), ..hero };
        assert!(!ImpactPair::retains(held, [Some(fractional_resume), Some(warrior)]));
        let cut = GraphStepStamp { step: 55, generation: 3, ..hero };
        assert!(!ImpactPair::retains(held, [Some(cut), Some(warrior)]));
        assert!(!ImpactPair::retains(held, [None, Some(warrior)]));
        assert!(!ImpactPair::retains(held, [Some(GraphStepStamp { step: 53, ..hero }), Some(warrior)]));
    }
}

#[cfg(test)]
mod restart_tests {
    use std::time::Duration;

    use sapphire_core::alloc::{self, PER_THREAD_COUNTS};
    use sapphire_platform::AppInitError;

    use super::Fight;
    use crate::combat::{Combat, CombatOption};

    /// The most a restart's ask may allocate on the frame's thread: the option's copy, the channel and the task.
    const ASKING: u64 = 32;

    /// M6 J2: a run starting over leaves its preparation off the frame. Asking for it and every poll until it's
    /// ready allocate next to nothing on the asking thread, where setting the same run up there takes thousands,
    /// and the run that's taken is the one a fresh setup makes, to its tables and its checksum.
    #[test]
    fn a_run_starting_over_leaves_its_preparation_off_the_frame() {
        if !PER_THREAD_COUNTS {
            return;
        }
        assert!(alloc::is_installed(), "the tests count allocations as an app does");
        // The party's fight, which reads no content: the stock arena's first is prepared on the frame.
        let option = CombatOption::Fight { script: Some("fight-back".to_owned()), party: true };
        let mut fight = Fight::default();
        let (fresh, on_the_frame) = alloc::count_in_scope(|| Combat::new(&option));
        let fresh = fresh.expect("the party's fight stands");
        let (mut next, asked) = alloc::count_in_scope(|| fight.prepare_run_off_frame(&option, true));
        let mut polls = 0_u32;
        let combat = loop {
            let (polled, counts) = alloc::count_in_scope(|| {
                next.poll(&mut fight, || Err(AppInitError::msg("the party's fight reads no content")))
            });
            let polled = polled.expect("it stands");
            assert_eq!(counts.allocations, 0, "a poll took room on the frame");
            if let Some(combat) = polled {
                break combat;
            }
            polls += 1;
            assert!(polls < 10_000, "still preparing after ten seconds");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(
            asked.allocations <= ASKING && on_the_frame.allocations > 50 * ASKING,
            "asking took {} allocations, setting the run up on the thread {}",
            asked.allocations,
            on_the_frame.allocations
        );
        assert_eq!(combat.simulation().tables_hash(), fresh.simulation().tables_hash());
        assert_eq!(combat.simulation().checksum(), fresh.simulation().checksum());
        assert_eq!(combat.cast(), fresh.cast());
        assert!(
            next.poll(&mut fight, || Err(AppInitError::msg("a spent run reads no content"))).is_err(),
            "a run once taken is spent"
        );
    }

    /// The run `next` prepares, or why it's refused.
    fn taken(next: &mut super::NextRun, fight: &mut Fight) -> Result<Box<Combat>, String> {
        for _ in 0..10_000 {
            if let Some(combat) = next.poll(fight, || Err(AppInitError::msg("the run reads no content")))? {
                return Ok(combat);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("still preparing after ten seconds");
    }

    /// M6 line 50: a counting walk waits for its next run rather than polling it across frames, and takes the run a
    /// poll would, to its checksum; once taken, waiting again answers that it's spent rather than block.
    #[test]
    fn waiting_for_a_run_takes_the_one_a_poll_would() {
        let option = CombatOption::Fight { script: Some("fight-back".to_owned()), party: true };
        let mut fight = Fight::default();
        let polled = taken(&mut fight.prepare_run_off_frame(&option, true), &mut fight).expect("it stands");
        let mut next = fight.prepare_run_off_frame(&option, true);
        let waited = next
            .wait(&mut fight, || Err(AppInitError::msg("the party's fight reads no content")))
            .expect("it stands");
        assert_eq!(waited.simulation().tables_hash(), polled.simulation().tables_hash());
        assert_eq!(waited.simulation().checksum(), polled.simulation().checksum());
        assert!(
            next.wait(&mut fight, || Err(AppInitError::msg("a spent run reads no content"))).is_err(),
            "a run once taken is spent"
        );
    }

    /// A run starting over is checked for the arena only where its first stand was: a bench of a scenario off the
    /// arena's colliders (`melee`, played without `--arena`) starts over, and the same run on the arena is refused,
    /// as its first stand there would be.
    #[test]
    fn a_run_is_checked_for_the_arena_only_where_it_stood_there() {
        let option = CombatOption::Run {
            scenario: "melee".to_owned(),
            start: sapphire_gameplay::replay::RunStart { zone: None, flags: Vec::new() },
            script: None,
            keep: None,
        };
        let mut fight = Fight::default();
        let off_the_arena = taken(&mut fight.prepare_run_off_frame(&option, false), &mut fight);
        assert_eq!(off_the_arena.expect("it starts over").scenario(), "melee");
        let refused = taken(&mut fight.prepare_run_off_frame(&option, true), &mut fight).err();
        assert!(refused.expect("the arena refuses it").contains("`melee`"));
    }
}

#[cfg(test)]
mod clock_tests;
#[cfg(all(test, feature = "dev"))]
mod content_tests;
#[cfg(test)]
mod falls_tests;
#[cfg(all(test, feature = "dev"))]
mod live_terrain_tests;
#[cfg(test)]
mod posing_tests;
#[cfg(test)]
mod scene_tests;
#[cfg(test)]
mod side_tests;
