//! Scenarios: the named starting worlds replays run from.
//!
//! A replay records the name of one, and running it means setting up the same world. **To add one,**
//! write a document in `content/scenarios/` ([`document`](super::document)), and no Rust changes. A world only
//! code can say gets its setup and a row in [`CODE_SCENARIOS`]. A setup does the same things in the same
//! order every run: the collision world and controller profiles, move sets, then spawns.
//!
//! One replay file holds one [`tables_hash`](Simulation::tables_hash) for every architecture, so a
//! scenario's move sets must come out byte for byte the same on every architecture: from a document,
//! as [`test_moves`] does, or from committed cooked bytes, and in scalars and `sapphire_math::det` if
//! a setup computes anything, never through glam's SIMD types. Anything else a run depends on belongs
//! in that hash too. Its collision world is already there: `arena`'s comes from a compiled-in
//! document, whose cook goes through `det` for that reason, and the hash takes its statics' digest.

use std::sync::LazyLock;

use sapphire_core::Name;
use sapphire_dialogue::EffectId;
use sapphire_ecs::prelude::*;
use sapphire_math::Vec3;
use sapphire_math::float_state::DefaultFloats;
use sapphire_moves::{Enemy, EnemyDocument, EnemyMind, MoveSet, MoveSetDocument, MoveSetError};
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape};
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;
use sapphire_time::ScaleSource;
use sapphire_timeline::TimelineDocument;
use sapphire_zone::{BuildZone, Zone};

use super::cinematics::{Cinematic, cinematics_of};
use super::document::{KindOfEnemy, KindOfPlayable, ScenarioDocument, ScenarioReads, ScenarioSetUp};
use super::play::RunStart;
use crate::checkpoint::Place;
use crate::faction::Faction;
use crate::zone::{ZoneEntry, ZoneGround, ZoneId};
use crate::{
    ActorId, ActorRequests, ActorSpawn, ActorTable, ActorTransform, BUDGET_DESKTOP_LOW, Buttons,
    ControllerProfile, Controls, DialogueEffect, DialogueId, MoveRunner, MoveSetId, PARTY_SLOTS,
    PHYSICS_BUDGET_DESKTOP_LOW, ProfileId, PropDesc, SimConfig, SimRng, Simulation, SlowMotion, TimelineId,
    WarpTarget, ZoneCast,
};

/// The test content's document: see that file for its numbers. The real moves came beside it (M2 O3,
/// `arena-fight`), and the older scenarios stay on it, so tuning those moves moves none of their replays.
const TEST_MOVES: &str = include_str!("../../../sapphire_moves/test_content/slice.moves.ron");

/// An enemy on [`TEST_MOVES`].
const TEST_ENEMY: &str = include_str!("../../../sapphire_moves/test_content/slice.enemy.ron");

/// Synthetic timelines, for the scripts that hold a skip to the same checksums as a watch.
const CINEMATIC_DOCUMENT: &str =
    include_str!("../../../sapphire_timeline/test_content/cinematic.timeline.ron");
const CUTSCENE_DOCUMENT: &str = include_str!("../../../sapphire_timeline/test_content/cutscene.timeline.ron");

/// What the `timelines` scenario loads, in order: what its scripts' `PlayTimeline(0)` and `(1)` play.
pub const CINEMATIC: TimelineId = TimelineId::from_raw(0);
pub const CUTSCENE: TimelineId = TimelineId::from_raw(1);

/// `ward-court`'s gate cutscene: the first of its document's `timelines`.
pub const COURT_GATE_ID: TimelineId = TimelineId::from_raw(0);

/// The first effect of the first dialogue a scenario loads, which for `dialogue-flag` is choosing to light
/// the ward: what `dialogue-choice` applies.
pub const LIGHT_THE_WARD: DialogueEffect =
    DialogueEffect { dialogue: DialogueId::from_raw(0), effect: EffectId(0) };

/// That document, from the repository's root.
const TEST_MOVES_PATH: &str = "crates/sapphire_moves/test_content/slice.moves.ron";

/// The enemy's moves (M2 O4), as this build holds them: a replay needs no assets.
pub const WARRIOR_MOVES: &str = include_str!("../../../../content/combat/enemy/warrior.moves.ron");

/// The player's and the warrior's documents, from the repository's root: what [`PreparedFight`] finds a live
/// edit of either by, and what the cinematics their moves name are beside ([`super::cinematics`]).
pub const PLAYER_MOVES_PATH: &str = "content/combat/player/player.moves.ron";
const WARRIOR_MOVES_PATH: &str = "content/combat/enemy/warrior.moves.ron";

/// A zone as a cook made it, its simulation's half: see `zone_trip`.
#[derive(Clone, Copy, Debug)]
pub struct BakedZone {
    /// The zone's source, by its sidecar's ID.
    pub asset: AssetId,
    /// The source's stem, from which its pack and its documents' names come.
    pub stem: &'static str,
    pub zone: &'static [u8],
    pub colliders: &'static [u8],
    pub navmesh: &'static [u8],
}

impl BakedZone {
    /// What a simulation runs on while it's there. The encounters it lists come from their documents, cooked
    /// as a pack's are, since what they say is in the zone's digest.
    pub fn load(&self) -> Result<ZoneGround, ScenarioError> {
        let aligned = |bytes: &[u8]| {
            let mut aligned = AlignedVec::<16>::with_capacity(bytes.len());
            aligned.extend_from_slice(bytes);
            aligned
        };
        let (zone, colliders, navmesh) = (aligned(self.zone), aligned(self.colliders), aligned(self.navmesh));
        let simulation = &Zone::read(&zone)?.simulation;
        let (collider_id, navmesh_id) =
            (simulation.colliders.as_ref().copied(), simulation.navigation.as_ref().copied());
        let encounters = simulation
            .encounters
            .iter()
            .map(|id| Ok((*id, super::document::cooked_encounter(*id)?)))
            .collect::<Result<Vec<_>, ScenarioError>>()?;
        let ground =
            ZoneGround::from_cooked(self.asset, &sapphire_zone::pack_name(self.stem), &zone, |id| {
                if Some(id) == collider_id {
                    Some(&colliders[..])
                } else if Some(id) == navmesh_id {
                    Some(&navmesh[..])
                } else {
                    encounters.iter().find(|(held, _)| *held == id).map(|(_, bytes)| bytes.as_slice())
                }
            })?;
        Ok(ground)
    }
}

// `BAKED_ZONES`, every zone a scenario document shelves that `baked/zones/` holds a cook's copies of, by stem;
// and `SHELVED_ZONES`, the stem of every zone a scenario document shelves, copied or not. `build.rs` finds them
// (M4 R3), so a scenario that shelves a new zone needs only that zone's copies.
include!(concat!(env!("OUT_DIR"), "/baked_zones.rs"));

/// The simulation's copy of the zone whose document's stem is `stem`, if a scenario shelves it and this build
/// holds its copies.
#[must_use]
pub fn baked_zone(stem: &str) -> Option<&'static BakedZone> {
    BAKED_ZONES.iter().find(|baked| baked.stem == stem)
}

/// What the `zone-trip` scenario's shelf holds, by stem, in the order its script's entries name them.
pub const ZONE_TRIP_SHELF: [&str; 2] = ["proving_hub", "proving_ground"];

/// Those zones' rows on the shelf, and the entries the `zone-trip` script makes: each zone's spawners count in
/// the order of their IDs, which `tests/zone_trip.rs` holds to their names.
pub const PROVING_HUB: ZoneId = ZoneId::from_raw(0);
pub const PROVING_GROUND: ZoneId = ZoneId::from_raw(1);
pub const HUB_START: ZoneEntry = ZoneEntry { zone: PROVING_HUB, spawner: 0 };
pub const HUB_FROM_GROUND: ZoneEntry = ZoneEntry { zone: PROVING_HUB, spawner: 1 };
pub const GROUND_START: ZoneEntry = ZoneEntry { zone: PROVING_GROUND, spawner: 3 };

/// What `nav-chase`'s chasers run: an attack they never get near enough to press.
pub(super) const CHASER_MOVES: &str = include_str!("../../../sapphire_moves/test_content/chaser.moves.ron");

/// That document, from the repository's root.
const CHASER_MOVES_PATH: &str = "crates/sapphire_moves/test_content/chaser.moves.ron";

/// Their kind (M3 B3): the brain that chases.
pub(super) const CHASER_ENEMY: &str = include_str!("../../../sapphire_moves/test_content/chaser.enemy.ron");
/// The enemy as a kind of enemy (M3 B3): its brain and phases, and its look.
pub const WARRIOR_ENEMY: &str = include_str!("../../../../content/combat/enemy/warrior.enemy.ron");

/// What the party's tests add to [`TEST_MOVES`]: a swap and three assists.
const PARTY_MOVES: &str = include_str!("../../../sapphire_moves/test_content/party.moves.ron");

use sapphire_simulation::fight::FightSetup;
pub use sapphire_simulation::fight::{FightWorld, PARTY_TUNING, PLAYERS, ScenarioError, WARRIORS};

/// A named starting world.
#[derive(Clone, Copy, Debug)]
pub struct Scenario {
    /// Its name in replay files: see [`super::is_valid_name`].
    pub name: &'static str,
    /// A line on what it holds, for listings.
    pub about: &'static str,
    /// What a new recording starts from. A replay keeps its own copy, so changing this moves
    /// nothing recorded.
    pub config: SimConfig,
    /// The documents its move sets come from, from the repository's root, in the order its setup adds
    /// them, one for each set, so a document a copy is made of is listed again for the copy (M3 B3b):
    /// what live tuning goes by (M2 T2), and what `link watch` watches. A test holds them to what the
    /// setup loads.
    pub documents: &'static [&'static str],
    /// Loads the move sets and spawns the actors.
    pub setup: ScenarioSetup,
    /// The zones code builds that a document naming one in `built` can stand on (M5 B5), by name: what whoever
    /// plays it hands over, since a builder lives in a crate no shipped build links. Empty in [`SCENARIOS`], so a
    /// scenario on a built zone can't start from there, and says so.
    pub zones: ZoneBuilders,
}

/// Zones code builds, by the name a scenario's `built` gives each, with its builder (M5 B5): see
/// [`Scenario::zones`].
pub type ZoneBuilders = &'static [(&'static str, BuildZone)];

/// How a scenario makes its world.
#[derive(Clone, Copy, Debug)]
pub enum ScenarioSetup {
    /// By a function, for a world only code can say.
    Code(fn(&mut Simulation) -> Result<Vec<ActorId>, ScenarioError>),
    /// By what a document says.
    Document(&'static ScenarioDocument),
    /// By what a document says, and then by a function given the document: how a crate that can bind what
    /// gameplay can't see, a script its kinds of enemy name (M3 C2), sets up a document's scenario.
    DocumentAnd(
        &'static ScenarioDocument,
        fn(&ScenarioDocument, &mut Simulation) -> Result<(), ScenarioError>,
    ),
}

impl Scenario {
    /// A new simulation set up as this scenario says, with `config`, and the actors input drives.
    pub fn start(&self, config: SimConfig) -> Result<(Simulation, Vec<ActorId>), ScenarioError> {
        let mut sim = Simulation::new(config);
        let cast = self.set_up(&mut sim)?;
        sim.check_cinematics()?;
        Ok((sim, cast))
    }

    /// What it was written from, if it's a document.
    #[must_use]
    pub const fn document(&self) -> Option<&'static ScenarioDocument> {
        match self.setup {
            ScenarioSetup::Code(_) => None,
            ScenarioSetup::Document(document) | ScenarioSetup::DocumentAnd(document, _) => Some(document),
        }
    }

    /// Loads its move sets and spawns its actors in `sim`, and returns the actors input drives, the player
    /// first, for an [`ActionSource`](super::ActionSource).
    pub fn set_up(&self, sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
        self.set_up_from(sim, &RunStart::default())
    }

    /// Its kinds of enemy, and the sets their fighters play, in the simulations it sets up: what a stage draws
    /// each as (M3 B3b). A scenario of code has none, and its fighters draw as the warrior.
    pub fn kinds_of_enemy(&self) -> Result<Vec<KindOfEnemy>, ScenarioError> {
        self.document().map_or(Ok(Vec::new()), ScenarioDocument::kinds_of_enemy)
    }

    /// The playable kind each of its cast draws as, in cast order (M5 C8): `None` for one that names none. A
    /// scenario of code names none.
    pub fn playable_kinds(&self) -> Result<Vec<Option<KindOfPlayable>>, ScenarioError> {
        self.document().map_or(Ok(Vec::new()), ScenarioDocument::playable_kinds)
    }

    /// [`Self::set_up`], from `start` (M3 G1): a document's first cast member stands at the save's checkpoint,
    /// and the encounters it cleared stay cleared. A scenario made by code refuses a place in a zone.
    pub fn set_up_from(&self, sim: &mut Simulation, start: &RunStart) -> Result<Vec<ActorId>, ScenarioError> {
        let _floats = DefaultFloats::hold();
        match (self.setup, &start.zone) {
            (ScenarioSetup::Code(setup), None) => setup(sim),
            (ScenarioSetup::Code(_), Some(_)) => Err(ScenarioError::Document {
                field: "zone".to_owned(),
                problem: format!("scenario `{}` is made by code, which starts in no zone's place", self.name),
            }),
            (ScenarioSetup::Document(document), _) => document.set_up_from(sim, start, self.zones),
            (ScenarioSetup::DocumentAnd(document, then), _) => {
                let cast = document.set_up_from(sim, start, self.zones)?;
                then(document, sim)?;
                Ok(cast)
            }
        }
    }

    /// The first set that plays the document with this file name, in this scenario's simulations.
    #[must_use]
    pub fn set_of(&self, file_name: &str) -> Option<MoveSetId> {
        self.sets_of(file_name).next()
    }

    /// Every set that plays the document with this file name, in this scenario's simulations: more than
    /// one when a second kind of enemy plays a copy of its moves (M3 B3b). A live edit goes to each.
    pub fn sets_of<'a>(&'a self, file_name: &'a str) -> impl Iterator<Item = MoveSetId> + 'a {
        let named = move |(index, path): (usize, &&str)| {
            (document_file_name(path) == file_name)
                .then(|| u32::try_from(index).ok().map(MoveSetId::from_raw))?
        };
        self.documents.iter().enumerate().filter_map(named)
    }

    /// The zone it stands in, by the stem the app's content finds it by, if it stands in one: the stage
    /// opens that zone around the fight and stands its ground on the zone's colliders.
    #[must_use]
    pub fn zone(&self) -> Option<&'static str> {
        self.document()?.zone_name()
    }

    /// The timelines its runs load, by their documents' IDs, and the ID each has there: a document's
    /// `timelines` (M3 G1). A scenario of code names none.
    pub fn timelines(&self) -> Result<Vec<(AssetId, TimelineId)>, ScenarioError> {
        self.document().map_or(Ok(Vec::new()), ScenarioDocument::timelines_by_id)
    }

    /// The actors a run that meets every fighter its zone's encounters bring needs room for, its cast among
    /// them: a document's [`ScenarioReads::room_for_everyone`] (M3 G1c). `None` for a scenario of code.
    pub fn room_for_everyone(&self) -> Result<Option<usize>, ScenarioError> {
        self.document().map(|document| document.room_for_everyone(self.zones)).transpose()
    }

    /// The dialogues its runs load, by their documents' IDs, and the ID each has there: a document's
    /// `dialogues` (M3 G1). A scenario of code names none.
    pub fn dialogues(&self) -> Result<Vec<(AssetId, DialogueId)>, ScenarioError> {
        self.document().map_or(Ok(Vec::new()), ScenarioDocument::dialogues_by_id)
    }
}

/// A document's file name, from its path from the repository's root: what a push names it by.
#[must_use]
pub fn document_file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A second side of warriors in `arena-skirmish`, who fight the first as readily as the player.
pub const RIVALS: Faction = Faction::new(3).expect("a faction's number");

/// The scenarios that need code: a setup adds a system, or computes who stands where. The rest are documents
/// ([`document`](super::document)), and a new one should be.
const CODE_SCENARIOS: &[Scenario] = &[
    Scenario {
        name: "melee",
        about: "three characters on flat ground within reach of each other on the test moves, warps aimed round \
                the ring, and buttons that slow clocks and spawn actors",
        config: SimConfig {
            seed: 7,
            max_actors: 16,
            step_budget: BUDGET_DESKTOP_LOW,
            physics_budget: PHYSICS_BUDGET_DESKTOP_LOW,
        },
        documents: &[TEST_MOVES_PATH],
        setup: ScenarioSetup::Code(melee),
        zones: &[],
    },
    Scenario {
        name: "duel",
        about: "a player and an opponent on flat ground and the test moves, 4 m apart and facing, each aiming \
                warps at the other",
        config: SimConfig {
            seed: 7,
            max_actors: 2,
            step_budget: BUDGET_DESKTOP_LOW,
            physics_budget: PHYSICS_BUDGET_DESKTOP_LOW,
        },
        documents: &[TEST_MOVES_PATH],
        setup: ScenarioSetup::Code(duel),
        zones: &[],
    },
    Scenario {
        name: "nav-chase",
        about: "the arena's square on its real navmesh: input drives the player, and 64 brains chase them, \
                on the budget of 1024 nodes a tick, through the stick and the controller, keeping apart",
        config: SimConfig {
            seed: 11,
            max_actors: 1 + super::chase::CHASERS as u32,
            step_budget: BUDGET_DESKTOP_LOW,
            physics_budget: PHYSICS_BUDGET_DESKTOP_LOW,
        },
        documents: &[TEST_MOVES_PATH, CHASER_MOVES_PATH],
        setup: ScenarioSetup::Code(super::chase::nav_chase),
        zones: &[],
    },
    Scenario {
        name: "crowd-15",
        about: "`nav-chase` with 14 chasers: 15 characters on the arena's square, for the animation bench's row \
                at 15 (M5 C1)",
        config: SimConfig {
            seed: 11,
            max_actors: super::chase::CROWDS[0] as u32,
            step_budget: BUDGET_DESKTOP_LOW,
            physics_budget: PHYSICS_BUDGET_DESKTOP_LOW,
        },
        documents: &[TEST_MOVES_PATH, CHASER_MOVES_PATH],
        setup: ScenarioSetup::Code(super::chase::crowd_15),
        zones: &[],
    },
    Scenario {
        name: "crowd-60",
        about: "`nav-chase` with 59 chasers: 60 characters on the arena's square, for the animation bench's row \
                at 60 (M5 C1)",
        config: SimConfig {
            seed: 11,
            max_actors: super::chase::CROWDS[1] as u32,
            step_budget: BUDGET_DESKTOP_LOW,
            physics_budget: PHYSICS_BUDGET_DESKTOP_LOW,
        },
        documents: &[TEST_MOVES_PATH, CHASER_MOVES_PATH],
        setup: ScenarioSetup::Code(super::chase::crowd_60),
        zones: &[],
    },
    Scenario {
        name: "nav-patrol",
        about: "the arena's square on its real navmesh: input drives the player, and two real warriors walk \
                the document's patrols until they notice them, fight, and go back when they've lost them",
        config: SimConfig {
            seed: 13,
            max_actors: 1 + super::chase::GUARDS as u32,
            step_budget: BUDGET_DESKTOP_LOW,
            physics_budget: PHYSICS_BUDGET_DESKTOP_LOW,
        },
        documents: &[PLAYER_MOVES_PATH, WARRIOR_MOVES_PATH],
        setup: ScenarioSetup::Code(super::chase::nav_patrol),
        zones: &[],
    },
    Scenario {
        name: "timelines",
        about: "`duel`, with a synthetic cinematic and a synthetic cutscene loaded, for the scripts that hold a \
                skip to the same checksums as a watch",
        config: SimConfig {
            seed: 7,
            max_actors: 2,
            step_budget: BUDGET_DESKTOP_LOW,
            physics_budget: PHYSICS_BUDGET_DESKTOP_LOW,
        },
        documents: &[TEST_MOVES_PATH],
        setup: ScenarioSetup::Code(timelines),
        zones: &[],
    },
    Scenario {
        name: "zone-trip",
        about: "`arena-fight`, with the proving hub and the proving ground on the shelf: the warrior stays behind \
                at the first entry, and the player goes on alone",
        config: SimConfig {
            seed: 7,
            max_actors: 8,
            step_budget: BUDGET_DESKTOP_LOW,
            physics_budget: PHYSICS_BUDGET_DESKTOP_LOW,
        },
        documents: &[PLAYER_MOVES_PATH, WARRIOR_MOVES_PATH],
        setup: ScenarioSetup::Code(zone_trip),
        zones: &[],
    },
    Scenario {
        name: "prop-yard",
        about: "a player on the test moves among crates and barrels in the proving hub, light ones to kick, heavy \
                ones to push, climb and knock over, with the proving ground to go to, and a button that slows the \
                world",
        config: SimConfig {
            seed: 7,
            max_actors: 8,
            step_budget: BUDGET_DESKTOP_LOW,
            physics_budget: PHYSICS_BUDGET_DESKTOP_LOW,
        },
        documents: &[TEST_MOVES_PATH],
        setup: ScenarioSetup::Code(prop_yard),
        zones: &[],
    },
];

/// The scenario documents this build holds, read. A bad one stops here, naming itself and the field.
static DOCUMENTS: LazyLock<Vec<(&'static str, ScenarioDocument)>> = LazyLock::new(super::document::read_all);

/// Each document's move sets' paths, for [`Scenario::documents`].
static DOCUMENT_PATHS: LazyLock<Vec<Vec<&'static str>>> = LazyLock::new(|| {
    let paths = |(name, document): &'static (&str, ScenarioDocument)| {
        document
            .set_documents()
            .unwrap_or_else(|error| panic!("content/scenarios/{name}.scenario.ron: {error}"))
    };
    DOCUMENTS.iter().map(paths).collect()
});

/// Every scenario: those that take code, then the documents by name. None hands a zone code builds its
/// builder over: a caller that has one maps it in (M5 B5), as the replay runner and a development build's fight do.
pub static SCENARIOS: LazyLock<Vec<Scenario>> = LazyLock::new(|| {
    let documents = DOCUMENTS.iter().zip(DOCUMENT_PATHS.iter()).map(|((name, document), paths)| Scenario {
        name,
        about: &document.about,
        config: document.config(),
        documents: paths,
        setup: ScenarioSetup::Document(document),
        zones: &[],
    });
    CODE_SCENARIOS.iter().copied().chain(documents).collect()
});

/// [`SCENARIOS`] with the benchmark zones' builders, as the replay runner holds them (M5 B5): what the tests
/// that set every scenario up walk.
#[cfg(test)]
pub(crate) static WITH_ZONES: LazyLock<Vec<Scenario>> = LazyLock::new(|| {
    SCENARIOS.iter().map(|scenario| Scenario { zones: sapphire_synthetic_zone::ZONES, ..*scenario }).collect()
});

/// The scenario named `name`, among `scenarios`.
#[must_use]
pub fn find_scenario<'a>(scenarios: &'a [Scenario], name: &str) -> Option<&'a Scenario> {
    scenarios.iter().find(|scenario| scenario.name == name)
}

/// The test content's moves: a three-hit string, a dash attack, a dodge and a skill.
pub fn test_moves() -> Result<MoveSet, MoveSetError> {
    MoveSetDocument::parse(TEST_MOVES)?.compile()
}

/// The real enemy's moves and fighter: `content/combat/enemy/warrior.moves.ron`.
pub fn warrior_moves() -> Result<MoveSet, MoveSetError> {
    MoveSetDocument::parse(WARRIOR_MOVES)?.compile()
}

/// The real enemy as a kind of enemy, compiled against its moves: `content/combat/enemy/warrior.enemy.ron`.
pub fn warrior_enemy() -> Result<Enemy, ScenarioError> {
    Ok(EnemyDocument::parse(WARRIOR_ENEMY)?.compile(&MoveSetDocument::parse(WARRIOR_MOVES)?)?)
}

/// Loads the warrior's moves into `sim` as a kind of enemy, between steps: what a fighter given a brain on
/// them fights with.
pub fn add_warrior(sim: &mut Simulation) -> Result<MoveSetId, ScenarioError> {
    let set = sim.add_move_set(warrior_moves()?);
    sim.add_enemy(set, warrior_enemy()?.mind)?;
    Ok(set)
}

/// The player's moves, from the simulation's cooked copy of them.
pub fn player_moves() -> Result<MoveSet, MoveSetError> {
    super::document::baked_moves("player").expect("`arena-fight` names them, so this build holds them")
}

/// Each [`party_document`] member's health: little enough that a test's fight reaches a defeat soon, and
/// different, so the three can't stand in for each other in a checksum.
const PARTY_HEALTH: [u32; PARTY_SLOTS] = [60, 90, 120];

/// A party member who differs from the others, for tests and benches, where identical members would hide an
/// order leak: the test content, with `party.moves.ron`'s swap, its assist as that member's `swap_in`,
/// and its own health. No scenario plays these, because a scenario's sets are each one document (M2 T2).
pub fn party_document(member: usize) -> Result<MoveSetDocument, MoveSetError> {
    let mut document = MoveSetDocument::parse(TEST_MOVES)?;
    let party = MoveSetDocument::parse(PARTY_MOVES)?;
    document.intents.extend(party.intents);
    let mut assist = party.moves[member % PARTY_SLOTS].clone();
    assist.name = "swap_in".to_owned();
    document.moves.push(assist);
    if let Some(fighter) = &mut document.fighter {
        fighter.health = PARTY_HEALTH[member % PARTY_SLOTS];
    }
    Ok(document)
}

/// A [`party_document`] member's moves.
pub fn party_moves(member: usize) -> Result<MoveSet, MoveSetError> {
    party_document(member)?.compile()
}

/// Steps a [`Buttons::ULTIMATE`] press slows the world for, in [`melee`], and to how many thousandths.
const MELEE_SLOW_STEPS: u16 = 45;
const MELEE_SLOW_PER_MILLE: u32 = 200;

/// The first three actors' buttons that do what no move in the test content does yet: [`Buttons::SWAP`]
/// toggles slowing the actor, [`Buttons::ULTIMATE`] slows the world for a while, as a perfect dodge
/// does, and [`Buttons::JUMP`] jumps and spawns another actor at a random yaw, which plays a skill and
/// leaves, with no capsule, as what a fight spawns that isn't a body has none. Hits freeze clocks on
/// their own.
pub fn melee_buttons(
    table: Res<'_, ActorTable>,
    mut requests: ResMut<'_, ActorRequests>,
    mut rng: ResMut<'_, SimRng>,
    mut slow: ResMut<'_, SlowMotion>,
    mut actors: Query<'_, '_, (&Controls, &mut EntityClock, &mut MoveRunner, &ActorTransform)>,
) {
    for (id, entity) in table.iter() {
        let Ok((controls, mut clock, mut runner, transform)) = actors.get_mut(entity) else { continue };
        // Actors past the first three are the ones spawned here.
        if id.raw() > 3 {
            if runner.started() == 0 {
                runner.force(Name::new("skill"));
            } else if !runner.is_running() {
                requests.despawn(id, &table);
            }
            continue;
        }
        let pressed = controls.pressed();
        if pressed.contains(Buttons::SWAP) && clock.0.remove_source(ScaleSource::Gameplay) == 0 {
            // Toggled, so the stack never fills.
            let _ = clock.0.push_scale(ScaleSource::Gameplay, 500);
        }
        if pressed.contains(Buttons::ULTIMATE) {
            slow.request(MELEE_SLOW_PER_MILLE, MELEE_SLOW_STEPS);
        }
        if pressed.contains(Buttons::JUMP) {
            let yaw = rng.0.unit_f32() * std::f32::consts::TAU;
            // A full pool refuses and counts it.
            let spawn = ActorSpawn {
                position: transform.position,
                yaw,
                moves: runner.set(),
                controller: None,
                ..ActorSpawn::default()
            };
            let _ = requests.spawn(spawn);
        }
    }
}

/// Each of `cast` aims its warps at the next, round the ring.
fn aim_round(sim: &mut Simulation, cast: &[ActorId]) {
    for (index, &actor) in cast.iter().enumerate() {
        sim.set_warp_target(actor, WarpTarget::Actor(cast[(index + 1) % cast.len()]));
    }
}

/// Flat ground for the test fights, 400 m across with its top at y = 0, and a profile of default tuning
/// for everyone on it. M2 O5's arena is the real stage.
fn flat_ground(sim: &mut Simulation) -> Result<ProfileId, ScenarioError> {
    let floor = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(200.0, 0.5, 200.0) }),
        pose: Pose::at(Vec3::new(0.0, -0.5, 0.0)),
        memberships: Group::World.mask(),
    };
    sim.set_physics_world(PhysicsWorld::new(vec![floor], sim.body_capacity())?)?;
    Ok(sim.add_controller_profile(&ControllerProfile::default())?)
}

/// Adds [`melee_buttons`] to `sim`, after the hits and perfect dodges of [`crate::CombatSet::Resolve`]: it forces a
/// skill on an actor it spawned, as a hit can force a reaction, and so the later of the two is the one an
/// actor plays. Without the order, which was later fell to how the schedule happened to sort them, and a
/// new set of systems elsewhere (M3 Q3b's) or a body attached could swap them.
pub fn add_melee_buttons(sim: &mut Simulation) {
    sim.add_after_dodges(melee_buttons);
}

/// Three characters that stand apart and turned differently, with [`melee_buttons`]: everything a step
/// can do to a move, on one world.
pub fn melee(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    let controller = Some(flat_ground(sim)?);
    let moves = sim.add_move_set(test_moves()?);
    add_melee_buttons(sim);
    let mut cast = Vec::with_capacity(3);
    for x in [-2.0, 0.0, 2.0] {
        cast.push(sim.spawn(ActorSpawn {
            position: Vec3::new(x, 0.0, 0.0),
            yaw: x * 0.5,
            moves: Some(moves),
            controller,
            ..ActorSpawn::default()
        })?);
    }
    aim_round(sim, &cast);
    Ok(cast)
}

/// A player at the origin and an opponent 4 m ahead of it, facing it: the string, its cancels and the
/// dash attack as a fight has them.
pub fn duel(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    duel_on(sim, test_moves()?)
}

/// [`duel`], with `set` for the test moves.
pub(super) fn duel_on(sim: &mut Simulation, set: MoveSet) -> Result<Vec<ActorId>, ScenarioError> {
    let controller = Some(flat_ground(sim)?);
    let moves = sim.add_move_set(set);
    let player = sim.spawn(ActorSpawn {
        position: Vec3::ZERO,
        yaw: 0.0,
        moves: Some(moves),
        controller,
        ..ActorSpawn::default()
    })?;
    let opponent = sim.spawn(ActorSpawn {
        position: Vec3::new(0.0, 0.0, 4.0),
        yaw: std::f32::consts::PI,
        moves: Some(moves),
        controller,
        ..ActorSpawn::default()
    })?;
    let cast = vec![player, opponent];
    aim_round(sim, &cast);
    Ok(cast)
}

/// [`duel`], with the synthetic timelines loaded: first the cinematic, then the cutscene. Their simulation
/// halves are decimal text cooked to whole numbers, so they come out the same on every architecture.
pub fn timelines(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    for document in [CINEMATIC_DOCUMENT, CUTSCENE_DOCUMENT] {
        let timeline = TimelineDocument::from_ron(document)?.cook()?;
        sim.add_timeline(timeline.simulation)?;
    }
    duel(sim)
}

/// Immutable inputs for repeated arena fights. Each start builds a fresh simulation and collision
/// world; preparation belongs to the combat session, so a restart never reparses its built-in content.
pub struct PreparedFight {
    player: MoveSet,
    /// The cinematics `player` and `warrior` name, which a start on them loads.
    cinematics: Vec<Cinematic>,
    warrior: MoveSet,
    /// The warrior as a kind of enemy (M3 B3): its brains and phases, given its set at each start.
    warrior_mind: EnemyMind,
    colliders: AlignedVec,
    spawns: crate::arena::ArenaSpawns,
    party: bool,
}

impl PreparedFight {
    pub fn new(party: bool) -> Result<Self, ScenarioError> {
        let _floats = DefaultFloats::hold();
        let (player, warrior) = (player_moves()?, warrior_moves()?);
        Ok(Self {
            cinematics: cinematics_of([(PLAYER_MOVES_PATH, &player), (WARRIOR_MOVES_PATH, &warrior)])?,
            player,
            warrior,
            warrior_mind: warrior_enemy()?.mind,
            colliders: crate::arena::cooked_colliders()?,
            spawns: crate::arena::spawns(),
            party,
        })
    }

    /// Starts at revision zero of the latest edits, before spawning or drawing a brain's first wait.
    pub fn start(
        &self,
        config: SimConfig,
        live: &super::LiveMoves,
    ) -> Result<(Simulation, Vec<ActorId>), ScenarioError> {
        let _floats = DefaultFloats::hold();
        let (sim, cast) = self.inputs(live)?.start(config)?;
        Ok((sim, cast.to_vec()))
    }

    fn inputs(&self, live: &super::LiveMoves) -> Result<FightSetup<'_>, ScenarioError> {
        let (edited_player, edited_warrior) = (
            live.latest(document_file_name(PLAYER_MOVES_PATH)),
            live.latest(document_file_name(WARRIOR_MOVES_PATH)),
        );
        let (player, warrior) =
            (edited_player.unwrap_or(&self.player), edited_warrior.unwrap_or(&self.warrior));
        // An edit can name a cinematic the sets this was prepared with don't, so an edited fight reads them again.
        let cinematics = if edited_player.is_some() || edited_warrior.is_some() {
            std::borrow::Cow::Owned(cinematics_of([
                (PLAYER_MOVES_PATH, player),
                (WARRIOR_MOVES_PATH, warrior),
            ])?)
        } else {
            std::borrow::Cow::Borrowed(self.cinematics.as_slice())
        };
        let spawns = &self.spawns;
        Ok(FightSetup {
            colliders: &self.colliders,
            cinematics,
            tuning: live.tuning,
            player: player.clone(),
            warrior: warrior.clone(),
            mind: self.warrior_mind.clone(),
            controller: crate::arena::profile(),
            party: self.party,
            player_start: Place { position: spawns.player.position(), yaw: spawns.player.yaw() },
            enemy_start: Place { position: spawns.enemy.position(), yaw: spawns.enemy.yaw() },
        })
    }
}

impl PreparedFight {
    /// Retains immutable inputs as above, and seals the built-in world's mutation boundary so reset
    /// can preserve capacities without retaining gameplay state.
    pub fn start_resettable(
        &self,
        config: SimConfig,
        live: &super::LiveMoves,
    ) -> Result<FightWorld, ScenarioError> {
        self.start_resettable_with_setup(config, live, |_, _| Ok(()))
    }

    /// Configures the new tick-zero arena before sealing its resettable mutation boundary.
    pub fn start_resettable_with_setup(
        &self,
        config: SimConfig,
        live: &super::LiveMoves,
        setup: impl FnOnce(&mut Simulation, &[ActorId]) -> Result<(), ScenarioError>,
    ) -> Result<FightWorld, ScenarioError> {
        let _floats = DefaultFloats::hold();
        FightWorld::start(config, self.inputs(live)?, setup)
    }
}

/// A fight, as `arena-fight`'s document says it: for a test that wants one with something of its own added
/// to it, by a setup of its own.
pub fn arena_fight(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    find_scenario(&SCENARIOS, "arena-fight").expect("this build holds its document").set_up(sim)
}

/// [`arena_fight`], with [`ZONE_TRIP_SHELF`]'s zones on the shelf, in that order.
///
/// **Copies, as the arena's navmesh and the player's moves are:** a replay needs no assets, so the simulation
/// keeps what a cook made of each, and `tools/sapphire_pipeline/tests/zone_baked.rs` holds those to the
/// documents. A row's digest is what a show beside a run holds the pack's own zone to.
pub fn zone_trip(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    let cast = arena_fight(sim)?;
    shelve_the_trip(sim, "zone-trip")?;
    Ok(cast)
}

fn shelve_the_trip(sim: &mut Simulation, scenario: &str) -> Result<(), ScenarioError> {
    for stem in ZONE_TRIP_SHELF {
        let baked = baked_zone(stem).ok_or_else(|| ScenarioError::Document {
            field: scenario.to_owned(),
            problem: format!("no scenario document shelves `{stem}`, so this build keeps no copy of it"),
        })?;
        sim.add_zone(baked.load()?)?;
    }
    Ok(())
}

/// Steps a [`Buttons::SWAP`] press slows the world for, in [`prop_yard`], and to how many thousandths.
const YARD_SLOW_STEPS: u16 = 60;
const YARD_SLOW_PER_MILLE: u32 = 200;

/// Any actor's [`Buttons::SWAP`] slows the world for a while, as a perfect dodge does.
fn slow_the_yard(actors: Query<'_, '_, &Controls>, mut slow: ResMut<'_, SlowMotion>) {
    if actors.iter().any(|controls| controls.pressed().contains(Buttons::SWAP)) {
        slow.request(YARD_SLOW_PER_MILLE, YARD_SLOW_STEPS);
    }
}

/// Which of [`prop_yard`]'s props are what, by their place in [`Simulation::props`] in the hub, where none ever goes:
/// crates and barrels of 3 kg that are kicked aside.
pub const YARD_LIGHT: std::ops::Range<usize> = 0..6;
/// A stack of four crates of 15 kg, the lowest first.
pub const YARD_STACK: std::ops::Range<usize> = 6..10;
/// A crate of 60 kg, the one of 20 kg it's pushed into, one of 300 kg, and a step up beside it.
pub const YARD_PUSHED: usize = 10;
pub const YARD_BESIDE: usize = 11;
pub const YARD_BLOCK: usize = 12;
pub const YARD_STEP: usize = 13;

/// A player in the proving hub among props (M7 D3b), and the proving ground on the shelf with one of its own.
/// `content/inputs/prop-yard.inputs.ron` walks it.
pub fn prop_yard(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    let controller = Some(flat_ground(sim)?);
    let moves = sim.add_move_set(test_moves()?);
    sim.add_after_dodges(slow_the_yard);
    // The ground has a fight in it, which the walk stays clear of, and which names a kind of enemy.
    let kind = EnemyDocument::parse(TEST_ENEMY)?.compile(&MoveSetDocument::parse(TEST_MOVES)?)?;
    sim.add_enemy(moves, kind.mind)?;
    sim.set_zone_cast(ZoneCast { moves: &[("warrior", moves)], controller });
    shelve_the_trip(sim, "prop-yard")?;

    let cube = |size: f32| Shape::Box { half_extents: Vec3::splat(size * 0.5) };
    let barrel = Shape::Capsule { half_height: 0.15, radius: 0.2 };
    let mut added = 0;
    let mut hub = |place: usize, shape: Shape, at: Vec3, mass: f32, light: bool| {
        debug_assert_eq!(place, added, "they go in in order");
        added += 1;
        sim.add_prop_in(PROVING_HUB, &PropDesc { light, ..PropDesc::new(shape, at, mass) })
    };
    // Two abreast, a barrel in each pair, on the way north from the hub's start.
    for place in YARD_LIGHT {
        let (row, side) = (place / 2, place % 2);
        let (shape, middle) = if (row + side) % 2 == 0 { (cube(0.4), 0.2) } else { (barrel, 0.35) };
        hub(place, shape, Vec3::new(side as f32 * 0.5 - 0.2, middle, 2.0 + row as f32), 3.0, true)?;
    }
    for place in YARD_STACK {
        let level = (place - YARD_STACK.start) as f32;
        hub(place, cube(0.5), Vec3::new(4.0, 0.25 + 0.5 * level, 9.0), 15.0, false)?;
    }
    hub(YARD_PUSHED, cube(0.8), Vec3::new(-2.0, 0.4, 9.0), 60.0, false)?;
    hub(YARD_BESIDE, cube(0.8), Vec3::new(-3.5, 0.4, 9.0), 20.0, false)?;
    let block = Shape::Box { half_extents: Vec3::new(0.5, 0.25, 0.5) };
    hub(YARD_BLOCK, block, Vec3::new(0.0, 0.25, 14.0), 300.0, false)?;
    // A profile steps up 0.3 m.
    let step = Shape::Box { half_extents: Vec3::new(0.5, 0.125, 0.5) };
    hub(YARD_STEP, step, Vec3::new(0.0, 0.125, 13.0), 300.0, false)?;
    // North of where the player comes in, `GROUND_START`.
    let there = PropDesc::new(cube(0.8), Vec3::new(1.0, 0.4, 2.6), 60.0);
    sim.add_prop_in(PROVING_GROUND, &there)?;

    let player = sim.spawn(ActorSpawn { moves: Some(moves), controller, ..ActorSpawn::default() })?;
    sim.enter_zone(HUB_START, player).expect("the hub is on the shelf, and the player just spawned");
    Ok(vec![player])
}

#[cfg(test)]
mod tests {
    use super::super::is_valid_name;
    use super::*;

    /// A zone without terrain has no heights for ground polygons, so its load refuses a navmesh with any, as
    /// `Simulation::set_navigation` does, rather than stand them on their planes (M6 W12c).
    #[test]
    fn a_zone_without_terrain_refuses_a_navmesh_with_ground_polygons() {
        use sapphire_navmesh::{NO_NEIGHBOUR, NavMesh};
        let baked = BAKED_ZONES.first().expect("a baked zone");
        baked.load().expect("its own navmesh loads");
        let mut mesh =
            NavMesh { cell_size: 1.0, cell_height: 1.0, polygon_starts: vec![0, 4], ..NavMesh::default() };
        mesh.vertices.extend([[0, 0, 8], [0, 0, 18], [10, 0, 18], [10, 0, 8]]);
        mesh.corners.extend([0, 1, 2, 3]);
        mesh.neighbours.extend([NO_NEIGHBOUR; 4]);
        mesh.set_ground(0, true);
        let navmesh: &'static [u8] =
            Box::leak(mesh.to_cooked().expect("writes").into_vec().into_boxed_slice());
        let refused = BakedZone { navmesh, ..*baked }.load().expect_err("no heights for its ground");
        assert!(format!("{refused:?}").contains("GroundHeights { ground: 1 }"), "{refused:?}");
    }

    /// Only a scenario's document gives a kind its moves that catch (M7 I6). What sets one up in code takes its mind
    /// alone, so a kind that code names and that came to have any would stand there without them, and say nothing.
    #[test]
    fn no_kind_that_code_sets_up_has_a_move_that_catches() {
        for text in [WARRIOR_ENEMY, CHASER_ENEMY, TEST_ENEMY] {
            let kind = EnemyDocument::parse(text).expect("reads");
            assert!(kind.grabs.is_empty(), "{}: give `Simulation::set_grabs` its rows too", kind.name);
        }
    }

    #[test]
    fn prepared_and_document_starts_take_the_same_tuning_and_cinematics() {
        let prepared = PreparedFight::new(false).unwrap();
        let scenario = find_scenario(&SCENARIOS, "arena-fight").unwrap();
        let mut live = super::super::LiveMoves::default();
        let mut fight = prepared.start_resettable(scenario.config, &live).unwrap();
        let mut aim = fight.targeting();
        aim.touch.range += 3.0;
        aim.touch.keep_range += 3.0;
        live.set_targeting(aim);
        let mut body = fight.body_tuning();
        body.look.rate += 0.5;
        live.set_bodies(body);
        let (tuned, _) = prepared.start(scenario.config, &live).unwrap();
        assert_eq!(
            (tuned.targeting().touch.range, tuned.body_tuning().look.rate),
            (aim.touch.range, body.look.rate)
        );

        let mut document =
            MoveSetDocument::parse(include_str!("../../../../content/combat/player/player.moves.ron"))
                .unwrap();
        for mv in &mut document.moves {
            mv.cinematic = None;
        }
        live.remember(
            document_file_name(PLAYER_MOVES_PATH),
            document.compile_over(&prepared.player).unwrap(),
        );
        let (played, _) = live.start(scenario, scenario.config).unwrap();
        assert_eq!(played.timeline_presentations().count(), 0);

        document.moves[0].cinematic = Some("missing".into());
        let edit = document.compile_over(&prepared.player).unwrap();
        fight.step(&crate::TickActions::NEUTRAL);
        fight.tune_move_set(MoveSetId::from_raw(0), edit).unwrap();
        let before = fight.checksum();
        assert!(fight.restart().is_err());
        assert_eq!(fight.checksum(), before);
    }

    #[test]
    fn restart_restores_configured_transforms_without_rounding_the_yaw() {
        let scenario = find_scenario(&SCENARIOS, "arena-fight").unwrap();
        let start = Place { position: Vec3::new(3.0, 0.0, -2.0), yaw: 0.81 };
        let mut world = PreparedFight::new(false)
            .unwrap()
            .start_resettable_with_setup(scenario.config, &super::super::LiveMoves::default(), |sim, cast| {
                sim.teleport(cast[0], start).unwrap();
                Ok(())
            })
            .unwrap();
        let places = |world: &FightWorld| {
            world
                .cast()
                .iter()
                .map(|&id| {
                    let actor = world.actor(id).unwrap();
                    Place { position: actor.position, yaw: actor.yaw }
                })
                .collect::<Vec<_>>()
        };
        let initial = places(&world);
        assert_eq!(initial[0], start);
        world.restart().unwrap();
        assert_eq!(places(&world), initial);
    }

    #[test]
    fn resettable_setup_refuses_a_replaced_cast() {
        let prepared = PreparedFight::new(false).unwrap();
        let result = prepared.start_resettable_with_setup(
            SimConfig::default(),
            &super::super::LiveMoves::default(),
            |sim, cast| {
                assert!(sim.despawn(cast[0]));
                sim.spawn(ActorSpawn::default())?;
                Ok(())
            },
        );
        assert!(matches!(result, Err(ScenarioError::RuntimeProfiles(_))));
    }

    #[test]
    fn resettable_setup_refuses_navigation_outside_a_zone() {
        let prepared = PreparedFight::new(false).unwrap();
        let result = prepared.start_resettable_with_setup(
            SimConfig::default(),
            &super::super::LiveMoves::default(),
            |sim, _| {
                sim.set_navigation(&crate::arena::cooked_navmesh())?;
                Ok(())
            },
        );
        assert!(matches!(result, Err(ScenarioError::RuntimeProfiles(_))));
    }

    #[test]
    fn resettable_setup_refuses_scripts() {
        let prepared = PreparedFight::new(false).unwrap();
        let result = prepared.start_resettable_with_setup(
            SimConfig::default(),
            &super::super::LiveMoves::default(),
            |sim, _| {
                sim.enable_scripts();
                Ok(())
            },
        );
        assert!(matches!(result, Err(ScenarioError::RuntimeProfiles(_))));
    }

    #[test]
    fn restart_restores_the_flags_present_at_the_end_of_setup() {
        let prepared = PreparedFight::new(false).unwrap();
        let scenario = find_scenario(&SCENARIOS, "arena-fight").unwrap();
        let first = Name::new("first");
        let later = Name::new("later");
        let mut world = prepared
            .start_resettable_with_setup(scenario.config, &super::super::LiveMoves::default(), |sim, _| {
                sim.start_with_flags(&[(first, 2)]).unwrap();
                sim.add_combat_system(
                    crate::CombatSet::Resolve,
                    move |mut flags: ResMut<'_, crate::Flags>| {
                        flags.set(first, 3);
                        flags.set(later, 4);
                    },
                );
                Ok(())
            })
            .unwrap();
        world.step(&crate::TickActions::NEUTRAL);
        assert_eq!(world.flags().get(first), 3);
        assert_eq!(world.flags().get(later), 4);
        world.restart().unwrap();
        assert!(world.flags().iter().eq([(first, 2)]));
    }

    #[test]
    fn reset_preflights_party_edits_and_restarts_from_the_latest_valid_revisions() {
        let prepared = PreparedFight::new(true).expect("prepares");
        let scenario = find_scenario(&SCENARIOS, "party").expect("listed");
        let mut live = super::super::LiveMoves::default();
        let mut world = prepared.start_resettable(scenario.config, &live).expect("starts");
        for tick in 0..120 {
            let actions =
                super::super::find_script("fight-back").expect("listed").actions(tick, world.cast());
            world.step(&actions);
        }
        let running_player = player_moves().expect("loads");
        // Removing an assist is supported live; forming the next party must still refuse it.
        let mut document =
            MoveSetDocument::parse(include_str!("../../../../content/combat/player/player.moves.ron"))
                .expect("parses");
        document.moves.retain(|mv| mv.name != "swap_in");
        let no_assist = document.compile_over(&running_player).expect("compiles without the assist");
        assert!(matches!(
            world.tune_move_set(MoveSetId::from_raw(0), no_assist),
            Some(crate::Tuned::Replaced { .. })
        ));
        let before = world.checksum();
        let tick = world.tick();
        assert!(matches!(world.restart(), Err(ScenarioError::Party(crate::PartyError::NoSwapInMove { .. }))));
        assert_eq!(world.checksum(), before, "failed restart is atomic");
        assert_eq!(world.tick(), tick);

        // Its brain is its kind of enemy's (M3 B3), so the edit is of a move.
        let mut warrior = MoveSetDocument::parse(WARRIOR_MOVES).expect("parses");
        warrior.moves[0].recovery += 1;
        let warrior = warrior.compile().expect("compiles");
        world.tune_move_set(MoveSetId::from_raw(1), warrior.clone()).expect("warrior's set");
        live.remember("warrior.moves.ron", warrior);
        let player = player_moves().expect("loads");
        world.tune_move_set(MoveSetId::from_raw(0), player).expect("restored player's set");
        world.restart().expect("the repair is taken");
        let (mut fresh, cast) = live.start(scenario, scenario.config).expect("independent fresh setup");
        for tick in 0..300 {
            assert_eq!(world.checksum(), fresh.checksum(), "tick={tick}");
            let actions = super::super::find_script("fight-back").expect("listed").actions(tick, &cast);
            world.step(&actions);
            fresh.step(&actions);
        }
        world.restart().expect("starts over again");
        let (fresh, _) = live.start(scenario, scenario.config).expect("fresh");
        assert_eq!(world.checksum(), fresh.checksum());
        assert_eq!(world.move_library().current_revision(MoveSetId::from_raw(0)), Some(0));
        assert_eq!(world.move_library().current_revision(MoveSetId::from_raw(1)), Some(0));
    }

    #[test]
    fn prepared_fights_make_independent_worlds_on_the_latest_edits() {
        for (name, party) in [("arena-fight", false), ("party", true)] {
            let scenario = find_scenario(&SCENARIOS, name).expect("listed");
            let prepared = PreparedFight::new(party).expect("prepares");
            let mut live = super::super::LiveMoves::default();
            for edited in [false, true] {
                if edited {
                    // A brain is its kind of enemy's (M3 B3), so the edit is of a move's timing.
                    let mut document = MoveSetDocument::parse(WARRIOR_MOVES).expect("parses");
                    document.moves[0].recovery += 2;
                    live.remember("warrior.moves.ron", document.compile().expect("compiles"));
                }
                let (mut expected, cast) = live.start(scenario, scenario.config).expect("fresh setup");
                let (mut actual, prepared_cast) = prepared.start(scenario.config, &live).expect("starts");
                assert_eq!(prepared_cast, cast);
                for tick in 0..300 {
                    assert_eq!(actual.checksum(), expected.checksum(), "{name} edited={edited} tick={tick}");
                    let actions =
                        super::super::find_script("fight-back").expect("listed").actions(tick, &cast);
                    expected.step(&actions);
                    actual.step(&actions);
                }
                let (again, _) = prepared.start(scenario.config, &live).expect("starts again");
                let (fresh, _) = live.start(scenario, scenario.config).expect("fresh setup");
                assert_eq!(again.tick(), 0);
                assert_eq!(
                    again.checksum(),
                    fresh.checksum(),
                    "the previous mutable world carries nothing over"
                );
            }
        }
    }

    #[test]
    fn every_scenario_has_a_good_unique_name_and_sets_up_from_its_own_config() {
        for (index, scenario) in WITH_ZONES.iter().enumerate() {
            assert!(is_valid_name(scenario.name), "{}", scenario.name);
            assert!(!scenario.about.is_empty(), "{}", scenario.name);
            let found = find_scenario(&WITH_ZONES, scenario.name).expect("listed");
            assert!(std::ptr::eq(found, &WITH_ZONES[index]), "{} is listed twice", scenario.name);
            let (sim, cast) = scenario.start(scenario.config).expect("sets up");
            assert_eq!(sim.tick(), 0);
            assert!(!cast.is_empty(), "{} has no one for input to drive", scenario.name);
        }
        assert!(find_scenario(&WITH_ZONES, "no-such-scenario").is_none());
    }

    /// A fight stands on the ground: every one of its cast has a capsule, and lands on its first tick where it
    /// was put, on the arena's floor or a zone's spawner or checkpoint, which may be up on something: a start at
    /// the proving ground's platform (M3 B4), or the ward's terrace, 1.2 m up.
    #[test]
    fn the_fights_stand_on_the_ground() {
        for scenario in WITH_ZONES.iter() {
            let (mut sim, cast) = scenario.start(scenario.config).expect("sets up");
            let put: Vec<_> = cast.iter().map(|&actor| sim.actor(actor).expect("there").position.y).collect();
            sim.step(&crate::TickActions::NEUTRAL);
            for (actor, put) in cast.into_iter().zip(put) {
                let view = sim.actor(actor).expect("alive");
                assert!(view.controller.is_active(), "{}", scenario.name);
                assert_eq!(view.controller.state.mode, crate::GroundMode::Grounded);
                let y = view.position.y;
                assert!((y - put).abs() < 1e-5, "{}: {y} from {put}", scenario.name);
            }
        }
    }

    /// The arena's cast stands where the document says, the player first, each facing the other.
    #[test]
    fn the_arena_spawns_its_two_actors_where_the_document_says() {
        let scenario = find_scenario(&SCENARIOS, "arena").expect("listed");
        let (mut sim, cast) = scenario.start(scenario.config).expect("sets up");
        let spawns = crate::arena::spawns();
        assert_eq!(cast.len(), 2);
        sim.step(&crate::TickActions::NEUTRAL);
        for (actor, spot) in cast.iter().zip([spawns.player, spawns.enemy]) {
            let view = sim.actor(*actor).expect("alive");
            assert_eq!(view.position, spot.position());
            assert_eq!(view.yaw, spot.yaw());
        }
    }

    /// One collision world is told from another by a replay's hash: moving a collider says so, rather
    /// than playing on and diverging at the first tick.
    #[test]
    fn the_tables_hash_holds_the_collision_world() {
        let hash_on = |top: f32| {
            let mut sim = Simulation::new(SimConfig::default());
            let floor = StaticCollider {
                id: ColliderId(0),
                shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(200.0, 0.5, 200.0) }),
                pose: Pose::at(Vec3::new(0.0, top - 0.5, 0.0)),
                memberships: Group::World.mask(),
            };
            sim.set_physics_world(PhysicsWorld::new(vec![floor], sim.body_capacity()).expect("builds"))
                .expect("room");
            sim.tables_hash()
        };
        assert_eq!(hash_on(0.0), hash_on(0.0));
        assert_ne!(hash_on(0.0), hash_on(0.25));
    }

    #[test]
    fn too_small_a_pool_is_an_error() {
        let config = SimConfig { max_actors: 1, ..SCENARIOS[0].config };
        assert!(matches!(
            SCENARIOS[0].start(config),
            Err(ScenarioError::Spawn(crate::SpawnError::PoolFull { capacity: 1 }))
        ));
    }
}
