//! A pair of opposing fighters, optionally with a party. Callers supply all documents and tuning.
//! Only a fresh simulation with the known cast can become a resettable [`FightWorld`].

use sapphire_colliders::{ColliderError, ColliderSet};
use sapphire_moves::{EnemyError, EnemyMind, MoveSet, MoveSetError};
use sapphire_physics::{PhysicsWorld, WorldError};
use sapphire_serialize::AssetId;
use sapphire_timeline::{TimelineError, TimelineSimulation};
use sapphire_zone::ZoneError;

use crate::zone::{ZoneEntry, ZoneEntryError, ZoneGround, ZoneId, ZoneLoadError};
use crate::{
    ActorId, ActorSpawn, ControllerProfile, Faction, MoveSetId, PARTY_SLOTS, Party, PartyError, PartyTuning,
    PhysicsWorldError, Place, ProfileError, ProfileId, PropError, SimConfig, Simulation, SpawnError,
    ZoneCast, ZoneStartError,
};

/// Why a scenario couldn't set its world up, as with a replay that asks for too small a pool.
#[derive(Debug, thiserror::Error)]
pub enum ScenarioError {
    #[error(transparent)]
    Spawn(#[from] SpawnError),
    #[error(transparent)]
    Moves(#[from] MoveSetError),
    #[error(transparent)]
    Colliders(#[from] WorldError),
    #[error(transparent)]
    ColliderDocument(#[from] ColliderError),
    #[error(transparent)]
    Patrol(#[from] crate::patrol::PatrolError),
    #[error(transparent)]
    World(#[from] PhysicsWorldError),
    #[error(transparent)]
    Prop(#[from] PropError),
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error(transparent)]
    Party(#[from] PartyError),
    #[error(transparent)]
    NavMesh(#[from] sapphire_navmesh::NavMeshError),
    #[error(transparent)]
    Timeline(#[from] TimelineError),
    #[error(transparent)]
    Cinematic(#[from] crate::CinematicError),
    #[error("the arena couldn't bind its runtime profiles: {0}")]
    RuntimeProfiles(String),
    #[error(transparent)]
    ZoneDocument(#[from] ZoneError),
    #[error(transparent)]
    Enemy(#[from] EnemyError),
    #[error(transparent)]
    Zone(#[from] ZoneStartError),
    /// A scenario's document names something it can't have.
    #[error("`{field}`: {problem}")]
    Document { field: String, problem: String },
    /// The script a setup binds didn't cook or load.
    #[error("script {name}: {problem}")]
    Script { name: String, problem: String },
    #[error(transparent)]
    ZoneLoad(#[from] ZoneLoadError),
}

/// A document's own check names the field as [`ScenarioError::Document`] does (M6 T21: the document's crate).
impl From<sapphire_scenario::DocumentError> for ScenarioError {
    fn from(error: sapphire_scenario::DocumentError) -> Self {
        Self::Document { field: error.field, problem: error.problem }
    }
}

/// The side the arena's player is on: a party is all of it.
pub const PLAYERS: Faction = Faction::new(1).expect("a faction's number");
/// The side the arena's warriors are on, who leave each other alone.
pub const WARRIORS: Faction = Faction::new(2).expect("a faction's number");
/// What a party's swap takes in a test: a second on the field, and two and a half off it.
pub const PARTY_TUNING: PartyTuning = PartyTuning { swap_cooldown: 60, rest: 150 };

/// A move's cinematic, as a fight loads it: the name its moves give it, and its simulation half.
#[derive(Clone, Debug)]
pub struct Cinematic {
    name: &'static str,
    timeline: TimelineSimulation,
    asset: Option<AssetId>,
}

impl Cinematic {
    /// A timeline bound by the name in a move, with an optional presentation asset.
    #[must_use]
    pub fn new(name: &'static str, timeline: TimelineSimulation, asset: Option<AssetId>) -> Self {
        Self { name, timeline, asset }
    }

    /// The fixed-step portion of this cinematic.
    #[must_use]
    pub fn timeline(&self) -> &TimelineSimulation {
        &self.timeline
    }

    /// Loads `cinematics` into `sim`, in their order.
    pub fn load(sim: &mut Simulation, cinematics: &[Cinematic]) -> Result<(), ScenarioError> {
        for cinematic in cinematics {
            sim.add_cinematic_asset(cinematic.name, cinematic.timeline.clone(), cinematic.asset)?;
        }
        Ok(())
    }

    /// The name its moves give it: its document's, before `.timeline.ron`.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }
}

/// Initial tuning overrides, installed before body binding and actor creation.
#[derive(Debug, Default, Clone, Copy)]
pub struct FightTuning {
    pub targeting: Option<crate::targeting::TargetingTuning>,
    pub bodies: Option<crate::body::BodyTuning>,
}

impl FightTuning {
    /// Creates a fresh simulation with these overrides.
    #[must_use]
    pub fn start(self, config: SimConfig) -> Simulation {
        let mut sim = Simulation::new(config);
        if let Some(tuning) = self.targeting {
            sim.tune_targeting(tuning);
        }
        if let Some(tuning) = self.bodies {
            sim.tune_bodies(tuning).expect("a new simulation has taken no step and bound no body");
        }
        sim
    }
}

/// Inputs to the two sides of a fight, in their initial positions.
pub struct FightSetup<'a> {
    pub colliders: &'a [u8],
    pub cinematics: std::borrow::Cow<'a, [Cinematic]>,
    pub tuning: FightTuning,
    pub player: MoveSet,
    pub warrior: MoveSet,
    pub mind: EnemyMind,
    pub player_start: Place,
    pub enemy_start: Place,
    pub controller: ControllerProfile,
    pub party: bool,
}

impl FightSetup<'_> {
    /// Loads the collision world, cinematics and cast into a fresh simulation.
    pub fn start(self, config: SimConfig) -> Result<(Simulation, [ActorId; 2]), ScenarioError> {
        let mut sim = self.tuning.start(config);
        let set = ColliderSet::read(self.colliders)?;
        sim.set_physics_world(PhysicsWorld::from_cooked(set, sim.body_capacity())?)?;
        Cinematic::load(&mut sim, &self.cinematics)?;
        let actors = FightActors {
            members: [self.player_start; PARTY_SLOTS],
            enemy: self.enemy_start,
            controller: sim.add_controller_profile(&self.controller)?,
            player: sim.add_move_set(self.player),
            warrior: sim.add_move_set(self.warrior),
        };
        sim.add_enemy(actors.warrior, self.mind)?;
        let moves = [("player", actors.player), ("warrior", actors.warrior)];
        sim.set_zone_cast(ZoneCast { moves: &moves, controller: Some(actors.controller) });
        let cast = actors.spawn(&mut sim, self.party, None)?;
        sim.check_cinematics()?;
        Ok((sim, cast))
    }
}

/// A fight with an explicitly resettable lifetime. Once sealed, it exposes stepping, tuning,
/// zone changes and immutable simulation views. Use a plain [`Simulation`] for custom scenarios.
///
/// Arbitrary simulation mutation cannot enter the reset boundary:
/// ```compile_fail
/// fn edit(mut fight: sapphire_simulation::fight::FightWorld) {
///     fight.world_clock_mut();
/// }
/// ```
pub struct FightWorld {
    simulation: Simulation,
    cast: [ActorId; 2],
    config: SimConfig,
    actors: FightActors,
    initial_party: Party,
    initial_flags: Box<crate::Flags>,
    /// Where it last entered a zone, which a restart starts at.
    door: Option<ZoneEntry>,
}

impl std::ops::Deref for FightWorld {
    type Target = Simulation;

    fn deref(&self) -> &Simulation {
        &self.simulation
    }
}

impl FightWorld {
    pub fn cast(&self) -> &[ActorId] {
        &self.cast
    }

    pub fn step(&mut self, actions: &crate::TickActions) {
        self.simulation.step(actions);
    }

    pub fn tune_move_set(&mut self, id: MoveSetId, set: MoveSet) -> Option<crate::Tuned> {
        self.simulation.tune_move_set(id, set)
    }

    /// Makes `tuning` the weights a soft lock is chosen by, between steps. A restart keeps them, as it keeps
    /// tuned moves. Says whether that changed anything ([`Simulation::tune_targeting`]).
    pub fn tune_targeting(&mut self, tuning: crate::targeting::TargetingTuning) -> bool {
        self.simulation.tune_targeting(tuning)
    }

    /// Makes `strength` how hard auto-target pulls, between steps: the player's setting. A restart keeps it.
    /// Says whether that changed anything ([`Simulation::set_auto_target`]).
    pub fn set_auto_target(&mut self, strength: crate::targeting::AutoTarget) -> bool {
        self.simulation.set_auto_target(strength)
    }

    /// Makes `step` how far the timing assist widens, between steps: the player's setting. A restart keeps it.
    /// Says whether that changed anything ([`Simulation::set_timing_assist`]).
    pub fn set_timing_assist(&mut self, step: crate::assist::TimingAssist) -> bool {
        self.simulation.set_timing_assist(step)
    }

    /// Gives the terrain's colliders a brush's edit, between steps (M6 W14b), as [`Simulation::edit_terrain`]
    /// does. A restart keeps it, as it keeps the zone's statics.
    ///
    /// # Errors
    ///
    /// As [`Simulation::edit_terrain`]'s, with nothing changed.
    pub fn edit_terrain(&mut self, cells: &[crate::zone::TerrainCellEdit]) -> Result<u32, WorldError> {
        self.simulation.edit_terrain(cells)
    }

    /// Start again at revision zero of the current moves, allocating no new storage. A live edit
    /// that no longer supports this party is refused before changing any state, allowing recovery.
    pub fn restart(&mut self) -> Result<(), ScenarioError> {
        self.simulation.check_cinematics()?;
        let party = self.initial_party.is_formed();
        if party {
            crate::party::check_member_set(
                self.cast[0],
                self.simulation.move_library().current(self.actors.player),
            )?;
        }
        self.simulation.restart_builtin_fight(self.config);
        self.simulation.resource_mut::<crate::Flags>().copy_from(&self.initial_flags);
        self.cast = self
            .actors
            .spawn(&mut self.simulation, party, Some(self.initial_party))
            .expect("the configured pool and preflighted move sets can spawn this fight");
        if let Some(door) = self.door {
            // The zone's statics, navmesh and row stayed, so this only stands the new cast at its door.
            self.simulation.enter_zone(door, self.cast[0]).expect("the zone it was in is still its own");
        }
        Ok(())
    }

    /// Puts a zone on the shelf between steps, as [`Simulation::add_zone`] does. A restart keeps the shelf,
    /// as it keeps the moves.
    ///
    /// # Errors
    ///
    /// As [`Simulation::add_zone`]'s.
    pub fn add_zone(&mut self, zone: ZoneGround) -> Result<ZoneId, ZoneStartError> {
        self.simulation.add_zone(zone)
    }

    /// Enters a zone on the shelf between steps with the player travelling, as [`Simulation::enter_zone`]
    /// does. From then on [`Self::restart`] starts each new fight there, at the same spawner, in the same
    /// retained storage: after the first, a restart in a zone allocates no more than one outside it.
    ///
    /// # Errors
    ///
    /// As [`Simulation::enter_zone`]'s, in which case nothing has changed.
    pub fn enter_zone(&mut self, entry: ZoneEntry) -> Result<(), ZoneEntryError> {
        self.simulation.enter_zone(entry, self.cast[0])?;
        self.door = Some(entry);
        Ok(())
    }

    /// The zone and spawner a restart starts at, once it's entered one.
    #[must_use]
    pub fn door(&self) -> Option<ZoneEntry> {
        self.door
    }
}

impl FightWorld {
    /// Loads the world and cast into a new simulation, then applies starting overrides.
    /// The setup callback must leave the cast and party in place at tick zero. Navigation
    /// belongs to a zone, and scripts to a simulation that never restarts, since nothing here starts
    /// them over. Custom systems and resources must manage their own reset state. A restart doesn't run
    /// the callback again, so a grab it makes ([`Simulation::seize`]) is there in the first run only.
    pub fn start(
        config: SimConfig,
        fight: FightSetup<'_>,
        setup: impl FnOnce(&mut Simulation, &[ActorId]) -> Result<(), ScenarioError>,
    ) -> Result<Self, ScenarioError> {
        let (mut simulation, cast) = fight.start(config)?;
        let initial_size = simulation.actors().len();
        let next_id = simulation.world().resource::<crate::ActorRequests>().next_id();
        let party = *simulation.party();
        setup(&mut simulation, &cast)?;
        if simulation.tick() != 0
            || simulation.actors().len() != initial_size
            || simulation.world().resource::<crate::ActorRequests>().next_id() != next_id
            || !party.slots().map(|slot| slot.actor).eq(simulation.party().slots().map(|slot| slot.actor))
        {
            return Err(ScenarioError::RuntimeProfiles(
                "a resettable fight must keep its initial cast at tick zero".into(),
            ));
        }
        if simulation.navigation().is_some() && simulation.current_zone().is_none() {
            return Err(ScenarioError::RuntimeProfiles(
                "a resettable fight requires navigation to belong to a zone".into(),
            ));
        }
        if simulation.scripts().is_some() {
            return Err(ScenarioError::RuntimeProfiles(
                "a resettable fight can't have scripts, which a restart would leave as they were".into(),
            ));
        }
        let initial_party = *simulation.party();
        let player = simulation.actor(cast[0]).expect("the player was spawned");
        let warrior = simulation.actor(cast[1]).expect("the warrior was spawned");
        let mut members = [Place { position: player.position, yaw: player.yaw }; PARTY_SLOTS];
        for (place, slot) in members.iter_mut().zip(initial_party.slots()) {
            let member = simulation.actor(slot.actor).expect("a party member was spawned");
            *place = Place { position: member.position, yaw: member.yaw };
        }
        let actors = FightActors {
            members,
            enemy: Place { position: warrior.position, yaw: warrior.yaw },
            player: player.moves.set.expect("the player has a set"),
            warrior: warrior.moves.set.expect("the warrior has a set"),
            controller: player.controller.profile().expect("the player has a controller"),
        };
        Ok(FightWorld {
            initial_flags: Box::new(simulation.flags().clone()),
            simulation,
            cast,
            config,
            actors,
            initial_party,
            door: None,
        })
    }
}

/// What a built-in fight spawns from. Keep configured transforms in radians without a lossy round trip.
struct FightActors {
    members: [Place; PARTY_SLOTS],
    enemy: Place,
    player: MoveSetId,
    warrior: MoveSetId,
    controller: ProfileId,
}

impl FightActors {
    fn spawn(
        &self,
        sim: &mut Simulation,
        party: bool,
        initial_party: Option<Party>,
    ) -> Result<[ActorId; 2], ScenarioError> {
        let Self { members, enemy, player, warrior, controller } = self;
        let (moves, warrior, controller) = (Some(*player), Some(*warrior), Some(*controller));
        let member = |slot: usize| ActorSpawn {
            position: members[slot].position,
            yaw: members[slot].yaw,
            moves,
            controller,
            faction: PLAYERS,
        };
        let first = sim.spawn(member(0))?;
        let enemy = sim.spawn(ActorSpawn {
            position: enemy.position,
            yaw: enemy.yaw,
            moves: warrior,
            controller,
            faction: WARRIORS,
        })?;
        // A built-in fight starts with the player's ultimate ready (M3 Q3c): every fight recorded before
        // the meter was, and a full meter stays out of the checksum.
        sim.fill_energy(first);
        if party {
            let members = [first, sim.spawn(member(1))?, sim.spawn(member(2))?];
            for &member in &members[1..] {
                sim.fill_energy(member);
            }
            if let Some(formation) = initial_party {
                sim.restore_builtin_party(formation);
            } else {
                sim.form_party(&members, PARTY_TUNING)?;
            }
            for member in members {
                sim.give_soft_lock(member);
            }
        } else {
            assert!(sim.prepare_standing_jump(first));
            sim.give_soft_lock(first);
        }
        // An edit can take the brain away, in which case the enemy stands there.
        sim.give_brain(enemy);
        Ok([first, enemy])
    }
}

#[cfg(test)]
mod restart_tests;
