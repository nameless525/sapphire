//! Every resource a fight's world can hold, and what starting it over does to each.
//!
//! A fight restarts in the storage it has, so a resource nobody thought of carries the last fight into the next one.
//! [`TABLE`] is where that gets thought of, and two tests hold it to what happens, on a fight with everything switched
//! on. One asks which resources the reset touches, and refuses a resource that isn't here and a row whose resource
//! isn't there. That can't see a touch that leaves something behind, so the other plays a fight, starts it over, and
//! compares it with one that was never played.
//!
//! Resources another crate inserts aren't here: whoever puts one in a fight that restarts starts it over too
//! ([`FightWorld::start`]).

use std::any::{TypeId, type_name};
use std::fmt::Debug;

use bevy_ecs::entity_disabling::DefaultQueryFilters;
use bevy_ecs::schedule::Schedules;
use sapphire_colliders::ColliderDocument;
use sapphire_dialogue::cooked::{DialogueSimulation, Effect, FlagWrite};
use sapphire_ecs::prelude::*;
use sapphire_ecs::{Interpolation, WorldClock};
use sapphire_navmesh::{NO_NEIGHBOUR, NavMesh};
use sapphire_zone::{EncounterDocument, ZoneDocument, ZoneGeometry};

use super::*;
use crate::body::{BodyAuthority, BodyTable};
use crate::checksum::StateHasher;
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
    /// What there is to compare of one that's made anew. Not what a restart may leave otherwise: which pooled entity
    /// an actor has, or what's in room only read back within one use.
    see: fn(&World) -> String,
}

const fn anew<R: Resource + Debug>(why: &'static str) -> Row {
    anew_seen::<R>(why, |world| format!("{:?}", world.resource::<R>()))
}

const fn anew_seen<R: Resource>(why: &'static str, see: fn(&World) -> String) -> Row {
    Row { id: TypeId::of::<R>, name: type_name::<R>, over: Over::Anew, why, see }
}

const fn kept<R: Resource>(why: &'static str) -> Row {
    Row { id: TypeId::of::<R>, name: type_name::<R>, over: Over::Kept, why, see: |_| String::new() }
}

/// What `write` hashes, for a resource with no text of its own.
fn hashed(write: impl FnOnce(&mut StateHasher)) -> String {
    let mut hasher = StateHasher::new();
    write(&mut hasher);
    format!("{:#x}", hasher.finish())
}

const TABLE: &[Row] = &[
    anew::<WorldClock>("the fight's time starts at nothing"),
    anew::<Interpolation>("what's drawn starts with the clock"),
    anew::<crate::SimRng>("the seed's stream, from its start"),
    anew_seen::<crate::ActorTable>("a new cast, counted from 1", |world| {
        let ids: Vec<ActorId> = world.resource::<crate::ActorTable>().iter().map(|(id, _)| id).collect();
        format!("{ids:?}")
    }),
    anew_seen::<crate::ActorRequests>("the pool is all free, and nothing's asked of it", |world| {
        let requests = world.resource::<crate::ActorRequests>();
        format!("next {}, refused {}", requests.next_id(), requests.refused())
    }),
    anew::<crate::actions::CurrentActions>("nobody has pressed anything"),
    anew::<crate::MoveLibrary>(
        "each set's newest revision, numbered from 0: edits stay, what they replaced goes",
    ),
    anew::<crate::moves::MoveStats>("counts of one fight"),
    anew::<crate::traversal::TraversalStats>("counts of one fight"),
    anew_seen::<crate::DialogueLibrary>("no effect has been applied: the dialogues stay", |world| {
        world.resource::<crate::DialogueLibrary>().applied().to_string()
    }),
    anew_seen::<crate::CharacterWorld>("its bodies go and its counts too: the ground stays", |world| {
        let characters = world.resource::<crate::CharacterWorld>();
        let casts = [characters.climb_casts, characters.swim_casts, characters.swims_started];
        format!(
            "{casts:?}, refused {}, {:?}, {} bodies",
            characters.refused,
            characters.last_time,
            characters.physics().body_count(),
        )
    }),
    anew::<crate::CueQueue>("the last step's cues were the last fight's"),
    anew_seen::<crate::HitQuery>("no swing is under way", |world| {
        let hits = world.resource::<crate::HitQuery>();
        format!("{:?}, {}", hits.stats(), hashed(|hasher| hits.write_canonical(hasher)))
    }),
    anew::<AppliedHits>("nothing has landed"),
    anew::<ResolveStats>("counts of one fight"),
    anew::<crate::SlowMotion>("the world runs at its own speed"),
    anew::<Party>("formed again, from its first member"),
    anew::<crate::TimelineRun>("nothing plays"),
    anew::<crate::Flags>("what the setup left them at"),
    anew::<SimZone>("nobody has been in it: its triggers and encounters wait"),
    anew_seen::<ZoneShelf>(
        "nobody has been in those on it either: which one the fight is in stays",
        |world| hashed(|hasher| world.resource::<ZoneShelf>().write_state(hasher)),
    ),
    anew_seen::<crate::SimNavigation>("its searches are over: the navmesh stays", |world| {
        let navigation = world.resource::<crate::SimNavigation>().navigation();
        hashed(|hasher| navigation.write_state(&mut |bytes| hasher.bytes(bytes)))
    }),
    anew_seen::<BodyAuthority>("nobody has a pose: the profiles stay", |world| {
        hashed(|hasher| world.resource::<BodyAuthority>().write_state(hasher))
    }),
    anew_seen::<Shadow>("it has seen no swing: what it's bound to stays", |world| {
        format!("{:?}", world.resource::<Shadow>().result)
    }),
    kept::<Schedules>("the step's systems, which remember nothing of a fight"),
    kept::<DefaultQueryFilters>("the engine's own"),
    kept::<crate::TimelineLibrary>("loaded before the fight and only read in it"),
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
        "nothing starts scripts over, so `FightWorld::start` refuses them: the test's fight gets them after",
    ),
    kept::<crate::script::ScriptEdits>("only read as a fight is set up"),
];

/// What [`everything_on`] makes: a fight that's yet to enter either of its two zones.
struct Everything {
    fight: FightWorld,
    zones: [ZoneEntry; 2],
    timeline: crate::TimelineId,
    dialogue: crate::DialogueId,
}

impl Everything {
    /// Fights in both zones until everything a restart makes anew is other than a new fight has it, which the second
    /// test checks. What fighting wouldn't reach is written in.
    fn play(&mut self) {
        let hero = self.fight.cast()[0];
        let pressed = |buttons| {
            let mut actions = TickActions::NEUTRAL;
            actions.set(hero, crate::ActorActions { buttons, ..crate::ActorActions::NEUTRAL }).unwrap();
            actions
        };
        let press = pressed(crate::Buttons::LIGHT);
        self.fight.enter_zone(self.zones[0]).unwrap();
        for _ in 0..60 {
            self.fight.step(&press);
        }
        while self.fight.simulation.party().swaps() == 0 {
            assert!(self.fight.simulation.tick() < 500, "nobody swapped");
            self.fight.step(&pressed(crate::Buttons::SWAP));
            self.fight.step(&TickActions::NEUTRAL);
        }
        // The second is where it starts over. The timeline waits for the trip, which one that plays would refuse.
        self.fight.enter_zone(self.zones[1]).unwrap();
        self.fight.simulation.play_timeline(self.timeline).unwrap();
        let effect =
            crate::DialogueEffect { dialogue: self.dialogue, effect: sapphire_dialogue::EffectId(0) };
        self.fight.simulation.apply_dialogue_effect(effect).unwrap();
        // It ends on a hit, so the step's lists hold something. A press is an edge, so every other step lets go.
        let mut steps = 0;
        while steps < 60 || self.fight.world().resource::<AppliedHits>().0.is_empty() {
            assert!(steps < 500, "nothing landed");
            let actions = if steps % 2 == 0 { &press } else { &TickActions::NEUTRAL };
            self.fight.step(actions);
            steps += 1;
        }

        // Away from the set and back is two revisions, on the moves it began with.
        let set = self.fight.actors.player;
        let first = self.fight.simulation.move_library().current(set).unwrap().clone();
        for tuned in [fixtures::party(1).compile().unwrap(), first] {
            self.fight.tune_move_set(set, tuned).unwrap();
        }
        assert!(self.fight.simulation.prepare_standing_jump(hero));
        // The pool is full but for a spawn and a despawn that wait for the next step, and has refused one.
        let sim = &mut self.fight.simulation;
        while sim.spawn(ActorSpawn::default()).is_ok() {}
        let last = sim.actors().last().unwrap().id;
        assert!(sim.despawn(last));
        let world = sim.ecs_mut().world_mut();
        world.resource_mut::<crate::ActorRequests>().spawn(ActorSpawn::default()).unwrap();
        world.resource_scope(|world, mut requests: Mut<'_, crate::ActorRequests>| {
            assert!(requests.despawn(hero, world.resource::<crate::ActorTable>()));
        });
        world.resource_mut::<crate::actions::CurrentActions>().actions = press;
        world.resource_mut::<crate::SimRng>().0.next_u32();
        world.resource_mut::<crate::SlowMotion>().request(500, 30);
        world.resource_mut::<Interpolation>().alpha = 0.5;
        world.resource_mut::<crate::traversal::TraversalStats>().ledge_casts += 1;
        world.resource_mut::<Shadow>().result = crate::OverheadShadowResult::Separated { probes: 1 };
        let mut characters = world.resource_mut::<crate::CharacterWorld>();
        characters.climb_casts += 1;
        characters.swim_casts += 1;
        characters.swims_started += 1;
        characters.refused += 1;
        // Searches until the tick's budget is spent, and one that has to wait.
        let mut navigation = world.resource_mut::<crate::SimNavigation>();
        let navigation = navigation.navigation_mut();
        navigation.begin_tick();
        let [here, there] = [4.0, 12.0].map(|x| sapphire_math::Vec3::new(x, 0.0, 8.0));
        for _ in 0..=sapphire_nav::NODES_PER_TICK {
            navigation.follow(&mut crate::WalkPath::default().0, here, there);
        }
    }
}

/// A fight in a zone, with a party, a body each, a timeline, a dialogue and the old rules: whatever puts a resource in the world
/// of a fight that restarts, done.
fn everything_on() -> Everything {
    let id = |byte: u8| AssetId::from_bytes([byte; 16]);
    let [colliders, navmesh, encounter] = [1, 2, 3].map(id);
    let floor = ColliderDocument::from_ron(
        r#"(type: "sapphire::colliders::ColliderDocument", version: 1, data: (
            colliders: [(name: "floor", shape: Box(half_extents: (10.0, 0.5, 10.0)), position: (0.0, -0.5, 0.0))],
        ))"#,
    );
    let ground = floor.unwrap().cook().unwrap().to_cooked().unwrap();
    let mesh = NavMesh {
        cell_size: 8.0,
        cell_height: 1.0,
        vertices: vec![[0, 0, 0], [0, 0, 2], [1, 0, 2], [1, 0, 0], [2, 0, 2], [2, 0, 0]],
        polygon_starts: vec![0, 4, 8],
        corners: vec![0, 1, 2, 3, 3, 2, 4, 5],
        neighbours: [
            [NO_NEIGHBOUR, NO_NEIGHBOUR, 1, NO_NEIGHBOUR],
            [0, NO_NEIGHBOUR, NO_NEIGHBOUR, NO_NEIGHBOUR],
        ]
        .concat(),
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
    let (mut timeline, mut dialogue) = (None, None);
    let mut fight = FightWorld::start(SimConfig::default(), setup, |sim, cast| {
        crate::body::tests::attach_late_overhead(
            sim,
            [cast[0], cast[1]],
            crate::OverheadShadowBracket::EngineSpatial,
            None,
        );
        sim.insert_resource(crate::script::ScriptEdits::default());
        sim.use_legacy_timing();
        timeline = Some(sim.add_timeline(TimelineSimulation { ticks: 600, beats: Vec::new() })?);
        let met = FlagWrite { flag: sapphire_core::Name::new("met").as_u64(), value: 1 };
        let effects = vec![Effect { writes: vec![met] }];
        dialogue = Some(sim.add_dialogue(DialogueSimulation { effects }).unwrap());
        Ok(())
    })
    .unwrap();
    let zones = [4, 5].map(|zone| {
        let ground = ZoneGround::from_cooked(id(zone), "test", &cooked, |id| match id {
            id if id == colliders => Some(&ground),
            id if id == navmesh => Some(&mesh),
            id if id == encounter => Some(&waves),
            _ => None,
        });
        ZoneEntry { zone: fight.add_zone(ground.unwrap()).unwrap(), spawner: 0 }
    });
    Everything { fight, zones, timeline: timeline.unwrap(), dialogue: dialogue.unwrap() }
}

/// Nothing a fight leaves in its world is forgotten: each resource is one a restart makes anew or one it keeps, the
/// table says which and why, and the reset touches the first kind and none of the second. Only the reset is watched:
/// the cast that comes after it, and the zone it enters, touch many of the same.
#[test]
fn a_restart_accounts_for_every_resource() {
    let mut everything = everything_on();
    everything.fight.simulation.enable_scripts();
    everything.play();
    let fight = &mut everything.fight;
    // Whatever changes from here on, the reset changed.
    let before = fight.simulation.ecs_mut().world_mut().increment_change_tick();
    fight.simulation.restart_builtin_fight(fight.config);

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
        // The flags are the fight's to put back, since only it knows what the setup left them at.
        let resets = row.over == Over::Anew && id != TypeId::of::<crate::Flags>();
        if touched != resets {
            wrong.push(format!("`{last}` is {:?} ({}), and touched: {touched}", row.over, row.why));
        }
    }
    for row in TABLE.iter().filter(|row| !seen.contains(&(row.id)())) {
        wrong.push(format!("`{}` has a row and isn't in the world", (row.name)()));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    let before = fight.simulation.ecs_mut().world_mut().increment_change_tick();
    fight.restart().unwrap();
    let world = fight.world();
    let flags = world.get_resource_change_ticks::<crate::Flags>().expect("it's there");
    assert!(flags.changed.is_newer_than(before, world.read_change_tick()), "the flags are as they were");
}

/// A fight that starts over, played or not, is one that never has: in each resource the table says is made anew, in the
/// checksum and the tables' hash, and in the statistics, then and as it goes on. Playing is seen to change each first,
/// so none passes for having been at its start all along.
#[test]
fn a_fight_started_over_is_a_new_one() {
    let see = |fight: &FightWorld| {
        let rows = TABLE.iter().filter(|row| row.over == Over::Anew);
        let mut seen: Vec<_> = rows.map(|row| ((row.name)(), (row.see)(fight.world()))).collect();
        let sim = &fight.simulation;
        seen.push(("the checksum", format!("{:#x}", sim.checksum())));
        // Who prepares their jumps is in this one, and in no resource.
        seen.push(("the tables' hash", format!("{:#x}", sim.tables_hash())));
        seen.push(("the statistics", format!("{:?}", sim.stats())));
        seen
    };
    let [mut fresh, mut unplayed, mut played] = [(); 3].map(|()| everything_on());
    for everything in [&mut fresh, &mut unplayed] {
        everything.fight.enter_zone(everything.zones[1]).unwrap();
    }
    let new = see(&fresh.fight);

    played.play();
    let before = see(&played.fight);
    let same: Vec<_> = before.iter().zip(&new).filter(|(a, b)| a == b).map(|(a, _)| a.0).collect();
    assert!(same.is_empty(), "as a new fight has them after all that: {same:?}");
    // Work asked of the physics since the last step, which the next one's statistics would count.
    let physics = played.fight.world().resource::<crate::CharacterWorld>().physics();
    let [up, down] = [sapphire_math::Vec3::Y, sapphire_math::Vec3::NEG_Y];
    physics.cast_ray(up, down, 2.0, &crate::traversal::ledge_filter());

    for (what, everything) in [("unplayed", &mut unplayed), ("played", &mut played)] {
        everything.fight.restart().unwrap();
        let after = see(&everything.fight);
        let left = after.iter().zip(&new).filter(|(a, b)| a != b);
        let left: Vec<_> = left.map(|(a, b)| format!("{}: {}\nand new: {}", a.0, a.1, b.1)).collect();
        assert!(left.is_empty(), "{what}, {}", left.join("\n"));
    }
    for tick in 0..60 {
        let [new, unplayed, played] = [&mut fresh, &mut unplayed, &mut played].map(|everything| {
            everything.fight.step(&TickActions::NEUTRAL);
            let sim = &everything.fight.simulation;
            (sim.checksum(), sim.stats().physics)
        });
        assert_eq!((unplayed, played), (new, new), "{tick} steps on");
    }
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
