//! Swimming (M6 A19), on the heroine's moves and numbers and a zone with a pool of W2's water, one case a test: a
//! fall into deep water swims, the water taking the plunge off and bringing her up to hold her line; shallows wade;
//! the stick swims her at the surface at her `swim_speed`; a dive takes her down to the floor and a press back up;
//! a glide into the water ends there; a swim up a sloping bed stands her on it; a jump at the side climbs out by
//! the ledge probe; a party won't swap in the water; stamina ends a dive; nobody attacks in the water, and a swing
//! she jumps in with ends as she enters; a defeat ends the swim; and inside open mesh ground under a raised tarn is in
//! no sea (M6 W2b). Each case says what the water's sample cast: two rays a tick while the feet are under a surface
//! (down for the floor, up for ground over the surface), none anywhere else.

use sapphire_core::Name;
use sapphire_gameplay::{
    ActorActions, ActorId, ActorSpawn, Buttons, DIVE_FLOOR_CLEARANCE, DIVE_SPEED, GroundMode, PartyTuning,
    SURFACING_SPEED, SceneryFloor, SimConfig, Simulation, Stick, TickActions, TraversalMode, ZoneCast,
    replay,
};
use sapphire_math::Vec3;
use sapphire_moves::MoveSet;
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape};
use sapphire_zone::{WaterKind, WaterVolumes, Zone, ZoneDocument, ZoneGeometry};

use std::cell::Cell;
use std::f32::consts::FRAC_PI_2;

/// The pool's surface, its bed, and where the heroine's feet hold under the surface: her `swim_depth` (0.75) of
/// her height (1.6 m).
const SURFACE: f32 = -0.25;
const BED: f32 = -3.0;
const LINE: f32 = SURFACE - 0.75 * 1.6;
/// Her swim's speed, her document's.
const SWIM_SPEED: f32 = 2.5;
/// The deck's side, the pool's west edge: the deck stands west of it, its top at 0.
const SIDE: f32 = -6.0;
/// The bed rises east from `RAMP.0` at the bed's height to `RAMP.1` at the shallows', which go on east of it.
const RAMP: (f32, f32) = (6.0, 20.0);
const SHALLOWS: f32 = -0.75;

fn block(id: u32, min: Vec3, max: Vec3) -> StaticCollider {
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: (max - min) * 0.5 }),
        pose: Pose::at((min + max) * 0.5),
        memberships: Group::World.mask(),
    }
}

/// The pool: a bed at `BED`, the deck west of `SIDE`, a ramp up east to the shallows, and the shallows.
fn pool() -> Vec<StaticCollider> {
    pool_with_ramp(RAMP.0, RAMP.1)
}

fn pool_with_ramp(ramp_x0: f32, ramp_x1: f32) -> Vec<StaticCollider> {
    let corners = [
        Vec3::new(ramp_x0, BED, -40.0),
        Vec3::new(ramp_x1, SHALLOWS, -40.0),
        Vec3::new(ramp_x1, SHALLOWS, 40.0),
        Vec3::new(ramp_x0, BED, 40.0),
    ];
    vec![
        block(0, Vec3::new(-60.0, BED - 1.0, -60.0), Vec3::new(60.0, BED, 60.0)),
        block(1, Vec3::new(-60.0, BED - 1.0, -60.0), Vec3::new(SIDE, 0.0, 60.0)),
        StaticCollider {
            id: ColliderId(2),
            shape: StaticShape::Mesh { vertices: corners.to_vec(), indices: vec![[0, 2, 1], [0, 3, 2]] },
            pose: Pose::IDENTITY,
            memberships: Group::World.mask(),
        },
        block(3, Vec3::new(ramp_x1, BED - 1.0, -60.0), Vec3::new(60.0, SHALLOWS, 60.0)),
    ]
}

/// The zone: the pool's water over everything east of the deck, swum in.
fn zone() -> sapphire_serialize::cooked::AlignedVec {
    let text = format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), water: [
            (name: "pool", shape: Lake(outline: [({SIDE:?}, -40.0), (50.0, -40.0), (50.0, 40.0), ({SIDE:?}, 40.0)], height: {SURFACE:?})),
        ]))"#
    );
    let document = ZoneDocument::from_ron(&text).expect("a good zone");
    let reflections = Some(sapphire_serialize::AssetId::from_bytes([0x77; 16]));
    document
        .cook(ZoneGeometry { reflections, ..ZoneGeometry::default() })
        .expect("cooks")
        .to_cooked()
        .expect("archives")
}

/// The heroine's moves, her document's with `from` replaced by `to` for each pair.
fn heroine_moves(tuned: &[(&str, &str)]) -> MoveSet {
    let running = replay::player_moves().unwrap();
    if tuned.is_empty() {
        return running;
    }
    let mut text = include_str!("../../../content/combat/player/player.moves.ron").to_owned();
    for (from, to) in tuned {
        let next = text.replacen(from, to, 1);
        assert_ne!(next, text, "the document still says {from:?}");
        text = next;
    }
    replay::compile_document(&text, Some(&running)).unwrap().set
}

/// A simulation on the pool with `count` heroines on `set` at `at` facing `yaw`, as a party if more than one.
fn swimmers(set: MoveSet, at: Vec3, yaw: f32, count: usize) -> (Simulation, Vec<ActorId>) {
    swimmers_in(true, set, at, yaw, count)
}

/// As [`swimmers`], with the pool's water only if `water`: drained, the pool is a pit of the same shape.
fn swimmers_in(water: bool, set: MoveSet, at: Vec3, yaw: f32, count: usize) -> (Simulation, Vec<ActorId>) {
    swimmers_in_pool(pool(), water, set, at, yaw, count)
}

fn swimmers_in_pool(
    pool: Vec<StaticCollider>,
    water: bool,
    set: MoveSet,
    at: Vec3,
    yaw: f32,
    count: usize,
) -> (Simulation, Vec<ActorId>) {
    let mut sim = Simulation::new(SimConfig { max_actors: 8, ..SimConfig::default() });
    sim.set_physics_world(PhysicsWorld::new(pool, sim.body_capacity()).unwrap()).unwrap();
    if water {
        let zone = zone();
        sim.set_zone(Zone::read(&zone).expect("reads"), ZoneCast { moves: &[], controller: None }, |_| None)
            .unwrap();
    }
    let profile = set.movement().copied().unwrap_or_default();
    let controller = Some(sim.add_controller_profile(&profile).unwrap());
    let moves = Some(sim.add_move_set(set));
    let actors: Vec<ActorId> = (0..count)
        .map(|_| {
            sim.spawn(ActorSpawn { position: at, yaw, moves, controller, ..ActorSpawn::default() }).unwrap()
        })
        .collect();
    if count > 1 {
        sim.form_party(&actors, PartyTuning { swap_cooldown: 10, rest: 10 }).unwrap();
    }
    (sim, actors)
}

/// One heroine on her own moves at `at`, facing +Z.
fn heroine(at: Vec3) -> (Simulation, ActorId) {
    let (sim, actors) = swimmers(heroine_moves(&[]), at, 0.0, 1);
    (sim, actors[0])
}

fn act(actor: ActorId, buttons: Buttons, stick: Stick) -> TickActions {
    let mut actions = TickActions::NEUTRAL;
    actions.set(actor, ActorActions { buttons, stick }).unwrap();
    actions
}

fn step(sim: &mut Simulation, actor: ActorId, buttons: Buttons, stick: Stick) {
    sim.step(&act(actor, buttons, stick));
}

fn idle(sim: &mut Simulation, ticks: u32) {
    for _ in 0..ticks {
        sim.step(&TickActions::NEUTRAL);
    }
}

fn feet(sim: &Simulation, actor: ActorId) -> Vec3 {
    sim.actor(actor).unwrap().position
}

fn mode(sim: &Simulation, actor: ActorId) -> TraversalMode {
    sim.actor(actor).unwrap().controller.state.traversal
}

/// Drops her into the deep end from just over the surface and lets her come to her line.
fn swimming_at(x: f32) -> (Simulation, ActorId) {
    let (mut sim, actor) = heroine(Vec3::new(x, 0.5, 0.0));
    idle(&mut sim, 120);
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
    assert!((feet(&sim, actor).y - LINE).abs() < 1e-5, "at her line: {}", feet(&sim, actor));
    (sim, actor)
}

#[test]
fn a_frozen_swimmer_casts_no_depth_rays_until_thaw() {
    let (mut sim, actor) = swimming_at(0.0);
    sim.clock_mut(actor).unwrap().0.apply_hitstop(3);
    let before = sim.stats().swim_casts;
    idle(&mut sim, 3);
    assert_eq!(sim.stats().swim_casts, before);
    idle(&mut sim, 1);
    assert!(sim.stats().swim_casts > before);
}

/// A fall into deep water swims: a plunge, in from the tick her feet meet the surface, braked well above the bed,
/// then up to her line, held there. Two rays a tick while her feet are under the surface (down for the floor, up
/// for ground over the surface), none
/// while they're over it.
#[test]
fn a_fall_into_deep_water_swims() {
    let (mut sim, actor) = heroine(Vec3::new(0.0, 6.0, 0.0));
    let mut lowest = f32::INFINITY;
    let mut entered = None;
    for tick in 0..240 {
        let before = sim.stats().swim_casts;
        let under = feet(&sim, actor).y <= SURFACE;
        sim.step(&TickActions::NEUTRAL);
        assert_eq!(
            sim.stats().swim_casts - before,
            2 * u64::from(under),
            "tick {tick}: rays only under the surface"
        );
        lowest = lowest.min(feet(&sim, actor).y);
        if entered.is_none() && mode(&sim, actor) == TraversalMode::Swimming {
            entered = Some(feet(&sim, actor).y);
        }
    }
    let entered = entered.expect("she swam");
    assert!(entered <= SURFACE && entered > LINE, "in as her feet met the surface: {entered}");
    assert!(lowest > BED + 1.0, "the water took the plunge off: lowest {lowest}");
    assert!((feet(&sim, actor).y - LINE).abs() < 1e-5, "held at her line: {}", feet(&sim, actor));
    assert!(sim.actor(actor).unwrap().controller.state.velocity.length() < 1e-3, "still");
    assert_eq!(sim.stats().swims_started, 1);
}

/// Water shallower than her line over the bed wades: she stands and walks in it, and only the sample's two rays are
/// cast.
#[test]
fn shallow_water_wades() {
    let (mut sim, actor) = heroine(Vec3::new(30.0, SHALLOWS + 0.1, 0.0));
    for _ in 0..60 {
        step(&mut sim, actor, Buttons::NONE, Stick::new(0, 127));
    }
    let state = sim.actor(actor).unwrap().controller.state;
    assert_eq!((state.traversal, state.mode), (TraversalMode::None, GroundMode::Grounded));
    assert!((feet(&sim, actor).y - SHALLOWS).abs() < 1e-4, "on the shallows' bed: {}", feet(&sim, actor));
    assert!(feet(&sim, actor).z > 3.0, "walking: {}", feet(&sim, actor));
    assert_eq!(sim.stats().swim_casts, 120, "a ray each way a tick");
    assert_eq!(sim.stats().swims_started, 0);
}

/// A horizontal square of one-sided mesh ground at height `y`, from −`half` to `half` across, facing up.
fn mesh_square(id: u32, y: f32, half: f32) -> StaticCollider {
    let corner = |x: f32, z: f32| Vec3::new(x * half, y, z * half);
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Mesh {
            vertices: vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)],
            indices: vec![[0, 3, 2], [0, 2, 1]],
        },
        pose: Pose::IDENTITY,
        memberships: Group::World.mask(),
    }
}

/// The simulation's floor on open mesh ground (M6 W2b): a tarn raised on a plateau whose top is one-sided mesh at
/// 18 m, over the sea at 0 m and its bed at −5 m, which runs on under the plateau. Inside the plateau's ground under
/// the tarn, under the sea's height, nobody is in the sea, since `PhysicsWorld::ground_over` meets the plateau's
/// underside over the sea's surface there; with a floor answering only the ray down, the sea's ray meets the bed
/// and reads the point as 5 m deep in it. In the tarn and in the open sea, a ray each way.
#[test]
fn inside_open_mesh_ground_under_a_raised_tarn_is_in_no_sea() {
    let physics = PhysicsWorld::new(vec![mesh_square(1, 18.0, 20.0), mesh_square(2, -5.0, 100.0)], 0)
        .expect("the ground builds");
    let document = ZoneDocument::from_ron(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), water: [
            (name: "tarn", shape: Lake(outline: [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)], height: 20.0)),
            (name: "sea", shape: Ocean(height: 0.0)),
        ]))"#,
    )
    .expect("a good zone");
    let reflections = Some(sapphire_serialize::AssetId::from_bytes([0x77; 16]));
    let cooked = document
        .cook(ZoneGeometry { reflections, ..ZoneGeometry::default() })
        .expect("cooks")
        .to_cooked()
        .expect("archives");
    let zone = Zone::read(&cooked).expect("reads");
    let rays = Cell::new(0);
    let volumes = WaterVolumes::new(&zone.simulation, SceneryFloor::new(&physics, &rays));
    let at = |x: f32, y: f32, z: f32| {
        rays.set(0);
        let found = volumes.at(x, y, z).map(|sample| (sample.kind, sample.depth));
        (found, rays.get())
    };
    assert_eq!(at(0.0, 19.0, 0.0), (Some((WaterKind::Lake, Some(2.0))), 2), "in the tarn");
    assert_eq!(at(0.0, -3.0, 0.0), (None, 3), "inside the ground under the tarn, under the sea's height");
    assert_eq!(at(15.0, -3.0, 0.0), (None, 2), "inside the ground beside the tarn");
    assert_eq!(at(50.0, -3.0, 0.0), (Some((WaterKind::Ocean, Some(5.0))), 2), "in the open sea");

    let only_down =
        |x: f32, from_y: f32, z: f32, reach: f32| physics.floor_below(Vec3::new(x, from_y, z), reach);
    let wrong = WaterVolumes::new(&zone.simulation, only_down).at(0.0, -3.0, 0.0).expect("the sea");
    assert_eq!((wrong.kind, wrong.depth), (WaterKind::Ocean, Some(5.0)), "what a ray down alone reads");
}

/// A dock flush with the sea (M6 W2b's review): a solid box whose underside lies at the sea's 0 m, over its bed at
/// −5 m. Under the dock the sea is as deep as beside it, since neither ray takes the dock's underside, which the
/// rays start on, for ground or floor; so too at heights that don't subtract exactly in f32, flush within 0.1 mm.
#[test]
fn a_dock_flush_with_the_sea_leaves_the_sea_under_it() {
    let dock = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(4.0, 0.5, 2.0) }),
        pose: Pose::at(Vec3::new(0.0, 0.5, 0.0)),
        memberships: Group::World.mask(),
    };
    let physics = PhysicsWorld::new(vec![dock, mesh_square(2, -5.0, 100.0)], 0).expect("the ground builds");
    let document = ZoneDocument::from_ron(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), water: [
            (name: "sea", shape: Ocean(height: 0.0)),
        ]))"#,
    )
    .expect("a good zone");
    let cooked = document.cook(ZoneGeometry::default()).expect("cooks").to_cooked().expect("archives");
    let zone = Zone::read(&cooked).expect("reads");
    let rays = Cell::new(0);
    let volumes = WaterVolumes::new(&zone.simulation, SceneryFloor::new(&physics, &rays));
    let at = |x: f32, y: f32| volumes.at(x, y, 0.0).map(|sample| (sample.kind, sample.depth));
    assert_eq!(at(0.0, -3.0), Some((WaterKind::Ocean, Some(5.0))), "under the dock");
    assert_eq!(at(10.0, -3.0), Some((WaterKind::Ocean, Some(5.0))), "beside it");

    // Heights that don't subtract exactly in f32: a sea at 0.5 under a dock centred at 0.7, 0.2 high each way.
    let dock = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(4.0, 0.2, 2.0) }),
        pose: Pose::at(Vec3::new(0.0, 0.7, 0.0)),
        memberships: Group::World.mask(),
    };
    let physics = PhysicsWorld::new(vec![dock, mesh_square(2, -5.0, 100.0)], 0).expect("the ground builds");
    let document = ZoneDocument::from_ron(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), water: [
            (name: "sea", shape: Ocean(height: 0.5)),
        ]))"#,
    )
    .expect("a good zone");
    let cooked = document.cook(ZoneGeometry::default()).expect("cooks").to_cooked().expect("archives");
    let zone = Zone::read(&cooked).expect("reads");
    let volumes = WaterVolumes::new(&zone.simulation, SceneryFloor::new(&physics, &rays));
    let sample = volumes.at(0.0, -3.0, 0.0).map(|sample| (sample.kind, sample.depth));
    assert_eq!(sample, Some((WaterKind::Ocean, Some(5.5))), "under the dock at 0.5");
}

/// The stick swims her along the surface at her swim's speed, turning her to it, her feet held on her line.
#[test]
fn the_stick_swims_at_the_surface() {
    let (mut sim, actor) = swimming_at(0.0);
    let from = feet(&sim, actor);
    for _ in 0..60 {
        step(&mut sim, actor, Buttons::NONE, Stick::new(0, 127));
        assert_eq!(feet(&sim, actor).y, LINE, "on her line");
    }
    let state = sim.actor(actor).unwrap().controller.state;
    assert!((state.velocity.z - SWIM_SPEED).abs() < 1e-5, "{}", state.velocity);
    let gone = feet(&sim, actor).z - from.z;
    assert!(gone > SWIM_SPEED * 0.9 && gone < SWIM_SPEED, "a second's swim: {gone}");
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
}

/// A press of dodge dives: she sinks at the dive's speed to the clearance over the bed and holds there, swimming
/// along; another press brings her up at the surfacing speed to her line.
#[test]
fn a_dive_goes_to_the_floor_and_a_press_brings_her_up() {
    let (mut sim, actor) = swimming_at(0.0);
    step(&mut sim, actor, Buttons::DODGE, Stick::CENTER);
    assert_eq!(mode(&sim, actor), TraversalMode::Diving);
    assert_eq!(sim.stats().dives_started, 1);
    assert_eq!(sim.stats().moves_started, 0, "the press dodged nothing");
    let mut ticks = 1;
    let floor = BED + DIVE_FLOOR_CLEARANCE;
    while feet(&sim, actor).y > floor {
        let was = feet(&sim, actor).y;
        step(&mut sim, actor, Buttons::NONE, Stick::new(127, 0));
        assert!(was - feet(&sim, actor).y <= DIVE_SPEED / 60.0 + 1e-5, "at the dive's speed");
        ticks += 1;
        assert!(ticks < 120, "she reached the floor: {}", feet(&sim, actor));
    }
    assert!((feet(&sim, actor).y - floor).abs() < 1e-5, "{}", feet(&sim, actor));
    assert!(feet(&sim, actor).x > 1.0, "swimming along under");
    idle(&mut sim, 10);
    assert!((feet(&sim, actor).y - floor).abs() < 1e-5, "held over the floor");
    step(&mut sim, actor, Buttons::DODGE, Stick::CENTER);
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
    let mut ticks = 0;
    while feet(&sim, actor).y < LINE - 1e-4 {
        let was = feet(&sim, actor).y;
        sim.step(&TickActions::NEUTRAL);
        assert!(feet(&sim, actor).y - was <= SURFACING_SPEED / 60.0 + 1e-5, "at the surfacing speed");
        ticks += 1;
        assert!(ticks < 200, "she came up: {}", feet(&sim, actor));
    }
    idle(&mut sim, 5);
    assert!((feet(&sim, actor).y - LINE).abs() < 1e-5, "on her line: {}", feet(&sim, actor));
    assert_eq!(sim.stats().moves_started, 0);
}

/// Up the ramp the bed comes nearer than the dive's clearance to her line: a dive there, begun over it or swum up it,
/// goes no higher than her line, and ends where the water gets too shallow to swim.
#[test]
fn a_dive_over_a_shallow_bed_lifts_nobody_out_of_the_water() {
    // The ramp's bed is 0.2 m under her line.
    let shallow = RAMP.0 + (LINE - 0.2 - BED) * (RAMP.1 - RAMP.0) / (SHALLOWS - BED);
    for from in [shallow, 4.0] {
        let (mut sim, actor) = swimming_at(from);
        step(&mut sim, actor, Buttons::DODGE, Stick::CENTER);
        assert_eq!(mode(&sim, actor), TraversalMode::Diving);
        for tick in 0..600 {
            assert!(feet(&sim, actor).y <= LINE + 1e-4, "from {from}, tick {tick}: {}", feet(&sim, actor));
            let stick = if from < shallow || tick > 60 { Stick::new(127, 0) } else { Stick::CENTER };
            step(&mut sim, actor, Buttons::NONE, stick);
            if mode(&sim, actor) != TraversalMode::Diving {
                break;
            }
        }
        assert_eq!(mode(&sim, actor), TraversalMode::None, "from {from}: {}", feet(&sim, actor));
    }
}

/// A glide over the pool ends in it: once her sinking feet are her line under the surface she swims, and the glide
/// is over.
#[test]
fn a_glide_into_water_swims() {
    let (mut sim, actor) = heroine(Vec3::new(10.0, 8.0, -18.0));
    idle(&mut sim, 2);
    step(&mut sim, actor, Buttons::JUMP, Stick::CENTER);
    assert_eq!(mode(&sim, actor), TraversalMode::Gliding);
    let mut ticks = 0;
    while mode(&sim, actor) == TraversalMode::Gliding {
        sim.step(&TickActions::NEUTRAL);
        ticks += 1;
        assert!(ticks < 600, "the glide reached the water: {}", feet(&sim, actor));
    }
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
    assert!(feet(&sim, actor).y <= LINE + 1e-4 && feet(&sim, actor).z < 20.0, "{}", feet(&sim, actor));
    idle(&mut sim, 120);
    assert_eq!(feet(&sim, actor).y, LINE);
    assert_eq!(sim.stats().swims_started, 1);
}

/// A swim up the sloping bed leaves the water where it gets too shallow to swim and stands her on the bed, walking
/// on into the shallows.
#[test]
fn a_swim_up_a_sloping_bed_stands_her_on_it() {
    let (mut sim, actor) = swimming_at(4.0);
    let mut ticks = 0;
    while mode(&sim, actor) == TraversalMode::Swimming {
        step(&mut sim, actor, Buttons::NONE, Stick::new(127, 0));
        ticks += 1;
        assert!(ticks < 600, "she reached the shallows: {}", feet(&sim, actor));
    }
    assert_eq!(mode(&sim, actor), TraversalMode::None);
    for _ in 0..240 {
        step(&mut sim, actor, Buttons::NONE, Stick::new(127, 0));
        assert_eq!(mode(&sim, actor), TraversalMode::None, "she stays out");
    }
    let state = sim.actor(actor).unwrap().controller.state;
    assert_eq!(state.mode, GroundMode::Grounded);
    assert!(feet(&sim, actor).x > RAMP.1, "walked into the shallows: {}", feet(&sim, actor));
}

#[test]
fn surface_swimmers_stand_where_their_round_foot_meets_a_walkable_bank() {
    for wider in [false, true] {
        for run in [3.0, 2.25, 2.0, 1.5] {
            for water in [false, true] {
                let moves = if wider {
                    heroine_moves(&[(" radius: 0.3,", " radius: 0.4,")])
                } else {
                    heroine_moves(&[])
                };
                let pool = pool_with_ramp(0.0, run);
                let (mut sim, actors) =
                    swimmers_in_pool(pool, water, moves, Vec3::new(-1.0, LINE, 0.0), FRAC_PI_2, 1);
                let actor = actors[0];
                idle(&mut sim, 90);
                let walkable = run >= 2.0;
                for _ in 0..180 {
                    step(&mut sim, actor, Buttons::NONE, Stick::new(127, 0));
                }
                let at = feet(&sim, actor);
                let what = format!("run {run}, water {water}, wider {wider}: {at}");
                assert_eq!(at.x > run, walkable, "{what}");
                if walkable {
                    assert_eq!(
                        sim.actor(actor).unwrap().controller.state.mode,
                        GroundMode::Grounded,
                        "{what}"
                    );
                    assert!((at.y - SHALLOWS).abs() < 0.001, "{what}");
                } else if water {
                    assert_eq!(mode(&sim, actor), TraversalMode::Swimming, "{what}");
                    assert!((at.y - LINE).abs() < 0.001, "{what}");
                }
                assert_eq!(sim.stats().swims_started, u64::from(water), "{what}");
            }
        }
    }
}

/// So does a dive swum up a walkable bank, whose round foot meets it at her line while the water under her axis is
/// still deep enough to swim.
#[test]
fn a_dive_up_a_walkable_bank_stands_her_on_it() {
    for run in [6.0, 3.0, 2.25, 2.1] {
        for tilt in [64, 127] {
            let pool = pool_with_ramp(0.0, run);
            let at = Vec3::new(run * 0.4, 0.5, 0.0);
            let (mut sim, actors) = swimmers_in_pool(pool, true, heroine_moves(&[]), at, FRAC_PI_2, 1);
            let actor = actors[0];
            idle(&mut sim, 90);
            step(&mut sim, actor, Buttons::DODGE, Stick::CENTER);
            assert_eq!(mode(&sim, actor), TraversalMode::Diving);
            for _ in 0..90 {
                step(&mut sim, actor, Buttons::NONE, Stick::new(tilt, 0));
            }
            for _ in 0..240 {
                step(&mut sim, actor, Buttons::NONE, Stick::new(127, 0));
            }
            let what = format!("run {run}, tilt {tilt}: {}", feet(&sim, actor));
            assert_eq!(mode(&sim, actor), TraversalMode::None, "{what}");
            assert!(feet(&sim, actor).x > run, "{what}");
            assert_eq!(sim.actor(actor).unwrap().controller.state.mode, GroundMode::Grounded, "{what}");
        }
    }
}

/// However far the stick leans, a swim or a dive toward a bank gentle enough to stand on gets her out of the water:
/// the bank takes the push, never the water's lift to her line.
#[test]
fn any_push_ashore_leaves_the_water_on_a_walkable_bank() {
    // The bank's run for its 2.25 m rise: 29, 37, 40, 43, 45, 47, 48 and 49 degrees.
    for run in [4.0, 3.0, 2.7, 2.4, 2.25, 2.1, 2.0, 1.95] {
        for tilt in [20, 30, 45, 57, 64, 80, 100, 127] {
            for dive in [false, true] {
                let pool = pool_with_ramp(0.0, run);
                let at = Vec3::new(run * 0.4, 0.5, 0.0);
                let (mut sim, actors) = swimmers_in_pool(pool, true, heroine_moves(&[]), at, FRAC_PI_2, 1);
                let actor = actors[0];
                idle(&mut sim, 90);
                if dive {
                    step(&mut sim, actor, Buttons::DODGE, Stick::CENTER);
                }
                for _ in 0..900 {
                    step(&mut sim, actor, Buttons::NONE, Stick::new(tilt, 0));
                }
                let what = format!("run {run}, tilt {tilt}, dive {dive}: {}", feet(&sim, actor));
                assert_eq!(mode(&sim, actor), TraversalMode::None, "{what}");
                assert!(feet(&sim, actor).x > run, "{what}");
            }
        }
    }
}

/// So does one at a bank's foot, where the bed bends: her side meets the bank before her axis is over it, and under
/// her axis the bed is still too deep to stand on.
#[test]
fn a_swim_leaves_the_water_where_the_bed_bends_up_to_a_bank() {
    for deeper in [0.11, 0.13, 0.15] {
        for degrees in [45.0f32, 47.0, 49.0] {
            for (tilt, dive) in [(45, false), (127, false), (45, true), (127, true)] {
                let bench = LINE - deeper;
                let run = |rise: f32| rise / sapphire_math::det::tan(degrees.to_radians());
                let mut pool = pool_with_ramp(run(BED - bench), run(SHALLOWS - bench));
                pool.push(block(4, Vec3::new(-1.5, BED - 1.0, -60.0), Vec3::new(0.0, bench, 60.0)));
                let at = Vec3::new(-2.5, 0.5, 0.0);
                let (mut sim, actors) = swimmers_in_pool(pool, true, heroine_moves(&[]), at, FRAC_PI_2, 1);
                let actor = actors[0];
                idle(&mut sim, 90);
                while feet(&sim, actor).x < -0.8 {
                    step(&mut sim, actor, Buttons::NONE, Stick::new(127, 0));
                }
                if dive {
                    step(&mut sim, actor, Buttons::DODGE, Stick::CENTER);
                }
                for _ in 0..600 {
                    step(&mut sim, actor, Buttons::NONE, Stick::new(tilt, 0));
                }
                let what =
                    format!("{deeper} m, {degrees} degrees, tilt {tilt}, {dive}: {}", feet(&sim, actor));
                assert_eq!(mode(&sim, actor), TraversalMode::None, "{what}");
                assert!(feet(&sim, actor).x > run(SHALLOWS - bench), "{what}");
            }
        }
    }
}

/// A press of jump at the surface by the deck's side climbs out by the ledge probe: her high mantle over a ledge
/// her line's height under the deck, standing her on it, out of the water.
#[test]
fn a_jump_at_the_side_climbs_out() {
    let (mut sim, actors) = swimmers(heroine_moves(&[]), Vec3::new(SIDE + 0.8, 0.5, 0.0), -FRAC_PI_2, 1);
    let actor = actors[0];
    idle(&mut sim, 120);
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
    for _ in 0..30 {
        step(&mut sim, actor, Buttons::NONE, Stick::new(-127, 0));
    }
    step(&mut sim, actor, Buttons::JUMP, Stick::new(-127, 0));
    assert_eq!(sim.stats().mantles_started, 1, "the probe found the deck");
    let mut ticks = 0;
    while sim.actor(actor).unwrap().moves.current.is_some() {
        sim.step(&TickActions::NEUTRAL);
        ticks += 1;
        assert!(ticks < 120, "the mantle ended");
    }
    idle(&mut sim, 10);
    let state = sim.actor(actor).unwrap().controller.state;
    assert_eq!((state.traversal, state.mode), (TraversalMode::None, GroundMode::Grounded));
    assert!(
        feet(&sim, actor).y.abs() < 1e-4 && feet(&sim, actor).x < SIDE,
        "on the deck: {}",
        feet(&sim, actor)
    );
}

/// A press of jump at the surface with no side in front climbs nothing and jumps nothing.
#[test]
fn a_jump_in_open_water_does_nothing() {
    let (mut sim, actor) = swimming_at(0.0);
    step(&mut sim, actor, Buttons::JUMP, Stick::CENTER);
    idle(&mut sim, 5);
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
    assert_eq!(feet(&sim, actor).y, LINE);
    assert_eq!((sim.stats().mantles_started, sim.stats().ledges_refused), (0, 1));
}

/// Nobody fights in the water: a light attack pressed while swimming starts nothing.
#[test]
fn nobody_attacks_in_the_water() {
    let (mut sim, actor) = swimming_at(0.0);
    let started = sim.stats().moves_started;
    step(&mut sim, actor, Buttons::LIGHT, Stick::CENTER);
    idle(&mut sim, 10);
    assert_eq!(sim.stats().moves_started, started);
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
}

#[test]
fn a_held_attack_cannot_fire_between_presses_in_the_water() {
    let moves = heroine_moves(&[(
        r#"(intent: "light", move: "light_1")"#,
        r#"(intent: "light", move: "light_1", when: Held)"#,
    )]);
    let (mut sim, actors) = swimmers(moves, Vec3::new(0.0, 0.5, 0.0), 0.0, 1);
    idle(&mut sim, 120);
    let actor = actors[0];
    for _ in 0..30 {
        step(&mut sim, actor, Buttons::LIGHT, Stick::CENTER);
        assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
        let view = sim.actor(actor).unwrap();
        assert_eq!(view.moves.started, 0);
        assert!(view.moves.volumes.iter().next().is_none());
    }
}

/// Nor does a swing she comes in on play on, or land (M6 A19): run off the deck and jumped, with light pressed
/// 34 ticks after the jump, as she falls, the swing's drive takes gravity, so she enters the water swinging, 41
/// ticks after the jump, on the swing's first instant with its blade out (its 7th tick). The swing ends as she
/// enters, and its blade sweeps nothing that step: a fighter standing where the blade is goes unhit. The same run
/// with the pool drained is the control: the swing plays on, and a fighter at the same offset from her feet is
/// struck on that step, so the offset is where the blade is.
#[test]
fn a_swing_she_jumps_into_the_pool_with_ends_as_she_enters() {
    // Where the blade is at the swing's 7th tick, from her feet, as she faces east (by her head, behind it), less
    // the test set's body's height over its feet: where a fighter of that set stands with its body on the blade.
    const STAND: Vec3 = Vec3::new(-0.235, 1.70 - 0.9, 0.41);
    let first = jump_and_swing(true, None);
    assert!(first.target.is_none() && first.sim.stats().moves_started == 1, "light_1 alone started");
    let second = jump_and_swing(true, Some(first.feet + STAND));
    assert_eq!(
        (second.tick, second.feet),
        (first.tick, first.feet),
        "a fighter standing by changes none of it"
    );
    let target = second.target.expect("standing");
    let health = second.sim.actor(target).unwrap().fighter.health();
    assert_eq!(health, second.target_health, "nothing of the swing swept on the tick she entered");
    assert_eq!(second.sim.stats().hits_applied, 0);

    // The control, the pool drained: the same swing at the same tick plays on, and strikes a fighter there.
    let dry = jump_and_swing(false, None);
    assert_eq!(dry.tick, first.tick);
    let control = jump_and_swing(false, Some(dry.feet + STAND));
    assert_eq!((control.tick, control.feet), (dry.tick, dry.feet));
    assert!(control.struck, "with no water the blade strikes a fighter at that offset on that step");
    assert!(control.sim.stats().hits_applied > 0);
}

/// What [`jump_and_swing`] saw: the tick she entered the water (or would have) and where her feet were.
struct SwungIn {
    sim: Simulation,
    tick: u32,
    feet: Vec3,
    target: Option<ActorId>,
    target_health: u32,
    /// The target lost health on that tick's step.
    struck: bool,
}

/// Runs her east off the deck, jumps at its edge and presses light 34 ticks later, with a fighter of the test set
/// standing at `target` if any, to the step 41 ticks after the jump, the swing's first instant with its blade
/// out. With `water`, she enters on that step, and the swing ends there, sweeping nothing; with the pool drained,
/// she's still falling and the swing plays on, its blade out.
fn jump_and_swing(water: bool, target: Option<Vec3>) -> SwungIn {
    let (mut sim, actors) =
        swimmers_in(water, heroine_moves(&[]), Vec3::new(SIDE - 3.0, 0.0, 0.0), FRAC_PI_2, 1);
    let actor = actors[0];
    let target = target.map(|at| {
        let moves = Some(sim.add_move_set(replay::test_moves().unwrap()));
        sim.spawn(ActorSpawn { position: at, yaw: -FRAC_PI_2, moves, ..ActorSpawn::default() }).unwrap()
    });
    let health = |sim: &Simulation| target.map_or(0, |target| sim.actor(target).unwrap().fighter.health());
    let target_health = health(&sim);
    idle(&mut sim, 10);
    let east = Stick::new(127, 0);
    let mut jumped = None;
    for tick in 0..240_u32 {
        let buttons = match jumped {
            None if feet(&sim, actor).x > SIDE - 0.6 => {
                jumped = Some(tick);
                Buttons::JUMP
            }
            Some(at) if tick == at + 34 => Buttons::LIGHT,
            _ => Buttons::NONE,
        };
        let (before, was) = (sim.actor(actor).unwrap().moves.current, health(&sim));
        step(&mut sim, actor, buttons, east);
        let entered = mode(&sim, actor) == TraversalMode::Swimming;
        if !entered && !jumped.is_some_and(|at| tick == at + 41) {
            continue;
        }
        assert!(
            entered == water && tick - jumped.unwrap() == 41,
            "in the water as it's filled, on that tick"
        );
        let swing = before.expect("she reached it swinging");
        assert_eq!(swing.elapsed.whole_ticks(), 6, "the step reads the swing to its blade's first instant");
        let view = sim.actor(actor).unwrap();
        if water {
            assert!(view.moves.current.is_none(), "the swing ended as she entered");
            assert_eq!(view.moves.volumes.len(), 0, "and swept nothing that step");
            assert_eq!(sim.stats().swims_started, 1);
        } else {
            assert!(view.moves.current.is_some(), "on dry land the swing plays on");
            assert_eq!(view.moves.volumes.len(), 1, "its blade out");
        }
        let (at, struck) = (feet(&sim, actor), health(&sim) < was);
        if water {
            idle(&mut sim, 30);
            assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
            let moves = sim.actor(actor).unwrap().moves;
            assert!(moves.current.is_none() && moves.started == 1, "nothing more of hers started");
        }
        return SwungIn { sim, tick, feet: at, target, target_health, struck };
    }
    panic!("she never got there");
}

/// Nor does an ultimate: run off the deck and jumped, with the ultimate pressed as she falls, she enters the water
/// before its chop. Its cinematic ends with it, so she swims by the stick at once, and what it cost is hers again.
#[test]
fn an_ultimate_she_falls_into_the_pool_with_lets_go_of_its_cinematic() {
    let (mut sim, actors) = swimmers(heroine_moves(&[]), Vec3::new(SIDE - 3.0, 0.0, 0.0), FRAC_PI_2, 1);
    let actor = actors[0];
    let shot = include_str!("../../../content/combat/player/ultimate.timeline.ron");
    let shot = sapphire_timeline::TimelineDocument::from_ron(shot).unwrap().cook().unwrap().simulation;
    sim.add_cinematic("ultimate", shot).unwrap();
    assert!(sim.fill_energy(actor));
    let full = sim.actor(actor).unwrap().fighter.max_energy();
    let ultimate = |sim: &Simulation| {
        sim.actor(actor).unwrap().moves.current.is_some_and(|mv| mv.name == Name::intern("ultimate"))
    };
    let east = Stick::new(127, 0);
    let mut jumped = None;
    for tick in 0..240_u32 {
        let buttons = match jumped {
            None if feet(&sim, actor).x > SIDE - 0.6 => {
                jumped = Some(tick);
                Buttons::JUMP
            }
            Some(at) if tick == at + 34 => Buttons::ULTIMATE,
            _ => Buttons::NONE,
        };
        let playing = ultimate(&sim);
        step(&mut sim, actor, buttons, east);
        if mode(&sim, actor) == TraversalMode::Swimming {
            assert!(playing && !ultimate(&sim), "the ultimate ended as she entered");
            break;
        }
    }
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
    let entered = feet(&sim, actor);
    for _ in 0..30 {
        step(&mut sim, actor, Buttons::NONE, east);
    }
    assert_eq!((sim.timeline(), sim.timeline_steps_held()), (None, 0));
    assert!(feet(&sim, actor).x > entered.x + 0.5, "she swims on: {} from {entered}", feet(&sim, actor));
    assert_eq!(sim.actor(actor).unwrap().fighter.energy(), full);
}

/// A party won't swap its swimmer out: the press waits, refused, while she swims.
#[test]
fn a_party_swaps_nobody_out_of_the_water() {
    let (mut sim, members) = swimmers(heroine_moves(&[]), Vec3::new(0.0, 0.5, 0.0), 0.0, 2);
    let party = members[0];
    idle(&mut sim, 120);
    assert_eq!(mode(&sim, party), TraversalMode::Swimming);
    step(&mut sim, party, Buttons::SWAP, Stick::CENTER);
    idle(&mut sim, 5);
    assert_eq!(sim.stats().swaps, 0, "refused in the water");
    assert_eq!(sim.party().on_field(party), members[0]);
}

/// Stamina ends a dive: with a second of it, she comes up after a second under, and, spent, a press dives no more
/// until she stands on the ground.
#[test]
fn stamina_ends_a_dive() {
    let set =
        heroine_moves(&[("swim_speed: 2.5,\n", "swim_speed: 2.5,\n                stamina: Some(1.0),\n")]);
    let (mut sim, actors) = swimmers(set, Vec3::new(0.0, 0.5, 0.0), 0.0, 1);
    let actor = actors[0];
    idle(&mut sim, 120);
    let spent = sim.actor(actor).unwrap().controller.state.stamina_spent;
    assert_eq!(spent.as_subticks(), 0, "a swim at the surface spends none");
    step(&mut sim, actor, Buttons::DODGE, Stick::CENTER);
    let mut ticks = 0;
    while mode(&sim, actor) == TraversalMode::Diving {
        sim.step(&TickActions::NEUTRAL);
        ticks += 1;
        assert!(ticks < 120, "the dive tired");
    }
    assert_eq!(ticks + 1, 60, "a second under, the press's tick with it");
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
    step(&mut sim, actor, Buttons::DODGE, Stick::CENTER);
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming, "spent, she dives no more");
    assert_eq!(sim.stats().dives_started, 1);
}

/// A blow that doesn't defeat her keeps her swimming: her reaction's table carries her across while the water holds
/// her to her line, with no gravity, so no swim starts again and nothing leaves the water. (Her own moves are
/// refused there: `settle_cancels` drops a swimmer's intents, `nobody_attacks_in_the_water`.)
#[test]
fn a_blow_in_the_water_keeps_her_swimming() {
    let (mut sim, actors) = swimmers(heroine_moves(&[]), Vec3::new(SIDE + 0.5, 0.5, 0.0), -FRAC_PI_2, 1);
    let actor = actors[0];
    idle(&mut sim, 120);
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
    let (started, health) = (sim.stats().swims_started, sim.actor(actor).unwrap().fighter.health());
    let opponent_moves = Some(sim.add_move_set(replay::test_moves().unwrap()));
    let opponent = sim
        .spawn(ActorSpawn {
            position: Vec3::new(SIDE + 1.6, LINE, 0.0),
            yaw: -FRAC_PI_2,
            moves: opponent_moves,
            ..ActorSpawn::default()
        })
        .unwrap();
    let mut lowest = f32::MAX;
    for tick in 0..120 {
        let buttons = if tick == 0 { Buttons::LIGHT } else { Buttons::NONE };
        sim.step(&act(opponent, buttons, Stick::CENTER));
        assert_eq!(mode(&sim, actor), TraversalMode::Swimming, "tick {tick}: still swimming");
        lowest = lowest.min(feet(&sim, actor).y);
    }
    let fighter = &sim.actor(actor).unwrap().fighter;
    assert!(
        fighter.health() < health && !fighter.is_defeated(),
        "a blow landed: {} of {health}",
        fighter.health()
    );
    assert_eq!(sim.stats().swims_started, started, "no swim started again");
    assert!(lowest > LINE - 0.05, "held to her line, not falling: {lowest}");
}

/// A blow as she falls into the pool swims her at once (M6 A19): struck as she falls toward the water, her
/// reaction's drive (gravity on, the stick taken) still comes in as any fall does, held to her line, rather than
/// falling through the water under gravity for the reaction's length. (A blow on the deck can't knock her in: a
/// reaction keeps to the ledge it's on.)
#[test]
fn a_blow_as_she_falls_into_the_pool_swims_her_at_once() {
    // Dropped 0.6 m over the water beside a fighter that hangs there with no controller, striking as she falls.
    let (mut sim, actors) =
        swimmers(heroine_moves(&[]), Vec3::new(SIDE + 2.0, SURFACE + 0.6, 0.0), -FRAC_PI_2, 1);
    let actor = actors[0];
    let opponent_moves = Some(sim.add_move_set(replay::test_moves().unwrap()));
    let opponent = sim
        .spawn(ActorSpawn {
            position: Vec3::new(SIDE + 3.1, SURFACE + 0.6, 0.0),
            yaw: -FRAC_PI_2,
            moves: opponent_moves,
            ..ActorSpawn::default()
        })
        .unwrap();
    let health = sim.actor(actor).unwrap().fighter.health();
    let (mut entered, mut lowest) = (None, f32::MAX);
    for tick in 0..240_u32 {
        let buttons = if tick % 4 == 0 { Buttons::LIGHT } else { Buttons::NONE };
        sim.step(&act(opponent, buttons, Stick::CENTER));
        let view = sim.actor(actor).unwrap();
        if entered.is_none() && view.controller.state.traversal == TraversalMode::Swimming {
            entered = Some((tick, view.moves.current.is_some()));
        }
        if entered.is_some() {
            lowest = lowest.min(feet(&sim, actor).y);
        }
    }
    let fighter = &sim.actor(actor).unwrap().fighter;
    assert!(
        fighter.health() < health && !fighter.is_defeated(),
        "a blow landed: {} of {health}",
        fighter.health()
    );
    let (_, reacting) = entered.expect("into the pool, she swims");
    assert!(reacting, "she came in reacting to the blow: {entered:?}");
    assert_eq!(sim.stats().swims_started, 1);
    assert!(lowest > LINE - 1.0, "braked in the water, not fallen through it: {lowest}");
}

/// A defeat in the water ends the swim: `move_characters` asks no water for the defeated, so she sinks to the bed
/// and lies there.
#[test]
fn a_defeat_in_the_water_ends_the_swim() {
    let set = heroine_moves(&[("health: 300,", "health: 1,")]);
    let (mut sim, actors) = swimmers(set, Vec3::new(SIDE + 0.5, 0.5, 0.0), -FRAC_PI_2, 1);
    let actor = actors[0];
    idle(&mut sim, 120);
    assert_eq!(mode(&sim, actor), TraversalMode::Swimming);
    // A fighter beside her in the water with no controller of its own, so it hangs where it's put and strikes.
    let opponent_moves = Some(sim.add_move_set(replay::test_moves().unwrap()));
    let opponent = sim
        .spawn(ActorSpawn {
            position: Vec3::new(SIDE + 1.6, LINE, 0.0),
            yaw: -FRAC_PI_2,
            moves: opponent_moves,
            ..ActorSpawn::default()
        })
        .unwrap();
    let mut defeated = false;
    for tick in 0..300 {
        let buttons = if tick % 10 == 0 { Buttons::LIGHT } else { Buttons::NONE };
        sim.step(&act(opponent, buttons, Stick::CENTER));
        if sim.actor(actor).unwrap().fighter.is_defeated() {
            defeated = true;
            break;
        }
    }
    assert!(defeated, "the blows defeated her, at {}", feet(&sim, actor));
    idle(&mut sim, 240);
    assert_eq!(mode(&sim, actor), TraversalMode::None, "out of the swim");
    assert!(feet(&sim, actor).y < LINE - 0.5, "she sank: {}", feet(&sim, actor));
}
