// Controls with prescribed target choices. Inputs are metres.
use sapphire_gameplay::{
    ActorTransform, ControllerDrive, ControllerInput, ControllerProfile, ControllerState,
    ResolvedProfile, step_controller,
};
use sapphire_math::{Vec2, Vec3 as V};
use sapphire_physics::{
    BodyId, ColliderId, Group, GroupMask, HitTarget, MoveOptions, PhysicsWorld, Pose, QueryFilter,
    Shape, StaticCollider, StaticShape, probe,
};
use sapphire_time::SimDuration;

fn solid(id: u32, center: V, half: V) -> StaticCollider {
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: half }),
        pose: Pose::at(center),
        memberships: Group::World.mask(),
    }
}
fn profile(skin: f32) -> ResolvedProfile {
    ResolvedProfile::new(&ControllerProfile {
        skin,
        ..Default::default()
    })
    .unwrap()
}
fn near(value: f32, expected: f32) {
    assert!((value - expected).abs() < 1e-5, "{value} vs {expected}");
}

// Static eligibility is one-way. Body eligibility for the mover must be reciprocal.
// The public cast deliberately sees an otherwise excluded body.
fn filters() {
    let p = profile(0.01);
    near(p.feet_to_center().y, 0.81);
    let at = p.body(BodyId(8), V::ZERO, 0.);
    let mut wall = solid(42, V::X * 2., V::ONE);
    wall.memberships = Group::CharacterBlocker.mask();
    let mut ignored = solid(2, V::X * 1.5, V::ONE);
    ignored.memberships = Group::CameraBlocker.mask();
    let mut world = PhysicsWorld::new(vec![ignored, wall], 4).unwrap();
    world.add_body(at).unwrap();
    let mut ghost = p.body(BodyId(1), V::X * 0.75, 0.);
    ghost.groups.filter = GroupMask::NONE;
    world.add_body(ghost).unwrap();
    let all = QueryFilter::new(GroupMask::ALL).excluding(at.id);
    assert_eq!(
        world
            .cast_shape(&at.shape, at.pose, V::X, 2., &all)
            .unwrap()
            .target,
        HitTarget::Body(ghost.id)
    );
    let options = MoveOptions {
        skin: 0.01,
        max_sweeps: 1,
    };
    let m = world.move_and_collide(at.id, V::X * 2., &options).unwrap();
    assert_eq!(m.hits()[0].target, HitTarget::Static(ColliderId(42)));
    near(m.position.x, 0.69);

    // Identical peers added in descending ID order, both nearer than the wall.
    for id in [6, 3] {
        world.add_body(p.body(BodyId(id), V::X, 0.)).unwrap();
    }
    for (start, length) in [(0., 2.), (0.37, 0.05)] {
        world
            .set_body_pose(at.id, Pose::at(at.pose.position + V::X * start))
            .unwrap();
        let m = world
            .move_and_collide(at.id, V::X * length, &options)
            .unwrap();
        assert_eq!(m.hits()[0].target, HitTarget::Body(BodyId(3)));
        near(m.position.x, 0.39);
        near(m.remaining.x, length + start - 0.39);
    }
}

// Identical shape, pose and direction. Both ranges reach the expanded box,
// but the nearer endpoint misses the true rounded corner.
fn limits() {
    let p = profile(0.01);
    let mut w = PhysicsWorld::new(vec![solid(1, V::X * 2., V::ONE)], 1).unwrap();
    let b = p.body(BodyId(4), V::Z * 1.2, 0.);
    w.add_body(b).unwrap();
    for (bound, hit) in [(0.73, false), (0.85, true), (0.73, false)] {
        assert_eq!(
            w.cast_body(b.id, V::ZERO, V::X, bound).unwrap().is_some(),
            hit
        );
    }
    // Leaving an overlap must not replay the public cast's hit for the mover.
    let at = Pose::at(V::X * 0.9);
    w.set_body_pose(b.id, at).unwrap();
    let all = QueryFilter::new(GroupMask::ALL).excluding(b.id);
    assert!(
        w.cast_shape(&b.shape, at, -V::X, 1., &all)
            .unwrap()
            .started_overlapping
    );
    assert!(w.cast_body(b.id, V::ZERO, -V::X, 1.).unwrap().is_none());
}

// Reuse an identical witness across two target IDs. A filtered intervening
// target must not consume or return that witness.
fn identity(candidate: bool) {
    let p = profile(0.01);
    let before = probe::counts();
    let world_only = QueryFilter::new(Group::World.mask());
    for (id, group) in [
        (8, Group::World),
        (9, Group::CameraBlocker),
        (10, Group::World),
    ] {
        let mut target = solid(id, V::X * 3., V::ONE);
        target.memberships = group.mask();
        let world = PhysicsWorld::new(vec![target], 0).unwrap();
        let result = world.cast_shape(&p.capsule(), Pose::IDENTITY, V::X, 4., &world_only);
        let expected = (group == Group::World).then_some(HitTarget::Static(ColliderId(id)));
        assert_eq!(result.map(|h| h.target), expected);
    }
    if candidate {
        let after = probe::counts();
        assert_eq!(
            (after.casts - before.casts, after.reused - before.reused),
            (2, 1)
        );
    }
}

// Distinct order-sensitive queries in one unchanged BVH. The first cast
// and the deepest penetration select different members of an exact tie.
fn ties() {
    let mut boxes = vec![
        solid(1, V::new(2., 0., 0.5), V::ONE),
        solid(2, V::new(2., 0., -0.5), V::ONE),
        solid(3, V::new(2., 0., -1.4), V::ONE),
    ];
    let p = profile(0.01);
    let all = QueryFilter::new(GroupMask::ALL);
    for _ in 0..2 {
        let w = PhysicsWorld::new(boxes.clone(), 0).unwrap();
        let at = Pose::at(V::X * 2.);
        let cast = w.cast_shape(&p.capsule(), at, V::X, 5., &all).unwrap();
        let depth = w.penetration(&p.capsule(), at, &all).unwrap();
        assert_eq!(cast.target, HitTarget::Static(ColliderId(1)));
        assert_eq!(depth.target, HitTarget::Static(ColliderId(2)));
        near(depth.depth, 0.8);
        boxes.reverse();
    }
    let mut w = PhysicsWorld::new(
        vec![
            solid(1, V::X * 1.25, V::ONE),
            solid(2, -V::X * 1.25, V::ONE),
        ],
        1,
    )
    .unwrap();
    let b = p.body(BodyId(5), V::ZERO, 0.);
    w.add_body(b).unwrap();
    let result = w
        .move_and_collide(b.id, V::ZERO, &MoveOptions::default())
        .unwrap();
    assert!(result.started_overlapping() && result.still_overlapping);
}

fn drive(w: &mut PhysicsWorld, id: BodyId, p: &ResolvedProfile, delta: f32) -> f32 {
    let mut transform = ActorTransform {
        position: w.body_pose(id).unwrap().position - p.feet_to_center(),
        yaw: 0.,
    };
    let input = ControllerInput {
        drive: ControllerDrive::flight(V::X * delta),
        ..Default::default()
    };
    step_controller(
        w,
        id,
        &mut transform,
        &mut ControllerState::default(),
        p,
        &input,
        SimDuration::from_ticks(1),
    )
    .unwrap();
    transform.position.x
}

// Roll back the earlier pose only for the deliberately stale peer control.
fn approach(stale: bool) -> (f32, f32) {
    let (a, b) = (profile(0.01), profile(0.02));
    let mut w = PhysicsWorld::new(vec![], 2).unwrap();
    let first = a.body(BodyId(1), V::ZERO, 0.);
    w.add_body(b.body(BodyId(2), V::X, 0.)).unwrap();
    w.add_body(first).unwrap();
    let x = drive(&mut w, first.id, &a, 0.25);
    if stale {
        w.set_body_pose(first.id, first.pose).unwrap()
    }
    (x, drive(&mut w, BodyId(2), &b, -0.25))
}

fn stairs() -> Vec<[u32; 6]> {
    let p = profile(0.01);
    let id = BodyId(5);
    let floor = solid(1, -V::Y, V::new(10., 1., 10.));
    let step = solid(2, V::new(2., 0.1, 0.), V::new(1., 0.1, 3.));
    let mut w = PhysicsWorld::new(vec![floor, step], 2).unwrap();
    w.add_body(p.body(id, V::ZERO, 0.)).unwrap();
    w.add_body(p.body(BodyId(9), V::X * 5., 0.)).unwrap();
    let mut state = ControllerState::default();
    let mut transform = ActorTransform::default();
    let mut stepped = false;
    let mut rows = Vec::new();
    for i in 0..80 {
        let input = ControllerInput {
            stick: if i == 0 { Vec2::ZERO } else { Vec2::X },
            ..Default::default()
        };
        step_controller(
            &mut w,
            id,
            &mut transform,
            &mut state,
            &p,
            &input,
            SimDuration::from_ticks(1),
        )
        .unwrap();
        stepped |= state.events.stepped_up;
        let pos = transform.position;
        let v = state.velocity;
        rows.push([pos.x, pos.y, pos.z, v.x, v.y, v.z].map(f32::to_bits));
    }
    assert!(stepped);
    near(transform.position.x, 4.39);
    rows
}

pub fn check() {
    probe::reset();
    let run = |candidate| {
        probe::begin(candidate);
        filters();
        limits();
        identity(candidate);
        ties();
        let serial = approach(false);
        let stale = approach(true);
        near(serial.0, 0.25);
        near(serial.1, 0.87);
        near(stale.0, 0.25);
        near(stale.1, 0.75);
        stairs()
    };
    assert_eq!(run(false), run(true));
    probe::finish();
    let counts = probe::counts();
    assert!(
        counts.multi > 0 && counts.body_wins > 0 && counts.positive > 0 && counts.unresolved > 0
    );
    eprintln!("fixtures {counts:?}");
}
