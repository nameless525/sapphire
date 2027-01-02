//! [`Simulation`]: one combat world, stepped one tick at a time.

use std::time::Duration;

use bevy_ecs::schedule::{IntoScheduleConfigs, ScheduleLabel, SingleThreadedExecutor, SystemSet};
use bevy_ecs::system::ScheduleSystem;
use bevy_ecs::system::SystemState;
use bevy_ecs::world::WorldId;
use sapphire_core::Name;
use sapphire_core::alloc::AllocScope;
use sapphire_dialogue::{DialogueError, DialogueSimulation};
use sapphire_ecs::prelude::*;
use sapphire_math::Pcg32;
use sapphire_math::float_state::DefaultFloats;
use sapphire_moves::{EnemyError, EnemyMind, GrabDef, MoveSet, MoveSetError};
use sapphire_nav::Path;
use sapphire_navmesh::NavMeshError;
use sapphire_physics::{PhysicsWorld, WorldError};
use sapphire_serialize::AssetId;
use sapphire_time::{SimDuration, Stopwatch};
use sapphire_timeline::{TimelineError, TimelineSimulation};

use crate::actions::{Controls, CurrentActions, TickActions, read_actions};
use crate::actors::{
    self, ActorId, ActorRequests, ActorSpawn, ActorState, ActorTable, ActorView, SpawnError, Teleports,
};
use crate::assist::{AssistWidths, TimingAssist, TimingAssistTuning};
use crate::body::{self, BodyAttachError, BodyAuthority, BodyProfile, BodySample, BodyTable, BodyTuning};
use crate::brain::{self, Brain, BrainState};
use crate::checkpoint::{CheckpointId, Place, TeleportError, ZoneStart};
use crate::checksum;
use crate::controller::{
    self, CharacterController, CharacterWorld, ControllerProfile, PhysicsWorldError, ProfileError, ProfileId,
    ResolvedProfile,
};
use crate::cues::{CueEvent, CueQueue};
use crate::dialogue::{DialogueEffect, DialogueEffectError, DialogueId, DialogueLibrary};
use crate::encounter::{self, HeldCast, SimZone, ZoneCast, ZoneStartError};
use crate::flags::Flags;
use crate::grabs::{Grabs, Seizes, rule};
use crate::hits::{self, HitQuery, remove_hurtboxes};
use crate::intents::{self, IntentRing};
use crate::movement::{self, ActorTransform};
use crate::moves::{
    self, MoveLibrary, MoveOutput, MoveRead, MoveRunner, MoveSetId, MoveStats, Tuned, WarpTarget,
};
use crate::navigation::{SimNavigation, WalkPath};
use crate::party::{self, Party, PartyError, PartySlot, PartyTuning};
use crate::patrol::{PatrolError, PatrolId, Patrols};
use crate::props::{self, Prop, PropDesc, PropError, PropId, PropMaker, Props};
use crate::resolve::{self, AppliedHits, Fighter, ResolveStats, SlowMotion};
use crate::script::{self, HookFrame, ScriptWorld};
use crate::stats::{BUDGET_DESKTOP_LOW, PHYSICS_BUDGET_DESKTOP_LOW, SimStats};
use crate::targeting::{self, AutoTarget, SoftLock, TargetingTuning};
use crate::timeline::{
    self, CinematicError, TimelineEvent, TimelineId, TimelineLibrary, TimelinePlayError, TimelineProgress,
    TimelineRun,
};
use crate::traversal::{self, TraversalStats};
use crate::zone::{self, ZoneEntry, ZoneEntryError, ZoneGround, ZoneId, ZoneShelf};
use sapphire_zone::ArchivedZone;

/// [`Pcg32`]'s sequence for combat's numbers (spec §5.4: seeded per subsystem). A subsystem that
/// draws its own takes another, so one's draws can't move another's.
const COMBAT_STREAM: u64 = 1;

/// Why [`SystemState::get_mut`] succeeds: [`Simulation::new`] inserts what it reads, and nothing
/// takes it away.
const ACTORS_EXIST: &str = "the actor resources exist from the moment the simulation does";

/// What a simulation starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimConfig {
    /// Seeds all randomness: a replay records it.
    pub seed: u64,
    /// The pool's size: most actors alive at once, counting those queued to spawn. A duel has few;
    /// projectiles and effects that can hit count too. Pooling them all up front is what keeps a
    /// spawn in the fixed step from allocating.
    pub max_actors: u32,
    /// What a step is held to in [`SimStats::over_budget_steps`]: the app gives its tier's, from
    /// [`BUDGET_DESKTOP_LOW`] or [`crate::BUDGET_MOBILE_LOW`].
    pub step_budget: Duration,
    /// What a step's physics is held to in [`SimStats::controllers_over_budget_steps`]: from
    /// [`PHYSICS_BUDGET_DESKTOP_LOW`] or [`crate::PHYSICS_BUDGET_MOBILE_LOW`]. It reaches no state, so
    /// a replay doesn't record it.
    pub physics_budget: Duration,
}

impl Default for SimConfig {
    /// Seed 0, room for 64 actors, Desktop-Low's budgets.
    fn default() -> Self {
        Self {
            seed: 0,
            max_actors: 64,
            step_budget: BUDGET_DESKTOP_LOW,
            physics_budget: PHYSICS_BUDGET_DESKTOP_LOW,
        }
    }
}

/// Which run of which simulation this is ([`Simulation::run`]): a fight that starts over in place has another, and so
/// has another simulation in its place, at whatever tick. Within one the tick only goes up, so a step is a key and a
/// tick: whatever puts an earlier state back in place has to take a new generation. It isn't hashed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RunKey {
    world: WorldId,
    generation: u64,
}

impl RunKey {
    /// How many times its simulation has started over: what tells its runs apart, for who only follows one simulation.
    #[must_use]
    pub const fn generation(self) -> u64 {
        self.generation
    }
}

/// Runs after every step, outside its time and its allocation count, for what belongs at a tick boundary
/// and isn't simulation: a script VM's collector (M3 L3). Whatever steps a simulation, a game or a replay's
/// runner, runs it, since [`Simulation::step`] does. Nothing here may change simulated state.
#[derive(ScheduleLabel, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BetweenSteps;

/// Combat's randomness (spec §5.4). No system reads the OS for numbers, and the state is in the
/// checksum.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimRng(pub Pcg32);

/// Replays recorded before the format 5 exact-timing flag used a whole-tick recovery
/// estimate, rounded sweep angles, truncated cinematic compensation, no lock or thumb
/// beneath a cinematic, a cinematic that outlived a cut move and the original navigation,
/// climbing, swimming and movement clearance rules. Live simulations never install this resource.
#[derive(Resource)]
pub(crate) struct LegacyTiming;

/// Spec §5.22's fixed-step order for combat, chained inside
/// [`FixedCombat`]. Each package's systems go in their step.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CombatSet {
    /// A playing timeline's beats, ahead of everything that might read what they told gameplay.
    Timeline,
    /// The intent ring: what actors want to do this tick.
    Intents,
    /// A party's swap, with every press in the ring and before any cancel reads one: so the assist starts
    /// on the press's own step, and everything from here on sees who came in, where it now stands.
    Party,
    /// The move graph checks cancel windows.
    Cancels,
    /// A move the cancels just started starts its cinematic, if it names one (M3 Q3b): after every move
    /// that starts this step has, and before anything reads one, so the run starts on the move's first tick.
    Cinematics,
    /// Each move advances on its local clock.
    Moves,
    /// Root motion, props and the controller, then hurtboxes: `movement::apply_root_motion` writes each
    /// character's drive, `props::step_props` moves the world's props (M7 D3b), `controller::move_characters` moves its
    /// capsule against them, and M2 G3's hurtboxes come last in that chain, because they read where the controller left
    /// the actor.
    Movement,
    /// Hit queries, queuing hit events.
    Hits,
    /// Attributes, effects and tags: damage, poise, stagger and reactions.
    Resolve,
    /// Hitstop and time scale, which take effect from the next tick's clocks.
    TimeScale,
    /// What this step did, for hooks to answer: only with [`Simulation::enable_scripts`].
    HookEvents,
    /// Hooks answer it, in `sapphire_script`, which reads and asks but changes nothing.
    Hooks,
    /// The one point what they asked for takes effect.
    Commands,
    /// Cues, which are presentation only.
    Cues,
}

type ResolveParams = (
    ResMut<'static, ActorRequests>,
    ResMut<'static, ActorTable>,
    ResMut<'static, WorldClock>,
    Res<'static, MoveLibrary>,
    ResMut<'static, HitQuery>,
    ResMut<'static, Grabs>,
    Query<'static, 'static, ActorState<'static>>,
    ResMut<'static, CharacterWorld>,
);

/// What [`Grabs::begin`] reads and changes.
type SeizeParams = (
    ResMut<'static, Grabs>,
    Res<'static, ActorTable>,
    Res<'static, Party>,
    Query<'static, 'static, &'static Fighter>,
);

/// One combat world with no window and no GPU. See the [crate docs](crate).
pub struct Simulation {
    ecs: Ecs,
    /// Resolves spawns and despawns asked for between steps.
    resolve: SystemState<ResolveParams>,
    /// Begins a grab between steps.
    seize: SystemState<SeizeParams>,
    stats: SimStats,
    physics_budget: Duration,
    /// How often its fight has started over, for [`RunKey`]. Not hashed.
    run_generation: u64,
    /// Setup opt-ins, kept in actor ID order even after an opted-in actor despawns.
    standing_jump_actors: Vec<ActorId>,
    /// Whether anything's in [`BetweenSteps`], so a world with nothing there doesn't look for it.
    between_steps: bool,
    /// Who stays and who travels, as [`Self::enter_zone`] lists them, kept so a repeated entry allocates
    /// nothing.
    travel: Vec<ActorId>,
}

impl Simulation {
    /// A world at tick 0, its pool of actors spawned ahead of time and its schedules built, so the
    /// first step allocates no more than any other.
    #[must_use]
    pub fn new(config: SimConfig) -> Self {
        let mut ecs = Ecs::new();
        let world = ecs.world_mut();
        world.insert_resource(SimRng(Pcg32::new(config.seed, COMBAT_STREAM)));
        world.insert_resource(CurrentActions::default());
        world.insert_resource(MoveLibrary::default());
        world.insert_resource(MoveStats::default());
        world.insert_resource(TraversalStats::default());
        world.insert_resource(CueQueue::default());
        world.insert_resource(HitQuery::new());
        world.insert_resource(Grabs::with_capacity(config.max_actors));
        world.insert_resource(AppliedHits::default());
        world.insert_resource(ResolveStats::default());
        world.insert_resource(SlowMotion::default());
        world.insert_resource(Party::default());
        world.insert_resource(TimelineLibrary::default());
        world.insert_resource(TimelineRun::default());
        world.insert_resource(DialogueLibrary::default());
        world.insert_resource(Flags::default());
        world.insert_resource(TargetingTuning::shipped());
        world.insert_resource(AutoTarget::Normal);
        world.insert_resource(TimingAssistTuning::shipped());
        world.insert_resource(TimingAssist::Off);
        world.insert_resource(BodyTable(*BodyTuning::shipped()));
        world.insert_resource(ZoneShelf::default());
        world.insert_resource(Patrols::default());
        let empty = PhysicsWorld::new(Vec::new(), actors::body_capacity(config.max_actors))
            .expect("a world with no colliders has nothing to refuse");
        world.insert_resource(CharacterWorld::new(empty));
        world.insert_resource(PropMaker::new(config.max_actors));
        actors::create_pool(world, config.max_actors);

        world.schedule_scope(FixedCombat, |_, schedule| {
            schedule.configure_sets(
                (
                    CombatSet::Timeline,
                    CombatSet::Intents,
                    CombatSet::Party,
                    CombatSet::Cancels,
                    CombatSet::Cinematics,
                    CombatSet::Moves,
                    CombatSet::Movement,
                    CombatSet::Hits,
                    CombatSet::Resolve,
                    CombatSet::TimeScale,
                    CombatSet::HookEvents,
                    CombatSet::Hooks,
                    CombatSet::Commands,
                    CombatSet::Cues,
                )
                    .chain(),
            );
        });
        ecs.add_systems(FixedFirst, read_actions.in_set(SimSet::Input))
            .add_systems(FixedCombat, timeline::advance_timeline.in_set(CombatSet::Timeline))
            .add_systems(
                FixedCombat,
                (
                    intents::press_intents,
                    encounter::direct,
                    targeting::choose_soft_locks,
                    brain::think,
                    traversal::find_ledges,
                    traversal::climb_and_glide,
                )
                    .chain()
                    .in_set(CombatSet::Intents),
            )
            .add_systems(FixedCombat, party::settle_swaps.in_set(CombatSet::Party))
            .add_systems(FixedCombat, moves::settle_cancels.in_set(CombatSet::Cancels))
            .add_systems(FixedCombat, timeline::start_cinematics.in_set(CombatSet::Cinematics))
            .add_systems(FixedCombat, moves::advance_moves.in_set(CombatSet::Moves))
            .add_systems(
                FixedCombat,
                (
                    rule::hold_still,
                    resolve::push_knockback,
                    movement::apply_root_motion,
                    props::step_props,
                    controller::move_characters,
                    hits::place_hurtboxes,
                )
                    .chain()
                    .in_set(CombatSet::Movement),
            )
            .add_systems(FixedCombat, hits::sweep_hits.in_set(CombatSet::Hits))
            .add_systems(
                FixedCombat,
                (resolve::apply_hits, rule::settle_grabs, resolve::knock_props, resolve::fire_perfect_dodges)
                    .chain()
                    .in_set(CombatSet::Resolve),
            )
            .add_systems(FixedCombat, resolve::apply_time.in_set(CombatSet::TimeScale))
            .add_systems(
                FixedCombat,
                (resolve::publish_hit_cues, props::publish_prop_cues).chain().in_set(CombatSet::Cues),
            )
            .add_systems(FixedPost, (actors::resolve_actor_requests, props::note_props).chain());
        ecs.startup();

        let resolve = SystemState::new(ecs.world_mut());
        let seize = SystemState::new(ecs.world_mut());
        let stats = SimStats { budget: config.step_budget, ..SimStats::default() };
        Self {
            ecs,
            resolve,
            seize,
            stats,
            physics_budget: config.physics_budget,
            run_generation: 0,
            standing_jump_actors: Vec::new(),
            between_steps: false,
            travel: Vec::new(),
        }
    }

    /// Only `FightWorld` calls this. After setup it cannot gain systems, resources, navigation
    /// or timelines. `fight/restart_tests.rs` lists every resource, whether this resets it, and why.
    /// Schedules/queries have no gameplay Local state or change-detection filters to reset.
    pub(crate) fn restart_builtin_fight(&mut self, config: SimConfig) {
        self.run_generation = self.run_generation.wrapping_add(1);
        self.standing_jump_actors.clear();
        let world = self.ecs.world_mut();
        // A built-in fight has no navmesh but a zone's, which stays with the zone it's in, as the statics do.
        // Its paths are its actors' (`WalkPath`), which start over with them.
        debug_assert!(
            world.get_resource::<SimNavigation>().is_none()
                || world.resource::<ZoneShelf>().current().is_some()
        );
        // A zone a trip brought, and those it shelved, start over with the fight, where they are.
        if let Some(mut zone) = world.get_resource_mut::<SimZone>() {
            zone.restart();
        }
        world.resource_mut::<ZoneShelf>().restart();
        if let Some(mut nav) = world.get_resource_mut::<SimNavigation>() {
            nav.navigation_mut().reset_searches();
        }
        *world.resource_mut::<WorldClock>() = WorldClock::default();
        *world.resource_mut::<SimRng>() = SimRng(Pcg32::new(config.seed, COMBAT_STREAM));
        *world.resource_mut::<CurrentActions>() = CurrentActions::default();
        *world.resource_mut::<MoveStats>() = MoveStats::default();
        *world.resource_mut::<TraversalStats>() = TraversalStats::default();
        *world.resource_mut::<CueQueue>() = CueQueue::default();
        world.resource_mut::<HitQuery>().reset();
        world.resource_mut::<Grabs>().clear();
        world.resource_mut::<AppliedHits>().0.clear();
        *world.resource_mut::<ResolveStats>() = ResolveStats::default();
        *world.resource_mut::<SlowMotion>() = SlowMotion::default();
        *world.resource_mut::<Party>() = Party::default();
        *world.resource_mut::<TimelineRun>() = TimelineRun::default();
        *world.resource_mut::<Interpolation>() = Interpolation::default();
        if let Some(mut body) = world.get_resource_mut::<BodyAuthority>() {
            body.restart();
            hits::overhead::clear_result(world, None);
        }
        let (requests, table, clock, _, _, _, actors, characters) =
            self.resolve.get_mut(world).expect(ACTORS_EXIST);
        actors::restart_pool(requests, table, clock, characters, actors);
        let world = self.ecs.world_mut();
        world.resource_mut::<MoveLibrary>().restart();
        world.resource_mut::<DialogueLibrary>().restart();
        self.stats = SimStats { budget: config.step_budget, ..SimStats::default() };
        self.physics_budget = config.physics_budget;
    }

    /// Adds a system to [`BetweenSteps`], which every step runs once it's done and counted: what
    /// `sapphire_script` collects a VM's garbage with. It builds the schedule here, as
    /// [`Self::add_combat_system`] does.
    pub fn add_between_steps_system<M>(&mut self, system: impl IntoScheduleConfigs<ScheduleSystem, M>) {
        let world = self.ecs.world_mut();
        if !self.between_steps {
            let mut schedule = Schedule::new(BetweenSteps);
            schedule.set_executor(SingleThreadedExecutor::new());
            world.add_schedule(schedule);
            self.between_steps = true;
        }
        world.schedule_scope(BetweenSteps, |world, schedule| {
            schedule.add_systems(system);
            if let Err(error) = schedule.initialize(world) {
                panic!(
                    "the between-steps schedule doesn't build: {}",
                    error.to_string(schedule.graph(), world)
                );
            }
        });
    }

    /// Adds a system to a [`CombatSet`], for a crate above gameplay (`sapphire_script` fires its hooks
    /// this way) and for a world built to test the simulation itself, such as the one that shows
    /// replays' allocation gate bites. What every fight runs goes in [`Self::new`].
    /// It rebuilds the schedule here, so that isn't paid inside the next step. Say its order against what's
    /// in that set (`.after(...)`) if it could matter: left to the schedule, that order can change when any
    /// other system is added, and the checksums with it.
    pub fn add_combat_system<M>(
        &mut self,
        set: CombatSet,
        system: impl IntoScheduleConfigs<ScheduleSystem, M>,
    ) {
        self.ecs.add_systems(FixedCombat, system.in_set(set));
        self.ecs.world_mut().schedule_scope(FixedCombat, |world, schedule| {
            if let Err(error) = schedule.initialize(world) {
                panic!("the combat schedule doesn't build: {}", error.to_string(schedule.graph(), world));
            }
        });
    }

    /// Adds a resolver that runs after hits and perfect dodges have forced reactions.
    pub fn add_after_dodges<M>(&mut self, system: impl IntoScheduleConfigs<ScheduleSystem, M>) {
        self.add_combat_system(CombatSet::Resolve, system.after(resolve::fire_perfect_dodges));
    }

    /// Preserves historical tick and collision behavior when loading older recordings.
    pub fn use_legacy_timing(&mut self) {
        self.insert_resource(LegacyTiming);
    }

    /// Whether the simulation observes the original recording rules.
    #[must_use]
    pub fn uses_legacy_timing(&self) -> bool {
        self.world().contains_resource::<LegacyTiming>()
    }

    /// Gives this simulation what scripts need, between steps: [`ScriptWorld`], and the systems either side
    /// of [`CombatSet::Hooks`], where whoever runs them adds its own. From here on its state is in
    /// [`Self::checksum`] and its chunk in [`Self::tables_hash`]; a simulation that never asks hashes
    /// neither. Asking again does nothing. Each of the three sets holds just its one system, so their chain
    /// is the order: a system added to one of them says its order against what's there.
    pub fn enable_scripts(&mut self) {
        if self.scripts().is_some() {
            return;
        }
        let actors = script::capacity_of(self.ecs.world().resource::<ActorRequests>());
        self.ecs.world_mut().insert_resource(ScriptWorld::new(actors));
        self.add_combat_system(CombatSet::HookEvents, script::gather_hook_events);
        self.add_combat_system(CombatSet::Commands, script::apply_script_commands);
    }

    /// Its script state, if [`Self::enable_scripts`] has given it one.
    #[must_use]
    pub fn scripts(&self) -> Option<&ScriptWorld> {
        self.ecs.world().get_resource::<ScriptWorld>()
    }

    /// Its script state, between steps: a chunk bound, or a test's numbers. What it changes is on the
    /// caller's checksum.
    pub fn scripts_mut(&mut self) -> Option<Mut<'_, ScriptWorld>> {
        self.ecs.world_mut().get_resource_mut::<ScriptWorld>()
    }

    /// Lends `R` and the hook frame, between steps, with the frame read-only and holding the flags as they
    /// stand: how a dialogue's condition is asked (M3 Q2). Nothing done through it reaches the checksum,
    /// since a read-only frame refuses commands, board writes and draws as faults, and it's given back
    /// writable with the fault it had. `None` with no scripts enabled, or no `R`.
    pub fn read_only_frame<R, T>(&mut self, ask: impl FnOnce(&mut R, &mut HookFrame) -> T) -> Option<T>
    where
        R: Resource + Component<Mutability = bevy_ecs::component::Mutable>,
    {
        let world = self.ecs.world_mut();
        if !world.contains_resource::<ScriptWorld>() || !world.contains_resource::<R>() {
            return None;
        }
        Some(world.resource_scope(|world, mut lent: Mut<'_, R>| {
            world.resource_scope(|world, mut scripts: Mut<'_, ScriptWorld>| {
                let frame = scripts.frame_mut();
                struct Restore<'a> {
                    frame: &'a mut HookFrame,
                    fault: bool,
                    read_only: bool,
                }
                impl Drop for Restore<'_> {
                    fn drop(&mut self) {
                        self.frame.set_read_only(self.read_only);
                        self.frame.fault = self.fault;
                    }
                }
                let loan = Restore { fault: frame.fault, read_only: frame.is_read_only(), frame };
                loan.frame.set_flags(world.resource::<Flags>());
                loan.frame.set_read_only(true);
                ask(&mut lent, loan.frame)
            })
        }))
    }

    /// Puts a resource in the world, where a system from [`Self::add_combat_system`] keeps its state.
    /// [`Self::world`] reads it; [`Self::resource_mut`] writes it between steps.
    pub fn insert_resource<R: Resource>(&mut self, resource: R) {
        self.ecs.world_mut().insert_resource(resource);
    }

    /// A resource put there by [`Self::insert_resource`], or one of the simulation's own, to change
    /// between steps. What it changes is on the caller's checksum.
    ///
    /// # Panics
    ///
    /// If the world has no such resource.
    pub fn resource_mut<R: Resource + Component<Mutability = bevy_ecs::component::Mutable>>(
        &mut self,
    ) -> Mut<'_, R> {
        self.ecs.world_mut().resource_mut::<R>()
    }

    /// Adds a prop to the zone the simulation is in, at rest, between steps, and says which it is: see the `props`
    /// module's docs. What sleeps near it wakes. It's part of the zone from then on: a fight that starts over puts it back
    /// too, one added in the middle of the fight as well, until [`Self::remove_prop`].
    ///
    /// # Errors
    ///
    /// If the zone has [`MAX_PROPS`](sapphire_zone::props::MAX_PROPS) already, one that fell out of the world among them,
    /// or `prop` is out of [`PropDesc`]'s ranges.
    pub fn add_prop(&mut self, prop: &PropDesc) -> Result<PropId, PropError> {
        self.add_prop_to(self.current_zone(), prop)
    }

    /// [`Self::add_prop`], to a zone on the shelf, which holds it until it's entered. In the zone the simulation is in,
    /// it's the same.
    ///
    /// # Panics
    ///
    /// If this simulation never gave `zone`, or [`Self::remove_zone`] took it.
    pub fn add_prop_in(&mut self, zone: ZoneId, prop: &PropDesc) -> Result<PropId, PropError> {
        self.add_prop_to(Some(zone), prop)
    }

    fn add_prop_to(&mut self, zone: Option<ZoneId>, prop: &PropDesc) -> Result<PropId, PropError> {
        self.ecs.world_mut().resource_scope(|world, mut maker: Mut<'_, PropMaker>| {
            if zone != world.resource::<ZoneShelf>().current() {
                let mut shelf = world.resource_mut::<ZoneShelf>();
                let waiting = shelf.waiting(zone).expect("the zone is on the shelf");
                return maker.add(zone, waiting, None, prop);
            }
            let mut characters = world.resource_mut::<CharacterWorld>();
            let id = maker.add(zone, characters.physics_and_props(), None, prop)?;
            characters.meet_props();
            Ok(id)
        })
    }

    /// Takes a prop out of its zone for good, whichever zone that is, between steps, and says whether it was part of it.
    /// What rested on it falls. A fight that starts over puts back every prop where it was added, but not one taken out
    /// this way. Its ID finds nothing from here on.
    pub fn remove_prop(&mut self, id: PropId) -> bool {
        let world = self.ecs.world_mut();
        world.resource_mut::<HitQuery>().forget_prop(id);
        if id.zone() != world.resource::<ZoneShelf>().current() {
            let mut shelf = world.resource_mut::<ZoneShelf>();
            return shelf.waiting(id.zone()).is_some_and(|(physics, props)| props.remove(physics, id));
        }
        let mut characters = world.resource_mut::<CharacterWorld>();
        let (physics, props) = characters.physics_and_props();
        let removed = props.remove(physics, id);
        characters.meet_props();
        removed
    }

    /// The props of the zone the simulation is in, each as the last two steps left it, for whoever draws or hears them.
    /// They're always in the same order, and one that fell out of the world isn't among them. Of several steps in one
    /// frame the last two count, and with none it's as it was.
    #[must_use]
    pub fn props(&self) -> &[Prop] {
        self.ecs.world().resource::<CharacterWorld>().props().there()
    }

    /// A prop of any zone, as that zone was left. None once it has fallen out of the world, or been taken out of it, or
    /// its zone has been taken off the shelf.
    #[must_use]
    pub fn prop(&self, id: PropId) -> Option<&Prop> {
        let world = self.ecs.world();
        let shelf = world.resource::<ZoneShelf>();
        if id.zone() == shelf.current() {
            return world.resource::<CharacterWorld>().props().get(id);
        }
        shelf.waiting_props(id.zone())?.get(id)
    }

    /// What the document of the zone the simulation is in calls a prop of that zone, one that has fallen out of the world
    /// too. None for one of another zone, and for one a caller added.
    #[must_use]
    pub fn prop_name(&self, id: PropId) -> Option<Name> {
        self.ecs.world().resource::<CharacterWorld>().props().name(id)
    }

    /// The prop that the document of the zone the simulation is in calls `name`.
    #[must_use]
    pub fn prop_named(&self, name: Name) -> Option<PropId> {
        self.ecs.world().resource::<CharacterWorld>().props().named(name)
    }

    /// Loads a set of moves, between steps. IDs count up from the first set added: a replay adds the
    /// same sets in the same order.
    pub fn add_move_set(&mut self, set: MoveSet) -> MoveSetId {
        self.ecs.world_mut().resource_mut::<MoveLibrary>().add(set)
    }

    /// Makes the set `id` a kind of enemy's, between steps (M3 B3): its fighters fight with `mind`'s brains
    /// and have its phases. Again for the same set, a new mind, as an edit of its document makes: a fighter
    /// on a brain the new one hasn't got fights with its first. Refused if a brain presses what the set
    /// hasn't got. A replay's `tables_hash` holds it.
    pub fn add_enemy(&mut self, id: MoveSetId, mind: EnemyMind) -> Result<(), EnemyError> {
        self.ecs.world_mut().resource_mut::<MoveLibrary>().set_mind(id, mind)
    }

    /// Gives the set `id` its kind's moves that catch somebody and hold them, between steps (M7 I6), in place of any it
    /// had: what [`EnemyDocument::compile_grabs`](sapphire_moves::EnemyDocument::compile_grabs) makes of an
    /// `.enemy.ron`'s, which a cooked kind doesn't hold, so whoever sets up a fight gives both. Refused if the set hasn't
    /// got a row's moves. A replay's `tables_hash` holds them if there are any.
    ///
    /// From then on a touch of such a move holds whoever it catches, as the `grabs` module says, and
    /// [`ActorView::seizes`] says who has whom.
    pub fn set_grabs(&mut self, id: MoveSetId, grabs: Vec<GrabDef>) -> Result<(), EnemyError> {
        self.ecs.world_mut().resource_mut::<MoveLibrary>().set_grabs(id, grabs)
    }

    /// [`Self::add_move_set`], from a cook's bytes, which must start 16-byte aligned.
    pub fn add_cooked_move_set(&mut self, cooked: &[u8]) -> Result<MoveSetId, MoveSetError> {
        Ok(self.add_move_set(MoveSet::from_cooked(cooked)?))
    }

    /// Replaces a loaded set, between steps, and returns the new revision's number, or `None` for an
    /// ID this simulation never gave. Moves already running finish on what they started with; the
    /// next move to start reads this (M2 T2). So do hurtboxes and reactions, from the next step. A
    /// fighter takes the new numbers at once, each meter keeping what it's lost
    /// ([`Fighter`]). A counter left open by a finished dodge closes on replacement,
    /// even if another actor still uses that revision. See the `moves` module.
    ///
    /// **Its `movement` is what the next step moves by.** Nothing moves now: position, velocity and
    /// what it's doing carry over, so a character in a jump finishes that jump's arc under the new
    /// gravity, and its new jump speed waits for its next jump. A new capsule stands on the same feet.
    /// Only a gravity too light for what someone's carrying cuts it ([`ResolvedProfile::carried`]).
    pub fn replace_move_set(&mut self, id: MoveSetId, set: MoveSet) -> Option<u32> {
        let _floats = DefaultFloats::hold();
        let world = self.ecs.world_mut();
        let moved_by = world.resource::<MoveLibrary>().movement(id).copied();
        let in_use: Vec<u32> = world
            .resource::<ActorTable>()
            .iter()
            .filter_map(|(_, entity)| world.get::<MoveRunner>(entity)?.running)
            .filter(|running| running.at.set == id)
            .map(|running| running.at.revision)
            .collect();
        let playing: Vec<ActorId> = world
            .resource::<ActorTable>()
            .iter()
            .filter(|&(_, entity)| world.get::<MoveRunner>(entity).is_some_and(|run| run.set() == Some(id)))
            .map(|(actor, _)| actor)
            .collect();
        let replaced =
            world.resource_mut::<MoveLibrary>().replace(id, set, |revision| in_use.contains(&revision))?;
        // The next step puts back what the new revision lists, under its numbers.
        let mut characters = world.resource_mut::<CharacterWorld>();
        for &actor in &playing {
            remove_hurtboxes(characters.physics_mut(), actor);
        }
        let def = world.resource::<MoveLibrary>().current(id).and_then(MoveSet::fighter).cloned();
        let moves_by = world.resource::<MoveLibrary>().movement(id).copied();
        for actor in playing {
            let Some(entity) = world.resource::<ActorTable>().entity(actor) else { continue };
            if let Some(mut runner) = world.get_mut::<MoveRunner>(entity)
                && !runner.is_running()
            {
                runner.counter = None;
            }
            if let Some(mut fighter) = world.get_mut::<Fighter>(entity) {
                fighter.refit(def.as_ref());
            }
            let spawned = world.get::<CharacterController>(entity).and_then(CharacterController::profile);
            let Some(transform) = world.get::<ActorTransform>(entity).copied() else { continue };
            let mut characters = world.resource_mut::<CharacterWorld>();
            let spawned = spawned.and_then(|profile| characters.profile(profile)).copied();
            if let (Some(was), Some(now)) = (moved_by.or(spawned), moves_by.or(spawned)) {
                characters.refit_body(actor, &was, &now, &transform);
                if was != now
                    && let Some(mut controller) = world.get_mut::<CharacterController>(entity)
                {
                    controller.state.velocity = now.carried(controller.state.velocity);
                }
            }
        }
        Some(replaced)
    }

    /// [`Self::replace_move_set`], for a document someone saved: bytes the same as the current
    /// revision's replace nothing, so saving a file again is no edit, and no recording ends over it.
    /// `None` for an ID this simulation never gave.
    pub fn tune_move_set(&mut self, id: MoveSetId, set: MoveSet) -> Option<Tuned> {
        let library = self.move_library();
        let revision = library.current_revision(id)?;
        if library.is_current(id, &set) {
            return Some(Tuned::Unchanged { revision });
        }
        self.replace_move_set(id, set).map(|revision| Tuned::Replaced { revision })
    }

    /// Makes `set` what the set added as `id` will be, whatever it's added with, before a scenario sets up:
    /// revision 0, with whatever its setup spawns and draws from it taking its numbers, as if the scenario
    /// had loaded it (see `LiveMoves`).
    pub fn stand_in_move_set(&mut self, id: MoveSetId, set: MoveSet) {
        self.ecs.world_mut().resource_mut::<MoveLibrary>().stand_in(id, set);
    }

    /// The hash of the move data, controller setup and collision world this simulation runs on,
    /// tables included, in ID order: what a replay records to identify the setup it ran against.
    #[must_use]
    pub fn tables_hash(&self) -> u64 {
        let world = self.ecs.world();
        let tables = checksum::tables_hash(world, &self.standing_jump_actors);
        let Some(body) = world.get_resource::<BodyAuthority>() else { return tables };
        let mut hash = checksum::StateHasher::new();
        hash.u64(tables);
        body.write_identity(&mut hash);
        hits::overhead::write_delivery_identity(world, &mut hash);
        hash.finish()
    }

    /// The table this simulation's bodies solve their feet and look by: [`BodyTuning::shipped`], or a
    /// game's own through [`Self::tune_bodies`]. A profile binds on it ([`body::BodyProfileOptions::tuning`]).
    #[must_use]
    pub fn body_tuning(&self) -> BodyTuning {
        self.ecs.world().resource::<BodyTable>().0
    }

    /// Makes `tuning` the table, before the first step and the first body, and says whether that changed
    /// anything: if it did, so did [`Self::tables_hash`], bodies or none. A running fight's bodies keep what
    /// they were bound on, so a new table reaches the next fight (`LiveMoves::set_bodies`).
    pub fn tune_bodies(&mut self, tuning: BodyTuning) -> Result<bool, BodyAttachError> {
        if self.tick() != 0 || self.ecs.world().contains_resource::<BodyAuthority>() {
            return Err(BodyAttachError::TableInUse);
        }
        let mut table = self.ecs.world_mut().resource_mut::<BodyTable>();
        let changed = table.0 != tuning;
        table.0 = tuning;
        Ok(changed)
    }

    /// Binds an immutable profile to one live actor before the first fixed step. The existing hit
    /// sweep remains active. An explicitly configured profile is included in the replay identity. It must
    /// have been bound on this simulation's table ([`Self::body_tuning`]).
    pub fn attach_body(
        &mut self,
        actor: ActorId,
        look_target: Option<ActorId>,
        profile: BodyProfile,
    ) -> Result<(), BodyAttachError> {
        if self.tick() != 0 {
            return Err(BodyAttachError::Started);
        }
        if *profile.tuning() != self.body_tuning() {
            return Err(BodyAttachError::Tuning);
        }
        let world = self.ecs.world_mut();
        if world.get_resource::<BodyAuthority>().is_some_and(|body| body.contains(actor)) {
            return Err(BodyAttachError::Bound);
        }
        let table = world.resource::<ActorTable>();
        if table.entity(actor).is_none()
            || look_target.is_some_and(|target| target == actor || table.entity(target).is_none())
        {
            return Err(BodyAttachError::Actor);
        }
        if let Some(mut body) = world.get_resource_mut::<BodyAuthority>() {
            body.insert(actor, look_target, profile);
        } else {
            let mut body = BodyAuthority::default();
            body.insert(actor, look_target, profile);
            world.insert_resource(body);
            self.add_combat_system(CombatSet::Movement, body::advance.after(hits::place_hurtboxes));
        }
        Ok(())
    }

    /// Marks an explicit discontinuity for a scripted reposition or other non-swept replacement.
    pub fn cut_body(&mut self, actor: ActorId) {
        let world = self.ecs.world_mut();
        body::cut(world, actor);
        world.resource_mut::<HitQuery>().cut_overhead_delivery(actor);
    }

    /// Creates a reusable read buffer for the configured body outside the fixed step.
    #[must_use]
    pub fn body_sample_buffer(&self, actor: ActorId) -> Option<BodySample> {
        self.ecs.world().get_resource::<BodyAuthority>()?.sample_buffer(actor)
    }

    /// Reads the already solved pre-Resolve pair. This cannot advance any pose or event history.
    pub fn read_body(&self, actor: ActorId, fraction: f32, sample: &mut BodySample) -> bool {
        let world = self.ecs.world();
        world.resource::<ActorTable>().entity(actor).is_some()
            && !world.resource::<Party>().is_off_field(actor)
            && world.get_resource::<BodyAuthority>().is_some_and(|body| body.read(actor, fraction, sample))
    }

    /// What `actor`'s fixed-step graph is doing as of its last step, into `out` (M6 T17b's graph pane): its
    /// history's read-only current player's snapshot. It reads and allocates nothing the step keeps, so no
    /// checksum can move. `false` for an actor the fixed step doesn't pose, or before its first step.
    pub fn body_graph_snapshot(&self, actor: ActorId, out: &mut sapphire_body_pose::GraphSnapshot) -> bool {
        let world = self.ecs.world();
        world.resource::<ActorTable>().entity(actor).is_some()
            && !world.resource::<Party>().is_off_field(actor)
            && world.get_resource::<BodyAuthority>().is_some_and(|body| body.graph_snapshot(actor, out))
    }

    /// The current readable body generation and clock without hashing the pose.
    #[doc(hidden)]
    pub fn body_stamp(&self, actor: ActorId) -> Option<sapphire_body_pose::GraphStepStamp> {
        let world = self.ecs.world();
        world.resource::<ActorTable>().entity(actor)?;
        if world.resource::<Party>().is_off_field(actor) {
            return None;
        }
        world.get_resource::<BodyAuthority>()?.stamp(actor)
    }

    /// The immutable endpoint's step stamp, contact state and canonical checksum.
    #[must_use]
    pub fn body_receipt(
        &self,
        actor: ActorId,
    ) -> Option<(sapphire_body_pose::GraphStepStamp, sapphire_body_pose::FootContact, u64)> {
        let world = self.ecs.world();
        world.resource::<ActorTable>().entity(actor)?;
        if world.resource::<Party>().is_off_field(actor) {
            return None;
        }
        world.get_resource::<BodyAuthority>()?.receipt(actor)
    }

    /// The weights a soft lock is chosen by in this simulation, [`TargetingTuning::shipped`] until told
    /// otherwise. Whatever reads a choice, in a step or out, reads them here.
    #[must_use]
    pub fn targeting(&self) -> TargetingTuning {
        *self.ecs.world().resource::<TargetingTuning>()
    }

    /// Makes `tuning` the weights, between steps. Says whether that changed anything: if it did, so did
    /// [`Self::tables_hash`], so a file recording this run has to end (`Recording`).
    pub fn tune_targeting(&mut self, tuning: TargetingTuning) -> bool {
        let mut current = self.ecs.world_mut().resource_mut::<TargetingTuning>();
        let changed = *current != tuning;
        *current = tuning;
        changed
    }

    /// How hard auto-target pulls on touch in this simulation: the player's setting, [`AutoTarget::Normal`]
    /// until told otherwise. A restart keeps it.
    #[must_use]
    pub fn auto_target(&self) -> AutoTarget {
        *self.ecs.world().resource::<AutoTarget>()
    }

    /// Makes `strength` how hard auto-target pulls, between steps, as a player's setting does. Says whether
    /// that changed anything: if it did, [`Self::tables_hash`] takes the weights it chose. A recording keeps
    /// it as a command (`Recording::set_auto_target`), so a replay chooses as its run did.
    pub fn set_auto_target(&mut self, strength: AutoTarget) -> bool {
        let changed = *self.ecs.world().resource::<AutoTarget>() != strength;
        if changed {
            *self.ecs.world_mut().resource_mut::<AutoTarget>() = strength;
        }
        changed
    }

    /// How far the timing assist widens in this simulation: the player's setting, [`TimingAssist::Off`] until
    /// told otherwise. A restart keeps it.
    #[must_use]
    pub fn timing_assist(&self) -> TimingAssist {
        *self.ecs.world().resource::<TimingAssist>()
    }

    /// Makes `step` how far the timing assist widens, between steps, as a player's setting does. Says whether
    /// that changed anything: if it did, [`Self::tables_hash`] takes the step and its numbers, or, turned off,
    /// none. A recording keeps it as a command (`Recording::set_timing_assist`), so a replay
    /// widens as its run did.
    pub fn set_timing_assist(&mut self, step: TimingAssist) -> bool {
        let changed = *self.ecs.world().resource::<TimingAssist>() != step;
        if changed {
            *self.ecs.world_mut().resource_mut::<TimingAssist>() = step;
        }
        changed
    }

    /// What the timing assist adds to `actor`'s perfect-dodge and counter windows now: nothing with it off,
    /// for an actor a brain plays, or for one that isn't there. Presentation reads it to show the windows a
    /// step runs on.
    #[must_use]
    pub fn assist_widths(&self, actor: ActorId) -> AssistWidths {
        let world = self.ecs.world();
        let Some(entity) = world.resource::<ActorTable>().entity(actor) else { return AssistWidths::NONE };
        let tuning = world.resource::<TimingAssistTuning>();
        tuning.widths_for(*world.resource::<TimingAssist>(), world.get::<Brain>(entity))
    }

    /// Gives this simulation a zone, between steps and before any character has spawned: its colliders if it
    /// names any, and its triggers and encounters, copied, so nothing here streams and nothing is read again.
    /// `read` hands over what the zone references, cooked, by ID. Its digest goes in [`Self::tables_hash`],
    /// without the navmesh, which [`Self::set_navigation`] takes apart, and what it's doing in
    /// [`Self::checksum`]. A simulation that's never given one hashes neither. See [`crate::encounter`].
    ///
    /// # Errors
    ///
    /// If what it names isn't there or isn't good, or it brings ground or props where there are props already, in which
    /// case it keeps what it had.
    pub fn set_zone<'a>(
        &mut self,
        zone: &ArchivedZone,
        cast: ZoneCast<'_>,
        mut read: impl FnMut(AssetId) -> Option<&'a [u8]>,
    ) -> Result<(), ZoneStartError> {
        let _floats = DefaultFloats::hold();
        let held = SimZone::new(zone, cast, self.move_library(), &mut read)?;
        let ground = SimZone::physics_of(zone, self.body_capacity(), &mut read)?;
        let brings = props::of_zone(zone);
        let already = self.ecs.world().resource::<CharacterWorld>().props().held();
        if already > 0 && (ground.is_some() || brings.len() > 0) {
            return Err(PhysicsWorldError::PropsExist(already).into());
        }
        let (at, needed) = (self.current_zone(), self.body_capacity());
        let world = self.ecs.world_mut();
        world.resource_scope(|world, mut maker: Mut<'_, PropMaker>| {
            let mut characters = world.resource_mut::<CharacterWorld>();
            if let Some(mut physics) = ground {
                let mut props = Props::default();
                maker.add_all(at, (&mut physics, &mut props), brings)?;
                characters.replace_physics(physics, props, needed)?;
            } else {
                maker.add_all(at, characters.physics_and_props(), brings)?;
                characters.meet_props();
            }
            Ok::<(), ZoneStartError>(())
        })?;
        world.insert_resource(held);
        world.insert_resource(HeldCast::of(cast));
        Ok(())
    }

    /// Says what the zones [`Self::add_zone`] shelves spawn by, for a simulation that wasn't given a zone
    /// of its own: [`Self::set_zone`] says it for the zones after it.
    pub fn set_zone_cast(&mut self, cast: ZoneCast<'_>) {
        self.ecs.world_mut().insert_resource(HeldCast::of(cast));
    }

    /// Its zone, if it's been given one.
    #[must_use]
    pub fn zone(&self) -> Option<&SimZone> {
        self.ecs.world().get_resource::<SimZone>()
    }

    /// Puts a zone on the shelf, between steps, for [`Self::enter_zone`], and says which row it took. Rows
    /// count up from the first added: a replay adds the same ones in the same order. It makes the zone's props
    /// and builds its triggers, encounters and checkpoints here, for the cast [`Self::set_zone`] or
    /// [`Self::set_zone_cast`] last gave, so an entry only swaps them in. Its digest goes in
    /// [`Self::tables_hash`].
    ///
    /// # Errors
    ///
    /// If its encounters spawn moves the cast doesn't name, in which case the shelf is as it was.
    pub fn add_zone(&mut self, mut zone: ZoneGround) -> Result<ZoneId, ZoneStartError> {
        let _floats = DefaultFloats::hold();
        let world = self.ecs.world_mut();
        world.resource_scope(|world, mut maker: Mut<'_, PropMaker>| {
            let library = world.resource::<MoveLibrary>();
            let id = world.resource::<ZoneShelf>().next();
            match world.get_resource::<HeldCast>() {
                Some(cast) => cast.lend(|cast| zone.build_zone(cast, library, id, &mut maker))?,
                None => {
                    zone.build_zone(ZoneCast { moves: &[], controller: None }, library, id, &mut maker)?
                }
            }
            Ok(world.resource_mut::<ZoneShelf>().add(zone))
        })
    }

    /// Takes a zone off the shelf, unless it's the one this is in, and says whether it did: a game that goes
    /// on through zones gives back what it can't reach any more. What's left keeps its row.
    pub fn remove_zone(&mut self, id: ZoneId) -> bool {
        self.ecs.world_mut().resource_mut::<ZoneShelf>().remove(id)
    }

    /// The zone this is in, once it's entered one.
    #[must_use]
    pub fn current_zone(&self) -> Option<ZoneId> {
        self.ecs.world().resource::<ZoneShelf>().current()
    }

    /// The ground of a zone on the shelf.
    #[must_use]
    pub fn zone_ground(&self, id: ZoneId) -> Option<&ZoneGround> {
        self.ecs.world().resource::<ZoneShelf>().row(id)
    }

    /// The row holding the zone asset `asset`, if it's on the shelf.
    #[must_use]
    pub fn find_zone(&self, asset: AssetId) -> Option<ZoneId> {
        self.ecs.world().resource::<ZoneShelf>().find(asset)
    }

    /// Enters a zone from the shelf, between steps, with `traveller` and its party standing at the entry's
    /// spawner and everyone else gone: see the [`zone`] module's docs for what it does and why it
    /// stays deterministic. Tick, clocks and random stream are untouched, and so are the travellers' health
    /// and their clocks' hitstop; what they were doing stops, as for [`Self::teleport`].
    ///
    /// Allocates. A paused world is the time for it: a wipe holds the steps.
    ///
    /// # Errors
    ///
    /// If it can't, in which case nothing has changed.
    pub fn enter_zone(&mut self, entry: ZoneEntry, traveller: ActorId) -> Result<(), ZoneEntryError> {
        let _floats = DefaultFloats::hold();
        let (position, yaw) = zone::check_entry(self.ecs.world(), entry, traveller)?;
        let mut listed = std::mem::take(&mut self.travel);
        listed.clear();
        let world = self.ecs.world();
        let party = world.resource::<Party>();
        let in_party = party.slots().any(|slot| slot.actor == traveller);
        let travelling = |actor: ActorId| {
            actor == traveller || (in_party && party.slots().any(|slot| slot.actor == actor))
        };
        listed.extend(
            world.resource::<ActorTable>().iter().map(|(actor, _)| actor).filter(|&actor| !travelling(actor)),
        );
        for &actor in &listed {
            self.despawn(actor);
        }
        let world = self.ecs.world_mut();
        zone::swap_in(world, entry);
        listed.clear();
        listed.extend(world.resource::<ActorTable>().iter().map(|(actor, _)| actor));
        for &actor in &listed {
            zone::forget_who_stayed(world, actor);
            zone::place(world, actor, position, yaw, zone::Capsule::Anew);
        }
        self.travel = listed;
        Ok(())
    }

    /// Starts its zone from what a save holds (M3 B4), after [`Self::set_zone`] and before the first step:
    /// the encounters it lists stay cleared, and its checkpoint is the latest. Returns where that checkpoint
    /// stands the player, for the caller to spawn them there, or `None` for a start with no checkpoint. See
    /// [`crate::checkpoint`].
    ///
    /// # Errors
    ///
    /// With no zone, after a step, or for a checkpoint or an encounter the zone doesn't have, in which case
    /// nothing changes.
    pub fn start_at(&mut self, start: &ZoneStart) -> Result<Option<Place>, ZoneStartError> {
        let ticks = self.tick();
        if ticks > 0 {
            return Err(ZoneStartError::Started { ticks });
        }
        let world = self.ecs.world_mut();
        let mut zone = world.get_resource_mut::<SimZone>().ok_or(ZoneStartError::NoZone)?;
        zone.start_at(start)
    }

    /// What a save written now would hold of its zone, if it has one: see [`crate::checkpoint`].
    #[must_use]
    pub fn zone_start(&self) -> Option<ZoneStart> {
        self.zone().map(SimZone::zone_start)
    }

    /// Stands a live actor at `place` between steps, at once, as a spawn there would stand: a checkpoint's
    /// return, the one way anything but its own movement or a zone's entry moves one. What it was doing stops:
    /// its move and that move's cinematic, its presses, its slide, what its swings remember having hit, its
    /// controller's state and motion, and any hold it has of anybody or anybody has of it. The last one doesn't
    /// spare its party the next either. Its capsule moves with it, its hurtboxes follow on its next step, and it takes nothing from the heap. Its health and clock go on,
    /// and it keeps its aim, its brain and whether it prepares its jumps ([`Self::prepare_standing_jump`]). See
    /// [`crate::checkpoint`]. What happens next comes from its next step, and presentation sees it counted in
    /// [`ActorView::teleports`](crate::ActorView::teleports).
    ///
    /// Moving it is a change of state as any other, so a replay has to make the same call at the same tick:
    /// nothing records this one by itself. [`Self::return_to_checkpoint`] and [`Self::enter_zone`] are the
    /// ones a file holds.
    ///
    /// # Errors
    ///
    /// For an actor that isn't alive or a place that isn't finite, in which case nothing moves.
    pub fn teleport(&mut self, actor: ActorId, place: Place) -> Result<(), TeleportError> {
        let _floats = DefaultFloats::hold();
        if !place.is_finite() {
            return Err(TeleportError::NotFinite);
        }
        if zone::place(self.ecs.world_mut(), actor, place.position, place.yaw, zone::Capsule::Moved) {
            timeline::end_with_its_move(self.ecs.world_mut());
            Ok(())
        } else {
            Err(TeleportError::UnknownActor(actor))
        }
    }

    /// Puts the zone's player back at a checkpoint, between steps, by [`Self::teleport`]: the soft-locked
    /// actor on the field with the lowest ID. Returns who that was. A replay records it as
    /// `ReplayCommand::ReturnTo`.
    ///
    /// # Errors
    ///
    /// With no zone, no such checkpoint or nobody playing, in which case nothing moves.
    pub fn return_to_checkpoint(&mut self, checkpoint: CheckpointId) -> Result<ActorId, TeleportError> {
        let zone = self.zone().ok_or(TeleportError::NoZone)?;
        let place = zone.checkpoint_place(checkpoint).ok_or(TeleportError::UnknownCheckpoint(checkpoint))?;
        let world = self.ecs.world();
        let party = world.resource::<Party>();
        let playing = world.resource::<ActorTable>().iter().find(|&(id, entity)| {
            !party.is_off_field(id) && world.get::<SoftLock>(entity).is_some_and(|lock| lock.on)
        });
        let (player, _) = playing.ok_or(TeleportError::NoPlayer)?;
        self.teleport(player, place)?;
        Ok(player)
    }

    /// Gives this simulation a zone's navmesh, from a cook's bytes, which must start 16-byte aligned,
    /// between steps. From here on its digest is in [`Self::tables_hash`] and its paths in
    /// [`Self::checksum`]; a simulation that's never given one hashes neither.
    ///
    /// # Errors
    ///
    /// If the bytes aren't a good navmesh, in which case it keeps what it had; and
    /// [`NavMeshError::GroundHeights`] for a navmesh baked over terrain (M6 W12c), whose ground polygons read
    /// their heights from the terrain's field, which only its zone's load hands in
    /// ([`ZoneGround::from_cooked`](crate::ZoneGround::from_cooked)).
    pub fn set_navigation(&mut self, cooked: &[u8]) -> Result<(), NavMeshError> {
        let navigation = SimNavigation::new(cooked)?;
        let ground = navigation.ground_polygons();
        if ground > 0 {
            return Err(NavMeshError::GroundHeights { ground });
        }
        let world = self.ecs.world_mut();
        for mut path in world.query::<&mut WalkPath>().iter_mut(world) {
            *path = WalkPath::default();
        }
        world.insert_resource(navigation);
        Ok(())
    }

    /// Its navigation, if it's been given a navmesh.
    #[must_use]
    pub fn navigation(&self) -> Option<&SimNavigation> {
        self.ecs.world().get_resource::<SimNavigation>()
    }

    /// Its navigation, between steps: to add a path, or read what paths have cost.
    pub fn navigation_mut(&mut self) -> Option<Mut<'_, SimNavigation>> {
        self.ecs.world_mut().get_resource_mut::<SimNavigation>()
    }

    /// The loaded sets of moves.
    #[must_use]
    pub fn move_library(&self) -> &MoveLibrary {
        self.ecs.world().resource::<MoveLibrary>()
    }

    /// Gives characters a world to move in, between steps and before any has spawned or a prop has gone in: a new
    /// simulation's is empty. It needs room for [`Self::body_capacity`] bodies.
    pub fn set_physics_world(&mut self, physics: PhysicsWorld) -> Result<(), PhysicsWorldError> {
        if physics.rigid_limits().is_some() {
            return Err(PhysicsWorldError::HasRigidBodies);
        }
        let props = self.ecs.world().resource::<CharacterWorld>().props().held();
        if props > 0 {
            return Err(PhysicsWorldError::PropsExist(props));
        }
        self.replace_physics(physics, Props::default())
    }

    fn replace_physics(&mut self, physics: PhysicsWorld, props: Props) -> Result<(), PhysicsWorldError> {
        let needed = self.body_capacity();
        self.ecs.world_mut().resource_mut::<CharacterWorld>().replace_physics(physics, props, needed)
    }

    /// How many bodies a world must have room for here: a capsule and every hurtbox for each actor in
    /// the pool, so a full cast is refused by nothing.
    #[must_use]
    pub fn body_capacity(&self) -> usize {
        actors::body_capacity(self.ecs.world().resource::<ActorRequests>().capacity())
    }

    /// The world characters move in.
    #[must_use]
    pub fn physics(&self) -> &PhysicsWorld {
        self.ecs.world().resource::<CharacterWorld>().physics()
    }

    /// Takes a brush's edit of the terrain the characters stand on, between steps (M6 W14b: a `dev` build's live
    /// link): each cell's collider in the world they move in takes its new heights and holes
    /// ([`zone::terrain_edits`]), the next step meeting them; a cell with no collider here is passed over.
    /// It moves the statics' digest, so [`Self::tables_hash`] and every checksum after it: a recording ends its
    /// file at it and no replay matches it; one that finds no collider moves nothing. Zones on the shelf and the
    /// navmesh's ground keep the cook's heights. Every actor on the field that stood on an edited cell's old
    /// ground and is now under its new ground is lifted onto it at once, its move and everything else kept
    /// (M6 W14d): the controller never lifts a capsule out of ground raised through it. Anything placed later at
    /// an edited cell's cooked height (a spawn, a teleport, a checkpoint's return, a restart, a zone's entry) stands
    /// on its edited ground. These edits last through same-zone entries and expire when leaving
    /// for another zone, just like the stage's live tiles.
    /// Returns how many colliders it replaced.
    pub fn edit_terrain(&mut self, cells: &[zone::TerrainCellEdit]) -> Result<u32, WorldError> {
        let _floats = DefaultFloats::hold();
        zone::edit_terrain(self.ecs.world_mut(), cells)
    }

    /// Checks and loads a character's tuning, between steps. IDs count up from the first added: a
    /// replay adds the same ones in the same order.
    pub fn add_controller_profile(&mut self, profile: &ControllerProfile) -> Result<ProfileId, ProfileError> {
        self.ecs.world_mut().resource_mut::<CharacterWorld>().add_profile(profile)
    }

    /// Opt this character into grounded jump preparation during scenario setup.
    /// Returns false without changing anything for an unknown actor.
    pub fn prepare_standing_jump(&mut self, actor: ActorId) -> bool {
        let world = self.ecs.world_mut();
        let Some(entity) = world.resource::<ActorTable>().entity(actor) else { return false };
        let Some(mut controller) = world.get_mut::<CharacterController>(entity) else { return false };
        controller.state.jump_preparation = Some(SimDuration::ZERO);
        if let Err(index) = self.standing_jump_actors.binary_search(&actor) {
            self.standing_jump_actors.insert(index, actor);
        }
        true
    }

    /// What an actor moves by now: its set's `movement`, if its document has one, and otherwise the
    /// profile it spawned with. `None` for an actor with no controller.
    #[must_use]
    pub fn movement_of(&self, actor: ActorId) -> Option<&ResolvedProfile> {
        let world = self.ecs.world();
        let entity = world.resource::<ActorTable>().entity(actor)?;
        let spawned = world.get::<CharacterController>(entity)?.profile()?;
        let set = world.get::<MoveRunner>(entity).and_then(MoveRunner::set);
        set.and_then(|set| world.resource::<MoveLibrary>().movement(set))
            .or_else(|| world.resource::<CharacterWorld>().profile(spawned))
    }

    /// The hash of every loaded controller profile, in ID order: with [`Self::tables_hash`], what a
    /// replay records to tell changed tuning from a broken simulation.
    #[must_use]
    pub fn controller_profiles_hash(&self) -> u64 {
        self.ecs.world().resource::<CharacterWorld>().profiles_hash()
    }

    /// Spawns an actor between steps, at once. Inside a step, systems queue spawns on
    /// [`ActorRequests`]. The same spawns in the same order give the same IDs.
    pub fn spawn(&mut self, spawn: ActorSpawn) -> Result<ActorId, SpawnError> {
        let _floats = DefaultFloats::hold();
        let id = self.ecs.world_mut().resource_mut::<ActorRequests>().spawn(spawn)?;
        self.resolve_requests();
        Ok(id)
    }

    /// Removes an actor between steps, at once, and returns whether it was alive. Its ID is never
    /// used again.
    pub fn despawn(&mut self, id: ActorId) -> bool {
        let (mut requests, table, clock, library, hits, grabs, actors, characters) =
            self.resolve.get_mut(self.ecs.world_mut()).expect(ACTORS_EXIST);
        let alive = requests.despawn(id, &table);
        actors::resolve_actor_requests(requests, table, clock, library, hits, grabs, actors, characters);
        if alive {
            self.cut_body(id);
            timeline::end_with_its_move(self.ecs.world_mut());
        }
        alive
    }

    fn resolve_requests(&mut self) {
        let (requests, table, clock, library, hits, grabs, actors, characters) =
            self.resolve.get_mut(self.ecs.world_mut()).expect(ACTORS_EXIST);
        actors::resolve_actor_requests(requests, table, clock, library, hits, grabs, actors, characters);
    }

    /// Runs one fixed step on `actions`: the only way time moves. Allocates nothing on this thread
    /// (rule R6), tested from the first tick. Then runs [`BetweenSteps`], if anything's in it, outside the
    /// step's time and count.
    ///
    /// All of it runs with the processor's floating-point state at its default, whatever a library left it
    /// at on this thread, and leaves the thread's own as it was ([`SimStats::float_state_resets`]).
    pub fn step(&mut self, actions: &TickActions) {
        profiling::scope!("Simulation::step");
        let floats = DefaultFloats::hold();
        if let Some(found) = floats.found() {
            self.stats.float_state_resets += 1;
            self.stats.float_state_found = Some(found);
        }
        let stopwatch = Stopwatch::start();
        let allocations = AllocScope::begin();

        let world = self.ecs.world_mut();
        timeline::end_with_its_move(world);
        let held = world.resource::<TimelineRun>().holds_input();
        *world.resource_mut::<CurrentActions>() = CurrentActions { actions: *actions, held };
        world.resource_mut::<CueQueue>().clear();
        self.ecs.fixed_step();

        let allocated = allocations.counts().allocations;
        let elapsed = stopwatch.elapsed();
        self.record_step(elapsed, allocated);
        if self.between_steps {
            self.ecs.world_mut().run_schedule(BetweenSteps);
        }
    }

    fn record_step(&mut self, elapsed: Duration, allocated: u64) {
        let world = self.ecs.world();
        let actors = u32::try_from(world.resource::<ActorTable>().len()).unwrap_or(u32::MAX);
        let physics_budget = self.physics_budget;
        let stats = &mut self.stats;
        stats.steps += 1;
        stats.last_step = elapsed;
        stats.longest_step = stats.longest_step.max(elapsed);
        stats.total_step_time += elapsed;
        stats.over_budget_steps += u64::from(elapsed > stats.budget);
        stats.allocations += allocated;
        stats.actors = actors;
        stats.peak_actors = stats.peak_actors.max(actors);
        stats.spawns_refused = world.resource::<ActorRequests>().refused();
        let moves = world.resource::<MoveStats>();
        stats.intents_pressed = moves.intents_pressed;
        stats.intents_expired = moves.intents_expired;
        stats.intents_overwritten = moves.intents_overwritten;
        stats.moves_started = moves.moves_started;
        stats.cancels_fired = moves.cancels_fired;
        stats.counters_fired = moves.counters_fired;
        stats.volumes_dropped = moves.volumes_dropped;
        stats.transition_limit_steps = moves.transition_limit;
        let traversal = world.resource::<TraversalStats>();
        stats.ledge_casts = traversal.ledge_casts;
        stats.mantles_started = traversal.mantles_started;
        stats.vaults_started = traversal.vaults_started;
        stats.ledges_refused = traversal.ledges_refused;
        stats.climbs_started = traversal.climbs_started;
        stats.climb_top_outs = traversal.climb_top_outs;
        stats.glide_casts = traversal.glide_casts;
        stats.glides_started = traversal.glides_started;
        stats.grapple_casts = traversal.grapple_casts;
        stats.grapples_started = traversal.grapples_started;
        stats.grapples_refused = traversal.grapples_refused;
        stats.dives_started = traversal.dives_started;
        let characters = world.resource::<CharacterWorld>();
        stats.climb_casts = traversal.climb_casts + characters.climb_casts;
        stats.swim_casts = characters.swim_casts;
        stats.swims_started = characters.swims_started;
        let cues = world.resource::<CueQueue>();
        stats.cues_published = cues.published();
        stats.cues_dropped = cues.dropped();
        let characters = world.resource::<CharacterWorld>();
        stats.controllers_last = characters.last_time;
        stats.controllers_longest = stats.controllers_longest.max(characters.last_time);
        stats.controllers_over_budget_steps += u64::from(characters.last_time > physics_budget);
        stats.controllers_refused = characters.refused;
        stats.physics = characters.physics().take_stats();
        stats.props_awake = stats.physics.rigid_awake;
        stats.props_lost = characters.props_lost;
        stats.prop_steps_overflowed += u64::from(stats.physics.rigid_steps_overflowed);
        let resolved = world.resource::<ResolveStats>();
        stats.hits_applied = resolved.hits_applied;
        stats.hits_absorbed = resolved.hits_absorbed;
        stats.reactions_forced = resolved.reactions_forced;
        stats.poise_breaks = resolved.poise_breaks;
        stats.defeats = resolved.defeats;
        stats.hurtboxes_refused = resolved.hurtboxes_refused;
        stats.perfect_dodges = resolved.perfect_dodges;
        let party = world.resource::<Party>();
        stats.swaps = party.swaps();
        stats.forced_swaps = party.forced_swaps();
        let timeline = world.resource::<TimelineRun>();
        stats.timelines_played = timeline.played();
        stats.timeline_events = timeline.events_fired();
        stats.timeline_scales_refused = timeline.scales_refused();
        stats.dialogue_effects = world.resource::<DialogueLibrary>().applied();
        stats.flags_refused = world.resource::<Flags>().refused();
    }

    /// The checksum of all simulated state: the same inputs give the same one on every run for an
    /// architecture (spec §9, gate 2). Reads the state, so it can be called at any tick, and
    /// allocates nothing.
    #[must_use]
    pub fn checksum(&self) -> u64 {
        checksum::state_checksum(self.ecs.world())
    }

    /// Checksums just the baseline state, omitting the fixed body and overhead delivery identity
    /// for diagnostic comparisons. Replay verification uses [`Self::checksum`].
    #[must_use]
    pub fn checksum_without_body(&self) -> u64 {
        checksum::legacy_state(self.ecs.world()).finish()
    }

    /// Fixed steps run so far.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.ecs.world().resource::<WorldClock>().0.ticks()
    }

    /// A live actor's state.
    #[must_use]
    pub fn actor(&self, id: ActorId) -> Option<ActorView> {
        let world = self.ecs.world();
        let entity = world.resource::<ActorTable>().entity(id)?;
        Some(view(world, id, entity))
    }

    /// Every live actor's state, in ID order.
    pub fn actors(&self) -> impl ExactSizeIterator<Item = ActorView> + '_ {
        let world = self.ecs.world();
        world.resource::<ActorTable>().iter().map(|(id, entity)| view(world, id, entity))
    }

    /// What the latest step's moves published for presentation. E3 drains these after each step.
    pub fn cues(&self) -> impl ExactSizeIterator<Item = CueEvent> + '_ {
        self.ecs.world().resource::<CueQueue>().iter()
    }

    /// A live actor's buffered intents, as T1's view draws them.
    #[must_use]
    pub fn intents(&self, id: ActorId) -> Option<&IntentRing> {
        let world = self.ecs.world();
        world.get::<IntentRing>(world.resource::<ActorTable>().entity(id)?)
    }

    /// Presses an intent on a live actor without a button, between steps, as a test or a tool would.
    /// Returns whether the actor's set has it. A brain does the same from inside a step, in
    /// [`CombatSet::Intents`], with [`IntentRing::press`].
    pub fn press_intent(&mut self, id: ActorId, intent: Name) -> bool {
        let world = self.ecs.world_mut();
        let Some(entity) = world.resource::<ActorTable>().entity(id) else { return false };
        let Some(set) = world.get::<MoveRunner>(entity).and_then(MoveRunner::set) else { return false };
        let Some(intent) = world
            .resource::<MoveLibrary>()
            .current(set)
            .and_then(|set| set.intent(intent).map(|(_, intent)| intent.clone()))
        else {
            return false;
        };
        let clock = world.get::<EntityClock>(entity).expect("every pooled entity has a clock").0.clone();
        let mut ring = world.get_mut::<IntentRing>(entity).expect("every pooled entity has a ring");
        let overwrote = ring.press(&intent, &clock);
        let mut stats = world.resource_mut::<MoveStats>();
        stats.intents_pressed += 1;
        stats.intents_overwritten += u64::from(overwrote);
        true
    }

    /// Starts a move on a live actor on the next step, whatever it's doing: [`MoveRunner::force`].
    pub fn force_move(&mut self, id: ActorId, name: Name) -> bool {
        let world = self.ecs.world_mut();
        let Some(entity) = world.resource::<ActorTable>().entity(id) else { return false };
        world.get_mut::<MoveRunner>(entity).expect("every pooled entity has a runner").force(name);
        true
    }

    /// Has `holder` take hold of `whom`, between steps, and says whether it did: a rule of the fight, which
    /// [`ActorView::seizes`] tells presentation of. `by` names the move that does it. It changes nothing that either
    /// does, and goes on until [`Self::release`], or until either of them is defeated, leaves the field (in a swap, or as
    /// a party forms), is put somewhere else ([`Self::teleport`], [`Self::enter_zone`]) or is despawned, or the run
    /// starts over. Nothing else ends it: it goes on however far apart they get, and through a hit, a broken poise, a
    /// boss's next phase and the end of the move. What a move that catches begins is another matter
    /// ([`Self::set_grabs`]): [`Seizes::until`] tells them apart, and [`Self::release`] ends either.
    ///
    /// Refused, with nothing changed, for somebody who isn't alive, is defeated or is off the field, for oneself, and
    /// for a holder who has hold of somebody already. Somebody held can be taken hold of again, by another or by taking
    /// hold of who holds them.
    ///
    /// It's in the checksum for as long as it lasts, and nothing records this call, so a replay has to make the same
    /// one at the same tick.
    pub fn seize(&mut self, holder: ActorId, whom: ActorId, by: Name) -> bool {
        let since = self.tick();
        let (mut grabs, actors, party, fighters) =
            self.seize.get_mut(self.ecs.world_mut()).expect(ACTORS_EXIST);
        grabs.begin(holder, Seizes { whom, since, by, until: None }, (&actors, &party), |id| {
            fighters.get(id).ok()
        })
    }

    /// Has `holder` let go, between steps, and says whether it had hold of anybody: see [`Self::seize`].
    pub fn release(&mut self, holder: ActorId) -> bool {
        self.ecs.world_mut().resource_mut::<Grabs>().release(holder)
    }

    /// Gives a live actor something for warp windows to bend toward, between steps. Whoever does
    /// targeting writes the [`WarpTarget`] component from inside a step instead.
    pub fn set_warp_target(&mut self, id: ActorId, target: WarpTarget) -> bool {
        let world = self.ecs.world_mut();
        let Some(entity) = world.resource::<ActorTable>().entity(id) else { return false };
        *world.get_mut::<WarpTarget>(entity).expect("every pooled entity has a target") = target;
        true
    }

    /// Fills a live actor's energy meter to the top (M3 Q3c), between steps: how a fight that wants its
    /// ultimate ready from the start begins. Returns whether it has a meter to fill.
    pub fn fill_energy(&mut self, id: ActorId) -> bool {
        let world = self.ecs.world_mut();
        let Some(entity) = world.resource::<ActorTable>().entity(id) else { return false };
        let mut fighter = world.get_mut::<Fighter>(entity).expect("every pooled entity has a fighter");
        fighter.fill_energy();
        fighter.max_energy() > 0
    }

    /// Gives a live actor a soft lock, between steps: from its next step on, each step chooses who it's
    /// aiming at from where it stands and where its stick points, and writes the [`WarpTarget`]. Returns
    /// whether the actor is alive. See [`crate::targeting`].
    pub fn give_soft_lock(&mut self, id: ActorId) -> bool {
        let world = self.ecs.world_mut();
        let Some(entity) = world.resource::<ActorTable>().entity(id) else { return false };
        *world.get_mut::<SoftLock>(entity).expect("every pooled entity has a soft lock") = SoftLock::ON;
        true
    }

    /// Gives a live actor a brain, from its next step, between steps: it picks its own foes, with the brain
    /// its kind of enemy's phases name for its health, or the kind's first. Returns whether its set is a kind
    /// of enemy's ([`Self::add_enemy`]). A brain already thinking keeps its state. See [`crate::brain`].
    pub fn give_brain(&mut self, id: ActorId) -> bool {
        let world = self.ecs.world_mut();
        let Some(entity) = world.resource::<ActorTable>().entity(id) else { return false };
        let set = world.get::<MoveRunner>(entity).and_then(MoveRunner::set);
        let library = world.resource::<MoveLibrary>();
        let fighter = world.get::<Fighter>(entity).expect("every pooled entity is a fighter");
        let Some(def) = set.and_then(|set| library.brain_for(set, fighter.health(), fighter.max_health()))
        else {
            return false;
        };
        if world.get::<Brain>(entity).is_some_and(Brain::is_on) {
            return true;
        }
        let now = world.get::<EntityClock>(entity).expect("every pooled entity has a clock").0.now();
        let mut rng = world.resource::<SimRng>().0;
        let brain = Brain::fighting(def, now, &mut rng);
        world.resource_mut::<SimRng>().0 = rng;
        *world.get_mut::<Brain>(entity).expect("every pooled entity has a brain") = brain;
        true
    }

    /// Holds a patrol, between steps, by the name its document gives it, a zone's or the arena's. From here
    /// on it's in [`Self::tables_hash`]. The module `patrol` has the rest.
    ///
    /// # Errors
    ///
    /// If it has no points, or too many, or one isn't a place, or there's one of that name.
    pub fn add_patrol(
        &mut self,
        name: Name,
        points: &[[f32; 3]],
        closed: bool,
    ) -> Result<PatrolId, PatrolError> {
        self.ecs.world_mut().resource_mut::<Patrols>().add(name, points, closed)
    }

    /// The patrol of this name, if it holds one.
    #[must_use]
    pub fn patrol_named(&self, name: Name) -> Option<PatrolId> {
        self.ecs.world().resource::<Patrols>().named(name)
    }

    /// Sets a live actor with a brain walking `patrol` from its nearest point, between steps, with no foe
    /// until it notices one. Returns whether it can: it needs a brain whose document has a `watch`, since
    /// that says how, and a patrol registered here. See [`crate::brain`].
    pub fn give_patrol(&mut self, id: ActorId, patrol: PatrolId) -> bool {
        let world = self.ecs.world_mut();
        let Some(entity) = world.resource::<ActorTable>().entity(id) else { return false };
        let (on, mind) = world.get::<Brain>(entity).map_or((false, 0), |brain| (brain.is_on(), brain.mind));
        let set = world.get::<MoveRunner>(entity).and_then(MoveRunner::set);
        let watches = set
            .and_then(|set| world.resource::<MoveLibrary>().mind(set))
            .and_then(|kind| kind.brain(mind))
            .is_some_and(|def| def.watch.is_some());
        if !(on && watches && world.resource::<Patrols>().contains(patrol)) {
            return false;
        }
        let position = world.get::<ActorTransform>(entity).expect("every pooled entity has a place").position;
        let walk = world.resource::<Patrols>().start(patrol, position);
        let mut brain = world.get_mut::<Brain>(entity).expect("every pooled entity has a brain");
        brain.patrol = Some(walk);
        brain.state = BrainState::Watching;
        brain.target = None;
        true
    }

    /// A live actor's path, for tools and tests: what it has of a route, if its brain has had to go round
    /// something.
    #[must_use]
    pub fn path_of(&self, id: ActorId) -> Option<&Path> {
        let world = self.ecs.world();
        let entity = world.resource::<ActorTable>().entity(id)?;
        world.get::<WalkPath>(entity).map(WalkPath::path)
    }

    /// Has a live actor fight with its kind of enemy's brain of this name, from its next step, between steps,
    /// as a phase or a script's `set_brain` does. Returns whether its kind has that brain. One with no brain
    /// on keeps none, and is given the one its phase names when it's given one.
    pub fn set_brain(&mut self, id: ActorId, name: Name) -> bool {
        let world = self.ecs.world_mut();
        let Some(entity) = world.resource::<ActorTable>().entity(id) else { return false };
        let set = world.get::<MoveRunner>(entity).and_then(MoveRunner::set);
        let place = set.and_then(|set| world.resource::<MoveLibrary>().mind(set)?.brain_named(name));
        let Some(place) = place else { return false };
        world.get_mut::<Brain>(entity).expect("every pooled entity has a brain").change_mind(place);
        true
    }

    /// Makes `members` a party, between steps: the first stays on the field where it stands, and its ID is
    /// what input names from here on, whoever's on the field. The others leave it at once. Each needs a
    /// set of moves with a `swap` intent and a `swap_in` move. A simulation has one party, for good. See
    /// the `party` module.
    pub fn form_party(&mut self, members: &[ActorId], tuning: PartyTuning) -> Result<(), PartyError> {
        party::form(self.ecs.world_mut(), members, tuning)?;
        for &benched in &members[1..] {
            self.cut_body(benched);
        }
        Ok(())
    }

    /// The formation was validated before resetting. Newly spawned off-field actors already have
    /// the neutral component state that form() establishes; only their bodies need removing.
    pub(crate) fn restore_builtin_party(&mut self, party: Party) {
        let mut characters = self.ecs.world_mut().resource_mut::<CharacterWorld>();
        for slot in party.slots().filter(|slot| party.is_off_field(slot.actor)) {
            characters.despawned(slot.actor);
        }
        *self.ecs.world_mut().resource_mut::<Party>() = party;
    }

    /// The party, if it's formed: who's on the field, and each slot's readiness.
    #[must_use]
    pub fn party(&self) -> &Party {
        self.ecs.world().resource::<Party>()
    }

    /// How long until a party's slot can next change place, by the clock of who's in it: the rest of its
    /// [`PartyTuning::swap_cooldown`] on the field, or of its [`PartyTuning::rest`] off it. `None` for a
    /// member that's gone. What a HUD's swap button reads.
    #[must_use]
    pub fn party_ready_in(&self, slot: PartySlot) -> Option<SimDuration> {
        let now = self.actor(slot.actor)?.clock_now;
        Some(if slot.ready_at > now { slot.ready_at.since(now) } else { SimDuration::ZERO })
    }

    /// Slows the world for a number of steps, between steps: [`SlowMotion::request`], as a test or a
    /// tool would. A system does the same with `ResMut<SlowMotion>`.
    pub fn request_slow_motion(&mut self, per_mille: u32, steps: u16) {
        self.ecs.world_mut().resource_mut::<SlowMotion>().request(per_mille, steps);
    }

    /// Loads a timeline's simulation half, between steps, for [`Self::play_timeline`]. It goes in
    /// [`Self::tables_hash`], so a replay that plays it says so if it changes. A scenario loads what a
    /// replay of it could play, up front.
    pub fn add_timeline(&mut self, timeline: TimelineSimulation) -> Result<TimelineId, TimelineError> {
        self.add_timeline_asset(timeline, None)
    }

    /// Loads a timeline with its presentation asset, which stays outside the simulation's hashes.
    pub fn add_timeline_asset(
        &mut self,
        timeline: TimelineSimulation,
        asset: Option<AssetId>,
    ) -> Result<TimelineId, TimelineError> {
        self.ecs.world_mut().resource_mut::<TimelineLibrary>().add(timeline, None, asset)
    }

    /// The presentation asset and expected simulation digest in timeline registration order.
    pub fn timeline_presentations(&self) -> impl Iterator<Item = (Option<AssetId>, u64)> + '_ {
        self.ecs.world().resource::<TimelineLibrary>().presentations()
    }

    /// Loads a move's cinematic under the `name` its moves give it, between steps and before the sets
    /// that name it (M3 Q3b). As [`Self::add_timeline`], it goes in [`Self::tables_hash`], its name too.
    /// It has to run on the [`Steps`](sapphire_timeline::TimelineClock::Steps) clock, beneath its move.
    pub fn add_cinematic(
        &mut self,
        name: &str,
        timeline: TimelineSimulation,
    ) -> Result<TimelineId, CinematicError> {
        self.add_cinematic_asset(name, timeline, None)
    }

    /// As [`Self::add_cinematic`], retaining the first document's presentation asset.
    pub fn add_cinematic_asset(
        &mut self,
        name: &str,
        timeline: TimelineSimulation,
        asset: Option<AssetId>,
    ) -> Result<TimelineId, CinematicError> {
        let library = self.ecs.world().resource::<TimelineLibrary>();
        if library.find(Name::intern(name)).is_some() {
            return Err(CinematicError::Taken(name.to_owned()));
        }
        if timeline.ticks == 0 {
            return Err(CinematicError::Held(name.to_owned()));
        }
        if let Some(beat) = timeline
            .beats
            .iter()
            .find(|beat| matches!(beat.what, sapphire_timeline::BeatKind::Scale { per_mille: 0 }))
        {
            return Err(CinematicError::Frozen { name: name.to_owned(), tick: beat.tick });
        }
        let library = &mut self.ecs.world_mut().resource_mut::<TimelineLibrary>();
        Ok(library.add(timeline, Some(Name::intern(name)), asset)?)
    }

    /// Refuses a fight whose move sets name a cinematic it hasn't loaded, naming the first: what a fight's
    /// preparation runs once its sets and timelines are in, so that no ultimate goes missing silently.
    pub fn check_cinematics(&self) -> Result<(), CinematicError> {
        let world = self.ecs.world();
        let timelines = world.resource::<TimelineLibrary>();
        for (set, moves) in world.resource::<MoveLibrary>().current_sets() {
            for mv in moves.moves() {
                if let Some(name) = mv.cinematic()
                    && timelines.find(name).is_none()
                {
                    return Err(CinematicError::Missing { set: set.0, mv: mv.label().to_owned(), name });
                }
            }
        }
        Ok(())
    }

    /// Starts a timeline, between steps: it does nothing until the next. A replay records this, as a
    /// `ReplayCommand`. The `timeline` module's docs say why there's no way to
    /// stop or skip one here.
    pub fn play_timeline(&mut self, id: TimelineId) -> Result<(), TimelinePlayError> {
        let world = self.ecs.world_mut();
        let mut run = *world.resource::<TimelineRun>();
        run.start(world.resource::<TimelineLibrary>(), id)?;
        *world.resource_mut::<TimelineRun>() = run;
        Ok(())
    }

    /// The digest of the loaded timeline `id` ([`TimelineSimulation::digest`]), for presentation to verify
    /// the cooked timeline that plays beside it.
    #[must_use]
    pub fn timeline_digest(&self, id: TimelineId) -> Option<u64> {
        self.ecs.world().resource::<TimelineLibrary>().digest(id)
    }

    /// How many timelines have started in this run: presentation follows a run that moved this on.
    #[must_use]
    pub fn timelines_played(&self) -> u64 {
        self.ecs.world().resource::<TimelineRun>().played()
    }

    /// How many moves' cinematics couldn't start, because another timeline was playing or the fight never
    /// loaded it: a fight that [`Self::check_cinematics`] passed counts only the first.
    #[must_use]
    pub fn cinematics_refused(&self) -> u64 {
        self.ecs.world().resource::<TimelineRun>().cinematics_refused()
    }

    /// Loads a dialogue's simulation half, its effects, between steps, for [`Self::apply_dialogue_effect`].
    /// It goes in [`Self::tables_hash`], so a replay that applies one says so if it changes. A scenario
    /// loads what a replay of it could apply, up front.
    pub fn add_dialogue(&mut self, dialogue: DialogueSimulation) -> Result<DialogueId, DialogueError> {
        self.add_dialogue_asset(dialogue, None)
    }

    /// Registers the effects and script requirement of a complete cooked dialogue.
    pub fn add_cooked_dialogue(
        &mut self,
        dialogue: sapphire_dialogue::Dialogue,
        asset: AssetId,
    ) -> Result<DialogueId, DialogueError> {
        let needs_scripts = dialogue.needs_scripts();
        let id = self.add_dialogue_asset(dialogue.simulation, Some(asset))?;
        self.resource_mut::<DialogueLibrary>().needs_scripts |= needs_scripts;
        Ok(id)
    }

    /// Loads a dialogue with its presentation asset, which stays outside the simulation's hashes.
    pub fn add_dialogue_asset(
        &mut self,
        dialogue: DialogueSimulation,
        asset: Option<AssetId>,
    ) -> Result<DialogueId, DialogueError> {
        self.ecs.world_mut().resource_mut::<DialogueLibrary>().add(dialogue, asset)
    }

    /// The presentation asset and expected simulation digest in dialogue registration order.
    pub fn dialogue_presentations(&self) -> impl Iterator<Item = (Option<AssetId>, u64)> + '_ {
        self.ecs.world().resource::<DialogueLibrary>().presentations()
    }

    /// The digest of loaded dialogue `id`'s simulation half, which `tables_hash` holds: what presentation checks
    /// the cooked dialogue against, as it does a timeline. `None` past the last one loaded.
    #[must_use]
    pub fn dialogue_digest(&self, id: DialogueId) -> Option<u64> {
        self.ecs.world().resource::<DialogueLibrary>().digest(id)
    }

    /// Applies one of a loaded dialogue's effects, between steps: its flags are set from the next step on.
    /// A replay records this, as a `ReplayCommand::Dialogue`. The
    /// `dialogue` module's docs say why nothing else of a dialogue reaches here.
    pub fn apply_dialogue_effect(&mut self, effect: DialogueEffect) -> Result<(), DialogueEffectError> {
        let world = self.ecs.world_mut();
        world.resource_scope(|world, mut library: Mut<'_, DialogueLibrary>| {
            library.apply(effect, &mut world.resource_mut::<Flags>())
        })
    }

    /// Sets the flags a run starts from, before its first step: a save's, which a replay keeps in its
    /// header. Refused once the run has started, since past then a flag changes only by a step or a recorded
    /// command; and refused for more than [`MAX_FLAGS`](crate::MAX_FLAGS), naming none.
    pub fn start_with_flags(&mut self, flags: &[(Name, i32)]) -> Result<(), StartFlagsError> {
        if self.tick() > 0 {
            return Err(StartFlagsError::Started);
        }
        let mut table = Flags::default();
        // Resolve overrides before omitting zero values from the replay header. A final zero
        // also releases its slot, so only the final nonzero names count against capacity.
        let mut cleared = std::collections::BTreeSet::new();
        for &(name, value) in flags.iter().rev() {
            if value == 0 {
                cleared.insert(name.as_u64());
            } else if table.get(name) == 0 && !cleared.contains(&name.as_u64()) && !table.set(name, value) {
                return Err(StartFlagsError::TooMany);
            }
        }
        *self.ecs.world_mut().resource_mut::<Flags>() = table;
        Ok(())
    }

    /// The flags as they stand.
    #[must_use]
    pub fn flags(&self) -> &Flags {
        self.ecs.world().resource::<Flags>()
    }

    /// The timeline playing, if one is.
    #[must_use]
    pub fn timeline(&self) -> Option<TimelineProgress> {
        self.ecs.world().resource::<TimelineRun>().progress()
    }

    /// The steps a run holding input has left. A skip takes exactly these, on [`TickActions::NEUTRAL`] or
    /// on anything else, since it's held, and lands where watching would have.
    #[must_use]
    pub fn timeline_steps_held(&self) -> u32 {
        self.ecs.world().resource::<TimelineRun>().steps_held()
    }

    /// What the latest step's timeline told gameplay.
    pub fn timeline_events(&self) -> impl Iterator<Item = TimelineEvent> + '_ {
        let world = self.ecs.world();
        world.resource::<TimelineRun>().events(world.resource::<TimelineLibrary>())
    }

    /// World-clock slow motion as it stands: whether it's running and what it has refused.
    #[must_use]
    pub fn slow_motion(&self) -> SlowMotion {
        *self.ecs.world().resource::<SlowMotion>()
    }

    /// A live actor's clock, between steps: hitstop and time scales from outside the simulation, as
    /// in a test. [`CombatSet::TimeScale`] does this for hits.
    pub fn clock_mut(&mut self, id: ActorId) -> Option<Mut<'_, EntityClock>> {
        let world = self.ecs.world_mut();
        let entity = world.resource::<ActorTable>().entity(id)?;
        world.get_mut::<EntityClock>(entity)
    }

    /// The world's clock, between steps: the same for time scales on everything.
    pub fn world_clock_mut(&mut self) -> Mut<'_, WorldClock> {
        self.ecs.world_mut().resource_mut::<WorldClock>()
    }

    /// Hit queries' latest events and counters.
    #[must_use]
    pub fn hits(&self) -> &HitQuery {
        self.ecs.world().resource::<HitQuery>()
    }

    /// Which run this is, for whoever follows it to tell when it's another: see [`RunKey`].
    #[must_use]
    pub fn run(&self) -> RunKey {
        RunKey { world: self.ecs.world().id(), generation: self.run_generation }
    }

    /// The simulation's counters (rule R9).
    #[must_use]
    pub fn stats(&self) -> SimStats {
        self.stats
    }

    /// The world, for presentation to read.
    #[must_use]
    pub fn world(&self) -> &World {
        self.ecs.world()
    }

    /// The engine's schedules and world, for this crate's own tests.
    #[cfg(test)]
    pub(crate) fn ecs_mut(&mut self) -> &mut Ecs {
        &mut self.ecs
    }
}

/// Whatever holds a simulation and can lend its hook frame read-only between steps
/// ([`Simulation::read_only_frame`]): the simulation itself, and a replay's `Recording` or `Player` of
/// one, which don't hand theirs out to be changed. How a dialogue's condition is asked of whichever a
/// caller has.
pub trait LendsFrame {
    /// See [`Simulation::read_only_frame`].
    fn read_only_frame<R, T>(&mut self, ask: impl FnOnce(&mut R, &mut HookFrame) -> T) -> Option<T>
    where
        R: Resource + Component<Mutability = bevy_ecs::component::Mutable>;
}

impl LendsFrame for Simulation {
    fn read_only_frame<R, T>(&mut self, ask: impl FnOnce(&mut R, &mut HookFrame) -> T) -> Option<T>
    where
        R: Resource + Component<Mutability = bevy_ecs::component::Mutable>,
    {
        Self::read_only_frame(self, ask)
    }
}

/// Why a run's starting flags weren't set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StartFlagsError {
    #[error("the run has started: past its first step, flags change by a step or a recorded command")]
    Started,
    #[error("more flags than the simulation's table holds")]
    TooMany,
}

pub(crate) fn view(world: &World, id: ActorId, entity: Entity) -> ActorView {
    let actor = world.entity(entity);
    let transform = *actor.get::<ActorTransform>().expect("every pooled entity has a transform");
    let clock = actor.get::<EntityClock>().expect("every pooled entity has a clock");
    let runner = actor.get::<MoveRunner>().expect("every pooled entity has a runner");
    let output = actor.get::<MoveOutput>().expect("every pooled entity has an output");
    let fighter = *actor.get::<Fighter>().expect("every pooled entity has a fighter");
    let brain = *actor.get::<Brain>().expect("every pooled entity has a brain");
    let controller = *actor.get::<CharacterController>().expect("every pooled entity has a controller");
    let characters = world.get_resource::<CharacterWorld>();
    let spawned = controller.profile().and_then(|profile| characters?.profile(profile));
    ActorView {
        id,
        position: transform.position,
        yaw: transform.yaw,
        clock_now: clock.0.now(),
        clock_delta: clock.0.last_delta(),
        hitstop_ticks: clock.0.hitstop_ticks(),
        moves: MoveRead::of(runner, output, world.resource::<MoveLibrary>(), spawned),
        controller,
        fighter,
        brain,
        soft_lock: *actor.get::<SoftLock>().expect("every pooled entity has a soft lock"),
        seizes: world.resource::<Grabs>().of(id),
        controls: *actor.get::<Controls>().expect("every pooled entity has controls"),
        off_field: world.resource::<Party>().is_off_field(id),
        teleports: actor.get::<Teleports>().expect("every pooled entity has a count").0,
    }
}
