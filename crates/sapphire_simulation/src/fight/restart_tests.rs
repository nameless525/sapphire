//! Every resource a fight's world can hold, and what starting it over does to each.
//!
//! A fight restarts in the storage it has, so a resource nobody thought of carries the last fight into the next one.
//! [`TABLE`] is where that gets thought of: the test below makes a fight with everything switched on, and refuses a
//! resource that isn't here, a row whose resource isn't there, and a row the restart doesn't bear out.
//!
//! Resources another crate inserts aren't here: whoever puts one in a fight that restarts starts it over too
//! ([`FightWorld::start`]).

use std::any::{TypeId, type_name};

use bevy_ecs::entity_disabling::DefaultQueryFilters;
use bevy_ecs::schedule::Schedules;
use sapphire_colliders::ColliderDocument;
use sapphire_ecs::prelude::*;
use sapphire_ecs::{Interpolation, WorldClock};
use sapphire_navmesh::{NO_NEIGHBOUR, NavMesh};
use sapphire_zone::{EncounterDocument, ZoneDocument, ZoneGeometry};

use super::*;
use crate::body::{BodyAuthority, BodyTable};
use crate::crowd::Crowd;
use crate::encounter::{HeldCast, SimZone};
use crate::hits::overhead::Shadow;
use crate::patrol::Patrols;
use crate::resolve::{AppliedHits, ResolveStats};
use crate::simulation::LegacyTiming;
use crate::targeting::{AutoTarget, LockCandidates, TargetingTuning};
use crate::zone::ZoneShelf;
use crate::{TickActions, fixtures};

/// What starting a fight over does to a resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Over {
    /// It's as a new fight has it.
    Anew,
    /// It goes on as it was.
    Kept,
}

struct Row {
    id: fn() -> TypeId,
    name: fn() -> &'static str,
    over: Over,
    why: &'static str,
}

const fn anew<R: Resource>(why: &'static str) -> Row {
    Row { id: TypeId::of::<R>, name: type_name::<R>, over: Over::Anew, why }
}

const fn kept<R: Resource>(why: &'static str) -> Row {
    Row { id: TypeId::of::<R>, name: type_name::<R>, over: Over::Kept, why }
}

const TABLE: &[Row] = &[
    anew::<WorldClock>("the fight's time starts at nothing"),
    anew::<Interpolation>("what's drawn starts with the clock"),
    anew::<crate::SimRng>("the seed's stream, from its start"),
    anew::<crate::ActorTable>("a new cast, counted from 1"),
    anew::<crate::ActorRequests>("the pool is all free, and nothing's asked of it"),
    anew::<crate::actions::CurrentActions>("nobody has pressed anything"),
    anew::<crate::MoveLibrary>(
        "each set's newest revision, numbered from 0: edits stay, what they replaced goes",
    ),
    anew::<crate::moves::MoveStats>("counts of one fight"),
    anew::<crate::traversal::TraversalStats>("counts of one fight"),
    anew::<crate::CharacterWorld>("its bodies go and its counts too: the ground stays"),
    anew::<crate::CueQueue>("the last step's cues were the last fight's"),
    anew::<crate::HitQuery>("no swing is under way"),
    anew::<AppliedHits>("nothing has landed"),
    anew::<ResolveStats>("counts of one fight"),
    anew::<crate::SlowMotion>("the world runs at its own speed"),
    anew::<Party>("formed again, from its first member"),
    anew::<crate::TimelineRun>("nothing plays"),
    anew::<crate::Flags>("what the setup left them at"),
    anew::<SimZone>("nobody has been in it: its triggers and encounters wait"),
    anew::<ZoneShelf>("nobody has been in those on it either: which one the fight is in stays"),
    anew::<crate::SimNavigation>("its searches are over: the navmesh stays"),
    anew::<BodyAuthority>("nobody has a pose: the profiles stay"),
    anew::<Shadow>("it has seen no swing: what it's bound to stays"),
    kept::<Schedules>("the step's systems, which remember nothing of a fight"),
    kept::<DefaultQueryFilters>("the engine's own"),
    kept::<crate::TimelineLibrary>("loaded before the fight and only read in it"),
    kept::<crate::DialogueLibrary>("loaded before the fight and only read in it"),
    kept::<Patrols>("loaded before the fight and only read in it"),
    kept::<HeldCast>("who a zone's spawners stand for, as its setup said"),
    kept::<TargetingTuning>("the game's numbers"),
    kept::<crate::assist::TimingAssistTuning>("the game's numbers"),
    kept::<BodyTable>("the game's numbers"),
    kept::<AutoTarget>("the player's setting"),
    kept::<crate::assist::TimingAssist>("the player's setting"),
    kept::<LegacyTiming>("the rules it plays by"),
    kept::<LockCandidates>("a step's working room, emptied before each use"),
    kept::<Crowd>("a step's working room, emptied before each use"),
    kept::<crate::ScriptWorld>(
        "its scripts are for whoever bound them to start over: no fight with any restarts",
    ),
    kept::<crate::script::ScriptEdits>("only read as a fight is set up"),
];

/// A fight in a zone, with a party, a body each, a timeline, flags, scripts and the old rules: whatever puts a
/// resource in a simulation's world, done.
fn everything_on() -> FightWorld {
    let id = |byte: u8| AssetId::from_bytes([byte; 16]);
    let [colliders, navmesh, encounter, zone] = [1, 2, 3, 4].map(id);
    let floor = ColliderDocument::from_ron(
        r#"(type: "sapphire::colliders::ColliderDocument", version: 1, data: (
            colliders: [(name: "floor", shape: Box(half_extents: (10.0, 0.5, 10.0)), position: (0.0, -0.5, 0.0))],
        ))"#,
    );
    let ground = floor.unwrap().cook().unwrap().to_cooked().unwrap();
    let mesh = NavMesh {
        cell_size: 16.0,
        cell_height: 1.0,
        vertices: vec![[0, 0, 0], [0, 0, 1], [1, 0, 1], [1, 0, 0]],
        polygon_starts: vec![0, 4],
        corners: vec![0, 1, 2, 3],
        neighbours: vec![NO_NEIGHBOUR; 4],
        ..NavMesh::default()
    };
    let mesh = mesh.to_cooked().unwrap();
    let waves = EncounterDocument::from_ron(
        r#"(type: "sapphire::zone::EncounterDocument", version: 1, data: (
            starts_on: "entered", faction: 2, tokens: 2, token_rest: 30,
            waves: [(when: Start, gap: 0, spawners: ["foe"])],
        ))"#,
    );
    let waves = waves.unwrap().cook().unwrap().to_cooked().unwrap();
    let document = format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (
            grid: (cell_size: 16.0),
            colliders: Some("{colliders}"),
            navigation: Some((min: (0.0, 0.0), max: (16.0, 16.0))),
            spawners: [(name: "foe", position: (0.0, 0.0, 1.0), yaw_degrees: 180.0, spawns: "warrior")],
            triggers: [(name: "start", position: (0.0, 0.0, 0.0), volume: Sphere(radius: 2.0), event: "entered")],
            encounters: ["{encounter}"],
        ))"#
    );
    let geometry = ZoneGeometry { navigation: Some(navmesh), ..ZoneGeometry::default() };
    let cooked = ZoneDocument::from_ron(&document).unwrap().cook(geometry).unwrap().to_cooked().unwrap();

    let warrior = fixtures::slice();
    let setup = FightSetup {
        colliders: &ground,
        cinematics: Vec::new().into(),
        tuning: FightTuning::default(),
        player: fixtures::party(0).compile().unwrap(),
        warrior: warrior.compile().unwrap(),
        mind: fixtures::enemy().compile(&warrior).unwrap().mind,
        player_start: Place { position: sapphire_math::Vec3::ZERO, yaw: 0.0 },
        enemy_start: Place { position: sapphire_math::Vec3::Z, yaw: std::f32::consts::PI },
        controller: ControllerProfile::default(),
        party: true,
    };
    let mut timeline = None;
    let mut fight = FightWorld::start(SimConfig::default(), setup, |sim, cast| {
        crate::body::tests::attach_late_overhead(
            sim,
            [cast[0], cast[1]],
            crate::OverheadShadowBracket::EngineSpatial,
            None,
        );
        sim.enable_scripts();
        sim.insert_resource(crate::script::ScriptEdits::default());
        sim.use_legacy_timing();
        timeline = Some(sim.add_timeline(TimelineSimulation { ticks: 600, beats: Vec::new() })?);
        Ok(())
    })
    .unwrap();
    let ground = ZoneGround::from_cooked(zone, "test", &cooked, |id| match id {
        id if id == colliders => Some(&ground),
        id if id == navmesh => Some(&mesh),
        id if id == encounter => Some(&waves),
        _ => None,
    });
    let zone = fight.add_zone(ground.unwrap()).unwrap();
    fight.enter_zone(ZoneEntry { zone, spawner: 0 }).unwrap();
    fight.simulation.play_timeline(timeline.unwrap()).unwrap();
    fight
}

/// Nothing a fight leaves in its world is forgotten: each resource is one a restart makes anew or one it keeps, the
/// table says which and why, and a restart touches the first kind and none of the second.
#[test]
fn a_restart_accounts_for_every_resource() {
    let mut fight = everything_on();
    for _ in 0..60 {
        fight.step(&TickActions::NEUTRAL);
    }
    // Whatever changes from here on, the restart changed.
    let before = fight.simulation.ecs_mut().world_mut().increment_change_tick();
    fight.restart().unwrap();

    let world = fight.world();
    let now = world.read_change_tick();
    let mut seen = Vec::new();
    let mut wrong = Vec::new();
    // Registered one after another, so the last one known says about where a stranger comes from: a build without
    // its engine's debug names can't name it.
    let mut last = "the first of them";
    for (component, info, _) in world.iter_resources() {
        let id = info.type_id().expect("every resource here is a Rust type");
        let Some(row) = TABLE.iter().find(|row| (row.id)() == id) else {
            wrong.push(format!("a resource registered after `{last}` ({:?}) has no row", info.layout()));
            continue;
        };
        last = (row.name)();
        seen.push(id);
        let ticks = world.get_resource_change_ticks_by_id(component).expect("it's there");
        let touched = ticks.changed.is_newer_than(before, now);
        if touched != (row.over == Over::Anew) {
            wrong.push(format!("`{last}` is {:?} ({}), and touched: {touched}", row.over, row.why));
        }
    }
    for row in TABLE.iter().filter(|row| !seen.contains(&(row.id)())) {
        wrong.push(format!("`{}` has a row and isn't in the world", (row.name)()));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Whoever follows a run tells another by its key alone: one that started over in place, at whatever tick, or another
/// simulation in its place. A step is the same run.
#[test]
fn a_run_has_a_key_of_its_own() {
    let mut sim = Simulation::new(SimConfig::default());
    let run = sim.run();
    sim.step(&TickActions::NEUTRAL);
    assert_eq!(sim.run(), run);
    sim.restart_builtin_fight(SimConfig::default());
    assert_ne!(sim.run(), run, "it started over");
    assert_ne!(Simulation::new(SimConfig::default()).run(), run, "at the same tick as the first");
}
