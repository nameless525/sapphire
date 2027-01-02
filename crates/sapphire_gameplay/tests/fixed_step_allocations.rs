//! Rule R6, from the first tick: no heap allocation on the simulation thread inside
//! [`Simulation::step`], with moves, cancels, cues, warp, spawns, despawns, hitstop and scales all
//! happening inside it. Installs `CountingAllocator` as this test binary's global allocator.

mod support;

use std::alloc::System;
use std::cell::Cell;
use std::f32::consts::PI;

use sapphire_core::Name;
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_ecs::prelude::*;
use sapphire_gameplay::replay::{
    CINEMATIC, CUTSCENE, Player, Recording, Replay, SCENARIOS, Scenario, ScenarioError, ScenarioSetup,
    StepAllocated, add_melee_buttons, find_scenario, find_script, melee,
};
use sapphire_gameplay::zone::zone_statics;
use sapphire_gameplay::{
    ActorActions, ActorId, ActorRequests, ActorSpawn, ActorTable, ActorTransform, Buttons,
    CharacterController, CharacterWorld, CombatSet, ControllerProfile, Faction, HitQuery, HurtboxId,
    INTENT_RING_LEN, MAX_HIT_RECORDS, OwnerStep, PropDesc, SceneryFloor, SimConfig, Simulation, TickActions,
    TraversalMode, VolumeSweep, WarpTarget, ZoneCast, remove_hurtboxes,
};
use sapphire_math::{Vec3, det};
use sapphire_moves::{BakedPath, GrabDef, MoveSet, MoveSetDocument, PathSample};
use sapphire_physics::{
    ColliderId, Group, GroupMask, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape,
};
use sapphire_serialize::cooked::AlignedVec;
use sapphire_time::{ScaleSource, SimDuration};
use sapphire_zone::{ArchivedZoneSimulation, WaterVolumes, Zone, ZoneDocument, ZoneGeometry};
use support::{SLICE, mesh_arena, press, script, slice, world};

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

/// The whole script, 2000 ticks, counted from the first step: `Simulation::new` builds what would
/// otherwise allocate later. The inputs are built ahead of time because filling one in isn't part of
/// a step, though it wouldn't allocate either.
#[test]
fn steps_do_not_allocate_from_the_first_tick() {
    // Counts are exact per thread only where Rust uses native TLS (see `sapphire_core::alloc`).
    if !PER_THREAD_COUNTS {
        return;
    }
    let (mut sim, actors) = world(1);
    let ticks: Vec<TickActions> = (0..2000).map(|tick| script(tick, &actors)).collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
        }
    });

    assert!(alloc::is_installed());
    assert_eq!(counts.allocations, 0, "2000 steps allocated {} times", counts.allocations);
    let stats = sim.stats();
    assert_eq!(stats.allocations, 0, "and the stat agrees");
    assert_eq!(stats.steps, 2000);
    assert!(stats.peak_actors > actors.len() as u32, "spawned actors came and went");
    assert!(stats.cancels_fired > 0 && stats.cues_published > 0, "{stats:?}");
    assert!(stats.intents_expired > 0, "{stats:?}");
}

/// A timeline's whole run under a fight, counted from the first step: its time scale ramping up and back,
/// its events firing, and input held, then a second timeline that takes no steps.
#[test]
fn a_timelines_run_does_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let scenario = find_scenario(&SCENARIOS, "timelines").expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("sets up");
    let ticks: Vec<TickActions> =
        (0..400).map(|tick| find_script("melee-sweep").expect("listed").actions(tick, &cast)).collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for (tick, actions) in ticks.iter().enumerate() {
            if tick == 20 {
                sim.play_timeline(CINEMATIC).expect("loaded");
            } else if tick == 300 {
                sim.play_timeline(CUTSCENE).expect("loaded");
            }
            sim.step(actions);
        }
    });

    let stats = sim.stats();
    assert_eq!(counts.allocations, 0, "a timeline's run allocated {} times", counts.allocations);
    assert_eq!((stats.timelines_played, stats.timeline_events), (2, 5), "{stats:?}");
}

/// A move's cinematic, started from inside a step (M3 Q3b), counted from the first step: twice, its time
/// scale holding a bystander and counter-scaling the owner both times.
#[test]
fn a_moves_cinematic_does_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut document = MoveSetDocument::parse(SLICE).expect("parses");
    let spin = document.moves.iter_mut().find(|mv| mv.name == "spin").expect("the test content spins");
    spin.cinematic = Some("finisher".to_owned());
    let mut sim = Simulation::new(SimConfig::default());
    let timeline = sapphire_timeline::TimelineDocument::from_ron(include_str!(
        "../../sapphire_timeline/test_content/cinematic.timeline.ron"
    ))
    .expect("reads");
    sim.add_cinematic("finisher", timeline.cook().expect("cooks").simulation).expect("loads");
    let moves = sim.add_move_set(document.compile().expect("compiles"));
    let owner = sim.spawn(ActorSpawn { moves: Some(moves), ..ActorSpawn::default() }).expect("room");
    sim.spawn(ActorSpawn {
        moves: Some(moves),
        position: Vec3::new(0.0, 0.0, 20.0),
        ..ActorSpawn::default()
    })
    .expect("room");
    sim.check_cinematics().expect("loaded");
    let ticks: Vec<TickActions> =
        (0..400)
            .map(|tick| {
                if tick == 10 || tick == 200 { press(owner, Buttons::ULTIMATE) } else { TickActions::NEUTRAL }
            })
            .collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
        }
    });

    assert_eq!(counts.allocations, 0, "a move's cinematic allocated {} times", counts.allocations);
    assert_eq!((sim.timelines_played(), sim.cinematics_refused()), (2, 0));
}

/// Everyone in a full pool has hold of somebody (M7 I6), each grab begun, ended and begun again between steps, and two
/// fighters' ended inside one: by a defeat, and by a despawn that a system asks for.
#[test]
fn grabs_do_not_allocate() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut document = MoveSetDocument::parse(SLICE).expect("parses");
    document.fighter.as_mut().expect("it fights").health = 1;
    let mut sim = Simulation::new(SimConfig { max_actors: 6, ..SimConfig::default() });
    let moves = Some(sim.add_move_set(document.compile().expect("compiles")));
    // The first two in reach of each other, and the rest of nobody.
    let places = [(0.0, 0.0), (1.0, PI), (50.0, 0.0), (60.0, 0.0), (70.0, 0.0), (80.0, 0.0)];
    let actors = places.map(|(z, yaw)| {
        let position = Vec3::Z * z;
        sim.spawn(ActorSpawn { position, yaw, moves, ..ActorSpawn::default() }).expect("room")
    });
    let goes = actors[2];
    sim.add_combat_system(
        CombatSet::Commands,
        move |mut requests: ResMut<'_, ActorRequests>,
              table: Res<'_, ActorTable>,
              clock: Res<'_, WorldClock>| {
            if clock.0.ticks() == 40 {
                requests.despawn(goes, &table);
            }
        },
    );
    let blow = press(actors[0], Buttons::LIGHT);
    let by = Name::new("seize");

    // So that whichever of the two grabs that somebody is in were left over, its holder would be there to show it.
    let round = || (0..6).map(|index| (actors[index], actors[(index + 4) % 6]));
    let ((), counts) = alloc::count_in_scope(|| {
        for _ in 0..2 {
            for (holder, whom) in round() {
                sim.release(holder);
                assert!(sim.seize(holder, whom, by));
            }
        }
        sim.step(&blow);
        for _ in 0..60 {
            sim.step(&TickActions::NEUTRAL);
        }
    });

    let fell = actors[1];
    assert!(sim.actor(fell).expect("there").fighter.is_defeated() && sim.actor(goes).is_none());
    let held: Vec<_> = sim.actors().filter_map(|actor| Some((actor.id, actor.seizes?.whom))).collect();
    let others: Vec<_> = round()
        .filter(|&(holder, whom)| ![fell, goes].iter().any(|&end| holder == end || whom == end))
        .collect();
    assert_eq!((held.len(), held), (2, others), "each of the two was in two grabs of the six");
    assert_eq!(counts.allocations, 0, "grabs allocated {} times", counts.allocations);
}

/// A move that catches (M7 I6), twice over from the first tick: two who catch each other and a third who's caught by one
/// of two, held for their time or until their presses free them.
#[test]
fn a_move_that_catches_does_not_allocate() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut document = MoveSetDocument::parse(SLICE).expect("parses");
    let seize = include_str!("../../sapphire_moves/test_content/seize.moves.ron");
    let seize = MoveSetDocument::parse(seize).expect("parses");
    document.intents.extend(seize.intents);
    document.moves.extend(seize.moves);
    let mut sim = Simulation::new(SimConfig { max_actors: 5, ..SimConfig::default() });
    let set = sim.add_move_set(document.compile().expect("compiles"));
    let [catches, holds, lets_go] = ["seize", "seize_hold", "seize_lost"].map(Name::new);
    let row = GrabDef { catches, holds, lets_go, ticks: 90, reach: 1.1, past: 1.4, press: 15, spares: 120 };
    sim.set_grabs(set, vec![row]).expect("it has the moves");
    let places = [(0.0, 0.0), (1.0, PI), (50.0, 0.0), (51.0, PI), (49.0, 0.0)];
    let actors = places.map(|(z, yaw)| {
        let position = Vec3::Z * z;
        sim.spawn(ActorSpawn { position, yaw, moves: Some(set), ..ActorSpawn::default() }).expect("room")
    });
    let mut most = [0; 2];
    let ((), counts) = alloc::count_in_scope(|| {
        // The second time is once they're spared no longer.
        for step in 0..500 {
            if step % 250 == 0 {
                for id in [actors[0], actors[1], actors[3], actors[4]] {
                    sim.force_move(id, catches);
                }
            }
            // For as long as they're held, which the fourth ends: any other press would be a dodge.
            let presses = [24, 32, 40, 48].contains(&(step % 250));
            sim.step(&if presses { press(actors[2], Buttons::DODGE) } else { TickActions::NEUTRAL });
            let most = &mut most[step / 250];
            *most = (*most).max(sim.actors().filter(|actor| actor.seizes.is_some()).count());
        }
    });
    assert_eq!(most, [3; 2], "the two each other, and one of the others");
    assert_eq!(sim.actors().filter(|actor| actor.seizes.is_some()).count(), 0, "all over");
    assert_eq!(counts.allocations, 0, "it allocated {} times", counts.allocations);
}

/// 64 props, kicked, pushed, swung at and falling out of the world, among eight characters (M7 D3b).
#[test]
fn a_step_among_props_does_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut sim = Simulation::new(SimConfig { max_actors: 8, ..SimConfig::default() });
    let floor = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(20.0, 0.5, 20.0) }),
        pose: Pose::at(Vec3::new(0.0, -0.5, 0.0)),
        memberships: Group::World.mask(),
    };
    sim.set_physics_world(PhysicsWorld::new(vec![floor], sim.body_capacity()).expect("builds"))
        .expect("fits");
    let controller = Some(sim.add_controller_profile(&ControllerProfile::default()).expect("a good one"));
    let moves = Some(sim.add_move_set(slice()));
    let cast: Vec<ActorId> = (0..8)
        .map(|index| {
            let position = Vec3::new((index % 4) as f32 * 2.0 - 3.0, 0.0, (index / 4) as f32 * 4.0 - 2.0);
            sim.spawn(ActorSpawn { position, moves, controller, ..ActorSpawn::default() }).expect("room")
        })
        .collect();
    for id in 0..64 {
        // Eight stacks of eight, every other crate light, but for four over the edge.
        let light = id % 2 == 1;
        let (column, level) = (id / 8, id % 8);
        let mut at = Vec3::new(column as f32 * 1.1 - 4.0, 0.2 + level as f32 * 0.4, 0.0);
        if id >= 60 {
            at += Vec3::X * 40.0;
        }
        let shape = Shape::Box { half_extents: Vec3::splat(0.2) };
        let (light, mass) = if light { (true, 3.0) } else { (false, 20.0) };
        let desc = PropDesc { light, ..PropDesc::new(shape, at, mass) };
        sim.add_prop(&desc).expect("room");
    }
    let ticks: Vec<TickActions> = (0..600)
        .map(|tick: usize| {
            let mut actions = TickActions::NEUTRAL;
            for (index, &actor) in cast.iter().enumerate() {
                let turn = (tick as f32) * 0.02 + index as f32;
                let buttons =
                    if (tick + index * 7).is_multiple_of(45) { Buttons::LIGHT } else { Buttons::NONE };
                let stick = sapphire_gameplay::Stick::from_axes(det::sin(turn), det::cos(turn));
                actions.set(actor, ActorActions { buttons, stick }).expect("room for eight");
            }
            actions
        })
        .collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
        }
    });

    assert_eq!(counts.allocations, 0, "600 steps among props allocated {} times", counts.allocations);
    let stats = sim.stats();
    assert_eq!((stats.allocations, stats.prop_steps_overflowed), (0, 0), "{stats:?}");
    assert!(stats.props_lost >= 4 && stats.props_awake > 0, "{stats:?}");
    assert!(sim.world().resource::<HitQuery>().stats().prop_hits > 20, "swung at");
}

/// A party's whole fight, counted from the first step: swaps, assists and falls, capsules and hurtboxes
/// leaving and coming back, and the party going down.
#[test]
fn a_partys_fight_does_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let scenario = find_scenario(&SCENARIOS, "party").expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("sets up");
    let script = find_script("party-swap").expect("listed");
    let ticks: Vec<TickActions> =
        (0..u64::from(script.ticks)).map(|tick| script.actions(tick, &cast)).collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
        }
    });

    assert_eq!(counts.allocations, 0, "the fight allocated {} times", counts.allocations);
    assert!(sim.stats().swaps >= 5 && sim.party().is_down(), "{:?}", sim.stats());
}

/// Characters on the mesh arena, counted from the first step: walking, stairs, walls, jumps, falls and
/// landings, every one of them a move or a cast, plus a move's root motion through the controller.
#[test]
fn characters_do_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let (mut sim, actors) = characters(6);
    let moves = sim.add_move_set(slice());
    let lunger = sim
        .spawn(ActorSpawn {
            position: Vec3::new(2.0, 0.3, 2.0),
            moves: Some(moves),
            controller: sim.actor(actors[0]).and_then(|view| view.controller.profile()),
            ..ActorSpawn::default()
        })
        .expect("room");
    let ticks: Vec<TickActions> = (0..3000)
        .map(|tick| {
            let mut actions = mesh_arena::tick_actions(tick, &actors);
            if tick % 101 == 0 {
                actions
                    .set(lunger, ActorActions { buttons: Buttons::LIGHT, ..Default::default() })
                    .expect("room");
            }
            actions
        })
        .collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
        }
    });

    assert_eq!(counts.allocations, 0, "3000 steps allocated {} times", counts.allocations);
    assert_eq!(sim.stats().allocations, 0, "and the stat agrees");
    assert!(sim.stats().moves_started > 0, "the moves ran");
    let moved = sim.actors().filter(|view| view.position != Vec3::ZERO).count();
    assert_eq!(moved, actors.len() + 1, "they all went somewhere");
}

/// A capsule comes and goes with its actor, which doesn't allocate either.
#[test]
fn a_characters_body_comes_and_goes_without_allocating() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let (mut sim, actors) = characters(2);
    let profile = sim.actor(actors[0]).and_then(|view| view.controller.profile());
    let spawn =
        ActorSpawn { position: Vec3::new(5.0, 1.0, 5.0), controller: profile, ..ActorSpawn::default() };
    let ((), counts) = alloc::count_in_scope(|| {
        for _ in 0..100 {
            let id = sim.spawn(spawn).expect("room");
            sim.step(&TickActions::NEUTRAL);
            assert!(sim.despawn(id));
        }
    });
    assert_eq!(counts.allocations, 0, "{} allocations", counts.allocations);
    assert_eq!(sim.physics().body_count(), 2);
}

/// What a step that asks where the water is reads, and what it found there.
#[derive(Resource)]
struct Wading {
    zone: &'static ArchivedZoneSimulation,
    samples: u32,
    deepest: f32,
    rays: u32,
}

/// Asks the water at every actor's feet, the floor's depth with it, as a system reading a zone's water would, on
/// the simulation's floor: a ray down for the floor and one up for ground over the surface (M6 W2b).
fn wade(
    mut wading: ResMut<'_, Wading>,
    world: Res<'_, CharacterWorld>,
    actors: Query<'_, '_, &ActorTransform>,
) {
    let rays = Cell::new(0);
    let volumes = WaterVolumes::new(wading.zone, SceneryFloor::new(world.physics(), &rays));
    let (mut samples, mut deepest) = (0, wading.deepest);
    for transform in &actors {
        let Vec3 { x, y, z } = transform.position;
        if let Some(sample) = volumes.at(x, y, z) {
            samples += 1;
            deepest = det::max(deepest, sample.depth.unwrap_or(0.0));
        }
    }
    wading.samples += samples;
    wading.deepest = deepest;
    wading.rays += rays.get();
}

/// Characters walking on the mesh arena through a lake and a river (M6 W2), every one's feet asked of the
/// water each step with a ray for the floor's depth and one up for ground over its surface (M6 W2b): nothing of
/// that allocates, from the first step.
#[test]
fn asking_where_the_water_is_does_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let document = ZoneDocument::from_ron(
        r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (
            grid: (cell_size: 16.0),
            water: [
                (name: "pond", shape: Lake(outline: [(-16.0, -16.0), (1.0, -16.0), (1.0, 16.0), (-16.0, 16.0)], height: 0.6)),
                (name: "brook", shape: River(points: [
                    (at: (-16.0, 0.4, -10.0), width: 4.0, speed: 1.0),
                    (at: (16.0, 0.4, -10.0), width: 4.0, speed: 2.0),
                ])),
            ],
        ))"#,
    )
    .expect("a good zone");
    // The pond and the brook name no probe, so a cook places one for each (M6 W3a), baked by some ID.
    let reflections = Some(sapphire_serialize::AssetId::from_bytes([0x77; 16]));
    let zone = document.cook(ZoneGeometry { reflections, ..ZoneGeometry::default() }).expect("cooks");
    let cooked: &'static AlignedVec = Box::leak(Box::new(zone.to_cooked().expect("archives")));
    let zone = &Zone::read(cooked).expect("reads").simulation;

    let (mut sim, actors) = characters(6);
    sim.insert_resource(Wading { zone, samples: 0, deepest: 0.0, rays: 0 });
    sim.add_combat_system(CombatSet::Movement, wade);
    let ticks: Vec<TickActions> = (0..1200).map(|tick| mesh_arena::tick_actions(tick, &actors)).collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
        }
    });

    assert_eq!(counts.allocations, 0, "1200 steps allocated {} times", counts.allocations);
    assert_eq!(sim.stats().allocations, 0, "and the stat agrees");
    let wading = sim.world().resource::<Wading>();
    assert!(wading.samples > 1200, "they waded: {}", wading.samples);
    // Open mesh ground stands over no surface here: every sample is answered by its two rays, down and up, and the
    // rest are the rays down of the few feet a hair under the ground there (1 in 15,634 samples, measured), which
    // cast none up.
    let (rays, samples) = (wading.rays, wading.samples);
    assert!((2 * samples..=2 * samples + samples / 1000).contains(&rays), "{rays} rays, {samples} samples");
    // The arena's ground is bumped by up to 12 cm, under a pond at 0.6 m.
    assert!(wading.deepest > 0.4 && wading.deepest <= 0.6, "{}", wading.deepest);
}

/// The modes [`hold_modes`] holds: the ones the controller keeps on dry ground. The water's modes leave on the
/// next step with no water at the feet, and which one is seen would rest on the order of `hold_modes` and the
/// controller in the set, which the schedule doesn't fix; `swimming_and_its_rays_in_the_step_do_not_allocate_from_
/// the_first_tick` holds those through the controller itself (M6 A19).
const HELD_MODES: [TraversalMode; 3] = [TraversalMode::None, TraversalMode::Climbing, TraversalMode::Gliding];

/// Puts every character in a traversal mode, a different one each half second and each its own, before the
/// controllers run: what the traversal rows' modes will be, held in the step (M6 A14).
fn hold_modes(mut ticks: Local<'_, u32>, mut controllers: Query<'_, '_, &mut CharacterController>) {
    *ticks += 1;
    for (index, mut controller) in controllers.iter_mut().enumerate() {
        controller.state.traversal = HELD_MODES[(*ticks as usize / 30 + index) % HELD_MODES.len()];
    }
}

/// Characters walking the mesh arena with each dry-ground traversal mode held in turn (M6 A14), each step's checksum
/// taken with them: holding a mode and hashing it allocate nothing, from the first step.
#[test]
fn traversal_modes_in_the_step_do_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let (mut sim, actors) = characters(6);
    sim.add_combat_system(CombatSet::Movement, hold_modes);
    let ticks: Vec<TickActions> = (0..1200).map(|tick| mesh_arena::tick_actions(tick, &actors)).collect();
    let mut held = [0_u32; HELD_MODES.len()];

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
            let _ = sim.checksum();
            for view in sim.actors() {
                let at = HELD_MODES.iter().position(|&mode| mode == view.controller.state.traversal);
                held[at.expect("only the held modes")] += 1;
            }
        }
    });

    assert_eq!(counts.allocations, 0, "1200 steps allocated {} times", counts.allocations);
    assert_eq!(sim.stats().allocations, 0, "and the stat agrees");
    assert!(held.iter().all(|&count| count > 1000), "every mode was held: {held:?}");
}

/// A staircase of ledges, two half a metre up each, a 1.5 m one and a wall too tall at its top: the heroine walks
/// up it pressing jump every 40 ticks, which mantles the first and the third, jumps the second and refuses the wall.
fn staircase() -> Vec<StaticCollider> {
    let block = |id: u32, z: f32, height: f32| StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(3.0, height * 0.5, 1.0) }),
        pose: Pose::at(Vec3::new(0.0, height * 0.5, z + 1.0)),
        memberships: Group::World.mask(),
    };
    let floor = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(50.0, 0.5, 50.0) }),
        pose: Pose::at(Vec3::new(0.0, -0.5, 0.0)),
        memberships: Group::World.mask(),
    };
    vec![floor, block(1, 2.0, 0.5), block(2, 4.0, 1.0), block(3, 6.0, 2.5), block(4, 8.0, 6.0)]
}

/// The heroine mantling up a staircase of ledges (M6 A15), each press probing in front of her and the
/// refused ones jumping: the probes' casts, the forced moves and their flight allocate nothing, from the
/// first step.
#[test]
fn mantles_and_their_probes_in_the_step_do_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(PhysicsWorld::new(staircase(), sim.body_capacity()).expect("builds"))
        .expect("room");
    let set = sapphire_gameplay::replay::player_moves().expect("the heroine's moves");
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).expect("a good one"));
    let moves = Some(sim.add_move_set(set));
    let heroine = sim.spawn(ActorSpawn { moves, controller, ..ActorSpawn::default() }).expect("room");
    let ticks: Vec<TickActions> = (0..800)
        .map(|tick| {
            let buttons = if tick % 40 == 39 { Buttons::JUMP } else { Buttons::NONE };
            let mut actions = TickActions::NEUTRAL;
            let stick = sapphire_gameplay::Stick::new(0, 64);
            actions.set(heroine, ActorActions { buttons, stick }).expect("room");
            actions
        })
        .collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
            let _ = sim.checksum();
        }
    });

    assert_eq!(counts.allocations, 0, "800 steps allocated {} times", counts.allocations);
    assert_eq!(sim.stats().allocations, 0, "and the stat agrees");
    let stats = sim.stats();
    assert_eq!(stats.mantles_started, 2, "a low mantle and a high one: {stats:?}");
    assert!(stats.ledges_refused > 0 && stats.ledge_casts > 0, "and the wall refused: {stats:?}");
}

/// The heroine on a zone's terrain (M6 W12b), counted from the first step: over its hills, against its cliff
/// pressing jump, and a second character dropped into its hole, every move, probe and cast of them a walk over
/// height fields.
#[test]
fn characters_on_terrain_do_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let cooked = support::terrain::cooked();
    let statics = zone_statics(None, Some(support::terrain::archived(&cooked)), &[]).expect("good");
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(PhysicsWorld::new(statics, sim.body_capacity()).expect("builds")).expect("room");
    let set = sapphire_gameplay::replay::player_moves().expect("the heroine's moves");
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).expect("a good one"));
    let moves = Some(sim.add_move_set(set));
    let on_ground = |x: f32, z: f32| Vec3::new(x, support::terrain::ground(x, z) + 0.3, z);
    let heroine = sim
        .spawn(ActorSpawn { position: on_ground(14.0, 14.0), moves, controller, ..ActorSpawn::default() })
        .expect("room");
    let hole = Vec3::new(5.5, 0.0, 5.0);
    let faller = sim
        .spawn(ActorSpawn { position: on_ground(hole.x, hole.z), controller, ..ActorSpawn::default() })
        .expect("room");
    let stick = sapphire_gameplay::Stick::new;
    // East to the cliff, north, west over the hills, south: each leg's last tick and its stick.
    let legs = [(90, stick(127, 0)), (200, stick(0, 127)), (330, stick(-127, 0)), (450, stick(0, -127))];
    let ticks: Vec<TickActions> = (0..450u32)
        .map(|tick| {
            let (_, stick) = legs.iter().copied().find(|(end, _)| tick < *end).expect("a leg");
            let buttons = if tick % 40 == 39 { Buttons::JUMP } else { Buttons::NONE };
            let mut actions = TickActions::NEUTRAL;
            actions.set(heroine, ActorActions { buttons, stick }).expect("room");
            actions
        })
        .collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
            let _ = sim.checksum();
        }
    });

    assert_eq!(counts.allocations, 0, "450 steps allocated {} times", counts.allocations);
    assert_eq!(sim.stats().allocations, 0, "and the stat agrees");
    let at = |actor: ActorId| sim.actor(actor).expect("there").position;
    // Her legs go round and come most of the way back.
    assert!(at(heroine).distance(on_ground(14.0, 14.0)) > 3.0, "she went somewhere: {}", at(heroine));
    let fallen = support::terrain::ground(hole.x, hole.z) - at(faller).y;
    assert!(fallen > 20.0, "through the hole: {} m under the ground", fallen);
}

/// A climbable wall 3 m tall, its face at z 1 facing −Z across x −3 to 3, with a climbable wing standing out from
/// its east end toward the climber, its west side an inside corner with the face (M6 A16a).
fn climbing_wall() -> Vec<StaticCollider> {
    let block = |id: u32, min: Vec3, max: Vec3, memberships: GroupMask| StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: (max - min) * 0.5 }),
        pose: Pose::at((min + max) * 0.5),
        memberships,
    };
    let climbable = Group::World | Group::Climbable;
    vec![
        block(0, Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0), Group::World.mask()),
        block(1, Vec3::new(-3.0, 0.0, 1.0), Vec3::new(3.0, 3.0, 3.0), climbable),
        block(2, Vec3::new(3.0, 0.0, -1.0), Vec3::new(5.0, 3.0, 1.0), climbable),
    ]
}

/// Two heroines climbing (M6 A16a), from the first step. One grabs the face, climbs up it and west round its
/// outside corner, lets go there and falls, grabs the west side from the floor and climbs it to its top, over
/// which she mantles. The other grabs the face further east, climbs east into the wing's inside corner, turns onto
/// the wing and climbs it to its top. The grabs' rays, the holds, the corners, the let-go and the top-outs' probes
/// allocate nothing.
#[test]
fn climbing_and_its_probes_in_the_step_do_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(PhysicsWorld::new(climbing_wall(), sim.body_capacity()).expect("builds"))
        .expect("room");
    let set = sapphire_gameplay::replay::player_moves().expect("the heroine's moves");
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).expect("a good one"));
    let moves = Some(sim.add_move_set(set));
    let heroines = [-2.0, 1.5].map(|x| {
        let position = Vec3::new(x, 0.0, 0.55);
        sim.spawn(ActorSpawn { position, moves, controller, ..ActorSpawn::default() }).expect("room")
    });
    let stick = sapphire_gameplay::Stick::new;
    let (still, toward, west, east) = (stick(0, 0), stick(0, 127), stick(-127, 0), stick(127, 0));
    // Each leg: the tick it lasts until, its stick, and whether it presses jump on its first tick.
    let outside = [
        (20, still, false),
        (60, toward, true),
        (110, west, false),
        (150, still, false),
        (180, still, true),
        (200, still, true),
        (290, east, false),
        (400, still, false),
    ];
    // Still once she's over the top, or the stick would run her off its far side.
    // East into the corner and on along the wing, the stick's meaning latched; released, then east again,
    // which on the wing's side is up it.
    let wing = [
        (20, still, false),
        (40, toward, true),
        (100, east, false),
        (102, still, false),
        (165, east, false),
        (400, still, false),
    ];
    let at = |legs: &[(u32, sapphire_gameplay::Stick, bool)], tick: u32| {
        let index = legs.iter().position(|(until, ..)| tick < *until).expect("a leg");
        let (_, stick, press) = legs[index];
        let first = index.checked_sub(1).map_or(0, |before| legs[before].0);
        let buttons = if press && tick == first { Buttons::JUMP } else { Buttons::NONE };
        ActorActions { buttons, stick }
    };
    let ticks: Vec<TickActions> = (0..400)
        .map(|tick| {
            let mut actions = TickActions::NEUTRAL;
            actions.set(heroines[0], at(&outside, tick)).expect("room");
            actions.set(heroines[1], at(&wing, tick)).expect("room");
            actions
        })
        .collect();

    let mut climbed = [0_u32; 2];
    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
            let _ = sim.checksum();
            for (climbed, heroine) in climbed.iter_mut().zip(heroines) {
                *climbed += u32::from(sim.actor(heroine).expect("alive").controller.state.climb.is_some());
            }
        }
    });

    assert_eq!(counts.allocations, 0, "400 steps allocated {} times", counts.allocations);
    assert_eq!(sim.stats().allocations, 0, "and the stat agrees");
    let stats = sim.stats();
    assert_eq!(
        (stats.climbs_started, stats.climb_top_outs),
        (3, 2),
        "three grabs and two top-outs: {stats:?}"
    );
    assert!(climbed.iter().all(|&ticks| ticks > 100), "{climbed:?} ticks on a face: {stats:?}");
    for heroine in heroines {
        let view = sim.actor(heroine).expect("alive");
        assert!((view.position.y - 3.0).abs() < 0.01, "both on a top: {}", view.position);
    }
}

/// Two heroines gliding (M6 A17), from the first step. Each starts high over a floor with a wall across it and
/// falls; one presses jump at once, too high to land on anything, glides, drops the glide with a press, opens
/// another and steers it west into the wall, against which it sinks, then lands; the other presses only low over
/// the floor, which refuses it, then lands and walks. The opening rays, the gliding ticks, the drop and the
/// landings allocate nothing.
#[test]
fn gliding_and_its_probes_in_the_step_do_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let block = |id: u32, min: Vec3, max: Vec3| StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: (max - min) * 0.5 }),
        pose: Pose::at((min + max) * 0.5),
        memberships: Group::World.mask(),
    };
    let statics = vec![
        block(0, Vec3::new(-100.0, -1.0, -100.0), Vec3::new(100.0, 0.0, 100.0)),
        block(1, Vec3::new(-12.0, 0.0, -20.0), Vec3::new(-10.0, 30.0, 40.0)),
    ];
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(PhysicsWorld::new(statics, sim.body_capacity()).expect("builds")).expect("room");
    let set = sapphire_gameplay::replay::player_moves().expect("the heroine's moves");
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).expect("a good one"));
    let moves = Some(sim.add_move_set(set));
    let heroines = [(0.0, 25.0), (5.0, 3.5)].map(|(x, height)| {
        let position = Vec3::new(x, height, 0.0);
        sim.spawn(ActorSpawn { position, moves, controller, ..ActorSpawn::default() }).expect("room")
    });
    let stick = sapphire_gameplay::Stick::new;
    let (still, west, ahead) = (stick(0, 0), stick(-127, 0), stick(0, 127));
    // Each leg: the tick it lasts until, its stick, and whether it presses jump on its first tick.
    let glider =
        [(2, still, false), (60, still, true), (70, still, true), (90, still, true), (900, west, false)];
    let faller =
        [(18, still, false), (19, still, true), (80, still, false), (200, ahead, false), (900, still, false)];
    let at = |legs: &[(u32, sapphire_gameplay::Stick, bool)], tick: u32| {
        let index = legs.iter().position(|(until, ..)| tick < *until).expect("a leg");
        let (_, stick, press) = legs[index];
        let first = index.checked_sub(1).map_or(0, |before| legs[before].0);
        let buttons = if press && tick == first { Buttons::JUMP } else { Buttons::NONE };
        ActorActions { buttons, stick }
    };
    let ticks: Vec<TickActions> = (0..900)
        .map(|tick| {
            let mut actions = TickActions::NEUTRAL;
            actions.set(heroines[0], at(&glider, tick)).expect("room");
            actions.set(heroines[1], at(&faller, tick)).expect("room");
            actions
        })
        .collect();

    let mut glided = 0_u32;
    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
            let _ = sim.checksum();
            let state = sim.actor(heroines[0]).expect("alive").controller.state;
            glided += u32::from(state.traversal == TraversalMode::Gliding);
        }
    });

    assert_eq!(counts.allocations, 0, "900 steps allocated {} times", counts.allocations);
    assert_eq!(sim.stats().allocations, 0, "and the stat agrees");
    let stats = sim.stats();
    assert_eq!((stats.glides_started, stats.glide_casts), (2, 3), "two glides, a refused press: {stats:?}");
    assert!(glided > 600, "{glided} ticks gliding: {stats:?}");
    for heroine in heroines {
        let state = sim.actor(heroine).expect("alive").controller.state;
        assert_eq!(state.traversal, TraversalMode::None, "both landed: {state:?}");
        assert!(sim.actor(heroine).expect("alive").position.y.abs() < 1e-3, "on the floor");
    }
    let glider = sim.actor(heroines[0]).expect("alive").position;
    assert!(glider.x > -10.0 - 0.3 - 0.05 && glider.x < -9.5, "came down along the wall: {glider}");
}

/// Two heroines grappling (M6 A18), from the first step, in a zone of three anchors over a floor with a wall. One
/// falls, presses jump and grapples the first anchor, swings, lets go and lands; jumps, and pressing again in the
/// air grapples the second, ahead of where she landed, and lands again. The other presses with the third, behind
/// the wall, nearest: its ray meets the wall, the next ray reaches the first, and she grapples that and lands. The
/// anchors weighed in distance order, the rays, the forced moves, their flight and the landings allocate nothing.
#[test]
fn grappling_and_its_rays_in_the_step_do_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let block = |id: u32, min: Vec3, max: Vec3| StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: (max - min) * 0.5 }),
        pose: Pose::at((min + max) * 0.5),
        memberships: Group::World.mask(),
    };
    let statics = vec![
        block(0, Vec3::new(-100.0, -1.0, -100.0), Vec3::new(100.0, 0.0, 100.0)),
        block(1, Vec3::new(4.0, 3.0, 1.8), Vec3::new(8.0, 9.0, 2.2)),
    ];
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(PhysicsWorld::new(statics, sim.body_capacity()).expect("builds")).expect("room");
    let zone = ZoneDocument::from_ron(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), anchors: [
            (name: "first", position: (0.0, 6.0, 4.0), reach: 8.0),
            (name: "second", position: (0.0, 6.5, 10.0), reach: 8.0),
            (name: "walled", position: (6.0, 6.0, 4.0), reach: 8.0),
        ]))"#,
    )
    .expect("a good zone");
    let zone = zone.cook(ZoneGeometry::default()).expect("cooks").to_cooked().expect("archives");
    let cast = ZoneCast { moves: &[], controller: None };
    sim.set_zone(Zone::read(&zone).expect("reads"), cast, |_| None).expect("starts");
    let set = sapphire_gameplay::replay::player_moves().expect("the heroine's moves");
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).expect("a good one"));
    let moves = Some(sim.add_move_set(set));
    let heroines = [0.0, 6.0].map(|x| {
        let position = Vec3::new(x, 3.0, 0.0);
        sim.spawn(ActorSpawn { position, moves, controller, ..ActorSpawn::default() }).expect("room")
    });
    let presses = [[3, 150, 160], [3, 3, 3]];
    let ticks: Vec<TickActions> = (0..600)
        .map(|tick| {
            let mut actions = TickActions::NEUTRAL;
            for (heroine, at) in heroines.iter().zip(presses) {
                let buttons = if at.contains(&tick) { Buttons::JUMP } else { Buttons::NONE };
                let stick = sapphire_gameplay::Stick::CENTER;
                actions.set(*heroine, ActorActions { buttons, stick }).expect("room");
            }
            actions
        })
        .collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
            let _ = sim.checksum();
        }
    });

    assert_eq!(counts.allocations, 0, "600 steps allocated {} times", counts.allocations);
    assert_eq!(sim.stats().allocations, 0, "and the stat agrees");
    let stats = sim.stats();
    let grapples = (stats.grapples_started, stats.grapples_refused, stats.grapple_casts);
    assert_eq!(grapples, (3, 0, 4), "three grapples, one past a walled anchor: {stats:?}");
    for heroine in heroines {
        let view = sim.actor(heroine).expect("alive");
        assert!(
            view.moves.current.is_none() && view.position.y.abs() < 1e-3,
            "both landed: {}",
            view.position
        );
    }
    let first = sim.actor(heroines[0]).expect("alive").position;
    assert!(first.z > 10.0, "past the second anchor: {first}");
}

/// Two heroines swimming (M6 A19), from the first step, in a zone with a pool of water over a bed with a deck at
/// its west side. Both fall in: one swims east, dives with a press of dodge, swims under, comes back up with
/// another and swims west to the deck's side, where a press of jump climbs her out over it; the other treads water
/// and swims round. The water's samples, the floor's rays, the dive, the surfacing and the climb out's probe and
/// mantle allocate nothing, and the casts are counted: one ray a tick for each pair of feet under the surface.
#[test]
fn swimming_and_its_rays_in_the_step_do_not_allocate_from_the_first_tick() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let block = |id: u32, min: Vec3, max: Vec3| StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: (max - min) * 0.5 }),
        pose: Pose::at((min + max) * 0.5),
        memberships: Group::World.mask(),
    };
    let statics = vec![
        block(0, Vec3::new(-60.0, -4.0, -60.0), Vec3::new(60.0, -3.0, 60.0)),
        block(1, Vec3::new(-60.0, -4.0, -60.0), Vec3::new(-6.0, 0.0, 60.0)),
    ];
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(PhysicsWorld::new(statics, sim.body_capacity()).expect("builds")).expect("room");
    let zone = ZoneDocument::from_ron(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), water: [
            (name: "pool", shape: Lake(outline: [(-6.0, -40.0), (50.0, -40.0), (50.0, 40.0), (-6.0, 40.0)], height: -0.25)),
        ]))"#,
    )
    .expect("a good zone");
    let reflections = Some(sapphire_serialize::AssetId::from_bytes([0x77; 16]));
    let geometry = ZoneGeometry { reflections, ..ZoneGeometry::default() };
    let zone = zone.cook(geometry).expect("cooks").to_cooked().expect("archives");
    let cast = ZoneCast { moves: &[], controller: None };
    sim.set_zone(Zone::read(&zone).expect("reads"), cast, |_| None).expect("starts");
    let set = sapphire_gameplay::replay::player_moves().expect("the heroine's moves");
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).expect("a good one"));
    let moves = Some(sim.add_move_set(set));
    let heroines = [0.0, 6.0].map(|x| {
        let position = Vec3::new(x, 0.5, 0.0);
        sim.spawn(ActorSpawn { position, moves, controller, ..ActorSpawn::default() }).expect("room")
    });
    let stick = sapphire_gameplay::Stick::new;
    let (still, east, west, round) = (stick(0, 0), stick(127, 0), stick(-127, 0), stick(0, 64));
    // Each leg: the tick it lasts until, its stick, and the button it presses on its first tick.
    let none = Buttons::NONE;
    let swimmer = [
        (60, still, none),
        (150, east, none),
        (260, still, Buttons::DODGE),
        (330, west, none),
        (400, still, Buttons::DODGE),
        (640, west, none),
        (660, west, Buttons::JUMP),
        (900, still, none),
    ];
    let treader = [(200, still, none), (500, round, none), (900, east, none)];
    let at = |legs: &[(u32, sapphire_gameplay::Stick, Buttons)], tick: u32| {
        let index = legs.iter().position(|(until, ..)| tick < *until).expect("a leg");
        let (_, stick, press) = legs[index];
        let first = index.checked_sub(1).map_or(0, |before| legs[before].0);
        let buttons = if tick == first { press } else { Buttons::NONE };
        ActorActions { buttons, stick }
    };
    let ticks: Vec<TickActions> = (0..900)
        .map(|tick| {
            let mut actions = TickActions::NEUTRAL;
            actions.set(heroines[0], at(&swimmer, tick)).expect("room");
            actions.set(heroines[1], at(&treader, tick)).expect("room");
            actions
        })
        .collect();

    let (mut swum, mut dived) = (0_u32, 0_u32);
    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &ticks {
            sim.step(actions);
            let _ = sim.checksum();
            for heroine in heroines {
                let state = sim.actor(heroine).expect("alive").controller.state;
                swum += u32::from(state.traversal == TraversalMode::Swimming);
                dived += u32::from(state.traversal == TraversalMode::Diving);
            }
        }
    });

    assert_eq!(counts.allocations, 0, "900 steps allocated {} times", counts.allocations);
    assert_eq!(sim.stats().allocations, 0, "and the stat agrees");
    let stats = sim.stats();
    assert_eq!((stats.swims_started, stats.dives_started), (2, 1), "{stats:?}");
    assert!(stats.mantles_started >= 1, "a climb out: {stats:?}");
    assert!(swum > 1000 && dived > 60, "{swum} ticks swimming, {dived} diving");
    // Two rays a tick (down for the floor, up for ground over the surface) for each pair of feet in the water,
    // swimming or not yet: from the fall's first tick under
    // the surface to the climb out.
    assert!(stats.swim_casts >= 2 * u64::from(swum + dived) && stats.swim_casts <= 3600, "{stats:?}");
    let out = sim.actor(heroines[0]).expect("alive");
    assert!(out.position.x < -6.0 && out.position.y.abs() < 1e-3, "out on the deck: {}", out.position);
    assert_eq!(sim.actor(heroines[1]).expect("alive").controller.state.traversal, TraversalMode::Swimming);
}

/// `count` different characters on the mesh arena.
fn characters(count: usize) -> (Simulation, Vec<ActorId>) {
    let mut sim = Simulation::new(SimConfig { max_actors: 16, ..SimConfig::default() });
    let world = PhysicsWorld::new(mesh_arena::statics(), sim.body_capacity()).expect("the arena builds");
    sim.set_physics_world(world).expect("it has room");
    let profiles =
        mesh_arena::profiles().map(|profile| sim.add_controller_profile(&profile).expect("a good one"));
    let actors = (0..count)
        .map(|index| {
            let (position, profile) = mesh_arena::start(index);
            sim.spawn(ActorSpawn { position, controller: Some(profiles[profile]), ..ActorSpawn::default() })
                .expect("room")
        })
        .collect();
    (sim, actors)
}

/// A pool that's too small refuses inside a step, and that doesn't allocate either.
#[test]
fn a_full_pool_refuses_without_allocating() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut sim = Simulation::new(SimConfig { max_actors: 2, ..SimConfig::default() });
    let moves = sim.add_move_set(slice());
    add_melee_buttons(&mut sim);
    let actor = sim.spawn(ActorSpawn { moves: Some(moves), ..ActorSpawn::default() }).expect("room");
    let spawn = press(actor, Buttons::JUMP);

    let ((), counts) = alloc::count_in_scope(|| {
        for tick in 0..240 {
            // Pressed every other tick, so it's a new press each time.
            sim.step(if tick % 2 == 0 { &spawn } else { &TickActions::NEUTRAL });
        }
    });

    assert_eq!(counts.allocations, 0, "{} allocations", counts.allocations);
    assert!(sim.stats().spawns_refused > 0, "the pool filled");
}

/// A replay may check every tick, under the same count.
#[test]
fn checksums_do_not_allocate() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let (mut sim, actors) = world(1);
    for tick in 0..200 {
        sim.step(&script(tick, &actors));
    }
    let (checksum, counts) = alloc::count_in_scope(|| sim.checksum());
    assert_ne!(checksum, 0);
    assert_eq!(counts.allocations, 0);
}

/// A recording of the sweep script from the melee scenario.
fn recorded(ticks: u32) -> Replay {
    let scenario = &SCENARIOS[0];
    let mut recording = Recording::new(scenario, scenario.config).expect("sets up");
    let mut source = find_script("melee-sweep").expect("listed");
    for _ in 0..ticks {
        recording.step(&mut source).expect("short");
    }
    recording.finish().0
}

/// Spec §9's gate 4, as a player sees it: every tick of a replay, the file's cursor and the
/// checksums around each step included.
#[test]
fn a_replay_runs_with_no_allocation_in_any_step() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut player = Player::new(recorded(2000), &SCENARIOS).expect("starts");
    let ((), counts) = alloc::count_in_scope(|| {
        // Past where a trail's reserved room would run out, it's the trail that grows, outside the
        // step. This run stays within it, so the whole of a tick costs nothing.
        while player.step() {}
    });
    assert_eq!(counts.allocations, 0, "2000 ticks allocated {} times", counts.allocations);
    let played = player.finish();
    assert_eq!(played.allocation_gate(), Ok(()));
    assert_eq!(played.stats.allocations, 0);
    assert_eq!(played.stats.steps, 2000);
}

/// The world's own system, added the way a scenario can: it allocates from its 40th run.
fn allocates_from_the_40th_step(mut runs: Local<'_, u32>) {
    *runs += 1;
    if *runs >= 40 {
        std::hint::black_box(Vec::<u8>::with_capacity(64));
    }
}

fn nothing() {}

fn with_an_allocating_system(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    let cast = melee(sim)?;
    sim.add_combat_system(CombatSet::Moves, allocates_from_the_40th_step);
    Ok(cast)
}

fn with_a_system_that_does_nothing(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    let cast = melee(sim)?;
    sim.add_combat_system(CombatSet::Moves, nothing);
    Ok(cast)
}

/// The gate bites: a step that allocates fails the run, and names the first tick that did.
#[test]
fn the_allocation_gate_bites_a_step_that_allocates() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let scenarios = [Scenario { setup: ScenarioSetup::Code(with_an_allocating_system), ..SCENARIOS[0] }];
    let mut player = Player::new(recorded(100), &scenarios).expect("starts");
    player.run_to_end();
    let played = player.finish();
    let failure = played.allocation_gate().expect_err("a step allocated");
    assert_eq!(failure, StepAllocated { first_tick: 40, allocations: 61 });
    assert!(failure.to_string().contains("first at tick 40"), "{failure}");

    // The same world without the allocation passes, so it's the allocation it bit on, and adding a
    // system costs its first step nothing.
    let scenarios =
        [Scenario { setup: ScenarioSetup::Code(with_a_system_that_does_nothing), ..SCENARIOS[0] }];
    let mut player = Player::new(recorded(100), &scenarios).expect("starts");
    player.run_to_end();
    assert_eq!(player.finish().allocation_gate(), Ok(()));
}

/// Allocates every time, and counts its runs where a test can read them.
fn allocates_between_steps(mut runs: ResMut<'_, BetweenRuns>) {
    runs.0 += 1;
    std::hint::black_box(Vec::<u8>::with_capacity(64));
}

#[derive(Resource, Default)]
struct BetweenRuns(u32);

fn with_an_allocating_system_between_steps(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
    let cast = melee(sim)?;
    sim.insert_resource(BetweenRuns::default());
    sim.add_between_steps_system(allocates_between_steps);
    Ok(cast)
}

/// What runs between steps runs after every one, whoever steps the simulation, and stays out of the step's
/// count and time: what a script VM's collector relies on.
#[test]
fn between_steps_runs_once_a_step_outside_the_gate() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let scenarios =
        [Scenario { setup: ScenarioSetup::Code(with_an_allocating_system_between_steps), ..SCENARIOS[0] }];
    let mut player = Player::new(recorded(100), &scenarios).expect("starts");
    player.run_to_end();
    assert_eq!(player.simulation().world().resource::<BetweenRuns>().0, 100);
    let played = player.finish();
    assert_eq!(played.allocation_gate(), Ok(()));
    assert_eq!(played.stats.allocations, 0);
}

/// With no counting allocator [`sapphire_gameplay::SimStats::allocations`] stays 0 whatever a step
/// does, so a bench holding a step to it without one would check nothing.
#[test]
fn every_bench_reading_the_allocation_stat_can_count() {
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut reading = Vec::new();
    for entry in std::fs::read_dir(&examples).expect("the examples are there") {
        let path = entry.expect("readable").path();
        let source = std::fs::read_to_string(&path).expect("readable");
        if source.contains(".allocations") {
            let installs = source.contains("#[global_allocator]") && source.contains("alloc::is_installed()");
            assert!(installs, "{} reads what it can't count", path.display());
            reading.push(path);
        }
    }
    assert!(!reading.is_empty(), "the benches moved, or this test has nothing to look at");
}

/// Every button at once on alternate ticks into a long move with nothing to take them: the ring fills
/// and gives up its oldest presses.
#[test]
fn a_full_ring_gives_up_its_oldest_without_allocating() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let intents: String = [("a", "Light"), ("b", "Heavy"), ("c", "Dodge"), ("d", "Skill"), ("e", "Ultimate")]
        .map(|(name, button)| format!(r#"(name: "{name}", button: {button}, buffer: 15),"#))
        .concat();
    let document = MoveSetDocument::parse(&format!(
        r#"(
            type: "sapphire::moves::MoveSetDocument",
            version: 1,
            data: (
                intents: [{intents}],
                neutral: [(intent: "a", move: "long")],
                moves: [(name: "long", startup: 1, active: 1, recovery: 400)],
            ),
        )"#
    ))
    .expect("parses");
    let mut sim = Simulation::new(SimConfig::default());
    let moves = sim.add_move_set(document.compile().expect("compiles"));
    let actor = sim.spawn(ActorSpawn { moves: Some(moves), ..ActorSpawn::default() }).expect("room");
    let all = Buttons::LIGHT | Buttons::HEAVY | Buttons::DODGE | Buttons::SKILL | Buttons::ULTIMATE;
    let mash = press(actor, all);

    let ((), counts) = alloc::count_in_scope(|| {
        for tick in 0..200 {
            sim.step(if tick % 2 == 0 { &mash } else { &TickActions::NEUTRAL });
        }
    });

    assert_eq!(counts.allocations, 0, "{} allocations", counts.allocations);
    let stats = sim.stats();
    assert!(stats.intents_overwritten > 0, "{stats:?}");
    assert!(sim.intents(actor).expect("alive").len() <= INTENT_RING_LEN);
}

/// More cues in one step than the queue holds, hit volumes past an actor's limit, warp windows and
/// a forced start, at a high time scale that crosses several windows a step.
#[test]
fn an_overfull_step_counts_what_it_drops_without_allocating() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let cues: String = (0..48).map(|cue| format!(r#"(name: "cue_{cue}", at: {}),"#, cue % 12)).collect();
    let hitboxes: String = (0..12)
        .map(|at| {
            format!(
                r#"(name: "hit_{at}", from: {at}, to: {}, path: "blade", shape: Sphere(radius: 0.5)),"#,
                at + 1
            )
        })
        .collect();
    let document = MoveSetDocument::parse(&format!(
        r#"(
            type: "sapphire::moves::MoveSetDocument",
            version: 1,
            data: (
                intents: [(name: "go", button: Light, buffer: 15)],
                neutral: [(intent: "go", move: "busy")],
                moves: [(
                    name: "busy",
                    startup: 2,
                    active: 10,
                    recovery: 2,
                    motion: (
                        root: [(at: 12, offset: (0.0, 0.0, 2.0))],
                        paths: [(name: "blade", keys: [(at: 0, offset: (0.0, 1.0, 1.0))])],
                    ),
                    hitboxes: [{hitboxes}],
                    hurtboxes: [
                        (name: "a", from: 0, to: 12, state: Off),
                        (name: "b", from: 0, to: 12, state: Off),
                        (name: "c", from: 0, to: 12, state: Off),
                        (name: "d", from: 0, to: 12, state: Off),
                        (name: "e", from: 0, to: 12, state: Off),
                    ],
                    warps: [(from: 0, to: 12, max_distance: 1.0, max_turn: 0.5, keep: 0.5)],
                    cues: [{cues}],
                )],
            ),
        )"#
    ))
    .expect("parses");
    let set: MoveSet = document.compile().expect("compiles");
    let mut sim = Simulation::new(SimConfig::default());
    let moves = sim.add_move_set(set);
    let actors: Vec<_> = (0..8)
        .map(|x| {
            let position = Vec3::new(x as f32, 0.0, 0.0);
            sim.spawn(ActorSpawn { position, moves: Some(moves), ..ActorSpawn::default() }).expect("room")
        })
        .collect();
    let mut go = TickActions::NEUTRAL;
    for &actor in &actors {
        go.set(actor, ActorActions { buttons: Buttons::LIGHT, ..ActorActions::NEUTRAL }).expect("room");
        assert!(sim.set_warp_target(actor, WarpTarget::Point(Vec3::new(0.0, 0.0, 9.0))));
        let mut clock = sim.clock_mut(actor).expect("alive");
        clock.0.push_scale(ScaleSource::Debug, 12_000).expect("room");
    }

    let ((), counts) = alloc::count_in_scope(|| {
        for tick in 0..120 {
            sim.step(if tick % 4 == 0 { &go } else { &TickActions::NEUTRAL });
        }
    });

    assert_eq!(counts.allocations, 0, "{} allocations", counts.allocations);
    let stats = sim.stats();
    assert!(stats.cues_dropped > 0 && stats.volumes_dropped > 0, "{stats:?}");
    assert!(sim.force_move(actors[0], Name::new("busy")));
    let ((), counts) = alloc::count_in_scope(|| sim.step(&TickActions::NEUTRAL));
    assert_eq!(counts.allocations, 0);
}

/// A live edit (M2 T2) is made between steps, and allocates there. The steps around it don't, however
/// many hurtboxes the new revision puts back and whatever is running through it: the frame of a reload
/// holds rule R6 like any other.
#[test]
fn steps_do_not_allocate_across_a_live_edit() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let (mut sim, actors) = world(1);
    let moves = sim.actor(actors[0]).expect("alive").moves.set.expect("a set");
    let ticks: Vec<TickActions> = (0..400).map(|tick| script(tick, &actors)).collect();
    let (before, after) = ticks.split_at(200);
    let ((), counts) = alloc::count_in_scope(|| {
        for actions in before {
            sim.step(actions);
        }
    });
    assert_eq!(counts.allocations, 0);

    let mut document = MoveSetDocument::parse(SLICE).expect("parses");
    document.moves[0].recovery += 2;
    if let Some(fighter) = &mut document.fighter {
        fighter.health += 50;
        // How it moves, the capsule included, which comes out of the world and goes back in.
        fighter.movement = Some(ControllerProfile {
            run_speed: 8.0,
            height: 1.9,
            radius: 0.35,
            ..ControllerProfile::default()
        });
    }
    assert!(sim.replace_move_set(moves, document.compile().expect("compiles")).is_some());

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in after {
            sim.step(actions);
        }
    });
    assert_eq!(counts.allocations, 0, "{} allocations after the edit", counts.allocations);
    assert_eq!(sim.stats().allocations, 0, "and the stat agrees");
}

/// Hit queries, counted from the very first sweep, on everything a sweep can do: turning, stopping at
/// a wall, re-arming, freezing, hurtboxes moving, coming and going, and every limit past full. Plain
/// inputs, so this needs no move system.
#[test]
fn hit_queries_do_not_allocate_from_the_first_sweep() {
    if !PER_THREAD_COUNTS {
        return;
    }
    const ATTACKERS: u32 = 40;
    const CROWD: u32 = 24;
    let actor = |raw: u32| ActorId::from_raw(raw).expect("not zero");

    let wall = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(0.1, 3.0, 3.0) }),
        pose: Pose::at(Vec3::new(1.5, 1.0, 0.0)),
        memberships: Group::World.mask(),
    };
    let mut physics = PhysicsWorld::new(vec![wall], CROWD as usize).expect("it builds");

    // One path around a half circle a tick at a time, turning as it goes.
    let samples = (0..=30)
        .map(|tick| {
            let angle = tick as f32 * 0.1;
            let (sin, cos) = det::sin_cos(angle);
            PathSample {
                translation: [2.0 * cos, 1.0, 2.0 * sin],
                rotation: det::quat_from_rotation_z(angle).to_array(),
            }
        })
        .collect();
    let path = BakedPath::new(Name::new("blade"), samples);
    let shapes = [
        Shape::Sphere { radius: 0.1 },
        Shape::Capsule { half_height: 0.5, radius: 0.05 },
        Shape::Box { half_extents: Vec3::new(0.3, 0.1, 0.02) },
    ];
    let groups = [Name::new("first"), Name::new("second")];
    let rearm = [10, 20];
    // All within the half circle's reach: rows of them from its middle out.
    let chest = |index: u32| {
        let (sin, cos) = det::sin_cos(index as f32 * 0.125);
        PathSample { translation: [2.0 * cos, 1.0, 2.0 * sin], ..PathSample::IDENTITY }
    };

    let mut hits = HitQuery::new();
    let ((), counts) = alloc::count_in_scope(|| {
        for tick in 0_u64..2000 {
            // Hurtboxes come and go, and move.
            let root = ActorTransform { position: Vec3::X * det::sin(tick as f32 * 0.05) * 0.1, yaw: 0.0 };
            for index in 0..CROWD {
                let owner = actor(1000 + index);
                let id = HurtboxId::new(owner, 0).expect("in range");
                if tick % 97 == u64::from(index) {
                    remove_hurtboxes(&mut physics, owner);
                }
                let shape = match (tick + u64::from(index)) % 11 {
                    0 => None,
                    1 => Some(Shape::Sphere { radius: 0.4 }),
                    _ => Some(Shape::Sphere { radius: 0.3 }),
                };
                id.set(&mut physics, shape, root, chest(index), Faction::NONE).expect("fits");
            }

            // Every attacker's volumes along the table, at speeds that change.
            let speed = [1000, 3000, 100, 0][(tick / 40 % 4) as usize];
            for attacker in 0..ATTACKERS {
                let reading = (tick * 1000 + u64::from(attacker) * 500) % 30_000;
                let previous = reading.saturating_sub(speed);
                let delta = SimDuration::from_subticks(speed);
                let spin = ActorTransform { yaw: speed as f32 * 0.0002, ..root };
                for volume in 0..3_u16 {
                    hits.sweep(
                        &physics,
                        &VolumeSweep {
                            dodgeable: true,
                            attacker: actor(1 + attacker),
                            faction: Faction::NONE,
                            instance: (tick / 40) as u32,
                            volume,
                            group: groups[usize::from(volume % 2)],
                            rearm: if volume == 0 { &rearm } else { &[] },
                            shape: shapes[usize::from(volume)],
                            path: &path,
                            blocked_by: if volume == 1 { Group::World.mask() } else { GroupMask::NONE },
                            owner: OwnerStep {
                                delta,
                                reading: SimDuration::from_subticks(reading),
                                root_before: root,
                                root_after: spin,
                            },
                            from: SimDuration::from_subticks(previous),
                            to: SimDuration::from_subticks(reading),
                        },
                    );
                }
            }
            hits.finish_step();
            if tick % 500 == 499 {
                hits.forget_actor(actor(1));
                hits.forget_actor(actor(1000));
            }
        }
    });

    assert_eq!(counts.allocations, 0, "{} bytes allocated in hit queries", counts.bytes);
    let stats = hits.stats();
    assert!(stats.frozen_skips > 0, "some steps were frozen: {stats:?}");
    assert!(stats.events > 1000, "the fight must land hits: {stats:?}");
    assert!(stats.volumes_stopped > 0, "and stop at walls: {stats:?}");
    assert!(stats.contacts_dropped > 0, "and overflow every limit: {stats:?}");
    assert!(stats.events_dropped > 0, "{stats:?}");
    assert!(stats.hits_refused > 0, "{stats:?}");
    assert!(hits.record_count() <= MAX_HIT_RECORDS);
}

/// Hashing what hit queries keep, through a simulation's checksum, allocates nothing either.
#[test]
fn a_simulations_hit_state_hashes_without_allocating() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let sim = Simulation::new(SimConfig::default());
    assert!(sim.hits().events().is_empty());
    let (checksum, counts) = alloc::count_in_scope(|| sim.checksum());
    assert_ne!(checksum, 0);
    assert_eq!(counts.allocations, 0);
}

/// The replay suite's perfect dodges in real steps, from the first: a volume placed, found by a sweep and
/// taken out again, the slowdown and its counter-scale pushed and replaced and popped, the cue, a counter
/// window read, opened, fired from and let lapse, and what the counter lands.
#[test]
fn perfect_dodges_and_counters_allocate_nothing_from_the_first_step() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let scenario = find_scenario(&SCENARIOS, "duel").expect("listed");
    let script = find_script("dodge-counter").expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("sets up");
    let scripted: Vec<TickActions> =
        (0..u64::from(script.ticks)).map(|tick| script.actions(tick, &cast)).collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &scripted {
            sim.step(actions);
        }
    });
    assert_eq!(counts.allocations, 0);
    let stats = sim.stats();
    assert_eq!(stats.allocations, 0);
    assert_eq!(stats.perfect_dodges, 3, "or that wasn't tested: {stats:?}");
    assert_eq!(stats.counters_fired, 2, "or that wasn't tested: {stats:?}");
    assert!(sim.hits().stats().dodge_touches >= 3);
}

/// A warp window long enough to read its root's path from a total, across a live edit that makes that
/// path for a new revision, between steps. Nothing in a step does (rule R6).
#[test]
fn a_long_warp_allocates_nothing_from_the_first_step() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let set = |edge: f32| {
        let text = format!(
            r#"(
                type: "sapphire::moves::MoveSetDocument",
                version: 1,
                data: (
                    intents: [(name: "go", button: Light, buffer: 8, priority: 1)],
                    neutral: [(intent: "go", move: "long")],
                    moves: [(
                        name: "long",
                        startup: 0,
                        active: 1,
                        recovery: 599,
                        motion: (root: [(at: 600, offset: (0.0, 0.0, {edge:?}), yaw: 0.0)]),
                        warps: [(from: 0, to: 600, max_distance: 1.0, max_turn: 0.5, keep: 0.5)],
                    )],
                ),
            )"#
        );
        MoveSetDocument::parse(&text).expect("parses").compile().expect("compiles")
    };
    let mut sim = Simulation::new(SimConfig::default());
    let moves = sim.add_move_set(set(1.0));
    let actor = sim.spawn(ActorSpawn { moves: Some(moves), ..ActorSpawn::default() }).expect("room");
    sim.set_warp_target(actor, WarpTarget::Point(Vec3::new(0.5, 0.0, 3.0)));
    sim.force_move(actor, Name::new("long"));
    let ((), before) = alloc::count_in_scope(|| {
        for _ in 0..100 {
            sim.step(&TickActions::NEUTRAL);
        }
    });
    sim.tune_move_set(moves, set(2.0)).expect("it's this library's");
    let ((), after) = alloc::count_in_scope(|| {
        for _ in 0..100 {
            sim.step(&TickActions::NEUTRAL);
        }
    });
    assert_eq!((before.allocations, after.allocations), (0, 0));
    assert!(sim.actor(actor).expect("alive").moves.windows.warp, "it's still warping");
}

/// A brain from its first thought to its target's fall and past it: it walks, circles, draws, presses,
/// reacts, gets up and stands, and nothing it does allocates (rule R6).
#[test]
fn a_brain_allocates_nothing_from_the_first_step() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("sets up");
    let script = find_script("fight-back").expect("listed");
    let scripted: Vec<TickActions> =
        (0..u64::from(script.ticks)).map(|tick| script.actions(tick, &cast)).collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for actions in &scripted {
            sim.step(actions);
        }
    });
    assert_eq!(counts.allocations, 0);
    let stats = sim.stats();
    assert_eq!(stats.allocations, 0);
    assert!(stats.moves_started > 20, "{stats:?}");
    assert!(stats.reactions_forced > 5, "{stats:?}");
    assert_eq!(stats.defeats, 1, "that wasn't a whole fight: {stats:?}");
}

/// A fight's worth of the test content's moves in real steps, from the first: hurtboxes placed, sweeps
/// and hits, reactions forced through whatever's running, hitstop, pushes, a poise break, a defeat with a
/// finish freeze, slow motion, cues, and a despawn with its records and bodies. Everyone's in reach, and
/// nobody's in charge.
#[test]
fn a_fight_with_hits_landing_allocates_nothing_from_the_first_step() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut sim = Simulation::new(SimConfig::default());
    // Few enough hit points and little enough poise that someone breaks, and someone falls, before
    // the pushes part them for good.
    let frail = SLICE.replacen("health: 300", "health: 40", 1).replacen("poise: 60", "poise: 20", 1);
    let frail = MoveSetDocument::parse(&frail).expect("parses");
    let moves = Some(sim.add_move_set(frail.compile().expect("compiles")));
    let attacker = sim.spawn(ActorSpawn { moves, ..ActorSpawn::default() }).expect("room");
    let position = Vec3::new(0.0, 0.0, 1.6);
    let target = sim
        .spawn(ActorSpawn { position, yaw: 3.0, moves, controller: None, ..ActorSpawn::default() })
        .expect("room");
    let at = Vec3::X;
    let second = sim
        .spawn(ActorSpawn { position: at, yaw: -1.0, moves, controller: None, ..ActorSpawn::default() })
        .expect("room");
    let scripted: Vec<TickActions> = (0..2400_u64)
        .map(|tick| {
            let mut actions = TickActions::NEUTRAL;
            let every = |period, offset| tick % period == offset;
            let mut press = |actor, buttons| {
                actions.set(actor, ActorActions { buttons, ..ActorActions::default() }).expect("room");
            };
            press(
                attacker,
                match () {
                    () if every(40, 0) => Buttons::LIGHT,
                    () if every(90, 20) => Buttons::HEAVY,
                    () if every(130, 70) => Buttons::ULTIMATE,
                    _ => Buttons::NONE,
                },
            );
            press(target, if every(90, 45) { Buttons::DODGE } else { Buttons::NONE });
            press(second, if every(55, 5) { Buttons::SKILL } else { Buttons::NONE });
            actions
        })
        .collect();

    let ((), counts) = alloc::count_in_scope(|| {
        for (tick, actions) in scripted.iter().enumerate() {
            if tick == 1200 {
                sim.request_slow_motion(200, 30);
            }
            sim.step(actions);
        }
    });
    assert_eq!(counts.allocations, 0);
    let stats = sim.stats();
    assert_eq!(stats.allocations, 0);
    assert!(stats.hits_applied > 5, "{stats:?}");
    assert!(stats.reactions_forced > 3, "{stats:?}");
    assert!(stats.poise_breaks > 0, "{stats:?}");
    assert!(stats.defeats > 0, "nobody fell, so that wasn't tested: {stats:?}");
    assert!(sim.actors().any(|view| view.fighter.is_defeated()), "{stats:?}");

    let ((), counts) = alloc::count_in_scope(|| {
        sim.despawn(target);
        sim.despawn(attacker);
        sim.step(&TickActions::NEUTRAL);
    });
    assert_eq!(counts.allocations, 0, "a despawn gives room back and takes none");
}

/// Built-in reset has a sealed mutation contract and keeps its full lifecycle inside this scope.
#[test]
fn restarting_a_builtin_fight_reuses_capacity_and_matches_a_fresh_world() {
    if !PER_THREAD_COUNTS {
        return;
    }
    assert!(alloc::is_installed());
    for party in [false, true] {
        let prepared = sapphire_gameplay::replay::PreparedFight::new(party).expect("prepares");
        let live = sapphire_gameplay::replay::LiveMoves::default();
        let scenario =
            find_scenario(&SCENARIOS, if party { "party" } else { "arena-fight" }).expect("listed");
        let mut world = prepared.start_resettable(scenario.config, &live).expect("starts");
        for length in [37, 400, 2000] {
            let (mut fresh, cast) = scenario.start(scenario.config).expect("independent constructor");
            assert_eq!(world.cast(), cast);
            for tick in 0..length {
                assert_eq!(world.checksum(), fresh.checksum(), "party={party}, tick={tick}");
                let actions = find_script("fight-back").expect("listed").actions(tick, &cast);
                world.step(&actions);
                fresh.step(&actions);
            }
            let scope = alloc::AllocScope::begin();
            world.restart().expect("unchanged valid sets");
            let counts = scope.counts();
            assert_eq!(counts.allocations, 0, "party={party}, length={length}: {counts:?}");
            assert_eq!(world.tick(), 0);
            let (fresh, _) = scenario.start(scenario.config).expect("fresh initial resource counters");
            assert_eq!(world.stats(), fresh.stats());
            assert_eq!(world.hits().stats(), fresh.hits().stats());
            assert_eq!(world.physics().body_count(), fresh.physics().body_count());
            assert_eq!(world.physics().static_count(), fresh.physics().static_count());
            assert_eq!(world.physics().body_capacity(), fresh.physics().body_capacity());
            assert_eq!(world.physics().take_stats(), fresh.physics().take_stats());
            assert_eq!(
                world.move_library().current_revision(
                    world.actor(world.cast()[0]).expect("alive").moves.set.expect("the player has a set")
                ),
                Some(0)
            );
        }
    }
}
