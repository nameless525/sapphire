use sapphire_moves::MoveSetDocument;
use sapphire_physics::{ColliderId, PhysicsWorld, StaticCollider, StaticShape, WorldError};
use sapphire_time::ScaleSource;

use super::*;
use crate::actions::{ActorActions, Buttons, Stick, TickActions};
use crate::actors::ActorTable;
use crate::controller::{CharacterController, PhysicsWorldError, actor_body};
use crate::fixtures::slice;
use crate::resolve::{Fighter, counter_scale};
use crate::zone::{ZoneEntry, ZoneGround};
use crate::{ActorId, ActorSpawn, ControllerProfile, Faction, Place, SimConfig, Simulation};

const CONFIG: SimConfig = SimConfig {
    seed: 7,
    max_actors: 8,
    step_budget: crate::BUDGET_DESKTOP_LOW,
    physics_budget: crate::PHYSICS_BUDGET_DESKTOP_LOW,
    max_props: 64,
};
const HZ: f32 = 60.0;

fn cube(size: f32) -> Shape {
    Shape::Box { half_extents: Vec3::splat(size * 0.5) }
}

/// A cube that stands on the floor with its middle at `x` and `z`.
fn crate_at(size: f32, mass: f32, x: f32, z: f32) -> PropDesc {
    PropDesc::new(cube(size), Vec3::new(x, size * 0.5, z), mass)
}

/// A floor 80 m across whose top is at 0.
fn floor() -> PhysicsWorld {
    let ground = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(40.0, 0.5, 40.0) }),
        pose: Pose::at(Vec3::new(0.0, -0.5, 0.0)),
        memberships: Group::World.mask(),
    };
    PhysicsWorld::new(vec![ground], 256).unwrap()
}

fn with_config(
    config: SimConfig,
    profile: &ControllerProfile,
    starts: &[Vec3],
) -> (Simulation, Vec<ActorId>) {
    let mut sim = Simulation::new(config);
    sim.set_physics_world(floor()).unwrap();
    let profile = sim.add_controller_profile(profile).unwrap();
    let spawn = |&position: &Vec3| {
        sim.spawn(ActorSpawn { position, controller: Some(profile), ..ActorSpawn::default() }).unwrap()
    };
    let actors = starts.iter().map(spawn).collect();
    (sim, actors)
}

fn on_the_floor(starts: &[Vec3]) -> (Simulation, Vec<ActorId>) {
    with_config(CONFIG, &ControllerProfile::default(), starts)
}

/// One who swings, looking along +Z.
fn swordsman(document: MoveSetDocument, position: Vec3) -> (Simulation, ActorId) {
    let mut sim = Simulation::new(CONFIG);
    sim.set_physics_world(floor()).unwrap();
    let controller = Some(sim.add_controller_profile(&ControllerProfile::default()).unwrap());
    let moves = Some(sim.add_move_set(document.compile().unwrap()));
    let actor = sim.spawn(ActorSpawn { position, moves, controller, ..ActorSpawn::default() }).unwrap();
    (sim, actor)
}

fn input(actor: ActorId, x: f32, z: f32, buttons: Buttons) -> TickActions {
    let mut actions = TickActions::NEUTRAL;
    actions.set(actor, ActorActions { buttons, stick: Stick::from_axes(x, z) }).unwrap();
    actions
}

fn stick(actor: ActorId, x: f32, z: f32) -> TickActions {
    input(actor, x, z, Buttons::NONE)
}

fn wait(sim: &mut Simulation, ticks: u32) {
    for _ in 0..ticks {
        sim.step(&TickActions::NEUTRAL);
    }
}

fn body(sim: &Simulation, id: u32) -> RigidBody {
    *sim.physics().rigid_body(RigidId(id)).unwrap()
}

fn middle(sim: &Simulation, id: u32) -> Vec3 {
    body(sim, id).state.position.as_vec3()
}

fn feet(sim: &Simulation, actor: ActorId) -> Vec3 {
    sim.actor(actor).unwrap().position
}

/// In degrees, from upright.
fn tilt(body: &RigidBody) -> f32 {
    det::acos((body.state.rotation * Vec3::Y).y.clamp(-1.0, 1.0)).to_degrees()
}

fn entity(sim: &Simulation, id: ActorId) -> Entity {
    sim.world().resource::<ActorTable>().entity(id).unwrap()
}

/// A run with room for props, and with one that came and went, is the run without, to the bit.
#[test]
fn without_props_nothing_changes() {
    let run = |config: SimConfig, visited: bool| {
        let (mut sim, actors) =
            with_config(config, &ControllerProfile::default(), &[Vec3::ZERO, Vec3::X * 2.0]);
        if visited {
            sim.add_prop(RigidId(3), &crate_at(1.0, 60.0, 9.0, 9.0)).unwrap();
            assert!(sim.remove_prop(RigidId(3)));
        }
        (0..240)
            .map(|tick| {
                let buttons = if tick % 50 == 0 { Buttons::JUMP } else { Buttons::NONE };
                sim.step(&input(actors[0], 1.0, 0.2, buttons));
                sim.checksum()
            })
            .collect::<Vec<_>>()
    };
    let before = run(SimConfig { max_props: 0, ..CONFIG }, false);
    assert_eq!(run(CONFIG, false), before);
    assert_eq!(run(CONFIG, true), before);
}

/// The room changes how a pile settles, so a recording made with another is another run.
#[test]
fn the_room_is_in_the_tables() {
    let tables = |max_props| Simulation::new(SimConfig { max_props, ..CONFIG }).tables_hash();
    assert_eq!(tables(0), Simulation::new(SimConfig { max_props: 0, ..CONFIG }).tables_hash());
    assert_ne!(tables(0), tables(64));
    assert_ne!(tables(63), tables(64));
}

#[test]
fn what_there_is_no_room_for_is_refused() {
    let prop = crate_at(1.0, 60.0, 3.0, 0.0);
    let (mut none, _) = with_config(SimConfig { max_props: 0, ..CONFIG }, &ControllerProfile::default(), &[]);
    assert!(matches!(none.add_prop(RigidId(0), &prop), Err(WorldError::NoRigidBodies)));
    assert!(!none.remove_prop(RigidId(0)));

    let (mut sim, _) = on_the_floor(&[]);
    assert!(sim.add_prop(RigidId(64), &prop).is_err());
    sim.add_prop(RigidId(63), &prop).unwrap();
    assert!(sim.add_prop(RigidId(63), &prop).is_err());
    assert!(sim.add_prop(RigidId(2), &PropDesc { mass: f32::NAN, ..prop }).is_err());
    assert_eq!(sim.props().len(), 1);

    let mut own = floor();
    own.make_rigid_room(&room(4, 4).unwrap()).unwrap();
    let mut sim = Simulation::new(CONFIG);
    assert!(matches!(sim.set_physics_world(own), Err(PhysicsWorldError::HasPropRoom)));
}

/// By the speed a run settles to behind it, over crates of three sizes: none tips, and the character keeps its place
/// behind the crate without stopping and starting.
#[test]
fn a_crate_of_60_kg_slows_its_pusher_and_one_of_300_kg_stops_them() {
    for size in [0.5, 0.8, 1.2, 1.6] {
        for push in [0.5, 1.0] {
            let speed = |mass: Option<f32>| {
                let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
                if let Some(mass) = mass {
                    sim.add_prop(RigidId(0), &crate_at(size, mass, 2.0, 0.05)).unwrap();
                }
                wait(&mut sim, 60);
                let start = mass.map(|_| middle(&sim, 0));
                let mut last = feet(&sim, actors[0]).x;
                let mut paces = Vec::new();
                for tick in 0..300 {
                    sim.step(&stick(actors[0], push, 0.0));
                    let now = feet(&sim, actors[0]).x;
                    if tick >= 180 {
                        paces.push((now - last) * HZ);
                    }
                    last = now;
                    if mass.is_some() {
                        let lean = tilt(&body(&sim, 0));
                        assert!(lean < 1.0, "{size} m, {mass:?} kg: it leans {lean} degrees");
                    }
                }
                let jerk = paces.windows(2).map(|two| (two[1] - two[0]).abs()).fold(0.0, f32::max);
                assert!(jerk < 0.01, "{size} m, {mass:?} kg: {jerk} m/s from one tick to the next");
                let last = paces[paces.len() - 1];
                (last, start.map(|start| (middle(&sim, 0) - start).length()))
            };
            let (free, _) = speed(None);
            let (behind, slid) = speed(Some(60.0));
            assert!(behind > 0.1 * free && behind < 0.5 * free, "{size} m: {behind} of {free} m/s");
            assert!(slid.unwrap() > 1.0, "{size} m: {slid:?}");
            let (stopped, stayed) = speed(Some(300.0));
            assert!(stopped.abs() < 0.01, "{size} m: {stopped} m/s");
            assert!(stayed.unwrap() < 0.005, "{size} m: {stayed:?}");
        }
    }
}

/// Kilograms are the profile's to push: none with no force, and 300 of them with enough.
#[test]
fn a_profile_says_how_hard_it_pushes() {
    let slid = |push_force: f32, mass: f32| {
        let profile = ControllerProfile { push_force: Some(push_force), ..ControllerProfile::default() };
        let (mut sim, actors) = with_config(CONFIG, &profile, &[Vec3::ZERO]);
        sim.add_prop(RigidId(0), &crate_at(1.0, mass, 1.5, 0.0)).unwrap();
        for _ in 0..180 {
            sim.step(&stick(actors[0], 1.0, 0.0));
        }
        middle(&sim, 0).x - 1.5
    };
    assert!(slid(0.0, 20.0).abs() < 0.005);
    assert!(slid(2500.0, 300.0) > 1.0);
}

/// Three crates of 60 kg on each other.
fn stack(sim: &mut Simulation, x: f32) {
    for level in 0..3 {
        let at = Vec3::new(x, 0.4 + 0.8 * level as f32, 0.0);
        sim.add_prop(RigidId(level), &PropDesc::new(cube(0.8), at, 60.0)).unwrap();
    }
}

/// The fastest that any crate of a stack goes while `actions` last.
fn fastest(sim: &mut Simulation, ticks: u32, mut actions: impl FnMut(&Simulation) -> TickActions) -> f32 {
    let mut most = 0.0_f32;
    for _ in 0..ticks {
        let tick = actions(sim);
        sim.step(&tick);
        most = sim.props().iter().map(|prop| prop.state.velocity.length()).fold(most, f32::max);
    }
    most
}

#[test]
fn a_stack_isnt_launched_by_who_is_on_it_lands_on_it_or_walks_into_it() {
    // Down at 10 m/s from 5.1 m over it, then ten seconds on top.
    let (mut sim, actors) = on_the_floor(&[Vec3::new(3.1, 2.4 + 5.1, 0.05)]);
    stack(&mut sim, 3.0);
    let mut fall = 0.0_f32;
    let landed = fastest(&mut sim, 90, |sim| {
        let entity = entity(sim, actors[0]);
        fall = fall.min(sim.world().get::<CharacterController>(entity).unwrap().state.velocity.y);
        TickActions::NEUTRAL
    });
    assert!(fall < -10.0, "{fall}");
    assert!((feet(&sim, actors[0]).y - 2.4).abs() < 0.02, "{}", feet(&sim, actors[0]));
    let stood = fastest(&mut sim, 600, |_| TickActions::NEUTRAL);
    assert!(landed < 0.1 && stood < 0.05, "{landed} and {stood} m/s");
    assert_eq!(sim.stats().props_awake, 0);
    for level in 0..3 {
        let drift = (middle(&sim, level) - Vec3::new(3.0, 0.4 + 0.8 * level as f32, 0.0)).length();
        assert!(drift < 0.01, "crate {level} is {drift} m off");
    }

    // Walked into for ten seconds, a stack of 180 kg stays.
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    stack(&mut sim, 1.5);
    let pushed = fastest(&mut sim, 600, |_| stick(actors[0], 1.0, 0.0));
    assert!(pushed < 1.0, "{pushed} m/s");
    let top = middle(&sim, 2);
    assert!((top.y - 2.0).abs() < 0.02, "the stack stands: {top}");
}

/// Off the edge of a stack, over its corner, and against its side in the air.
#[test]
fn a_heavy_crate_is_left_where_it_is_by_who_comes_down_beside_it() {
    for x in [0.3, 0.5, 0.6, 0.75, 0.85] {
        for z in [0.0, 0.45] {
            let (mut sim, _) = on_the_floor(&[Vec3::new(x, 4.0, z)]);
            sim.add_prop(RigidId(0), &crate_at(1.0, 60.0, 0.0, 0.0)).unwrap();
            let most = fastest(&mut sim, 180, |_| TickActions::NEUTRAL);
            assert!(most < 0.5, "from {x}, {z}: {most} m/s");
        }
    }
}

#[test]
fn what_someone_stands_on_can_go() {
    let (mut sim, actors) = on_the_floor(&[Vec3::new(0.0, 1.0, 0.0)]);
    sim.add_prop(RigidId(0), &crate_at(1.0, 60.0, 0.0, 0.0)).unwrap();
    wait(&mut sim, 60);
    assert!((feet(&sim, actors[0]).y - 1.0).abs() < 0.02);
    assert!(sim.remove_prop(RigidId(0)));
    wait(&mut sim, 60);
    assert!(feet(&sim, actors[0]).y.abs() < 0.02, "{}", feet(&sim, actors[0]));
}

/// Up a step of 0.3 m by walking, and onto one of 0.8 m with a jump.
#[test]
fn heavy_crates_are_climbed_on() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let low = Shape::Box { half_extents: Vec3::new(1.0, 0.15, 1.0) };
    sim.add_prop(RigidId(0), &PropDesc::new(low, Vec3::new(2.0, 0.15, 0.0), 300.0)).unwrap();
    sim.add_prop(RigidId(1), &crate_at(0.8, 300.0, 3.5, 0.0)).unwrap();
    for _ in 0..40 {
        sim.step(&stick(actors[0], 0.5, 0.0));
    }
    let mut highest = 0.0_f32;
    for tick in 0..90 {
        let buttons = if tick == 20 { Buttons::JUMP } else { Buttons::NONE };
        let push = if feet(&sim, actors[0]).x < 3.4 { 0.5 } else { 0.0 };
        sim.step(&input(actors[0], push, 0.0, buttons));
        highest = highest.max(feet(&sim, actors[0]).y);
    }
    wait(&mut sim, 30);
    assert!((feet(&sim, actors[0]).y - 0.8).abs() < 0.02, "{} after {highest}", feet(&sim, actors[0]));
}

/// The lowest point of a cube.
fn bottom(prop: &RigidBody) -> f32 {
    prop.state.position.as_vec3().y - reach_down(&prop.desc.shape, prop.state.rotation)
}

/// 3 kg, square on and askew, walked and run into over 5 m.
#[test]
fn a_light_crate_is_kicked_along_the_ground() {
    for (push, across) in [(0.5, 0.0), (0.5, 0.12), (1.0, 0.0), (1.0, 0.12), (1.0, 0.2)] {
        for size in [0.3, 0.4, 0.5] {
            let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
            let light = PropDesc { light: true, ..crate_at(size, 3.0, 1.5, across) };
            sim.add_prop(RigidId(0), &light).unwrap();
            wait(&mut sim, 30);
            let start = feet(&sim, actors[0]).x;
            let mut ticks = 0;
            while feet(&sim, actors[0]).x < start + 6.5 {
                sim.step(&stick(actors[0], push, 0.0));
                let gap = bottom(&body(&sim, 0));
                assert!(gap < 0.02, "{size} m at {push}, {across} across: {gap} m off the ground");
                ticks += 1;
                assert!(ticks < 600, "a light crate stops nobody");
            }
            assert!((middle(&sim, 0) - Vec3::new(1.5, size * 0.5, across)).length() > 0.3, "and it's kicked");
        }
    }
}

/// How far a crate given a push slides in `ticks`, with the world's clock at `per_mille`.
fn slides(per_mille: u32, ticks: u32) -> f32 {
    let (mut sim, _) = on_the_floor(&[]);
    sim.add_prop(RigidId(0), &crate_at(1.0, 60.0, 0.0, 0.0)).unwrap();
    wait(&mut sim, 30);
    sim.ecs_mut()
        .world_mut()
        .resource_mut::<WorldClock>()
        .0
        .push_scale(ScaleSource::Gameplay, per_mille)
        .unwrap();
    let blow = Vec3::X * 60.0 * 4.0;
    let mut characters = sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>();
    characters.physics_mut().push_rigid(RigidId(0), blow, Vec3::new(-0.5, 0.0, 0.0)).unwrap();
    wait(&mut sim, ticks);
    middle(&sim, 0).x
}

#[test]
fn slow_motion_slows_props() {
    let (whole, tenth) = (slides(1000, 6), slides(100, 60));
    assert!(whole > 0.3 && (whole - tenth).abs() < 0.03, "{whole} and {tenth}");
    assert!(slides(0, 60).abs() < 1.0e-3);
    // A tick ten times as long is longer than one of the solver's steps, and takes two.
    let (sixty, six) = (slides(1000, 60), slides(10_000, 6));
    assert!(sixty > 1.0 && (sixty - six).abs() < 0.2, "{sixty} and {six}");
}

/// Slows the world for a long time and leaves `actor` at its own speed, as a perfect dodge does.
fn dodged(sim: &mut Simulation, actor: ActorId, per_mille: u32) {
    sim.request_slow_motion(per_mille, u16::MAX);
    let entity = entity(sim, actor);
    let mut clock = sim.ecs_mut().world_mut().get_mut::<EntityClock>(entity).unwrap();
    clock.0.push_scale(ScaleSource::PerfectDodge, counter_scale(per_mille)).unwrap();
    wait(sim, 1);
}

/// Ten times as quick as the world, a runner kicks a crate no harder than at the world's speed.
#[test]
fn slow_motion_kicks_no_harder() {
    let kicked = |per_mille: u32, light: bool| {
        let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
        let mass = if light { 3.0 } else { 60.0 };
        sim.add_prop(RigidId(0), &PropDesc { light, ..crate_at(0.5, mass, 1.5, 0.0) }).unwrap();
        wait(&mut sim, 30);
        dodged(&mut sim, actors[0], per_mille);
        // As long for a heavy one by the world's clock, for its pace to settle.
        let ticks = if light { 200 } else { 200_000 / per_mille };
        fastest(&mut sim, ticks, |_| stick(actors[0], 1.0, 0.0))
    };
    for light in [false, true] {
        let (whole, tenth) = (kicked(1000, light), kicked(100, light));
        assert!(whole > 1.0 && tenth < whole * 1.05, "light {light}: {whole} and {tenth} m/s");
    }
}

/// Behind a crate that the world's clock holds back, a runner's own velocity is the pace it goes at.
#[test]
fn a_pusher_in_slow_motion_goes_as_fast_as_it_says() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    sim.add_prop(RigidId(0), &crate_at(1.0, 60.0, 1.5, 0.0)).unwrap();
    for _ in 0..120 {
        sim.step(&stick(actors[0], 1.0, 0.0));
    }
    dodged(&mut sim, actors[0], 200);
    for _ in 0..60 {
        let before = feet(&sim, actors[0]).x;
        sim.step(&stick(actors[0], 1.0, 0.0));
        let pace = (feet(&sim, actors[0]).x - before) * HZ;
        let says = sim.actor(actors[0]).unwrap().controller.state.velocity.x;
        assert!(pace > 0.2 && (says - pace).abs() < 0.01, "{says} m/s, and it goes {pace}");
    }
}

/// A document whose first light attack has this knockback.
fn hits_with(knockback: Knockback) -> MoveSetDocument {
    let mut document = slice();
    let light = document.moves.iter_mut().find(|mv| mv.name == "light_1").unwrap();
    light.hitboxes[0].attack.as_mut().unwrap().knockback = knockback;
    document
}

/// The fastest a tall prop of `mass` goes after a swing, and how many hits it took.
fn swung_at(mass: f32, light: bool, knockback: Knockback) -> (f32, u64) {
    let (mut sim, actor) = swordsman(hits_with(knockback), Vec3::ZERO);
    let shape = Shape::Box { half_extents: Vec3::new(0.5, 0.9, 0.5) };
    let desc = PropDesc { light, ..PropDesc::new(shape, Vec3::new(0.0, 0.9, 1.6), mass) };
    sim.add_prop(RigidId(0), &desc).unwrap();
    wait(&mut sim, 60);
    let mut pressed = false;
    let mut hit = 0.0_f32;
    for _ in 0..40 {
        let buttons = if pressed { Buttons::NONE } else { Buttons::LIGHT };
        pressed = true;
        sim.step(&input(actor, 0.0, 0.0, buttons));
        if !sim.hits().prop_hits().is_empty() {
            hit = body(&sim, 0).state.velocity.length();
            assert!(body(&sim, 0).state.velocity.z >= 0.0, "away from the attacker");
        }
        assert_eq!(sim.world().get::<EntityClock>(entity(&sim, actor)).unwrap().0.hitstop_ticks(), 0);
    }
    (hit, sim.hits().stats().prop_hits)
}

#[test]
fn a_swing_knocks_each_prop_once_and_a_heavy_one_less() {
    let knockback = Knockback { distance: 1.0, ticks: 12 };
    let (sixty, hits) = swung_at(60.0, false, knockback);
    assert_eq!(hits, 1);
    let (heavy, hits) = swung_at(300.0, false, knockback);
    assert_eq!(hits, 1);
    assert!((sixty - 5.0).abs() < 0.01, "a person's speed: {sixty} m/s");
    assert!((heavy - 5.0 * PERSON / 300.0).abs() < 0.01, "{heavy} m/s");
    let (light, hits) = swung_at(3.0, true, knockback);
    assert_eq!(hits, 1);
    assert!((light - 5.0).abs() < 0.01, "and no more than a person's: {light} m/s");
    assert_eq!(swung_at(60.0, false, Knockback { distance: 0.0, ticks: 0 }).1, 1);
}

/// A move that hits again and again does, a crate as a person: once each time its group re-arms.
#[test]
fn a_spin_knocks_a_prop_each_time_it_comes_round() {
    let (mut sim, actor) = swordsman(slice(), Vec3::ZERO);
    let shape = Shape::Box { half_extents: Vec3::new(0.5, 0.9, 0.5) };
    sim.add_prop(RigidId(0), &PropDesc::new(shape, Vec3::new(0.0, 0.9, 1.3), 2000.0)).unwrap();
    wait(&mut sim, 60);
    let mut volleys = Vec::new();
    for tick in 0..120 {
        sim.step(&input(actor, 0.0, 0.0, if tick == 0 { Buttons::ULTIMATE } else { Buttons::NONE }));
        volleys.extend(sim.hits().prop_hits().iter().map(|hit| hit.volley));
    }
    assert!(volleys.len() > 1 && volleys.windows(2).all(|two| two[0] < two[1]), "{volleys:?}");
}

#[test]
fn a_hits_momentum_is_a_persons() {
    let knockback = Knockback { distance: 1.0, ticks: 12 };
    let near = |a: Vec3, b: Vec3| assert!((a - b).length() < 1.0e-3, "{a} is not {b}");
    near(knock(knockback, Vec3::Z, 300.0), Vec3::Z * PERSON * 5.0);
    near(knock(knockback, Vec3::Z, PERSON), Vec3::Z * PERSON * 5.0);
    near(knock(knockback, Vec3::Z, 3.0), Vec3::Z * 3.0 * 5.0);
    near(knock(Knockback { distance: 0.0, ticks: 0 }, Vec3::Z, 3.0), Vec3::ZERO);
}

/// Teleported at a run to stand a centimetre from a crate, light or heavy: nothing is flung.
#[test]
fn who_is_placed_flings_nothing() {
    for light in [false, true] {
        let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
        let mass = if light { 3.0 } else { 60.0 };
        sim.add_prop(RigidId(0), &PropDesc { light, ..crate_at(1.0, mass, 10.0, 0.0) }).unwrap();
        for _ in 0..60 {
            sim.step(&stick(actors[0], 1.0, 0.0));
        }
        assert!(feet(&sim, actors[0]).x < 8.0);
        sim.teleport(actors[0], Place { position: Vec3::new(9.19, 0.0, 0.0), yaw: 0.0 }).unwrap();
        let most = fastest(&mut sim, 60, |_| TickActions::NEUTRAL);
        assert!(most < 0.05, "light {light}: {most} m/s");
    }
}

#[test]
fn a_prop_out_of_the_world_is_gone_and_counted() {
    let (mut sim, _) = on_the_floor(&[]);
    for (id, x) in [(4, 60.0), (9, 62.0), (2, 0.0)] {
        sim.add_prop(RigidId(id), &crate_at(1.0, 60.0, x, 0.0)).unwrap();
    }
    wait(&mut sim, 60);
    assert_eq!((sim.props().len(), sim.stats().props_lost), (3, 0));
    // From half a metre up to 51 m under 0, with nothing to land on.
    wait(&mut sim, 180);
    assert_eq!((sim.props().len(), sim.stats().props_lost), (1, 2));
    assert_eq!(sim.props()[0].id, RigidId(2));
}

/// The dead rest on a crate, and don't fall through it.
#[test]
fn the_defeated_lie_on_a_heavy_crate() {
    let (mut sim, actors) = on_the_floor(&[Vec3::new(0.0, 1.0, 0.0)]);
    sim.add_prop(RigidId(0), &crate_at(1.0, 60.0, 0.0, 0.0)).unwrap();
    wait(&mut sim, 30);
    sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>().fell(actors[0]);
    wait(&mut sim, 60);
    assert!((feet(&sim, actors[0]).y - 1.0).abs() < 0.02);
    // And a crate added or taken out after leaves it one of the dead.
    sim.add_prop(RigidId(1), &crate_at(1.0, 60.0, 9.0, 0.0)).unwrap();
    let groups = |sim: &Simulation| sim.physics().body_groups(actor_body(actors[0])).unwrap();
    assert_eq!(groups(&sim).memberships, FALLEN);
    assert!(sim.remove_prop(RigidId(0)) && sim.remove_prop(RigidId(1)));
    assert_eq!(groups(&sim).memberships, GroupMask::NONE);
}

/// A fight among crates: run through, swung at and jumped on.
fn brawl(sim: &mut Simulation, actor: ActorId) -> Vec<u64> {
    (0..360)
        .map(|tick| {
            let buttons = match tick % 60 {
                5 => Buttons::LIGHT,
                40 => Buttons::JUMP,
                _ => Buttons::NONE,
            };
            let turn = tick as f32 * 0.03;
            sim.step(&input(actor, det::sin(turn), det::cos(turn), buttons));
            sim.checksum()
        })
        .collect()
}

fn a_yard() -> (Simulation, ActorId) {
    let (mut sim, actor) = swordsman(slice(), Vec3::ZERO);
    stack(&mut sim, 2.0);
    for id in 3..20 {
        let light = id % 2 == 0;
        let (mass, size) = if light { (4.0, 0.4) } else { (60.0, 0.9) };
        let around = id as f32 * 0.37;
        let desc = crate_at(size, mass, det::sin(around) * 5.0, det::cos(around) * 5.0);
        sim.add_prop(RigidId(id), &PropDesc { light, ..desc }).unwrap();
    }
    (sim, actor)
}

/// Twice, and in another simulation whose props went in by another order.
#[test]
fn the_same_run_gives_the_same_checksums() {
    let (mut sim, actor) = a_yard();
    let first = brawl(&mut sim, actor);
    let (mut sim, actor) = a_yard();
    assert_eq!(brawl(&mut sim, actor), first);
    assert!(first.windows(2).all(|two| two[0] != two[1]));
}

/// What moves in the checksum: a prop alone, with everyone still.
#[test]
fn the_checksum_holds_props() {
    let run = |push: Vec3| {
        let (mut sim, _) = on_the_floor(&[Vec3::ZERO]);
        sim.add_prop(RigidId(0), &crate_at(1.0, 60.0, 5.0, 0.0)).unwrap();
        wait(&mut sim, 30);
        let mut characters = sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>();
        characters.physics_mut().push_rigid(RigidId(0), push, Vec3::new(5.0, 0.5, 0.0)).unwrap();
        wait(&mut sim, 1);
        sim.checksum()
    };
    assert_eq!(run(Vec3::X * 60.0), run(Vec3::X * 60.0));
    assert_ne!(run(Vec3::X * 60.0), run(Vec3::X * 61.0));
}

/// Two zones, each with its crates, left and entered again.
#[test]
fn props_stay_in_their_zone_as_they_were_left() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let entries = [1, 2].map(|id| ZoneEntry {
        zone: sim.add_zone(ZoneGround::bare(id, floor(), Vec3::ZERO)).unwrap(),
        spawner: 0,
    });
    let [home, away] = entries;
    sim.add_prop_in(home.zone, RigidId(0), &crate_at(1.0, 60.0, 1.5, 0.0)).unwrap();
    sim.add_prop_in(away.zone, RigidId(7), &crate_at(1.0, 60.0, 4.0, 0.0)).unwrap();
    assert!(sim.props().is_empty());
    let player = actors[0];
    sim.enter_zone(home, player).unwrap();
    assert_eq!(sim.props().len(), 1);
    // In the zone it's in, the call is the plain one.
    sim.add_prop_in(home.zone, RigidId(1), &crate_at(1.0, 60.0, -9.0, 0.0)).unwrap();
    assert_eq!(sim.props().len(), 2);
    for _ in 0..90 {
        sim.step(&stick(player, 1.0, 0.0));
    }
    let left = body(&sim, 0).state;
    assert!(left.position.x > 1.7 && left.velocity.length() > 0.5, "left on the move: {left:?}");

    sim.enter_zone(away, player).unwrap();
    assert_eq!(sim.props().iter().map(|prop| prop.id).collect::<Vec<_>>(), [RigidId(7)]);
    let parked = sim.checksum();
    sim.ecs_mut()
        .world_mut()
        .resource_mut::<crate::zone::ZoneShelf>()
        .waiting(home.zone)
        .unwrap()
        .remove_rigid(RigidId(1));
    assert_ne!(sim.checksum(), parked, "what's on the shelf is in the checksum");
    let most = fastest(&mut sim, 60, |_| TickActions::NEUTRAL);
    assert!(most < 0.05, "{most} m/s");

    sim.enter_zone(home, player).unwrap();
    let back = body(&sim, 0).state;
    assert_eq!((back.position, back.velocity), (left.position, left.velocity));
    // And it's pushed as before, by a character that came in anew.
    let before = middle(&sim, 0).x;
    for _ in 0..180 {
        sim.step(&stick(player, 1.0, 0.0));
    }
    assert!(middle(&sim, 0).x > before + 1.0);
}

#[test]
fn a_fighter_out_of_the_fight_pushes_nothing() {
    // One defeated isn't a character to the solver from the tick it falls.
    let (mut sim, actor) = swordsman(slice(), Vec3::ZERO);
    let light = PropDesc { light: true, ..crate_at(0.4, 3.0, 0.45, 0.0) };
    sim.add_prop(RigidId(0), &light).unwrap();
    assert_eq!(sim.world().get::<Fighter>(entity(&sim, actor)).map(Fighter::is_defeated), Some(false));
    wait(&mut sim, 30);
    let still = middle(&sim, 0);
    sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>().fell(actor);
    for _ in 0..60 {
        sim.step(&stick(actor, 1.0, 0.0));
    }
    assert!((middle(&sim, 0) - still).length() < 0.01);

    // Nor does it push a heavy one, by whatever moves it.
    let shoved = |falls: bool| {
        let mut document = slice();
        document.moves.iter_mut().find(|mv| mv.name == "dodge").unwrap().motion.root[1].offset =
            (0.0, 0.0, -4.0).into();
        let (mut sim, actor) = swordsman(document, Vec3::ZERO);
        sim.add_prop(RigidId(0), &crate_at(1.0, 60.0, 0.0, -1.0)).unwrap();
        wait(&mut sim, 30);
        if falls {
            sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>().fell(actor);
        }
        sim.step(&input(actor, 0.0, 0.0, Buttons::DODGE));
        wait(&mut sim, 20);
        middle(&sim, 0).z + 1.0
    };
    assert!(shoved(false) < -0.05, "{}", shoved(false));
    assert!(shoved(true).abs() < 0.001, "{}", shoved(true));
}

/// The marks are clear of the factions' and of the one the solver has.
#[test]
fn the_marks_are_their_own() {
    let factions = (0..Faction::COUNT as u32).fold(GroupMask::NONE, |all, mark| all | GroupMask::mark(mark));
    assert!(!STANDS.intersects(factions | FALLEN | GroupMask::mark(GroupMask::MARKS - 1)));
    assert!(!FALLEN.intersects(factions | GroupMask::mark(GroupMask::MARKS - 1)));
}

/// Once the last crate is gone, a runner who stops or is put elsewhere is to the next one what they'd be had there never
/// been any. One a centimetre away stays, and one put into them is out of them no sooner.
#[test]
fn nobody_kicks_a_crate_for_how_fast_they_once_were() {
    let run = |how: &str, gap: f32, there: bool| {
        let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
        if there {
            // Off the floor's edge, with a second to fall to where the world ends.
            let desc = PropDesc::new(cube(1.0), Vec3::new(60.0, -46.0, 0.0), 60.0);
            sim.add_prop(RigidId(0), &desc).unwrap();
        }
        for _ in 0..if how == "fallen out" { 90 } else { 30 } {
            sim.step(&stick(actors[0], 1.0, 0.0));
        }
        assert_eq!(sim.remove_prop(RigidId(0)), there && how != "fallen out");
        if how == "teleported" {
            sim.teleport(actors[0], Place { position: Vec3::new(-9.0, 0.0, 0.0), yaw: 0.0 }).unwrap();
        } else {
            wait(&mut sim, 120);
        }
        let near = feet(&sim, actors[0]).x + 0.3 + gap + 0.2;
        sim.add_prop(RigidId(1), &PropDesc { light: true, ..crate_at(0.4, 3.0, near, 0.0) }).unwrap();
        let mut sums = Vec::new();
        let most = fastest(&mut sim, 30, |sim| {
            sums.push(sim.checksum());
            TickActions::NEUTRAL
        });
        assert!(gap < 0.0 || most < 0.05, "{how}: {most} m/s");
        sums
    };
    for how in ["taken out", "fallen out", "teleported"] {
        for gap in [0.01, -0.05] {
            assert!(run(how, gap, true) == run(how, gap, false), "{how}, {gap} m away");
        }
    }
}

/// Moves that go at up to 44 m/s throw a crate no harder than a sprint at 8 does, but for what its corners add.
#[test]
fn a_dash_kicks_no_harder_than_a_sprint() {
    for speed in [16.0, 26.0, 44.0] {
        for (size, across, ahead) in [(0.2, 0.05, 1.1), (0.4, 0.0, 1.0), (0.4, 0.12, 1.3), (0.5, 0.2, 1.45)] {
            let mut document = slice();
            let root = &mut document.moves.iter_mut().find(|mv| mv.name == "dodge").unwrap().motion.root;
            root[0].offset = (0.0, 0.0, 0.0).into();
            root[1].offset = (0.0, 0.0, -speed * 13.0 / HZ).into();
            let (mut sim, actor) = swordsman(document, Vec3::ZERO);
            let light = PropDesc { light: true, ..crate_at(size, 3.0, across, -ahead) };
            sim.add_prop(RigidId(0), &light).unwrap();
            wait(&mut sim, 30);
            let mut buttons = Buttons::DODGE;
            let most = fastest(&mut sim, 60, |_| {
                input(actor, 0.0, 0.0, std::mem::replace(&mut buttons, Buttons::NONE))
            });
            assert!(most < 9.6, "{size} m at {speed} m/s, {across} across: {most} m/s");
        }
    }
}

/// A push at the hip would lay a tall one down.
#[test]
fn a_tall_crate_slides_and_stays_upright() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let shape = Shape::Box { half_extents: Vec3::new(0.25, 0.9, 0.25) };
    sim.add_prop(RigidId(0), &PropDesc::new(shape, Vec3::new(1.5, 0.9, 0.0), 60.0)).unwrap();
    let mut lean = 0.0_f32;
    for _ in 0..240 {
        sim.step(&stick(actors[0], 1.0, 0.0));
        lean = lean.max(tilt(&body(&sim, 0)));
    }
    assert!(lean < 1.0, "it leans {lean} degrees");
    assert!(middle(&sim, 0).x > 3.0, "{}", middle(&sim, 0));
}

/// Steps until a swing meets a prop, having pressed for one.
fn swing_until_it_hits(sim: &mut Simulation, actor: ActorId) {
    sim.step(&input(actor, 0.0, 0.0, Buttons::LIGHT));
    for _ in 0..40 {
        if !sim.hits().prop_hits().is_empty() {
            return;
        }
        wait(sim, 1);
    }
    panic!("the swing met nothing");
}

/// What a swing hit is off its record as it goes: another prop of that number is hit anew by the same swing, whether the
/// first was taken out or fell, and one taken out leaves no trace in the checksum.
#[test]
fn a_number_used_again_is_another_prop() {
    let shape = Shape::Box { half_extents: Vec3::new(0.5, 0.9, 0.5) };
    let desc = PropDesc::new(shape, Vec3::new(0.0, 0.9, 1.6), 300.0);
    let (mut sim, actor) = swordsman(slice(), Vec3::ZERO);
    sim.add_prop(RigidId(0), &desc).unwrap();
    swing_until_it_hits(&mut sim, actor);
    sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>().physics_mut().remove_rigid_under(100.0);
    sim.add_prop(RigidId(0), &desc).unwrap();
    wait(&mut sim, 1);
    assert_eq!(sim.hits().stats().prop_hits, 2, "the new one is hit too");
    assert_eq!(sim.hits().prop_hits()[0].instance, 1, "by the same swing");

    let (mut other, twin) = swordsman(slice(), Vec3::ZERO);
    other.add_prop(RigidId(0), &desc).unwrap();
    let (mut without, _) = swordsman(slice(), Vec3::ZERO);
    swing_until_it_hits(&mut other, twin);
    without.step(&input(twin, 0.0, 0.0, Buttons::LIGHT));
    while without.tick() < other.tick() {
        wait(&mut without, 1);
    }
    assert!(other.remove_prop(RigidId(0)));
    wait(&mut other, 1);
    wait(&mut without, 1);
    assert_eq!(other.checksum(), without.checksum());
}

/// Who dashes into a wall two centimetres behind them doesn't kick the crate at their side as if they'd gone on.
#[test]
fn a_wall_stops_a_kick() {
    let (mut sim, actor) = swordsman(slice(), Vec3::ZERO);
    let wall = Shape::Box { half_extents: Vec3::new(5.0, 2.0, 0.5) };
    sim.add_prop(RigidId(1), &PropDesc::new(wall, Vec3::new(0.0, 2.0, -0.83), 1.0e6)).unwrap();
    sim.add_prop(RigidId(0), &PropDesc { light: true, ..crate_at(0.4, 3.0, 0.42, -0.12) }).unwrap();
    wait(&mut sim, 60);
    let mut buttons = Buttons::DODGE;
    let most =
        fastest(&mut sim, 40, |_| input(actor, 0.0, 0.0, std::mem::replace(&mut buttons, Buttons::NONE)));
    assert!(feet(&sim, actor).length() < 0.05, "against the wall: {}", feet(&sim, actor));
    assert!(most < 0.05, "{most} m/s");
}

/// Started over while another zone is on, a shelved zone has its props where they were put.
#[test]
fn a_shelved_zones_props_start_over_too() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let [home, away] = [1, 2].map(|id| ZoneEntry {
        zone: sim.add_zone(ZoneGround::bare(id, floor(), Vec3::ZERO)).unwrap(),
        spawner: 0,
    });
    sim.add_prop_in(home.zone, RigidId(0), &crate_at(1.0, 60.0, 1.5, 0.0)).unwrap();
    sim.enter_zone(home, actors[0]).unwrap();
    for _ in 0..120 {
        sim.step(&stick(actors[0], 1.0, 0.0));
    }
    assert!(middle(&sim, 0).x > 2.0);
    sim.enter_zone(away, actors[0]).unwrap();
    sim.ecs_mut().world_mut().resource_mut::<crate::zone::ZoneShelf>().restart();
    sim.enter_zone(home, actors[0]).unwrap();
    assert_eq!(middle(&sim, 0), Vec3::new(1.5, 0.5, 0.0));
    assert_eq!(body(&sim, 0).state.velocity, Vec3::ZERO);
}

/// One afloat pushes a heavy crate that stands on the bed.
#[test]
fn a_swimmer_pushes_a_crate() {
    use sapphire_serialize::AssetId;
    use sapphire_zone::{Zone, ZoneDocument, ZoneGeometry};
    let zone = r#"(type:"sapphire::zone::ZoneDocument",version:2,data:(
        grid:(cell_size:32.0),water:[(name:"pool",
        shape:Lake(outline:[(-20.0,-20.0),(20.0,-20.0),(20.0,20.0),(-20.0,20.0)],height:3.0))]))"#;
    let geometry = ZoneGeometry { reflections: Some(AssetId::from_bytes([7; 16])), ..Default::default() };
    let bytes = ZoneDocument::from_ron(zone).unwrap().cook(geometry).unwrap().to_cooked().unwrap();
    let (mut sim, actors) = on_the_floor(&[Vec3::new(0.0, 1.6, 0.0)]);
    let cast = crate::ZoneCast { moves: &[], controller: None };
    sim.set_zone(Zone::read(&bytes).unwrap(), cast, |_| None).unwrap();
    let shape = Shape::Box { half_extents: Vec3::new(1.0, 1.75, 1.0) };
    sim.add_prop(RigidId(0), &PropDesc::new(shape, Vec3::new(2.0, 1.75, 0.0), 60.0)).unwrap();
    for _ in 0..180 {
        sim.step(&stick(actors[0], 1.0, 0.0));
    }
    let traversal = sim.actor(actors[0]).unwrap().controller.state.traversal;
    assert_eq!(traversal, crate::TraversalMode::Swimming);
    assert!(middle(&sim, 0).x > 2.2, "{}", middle(&sim, 0));
}

/// A world that can't have the room says why.
#[test]
fn a_refused_room_says_why() {
    let bad = RigidLimits { bodies: 4, pairs: 0, contacts: 64, characters: 1 };
    let why = floor().make_rigid_room(&bad).unwrap_err().to_string();
    let refused = crate::controller::make_prop_room(&mut floor(), Some(bad)).unwrap_err();
    assert!(refused.to_string().contains(&why), "{refused}");
}
