use sapphire_moves::MoveSetDocument;
use sapphire_physics::{ColliderId, PhysicsWorld, StaticCollider, StaticShape, WorldError};
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;
use sapphire_time::ScaleSource;
use sapphire_zone::{PropKind, Zone, ZoneDocument, ZoneGeometry};

use super::*;
use crate::actions::{ActorActions, Buttons, Stick, TickActions};
use crate::actors::ActorTable;
use crate::controller::{CharacterController, PhysicsWorldError, actor_body};
use crate::cues::{About, CueEvent, CueFrom, CueQueue, PropHitCue, PropLandedCue};
use crate::fixtures::slice;
use crate::resolve::{Fighter, counter_scale};
use crate::zone::{ZoneEntry, ZoneGround};
use crate::{
    ActorId, ActorSpawn, ControllerProfile, Faction, Place, SimConfig, Simulation, ZoneCast, ZoneStartError,
};

const CONFIG: SimConfig = SimConfig {
    seed: 7,
    max_actors: 8,
    step_budget: crate::BUDGET_DESKTOP_LOW,
    physics_budget: crate::PHYSICS_BUDGET_DESKTOP_LOW,
};
const HZ: f32 = 60.0;

#[path = "impact_tests.rs"]
mod impact_tests;
#[path = "part_tests.rs"]
mod part_tests;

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

/// Whose the slot is.
fn at(sim: &Simulation, slot: u32) -> PropId {
    sim.world().resource::<CharacterWorld>().props().holder(RigidId(slot)).unwrap()
}

fn entity(sim: &Simulation, id: ActorId) -> Entity {
    sim.world().resource::<ActorTable>().entity(id).unwrap()
}

/// A run in which one came and went is the run without, to the bit, and a world without one has no solver.
#[test]
fn without_props_nothing_changes() {
    let run = |visited: bool| {
        let (mut sim, actors) = on_the_floor(&[Vec3::ZERO, Vec3::X * 2.0]);
        if visited {
            let id = sim.add_prop(&crate_at(1.0, 60.0, 9.0, 9.0)).unwrap();
            assert!(sim.remove_prop(id));
        }
        assert_eq!(sim.physics().rigid_limits().is_some(), visited);
        (0..240)
            .map(|tick| {
                let buttons = if tick % 50 == 0 { Buttons::JUMP } else { Buttons::NONE };
                sim.step(&input(actors[0], 1.0, 0.2, buttons));
                sim.checksum()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(run(true), run(false));
}

#[test]
fn what_there_is_no_room_for_is_refused() {
    let prop = crate_at(1.0, 60.0, 3.0, 0.0);
    let (mut sim, _) = on_the_floor(&[]);
    for at in 0..MAX_PROPS {
        sim.add_prop(&crate_at(0.4, 5.0, (at % 16) as f32 - 8.0, (at / 16) as f32)).unwrap();
    }
    let full = sim.add_prop(&prop).unwrap_err();
    assert!(matches!(full, PropError::NoRoom { adding: 1, held: MAX_PROPS, room: MAX_PROPS }));
    assert_eq!(full.to_string(), "a world has room for 128 props, and this one has 128, so 1 more don't fit");
    let one = sim.props()[17].id;
    assert!(sim.remove_prop(one));
    let bad = sim.add_prop(&PropDesc { mass: f32::NAN, ..prop });
    assert!(matches!(bad, Err(PropError::Refused(WorldError::InvalidRigidBody(_)))), "{bad:?}");
    assert_eq!(sim.props().len(), MAX_PROPS - 1);
    assert_eq!(sim.add_prop(&prop).unwrap().slot(), one.slot(), "the slot that's free");

    // A world that comes with rigid bodies has none of a simulation's IDs, and one that goes would take its props along.
    assert_eq!(sim.set_physics_world(floor()), Err(PhysicsWorldError::PropsExist(MAX_PROPS)));
    let mut own = floor();
    own.make_rigid_room(&room(4)).unwrap();
    let mut sim = Simulation::new(CONFIG);
    assert_eq!(sim.set_physics_world(own), Err(PhysicsWorldError::HasRigidBodies));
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
                    sim.add_prop(&crate_at(size, mass, 2.0, 0.05)).unwrap();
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
        sim.add_prop(&crate_at(1.0, mass, 1.5, 0.0)).unwrap();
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
        sim.add_prop(&PropDesc::new(cube(0.8), at, 60.0)).unwrap();
    }
}

/// The fastest that any crate of a stack goes while `actions` last.
fn fastest(sim: &mut Simulation, ticks: u32, mut actions: impl FnMut(&Simulation) -> TickActions) -> f32 {
    let mut most = 0.0_f32;
    for _ in 0..ticks {
        let tick = actions(sim);
        sim.step(&tick);
        most = sim.props().iter().map(|prop| prop.velocity.length()).fold(most, f32::max);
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
            sim.add_prop(&crate_at(1.0, 60.0, 0.0, 0.0)).unwrap();
            let most = fastest(&mut sim, 180, |_| TickActions::NEUTRAL);
            assert!(most < 0.5, "from {x}, {z}: {most} m/s");
        }
    }
}

#[test]
fn what_someone_stands_on_can_go() {
    let (mut sim, actors) = on_the_floor(&[Vec3::new(0.0, 1.0, 0.0)]);
    sim.add_prop(&crate_at(1.0, 60.0, 0.0, 0.0)).unwrap();
    wait(&mut sim, 60);
    assert!((feet(&sim, actors[0]).y - 1.0).abs() < 0.02);
    assert!(sim.remove_prop(at(&sim, 0)));
    wait(&mut sim, 60);
    assert!(feet(&sim, actors[0]).y.abs() < 0.02, "{}", feet(&sim, actors[0]));
}

/// Up a step of 0.3 m by walking, and onto one of 0.8 m with a jump.
#[test]
fn heavy_crates_are_climbed_on() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let low = Shape::Box { half_extents: Vec3::new(1.0, 0.15, 1.0) };
    sim.add_prop(&PropDesc::new(low, Vec3::new(2.0, 0.15, 0.0), 300.0)).unwrap();
    sim.add_prop(&crate_at(0.8, 300.0, 3.5, 0.0)).unwrap();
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
    prop.state.position.as_vec3().y - reach_down(prop)
}

/// 3 kg, square on and askew, walked and run into over 5 m.
#[test]
fn a_light_crate_is_kicked_along_the_ground() {
    for (push, across) in [(0.5, 0.0), (0.5, 0.12), (1.0, 0.0), (1.0, 0.12), (1.0, 0.2)] {
        for size in [0.3, 0.4, 0.5] {
            let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
            let light = PropDesc { light: true, ..crate_at(size, 3.0, 1.5, across) };
            sim.add_prop(&light).unwrap();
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
    sim.add_prop(&crate_at(1.0, 60.0, 0.0, 0.0)).unwrap();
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
        sim.add_prop(&PropDesc { light, ..crate_at(0.5, mass, 1.5, 0.0) }).unwrap();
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
    sim.add_prop(&crate_at(1.0, 60.0, 1.5, 0.0)).unwrap();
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
    sim.add_prop(&desc).unwrap();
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
    sim.add_prop(&PropDesc::new(shape, Vec3::new(0.0, 0.9, 1.3), 2000.0)).unwrap();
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
        sim.add_prop(&PropDesc { light, ..crate_at(1.0, mass, 10.0, 0.0) }).unwrap();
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
    let ids = [60.0, 0.0, 62.0].map(|x| sim.add_prop(&crate_at(1.0, 60.0, x, 0.0)).unwrap());
    wait(&mut sim, 60);
    assert_eq!((sim.props().len(), sim.stats().props_lost), (3, 0));
    // From half a metre up to 51 m under 0, with nothing to land on.
    wait(&mut sim, 180);
    assert_eq!((sim.props().len(), sim.stats().props_lost), (1, 2));
    assert_eq!(sim.props()[0].id, ids[1]);
    assert_eq!(ids.map(|id| sim.prop(id).is_some()), [false, true, false]);
    // A restart would put them back, so their slots are theirs until they're taken out.
    let next = sim.add_prop(&crate_at(1.0, 60.0, 3.0, 0.0)).unwrap();
    assert_eq!(next.slot(), RigidId(3));
    assert!(sim.remove_prop(ids[0]) && !sim.remove_prop(ids[0]));
    let next = sim.add_prop(&crate_at(1.0, 60.0, 6.0, 0.0)).unwrap();
    assert_eq!(next.slot(), RigidId(0));
}

/// The dead rest on a crate, and don't fall through it.
#[test]
fn the_defeated_lie_on_a_heavy_crate() {
    let (mut sim, actors) = on_the_floor(&[Vec3::new(0.0, 1.0, 0.0)]);
    sim.add_prop(&crate_at(1.0, 60.0, 0.0, 0.0)).unwrap();
    wait(&mut sim, 30);
    sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>().fell(actors[0]);
    wait(&mut sim, 60);
    assert!((feet(&sim, actors[0]).y - 1.0).abs() < 0.02);
    // And a crate added or taken out after leaves it one of the dead.
    sim.add_prop(&crate_at(1.0, 60.0, 9.0, 0.0)).unwrap();
    let groups = |sim: &Simulation| sim.physics().body_groups(actor_body(actors[0])).unwrap();
    assert_eq!(groups(&sim).memberships, FALLEN);
    let ids = [at(&sim, 0), at(&sim, 1)];
    assert!(ids.into_iter().all(|id| sim.remove_prop(id)));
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
    a_yard_in(room(CONFIG.max_actors))
}

fn a_yard_in(room: RigidLimits) -> (Simulation, ActorId) {
    let (mut sim, actor) = swordsman(slice(), Vec3::ZERO);
    sim.ecs_mut().world_mut().resource_mut::<PropMaker>().room = room;
    stack(&mut sim, 2.0);
    for id in 3..20 {
        // Its slot, which is what the numbers below go by.
        let light = id % 2 == 0;
        let (mass, size) = if light { (4.0, 0.4) } else { (60.0, 0.9) };
        let around = id as f32 * 0.37;
        let desc = crate_at(size, mass, det::sin(around) * 5.0, det::cos(around) * 5.0);
        sim.add_prop(&PropDesc { light, ..desc }).unwrap();
    }
    (sim, actor)
}

/// Twice over, in two simulations.
#[test]
fn the_same_run_gives_the_same_checksums() {
    let (mut sim, actor) = a_yard();
    let first = brawl(&mut sim, actor);
    let (mut sim, actor) = a_yard();
    assert_eq!(brawl(&mut sim, actor), first);
    assert!(first.windows(2).all(|two| two[0] != two[1]));
}

/// So a recording doesn't say what room its worlds had, and a later version may give them another.
#[test]
fn the_room_changes_nothing() {
    let run = |room: RigidLimits| {
        let (mut sim, actor) = a_yard_in(room);
        assert_eq!(sim.physics().rigid_limits(), Some(room));
        (sim.tables_hash(), brawl(&mut sim, actor))
    };
    let usual = room(CONFIG.max_actors);
    let first = run(usual);
    for other in [
        RigidLimits { bodies: 20, ..usual },
        RigidLimits { bodies: MAX_RIGID_BODIES, ..usual },
        RigidLimits { characters: 61, ..usual },
        room(200),
    ] {
        assert!(run(other) == first, "{other:?}");
    }
}

/// What moves in the checksum: a prop alone, with everyone still.
#[test]
fn the_checksum_holds_props() {
    let run = |push: Vec3| {
        let (mut sim, _) = on_the_floor(&[Vec3::ZERO]);
        sim.add_prop(&crate_at(1.0, 60.0, 5.0, 0.0)).unwrap();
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
    let first = sim.add_prop_in(home.zone, &crate_at(1.0, 60.0, 1.5, 0.0)).unwrap();
    let other = sim.add_prop_in(away.zone, &crate_at(1.0, 60.0, 4.0, 0.0)).unwrap();
    assert!(sim.props().is_empty());
    let player = actors[0];
    sim.enter_zone(home, player).unwrap();
    assert_eq!(sim.props().len(), 1);
    // In the zone it's in, the call is the plain one.
    let second = sim.add_prop_in(home.zone, &crate_at(1.0, 60.0, -9.0, 0.0)).unwrap();
    assert_eq!(sim.props().len(), 2);
    for _ in 0..90 {
        sim.step(&stick(player, 1.0, 0.0));
    }
    let left = body(&sim, 0).state;
    assert!(left.position.x > 1.7 && left.velocity.length() > 0.5, "left on the move: {left:?}");

    sim.enter_zone(away, player).unwrap();
    assert_eq!(sim.props().iter().map(|prop| prop.id).collect::<Vec<_>>(), [other]);
    assert_eq!(sim.prop(first).unwrap().now.position, left.position.as_vec3(), "found on the shelf too");
    let parked = sim.checksum();
    assert!(sim.remove_prop(second), "from the shelf");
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
    sim.add_prop(&light).unwrap();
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
        sim.add_prop(&crate_at(1.0, 60.0, 0.0, -1.0)).unwrap();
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
    assert!(!BEARS.intersects(factions | FALLEN | GroupMask::mark(GroupMask::MARKS - 1)));
    assert!(!FALLEN.intersects(factions | GroupMask::mark(GroupMask::MARKS - 1)));
}

/// Once the last crate is gone, a runner who stops or is put elsewhere is to the next one what they'd be had there never
/// been any. One a centimetre away stays, and one put into them is out of them no sooner.
#[test]
fn nobody_kicks_a_crate_for_how_fast_they_once_were() {
    let run = |how: &str, gap: f32, there: bool| {
        let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
        // Off the floor's edge, with a second to fall to where the world ends.
        let desc = PropDesc::new(cube(1.0), Vec3::new(60.0, -46.0, 0.0), 60.0);
        let first = there.then(|| sim.add_prop(&desc).unwrap());
        for _ in 0..if how == "fallen out" { 90 } else { 30 } {
            sim.step(&stick(actors[0], 1.0, 0.0));
        }
        assert_eq!(sim.props().len(), usize::from(there && how != "fallen out"));
        assert_eq!(first.is_some_and(|id| sim.remove_prop(id)), there);
        if how == "teleported" {
            sim.teleport(actors[0], Place { position: Vec3::new(-9.0, 0.0, 0.0), yaw: 0.0 }).unwrap();
        } else {
            wait(&mut sim, 120);
        }
        let near = feet(&sim, actors[0]).x + 0.3 + gap + 0.2;
        sim.add_prop(&PropDesc { light: true, ..crate_at(0.4, 3.0, near, 0.0) }).unwrap();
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
            sim.add_prop(&light).unwrap();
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
    sim.add_prop(&PropDesc::new(shape, Vec3::new(1.5, 0.9, 0.0), 60.0)).unwrap();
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

/// Another prop in the place of one that's gone is hit anew by the same swing, and one taken out leaves no trace in the
/// checksum but how many cues there have been.
#[test]
fn a_slot_used_again_is_another_prop() {
    let shape = Shape::Box { half_extents: Vec3::new(0.5, 0.9, 0.5) };
    let desc = PropDesc::new(shape, Vec3::new(0.0, 0.9, 1.6), 300.0);
    let (mut sim, actor) = swordsman(slice(), Vec3::ZERO);
    let first = sim.add_prop(&desc).unwrap();
    swing_until_it_hits(&mut sim, actor);
    assert_eq!(sim.hits().prop_hits()[0].prop, first);
    assert!(sim.remove_prop(first));
    let second = sim.add_prop(&desc).unwrap();
    assert_eq!((second.slot(), second == first), (first.slot(), false));
    wait(&mut sim, 1);
    assert_eq!(sim.hits().prop_hits()[0].prop, second);
    assert_eq!(sim.hits().stats().prop_hits, 2, "the new one is hit too");
    assert_eq!(sim.hits().prop_hits()[0].instance, 1, "by the same swing");

    let (mut other, twin) = swordsman(slice(), Vec3::ZERO);
    let hit = other.add_prop(&desc).unwrap();
    let (mut without, _) = swordsman(slice(), Vec3::ZERO);
    swing_until_it_hits(&mut other, twin);
    without.step(&input(twin, 0.0, 0.0, Buttons::LIGHT));
    while without.tick() < other.tick() {
        wait(&mut without, 1);
    }
    assert!(other.remove_prop(hit));
    wait(&mut other, 1);
    wait(&mut without, 1);
    assert_ne!(other.checksum(), without.checksum(), "the blow was told of, and those are counted");
    for sim in [&mut other, &mut without] {
        *sim.ecs_mut().world_mut().resource_mut::<CueQueue>() = CueQueue::default();
    }
    assert_eq!(other.checksum(), without.checksum());
}

/// Who dashes into a wall two centimetres behind them doesn't kick the crate at their side as if they'd gone on.
#[test]
fn a_wall_stops_a_kick() {
    let (mut sim, actor) = swordsman(slice(), Vec3::ZERO);
    let wall = Shape::Box { half_extents: Vec3::new(5.0, 2.0, 0.5) };
    sim.add_prop(&PropDesc { light: true, ..crate_at(0.4, 3.0, 0.42, -0.12) }).unwrap();
    sim.add_prop(&PropDesc::new(wall, Vec3::new(0.0, 2.0, -0.83), 1.0e6)).unwrap();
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
    sim.add_prop_in(home.zone, &crate_at(1.0, 60.0, 1.5, 0.0)).unwrap();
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
    let zone = r#"(type:"sapphire::zone::ZoneDocument",version:2,data:(
        grid:(cell_size:32.0),water:[(name:"pool",
        shape:Lake(outline:[(-20.0,-20.0),(20.0,-20.0),(20.0,20.0),(-20.0,20.0)],height:3.0))]))"#;
    let geometry = ZoneGeometry { reflections: Some(AssetId::from_bytes([7; 16])), ..Default::default() };
    let bytes = ZoneDocument::from_ron(zone).unwrap().cook(geometry).unwrap().to_cooked().unwrap();
    let (mut sim, actors) = on_the_floor(&[Vec3::new(0.0, 1.6, 0.0)]);
    sim.set_zone(Zone::read(&bytes).unwrap(), NOBODY, |_| None).unwrap();
    let shape = Shape::Box { half_extents: Vec3::new(1.0, 1.75, 1.0) };
    sim.add_prop(&PropDesc::new(shape, Vec3::new(2.0, 1.75, 0.0), 60.0)).unwrap();
    for _ in 0..180 {
        sim.step(&stick(actors[0], 1.0, 0.0));
    }
    let traversal = sim.actor(actors[0]).unwrap().controller.state.traversal;
    assert_eq!(traversal, crate::TraversalMode::Swimming);
    assert!(middle(&sim, 0).x > 2.2, "{}", middle(&sim, 0));
}

/// A restart takes a zone's props back to where they went in, those that fell out too, as the same props.
#[test]
fn a_restart_puts_the_same_props_back() {
    let (mut sim, _) = on_the_floor(&[]);
    let ids = [0.0, 60.0, 3.0].map(|x| sim.add_prop(&crate_at(1.0, 60.0, x, 0.0)).unwrap());
    let starts = ids.map(|id| sim.prop(id).unwrap().now);
    assert!(sim.remove_prop(ids[2]));
    wait(&mut sim, 240);
    let late = sim.add_prop(&crate_at(1.0, 60.0, 6.0, 0.0)).unwrap();
    assert_eq!(sim.props().iter().map(|prop| prop.id).collect::<Vec<_>>(), [ids[0], late]);
    sim.restart_builtin_fight(CONFIG);
    assert_eq!(sim.props().iter().map(|prop| prop.id).collect::<Vec<_>>(), [ids[0], ids[1], late]);
    for (id, start) in ids.into_iter().zip(starts).take(2) {
        let prop = sim.prop(id).unwrap();
        assert_eq!((prop.now, prop.before, prop.slept), (start, None, false));
    }
    let next = sim.add_prop(&crate_at(1.0, 60.0, 9.0, 0.0)).unwrap();
    assert!(!ids.contains(&next) && next != late, "a restart makes no old ID anew");
}

/// Two zones' props have the same slots and not the same IDs, and a zone put where another was has none of its IDs.
#[test]
fn no_id_finds_another_zones_prop() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let desc = crate_at(1.0, 60.0, 4.0, 0.0);
    let started_on = sim.add_prop(&desc).unwrap();
    let [home, away] = [1, 2].map(|id| sim.add_zone(ZoneGround::bare(id, floor(), Vec3::ZERO)).unwrap());
    let ids = [home, away].map(|zone| sim.add_prop_in(zone, &desc).unwrap());
    assert_eq!([started_on, ids[0], ids[1]].map(PropId::slot), [RigidId(0); 3]);
    assert_eq!([started_on, ids[0], ids[1]].map(PropId::zone), [None, Some(home), Some(away)]);
    for enter in [None, Some(home), Some(away), Some(home)] {
        if let Some(zone) = enter {
            sim.enter_zone(ZoneEntry { zone, spawner: 0 }, actors[0]).unwrap();
        }
        for (at, zone) in [(started_on, None), (ids[0], Some(home)), (ids[1], Some(away))] {
            assert_eq!(sim.prop(at).map(|prop| prop.id), Some(at), "in {enter:?}");
            assert_eq!(sim.props().iter().any(|prop| prop.id == at), zone == enter, "in {enter:?}");
        }
    }

    assert!(sim.remove_zone(away));
    assert!(sim.prop(ids[1]).is_none() && !sim.remove_prop(ids[1]));
    let next = sim.add_zone(ZoneGround::bare(3, floor(), Vec3::ZERO)).unwrap();
    assert_eq!(next, away, "on the same row");
    let there = sim.add_prop_in(next, &desc).unwrap();
    assert_eq!(there.slot(), ids[1].slot());
    assert!(sim.prop(ids[1]).is_none() && !sim.remove_prop(ids[1]), "a stale ID finds nothing");
    assert!(sim.prop(there).is_some());
}

/// No serial is given twice: not to another zone's prop, to one in a removed one's slot or on a removed zone's row, or
/// after a restart, a trip or a zone that was refused. A prop keeps its own through all of them.
#[test]
fn no_serial_is_given_twice() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let desc = crate_at(1.0, 60.0, 4.0, 0.0);
    let mut given = std::collections::BTreeSet::new();
    let mut new = |id: PropId| assert!(given.insert(id.serial()), "{id:?} has another's");
    let kept = sim.add_prop(&desc).unwrap();
    new(kept);
    let removed = sim.add_prop(&crate_at(1.0, 60.0, 8.0, 0.0)).unwrap();
    new(removed);
    assert!(sim.remove_prop(removed));
    let again = sim.add_prop(&crate_at(1.0, 60.0, 8.0, 0.0)).unwrap();
    assert_eq!(again.slot(), removed.slot());
    new(again);

    let [home, away] = [1, 2].map(|id| sim.add_zone(ZoneGround::bare(id, floor(), Vec3::ZERO)).unwrap());
    let homes = sim.add_prop_in(home, &desc).unwrap();
    new(homes);
    new(sim.add_prop_in(away, &desc).unwrap());
    assert!(sim.remove_zone(away));
    let bytes = cooked_zone(true, &[("a", [3.0, 0.5, 0.0]), ("b", [6.0, 0.2, 0.0])]);
    sim.set_zone(Zone::read(&bytes).unwrap(), NOBODY, |_| None).unwrap_err();
    let ground = ZoneGround::from_cooked(AssetId::from_bytes([3; 16]), "", &bytes, |_| None).unwrap();
    let cooked = sim.add_zone(ground).unwrap();
    assert_eq!(cooked, away, "on the removed one's row");
    sim.enter_zone(ZoneEntry { zone: cooked, spawner: 0 }, actors[0]).unwrap();
    sim.props().iter().for_each(|prop| new(prop.id));

    sim.enter_zone(ZoneEntry { zone: home, spawner: 0 }, actors[0]).unwrap();
    new(sim.add_prop(&crate_at(1.0, 60.0, 8.0, 0.0)).unwrap());
    let before = sim.props().iter().map(|prop| prop.id.serial()).collect::<Vec<_>>();
    sim.restart_builtin_fight(CONFIG);
    for (id, zone) in [(kept, None), (homes, Some(home))] {
        assert_eq!(sim.prop(id).map(|prop| (prop.id.serial(), prop.id.zone())), Some((id.serial(), zone)));
    }
    assert_eq!(before[0], homes.serial());
    new(sim.add_prop(&crate_at(1.0, 60.0, 12.0, 0.0)).unwrap());
    new(sim.add_prop_in(home, &crate_at(1.0, 60.0, 16.0, 0.0)).unwrap());
    assert_eq!(given.len(), 10);
}

/// Where each was after the last two steps, however many there were since anyone looked.
#[test]
fn the_two_states_are_the_last_two_steps() {
    for steps in [0, 1, 4] {
        let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
        let id = sim.add_prop(&crate_at(1.0, 60.0, 1.0, 0.0)).unwrap();
        let resting = sim.add_prop(&crate_at(1.0, 60.0, -9.0, 0.0)).unwrap();
        assert_eq!(sim.prop(id).unwrap().before, None, "it has only just gone in");
        for _ in 0..90 {
            sim.step(&stick(actors[0], 1.0, 0.0));
        }
        let mut places = vec![sim.prop(id).unwrap().before.unwrap(), sim.prop(id).unwrap().now];
        for _ in 0..steps {
            sim.step(&stick(actors[0], 1.0, 0.0));
            places.push(Pose::new(middle(&sim, 0), body(&sim, 0).state.rotation));
        }
        let prop = sim.prop(id).unwrap();
        assert_eq!([prop.before.unwrap(), prop.now], places[steps..], "{steps} steps");
        assert_ne!(prop.before.unwrap().position, prop.now.position, "it's pushed");
        assert_eq!((prop.velocity, prop.slept), (body(&sim, 0).state.velocity, false));
        let still = sim.prop(resting).unwrap();
        assert!(still.slept && still.before == Some(still.now), "{still:?}");
    }
}

/// One that falls asleep in a step slept through the next, and one that's woken didn't sleep through the step it woke in.
#[test]
fn a_prop_slept_if_it_lay_at_rest_after_both_steps() {
    let (mut sim, _) = on_the_floor(&[]);
    let id = sim.add_prop(&crate_at(1.0, 60.0, 0.0, 0.0)).unwrap();
    let mut was_awake = true;
    for _ in 0..240 {
        wait(&mut sim, 1);
        let awake = body(&sim, 0).state.awake;
        assert_eq!(sim.prop(id).unwrap().slept, !awake && !was_awake);
        was_awake = awake;
    }
    assert!(!was_awake);
    let mut characters = sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>();
    characters.physics_mut().push_rigid(RigidId(0), Vec3::X * 60.0, Vec3::new(0.0, 0.5, 0.0)).unwrap();
    wait(&mut sim, 1);
    assert!(!sim.prop(id).unwrap().slept);
}

/// A zone that's entered shows its props where they are, not on their way from where they were a step before they were
/// left.
#[test]
fn a_zone_thats_entered_has_no_old_places() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let [home, away] = [1, 2].map(|id| ZoneEntry {
        zone: sim.add_zone(ZoneGround::bare(id, floor(), Vec3::ZERO)).unwrap(),
        spawner: 0,
    });
    let id = sim.add_prop_in(home.zone, &crate_at(1.0, 60.0, 1.5, 0.0)).unwrap();
    sim.enter_zone(home, actors[0]).unwrap();
    for _ in 0..90 {
        sim.step(&stick(actors[0], 1.0, 0.0));
    }
    let left = *sim.prop(id).unwrap();
    assert!(left.before.is_some_and(|before| before != left.now), "left on the move");
    sim.enter_zone(away, actors[0]).unwrap();
    wait(&mut sim, 3);
    sim.enter_zone(home, actors[0]).unwrap();
    let back = *sim.prop(id).unwrap();
    assert_eq!((back.before, back.now, back.slept), (None, left.now, false));
    wait(&mut sim, 1);
    assert_eq!(sim.prop(id).unwrap().before, Some(left.now));
}

/// A cooked zone of props named and placed, a metre a side and 60 kg but for its last, a light ball: on ice 80 m
/// across, unless it has no ground of its own, and arrived at 10 m off.
fn cooked_zone(ground: bool, props: &[(&str, [f32; 3])]) -> AlignedVec<16> {
    let id = AssetId::from_bytes([7; 16]);
    let surface = if ground { ", surface: Frozen" } else { "" };
    let placed: Vec<String> = props
        .iter()
        .enumerate()
        .map(|(index, (name, [x, y, z]))| {
            let kind = if index + 1 == props.len() { "ball" } else { "crate" };
            format!(r#"(name: "{name}", kind: "{kind}.prop.ron", position: ({x:?}, {y:?}, {z:?}))"#)
        })
        .collect();
    let document = ZoneDocument::from_ron(&format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 3, data: (
            grid: (cell_size: 32.0),
            water: [(name: "ice", shape: Lake(outline: [(-40.0, -40.0), (40.0, -40.0), (40.0, 40.0), (-40.0, 40.0)], height: 0.0){surface})],
            spawners: [(name: "in", position: (-10.0, 0.0, -10.0), spawns: "player")],
            props: [{}],
        ))"#,
        placed.join(", ")
    ))
    .unwrap();
    let crated = PropKind {
        mesh: id,
        shape: PropShape::Box { half_extents: [0.5; 3] },
        mass: 60.0,
        light: false,
        friction: 0.7,
        restitution: 0.0,
        surface: None,
    };
    let ball = PropKind {
        shape: PropShape::Sphere { radius: 0.2 },
        mass: 3.0,
        light: true,
        restitution: 0.4,
        ..crated.clone()
    };
    let kinds = document
        .prop_kinds()
        .into_iter()
        .map(|kind| if kind.starts_with("ball") { ball.clone() } else { crated.clone() })
        .collect();
    let geometry = ZoneGeometry { reflections: Some(id), prop_kinds: kinds, ..Default::default() };
    document.cook(geometry).unwrap().to_cooked().unwrap()
}

const NOBODY: ZoneCast<'_> = ZoneCast { moves: &[], controller: None };

/// Each goes in as its document says, by its document's name.
#[test]
fn a_zones_props_go_in_with_it() {
    let placed = [("low", [3.0, 0.5, 0.0]), ("high", [3.0, 1.5, 0.0]), ("ball", [6.0, 0.2, 1.0])];
    let bytes = cooked_zone(true, &placed);
    let mut sim = Simulation::new(CONFIG);
    sim.set_zone(Zone::read(&bytes).unwrap(), NOBODY, |_| None).unwrap();
    assert_eq!(sim.props().len(), 3);
    for (name, position) in placed {
        let id = sim.prop_named(Name::new(name)).expect(name);
        let prop = *sim.prop(id).unwrap();
        assert_eq!((prop.name, prop.now.position), (Some(Name::new(name)), Vec3::from(position)), "{name}");
        assert_eq!((prop.before, id.zone()), (None, None), "{name}");
        let desc = sim.physics().rigid_body(id.slot()).unwrap().desc;
        let light = name == "ball";
        let told = if light { (3.0, 0.7, 0.4) } else { (60.0, 0.7, 0.0) };
        assert_eq!((desc.mass, desc.friction, desc.restitution), told, "{name}");
        assert_eq!(desc.groups.memberships.intersects(BEARS), !light, "{name}");
        assert_eq!(prop.light, light, "{name}");
    }
    assert_eq!(sim.prop_named(Name::new("other")), None);
    let most = fastest(&mut sim, 60, |_| TickActions::NEUTRAL);
    assert!(most < 0.05, "they lie as they were put: {most} m/s");
    // One a caller adds is one more, in the same zone.
    let id = sim.add_prop(&crate_at(1.0, 60.0, -5.0, 0.0)).unwrap();
    assert_eq!((sim.props().len(), sim.prop(id).unwrap().name), (4, None));
}

/// Over a trip there and back each is where it was left, and a fight that starts over has all of them where their
/// documents say, in every zone.
#[test]
fn a_zones_props_wait_on_the_shelf_and_start_over() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let asset = AssetId::from_bytes([1; 16]);
    let placed = [("near", [-8.5, 0.5, -10.0]), ("far", [6.0, 0.2, 1.0])];
    let bytes = cooked_zone(true, &placed);
    let ground = ZoneGround::from_cooked(asset, "", &bytes, |_| None).unwrap();
    let home = ZoneEntry { zone: sim.add_zone(ground).unwrap(), spawner: 0 };
    let away = ZoneGround::bare(2, floor(), Vec3::ZERO);
    let away = ZoneEntry { zone: sim.add_zone(away).unwrap(), spawner: 0 };
    assert_eq!(
        (sim.props().len(), sim.prop_named(Name::new("near"))),
        (0, None),
        "they wait with their zone"
    );

    sim.enter_zone(home, actors[0]).unwrap();
    let ids = placed.map(|(name, _)| sim.prop_named(Name::new(name)).unwrap());
    assert_eq!(ids.map(PropId::zone), [Some(home.zone); 2]);
    for _ in 0..90 {
        sim.step(&stick(actors[0], 1.0, 0.0));
    }
    let left = ids.map(|id| sim.prop(id).unwrap().now);
    assert!(left[0].position.x > -8.0, "it was pushed: {:?}", left[0]);
    sim.enter_zone(away, actors[0]).unwrap();
    assert!(sim.props().is_empty() && sim.prop_named(Name::new("near")).is_none());
    wait(&mut sim, 30);
    sim.enter_zone(home, actors[0]).unwrap();
    assert_eq!(ids.map(|id| sim.prop(id).unwrap().now), left, "each is where it was left");

    for entered in [home, away] {
        sim.enter_zone(entered, actors[0]).unwrap();
        for _ in 0..30 {
            sim.step(&stick(actors[0], 1.0, 0.0));
        }
        let world = sim.ecs_mut().world_mut();
        world.resource_scope(|world, mut characters: Mut<'_, CharacterWorld>| {
            world.resource_mut::<crate::zone::ZoneShelf>().restart();
            let (physics, props) = characters.physics_and_props();
            props.restart(physics);
        });
        for (id, (name, position)) in ids.into_iter().zip(placed) {
            let prop = sim.prop(id).unwrap();
            assert_eq!((prop.now.position, prop.velocity), (Vec3::from(position), Vec3::ZERO), "{name}");
            assert_eq!(prop.before, None, "{name}");
        }
    }
}

/// A zone that can't be given leaves the simulation as it was: with none of its props, and not in it.
#[test]
fn a_zone_goes_in_whole_or_not_at_all() {
    let grounded = cooked_zone(true, &[("a", [3.0, 0.5, 0.0])]);
    let ungrounded = cooked_zone(false, &[("a", [3.0, 0.5, 0.0]), ("b", [6.0, 0.2, 0.0])]);
    let (mut sim, _) = on_the_floor(&[]);
    let mine = sim.add_prop(&crate_at(1.0, 60.0, 0.0, 0.0)).unwrap();
    let (checksum, tables) = (sim.checksum(), sim.tables_hash());
    for bytes in [&grounded, &ungrounded] {
        let refused = sim.set_zone(Zone::read(bytes).unwrap(), NOBODY, |_| None).unwrap_err();
        assert!(matches!(refused, ZoneStartError::World(PhysicsWorldError::PropsExist(1))), "{refused}");
        assert!(sim.zone().is_none());
        assert_eq!((sim.checksum(), sim.tables_hash()), (checksum, tables));
    }
    assert!(sim.remove_prop(mine));
    // One with no ground of its own puts them on what's there.
    sim.set_zone(Zone::read(&ungrounded).unwrap(), NOBODY, |_| None).unwrap();
    assert_eq!(sim.props().len(), 2);
    assert!(fastest(&mut sim, 60, |_| TickActions::NEUTRAL) < 0.05, "they lie on the floor");

    // As many as there's room for go in, and with one more none does.
    let many = |count: usize| {
        (0..count).map(|index| (Name::new(&format!("crate_{index}")), crate_at(0.4, 20.0, index as f32, 0.0)))
    };
    let names = many(MAX_PROPS + 1).collect::<Vec<_>>();
    let mut maker = PropMaker::new(8);
    let (mut physics, mut props) = (floor(), Props::default());
    let refused = maker.add_all(None, (&mut physics, &mut props), names.clone().into_iter()).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "a world has room for 128 props, and this one has 0, so 129 more don't fit"
    );
    assert!(props.held() == 0 && physics.rigid_bodies().is_empty());
    let mut bad = names[..MAX_PROPS].to_vec();
    bad[MAX_PROPS - 1].1.mass = 0.0;
    let refused = maker.add_all(None, (&mut physics, &mut props), bad.into_iter()).unwrap_err();
    assert!(matches!(refused, PropError::Refused(_)), "{refused}");
    assert!(props.held() == 0 && props.there().is_empty() && physics.rigid_bodies().is_empty());
    maker.add_all(None, (&mut physics, &mut props), names[..MAX_PROPS].iter().copied()).unwrap();
    assert_eq!((props.held(), physics.rigid_bodies().len()), (MAX_PROPS, MAX_PROPS));
}

/// One that's refused leaves no solver behind it, where there was none, here or on the shelf.
#[test]
fn a_refused_prop_changes_nothing() {
    let (mut sim, _) = on_the_floor(&[Vec3::ZERO]);
    let shelved = sim.add_zone(ZoneGround::bare(1, floor(), Vec3::ZERO)).unwrap();
    let good = crate_at(1.0, 60.0, 3.0, 0.0);
    let bytes = cooked_zone(false, &[("a", [3.0, 0.5, 0.0])]);
    let state = |sim: &mut Simulation| {
        let here = sim.physics().rigid_limits();
        let shelf = sim.ecs_mut().world_mut().resource_mut::<crate::zone::ZoneShelf>().into_inner();
        let there = shelf.waiting(Some(shelved)).unwrap().0.rigid_limits();
        (sim.checksum(), sim.tables_hash(), here, there)
    };
    let before = state(&mut sim);
    assert_eq!((before.2, before.3), (None, None));
    let small = Shape::Box { half_extents: Vec3::splat(0.001) };
    for bad in [
        PropDesc { mass: f32::NAN, ..good },
        PropDesc { mass: 0.0, ..good },
        PropDesc { friction: 101.0, ..good },
        PropDesc { parts: Shape::Sphere { radius: 0.0 }.into(), ..good },
        PropDesc { parts: small.into(), mass: 0.1, ..good },
        PropDesc { pose: Pose::at(Vec3::X * 2.0e6), ..good },
    ] {
        for refused in [sim.add_prop(&bad), sim.add_prop_in(shelved, &bad)] {
            assert!(matches!(refused, Err(PropError::Refused(_))), "{bad:?}: {refused:?}");
        }
        // Nor does a zone's, the last of them the bad one.
        let world = sim.ecs_mut().world_mut();
        world.resource_scope(|world, mut maker: Mut<'_, PropMaker>| {
            let mut characters = world.resource_mut::<CharacterWorld>();
            let both = [(Name::new("good"), good), (Name::new("bad"), bad)];
            maker.add_all(None, characters.physics_and_props(), both.into_iter()).unwrap_err();
        });
        assert_eq!(state(&mut sim), before, "{bad:?}");
    }
    assert!(sim.props().is_empty());
    sim.set_zone(Zone::read(&bytes).unwrap(), NOBODY, |_| None).unwrap();
    assert_eq!(sim.prop_named(Name::new("a")).unwrap().serial(), 0, "none was made before it");
}

/// What a zone's document may say of a prop is what the solver takes, so a zone that cooks is never refused for one.
#[test]
fn a_zones_ranges_are_the_solvers() {
    use sapphire_zone::props::{EXTENTS, FRICTIONS, MASSES, RESTITUTIONS};
    let (mut sim, _) = on_the_floor(&[]);
    let good = crate_at(1.0, 60.0, 0.0, 0.0);
    let mut takes = |desc: PropDesc| sim.add_prop(&desc).is_ok_and(|id| sim.remove_prop(id));
    // The nearest number past an end, away from the other.
    let past = |end: f32, other: f32| if end > other { end.next_up() } else { end.next_down() };
    type Set = fn(&mut PropDesc, f32);
    let set: [(_, Set); 7] = [
        (MASSES, |desc, value| desc.mass = value),
        (FRICTIONS, |desc, value| desc.friction = value),
        (RESTITUTIONS, |desc, value| desc.restitution = value),
        (EXTENTS, |desc, value| desc.parts = Shape::Sphere { radius: value }.into()),
        (EXTENTS, |desc, value| desc.parts = Shape::Box { half_extents: Vec3::new(1.0, value, 1.0) }.into()),
        (EXTENTS, |desc, value| desc.parts = Shape::Capsule { half_height: value, radius: 0.5 }.into()),
        (EXTENTS, |desc, value| desc.parts = Shape::Capsule { half_height: 0.5, radius: value }.into()),
    ];
    for (index, (range, set)) in set.into_iter().enumerate() {
        let (low, high) = (*range.start(), *range.end());
        for (end, other) in [(low, high), (high, low)] {
            let [mut at, mut beyond] = [good; 2];
            set(&mut at, end);
            set(&mut beyond, past(end, other));
            assert!(takes(at), "{index}: {end}");
            assert!(!takes(beyond), "{index}: past {end}");
        }
    }
}
