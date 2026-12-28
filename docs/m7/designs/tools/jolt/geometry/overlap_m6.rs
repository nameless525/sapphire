// M6 development pin. Check the single-threaded headless scripts without changing their contacts.
use sapphire_core::alloc::{CountingAllocator, is_installed};
use sapphire_gameplay::replay::*;
use sapphire_physics::{
    BodyDesc, BodyId, ColliderId, CollisionGroups, GroupMask, HitTarget, MoveHit, MoveOptions,
    Penetration, PhysicsWorld, Pose, QueryFilter, Shape, ShapeHit, StaticCollider, StaticShape,
    take_probe,
};
use std::{collections::BTreeSet, fs, path::Path};
#[global_allocator]
static GLOBAL: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);

const CAP: Shape = Shape::Capsule {
    half_height: 0.5,
    radius: 0.3,
};
const FILTER: QueryFilter = QueryFilter::new(GroupMask::ALL);

fn cube(id: u32, center: [f32; 3]) -> StaticCollider {
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box {
            half_extents: [1.; 3].into(),
        }),
        pose: Pose::at(center.into()),
        memberships: GroupMask::ALL,
    }
}

fn hit(id: u32, point: [f32; 3], normal: [f32; 3]) -> ShapeHit {
    ShapeHit {
        target: HitTarget::Static(ColliderId(id)),
        distance: 0.,
        fraction: 0.,
        point: point.into(),
        normal: normal.into(),
        started_overlapping: true,
    }
}

// Pin aarch64 f32 outputs. Single-hit queries can pick a later entry in the sorted list.
fn queries(
    w: &PhysicsWorld,
    at: Pose,
    dir: [f32; 3],
    overlaps: &[HitTarget],
    casts: &[ShapeHit],
    single: usize,
    deepest: Option<(usize, f32)>,
) {
    let mut ids = [HitTarget::Body(BodyId(0)); 3];
    let n = w.overlap(&CAP, at, &FILTER, &mut ids);
    assert_eq!(n.found, overlaps.len());
    assert_eq!(&ids[..n.written], overlaps);
    let mut all = [ShapeHit::NONE; 3];
    let n = w.cast_shape_all(&CAP, at, dir.into(), 5., &FILTER, &mut all);
    assert_eq!(n.found, casts.len());
    assert_eq!(&all[..n.written], casts);
    assert_eq!(
        w.cast_shape(&CAP, at, dir.into(), 5., &FILTER),
        casts.get(single).copied()
    );
    let expected = deepest.map(|(winner, depth)| {
        let h = casts[winner];
        Penetration {
            target: h.target,
            normal: h.normal,
            point: h.point,
            depth,
        }
    });
    assert_eq!(w.penetration(&CAP, at, &FILTER), expected);
}

fn sharp_box() {
    let world = PhysicsWorld::new(vec![cube(1, [0.; 3])], 0).unwrap();
    let id = [HitTarget::Static(ColliderId(1))];
    let dir = [1., 0., 1.];
    let check = |p: [f32; 3], casts: &[ShapeHit], depth: Option<f32>| {
        let deepest = depth.map(|d| (0, d));
        queries(&world, Pose::at(p.into()), dir, &id, casts, 0, deepest)
    };
    let x = [1., 0., 0.];
    let edge = [1., 0.5, 1.];
    // The core near the edge switches witnesses and normals within a few ulps.
    #[rustfmt::skip]
    let cases = [
        ([0.; 3],                    1.3,          x,                  x),
        ([1.0000005, 0., 1.0000005], 0.29999954,   [1., 0., 1.0000005], x),
        ([1.000001, 0., 1.000001],   0.29999867,   edge, [0.70710677, 0., 0.70710677]),
        ([1.205, 0., 1.205],         0.010086149,  edge, [0.7071068, 0., 0.7071068]),
        ([1.2897778, 0., 1.0776458], 2.9802322e-8, edge, [0.9659257, 0., 0.25881922]),
    ];
    for (p, depth, point, normal) in cases {
        check(p, &[hit(1, point, normal)], Some(depth));
    }
    // Both pass Boolean overlap. Only the face touches in the outward cast.
    check([1.2997136, 0.05, 1.0157074], &[], None);
    let mut face = hit(
        1,
        [0.99999994, 0.33333325, -7.4505806e-8],
        [1., 4.9670547e-8, 9.9341094e-8],
    );
    face.started_overlapping = false;
    check([1.3, 0., 0.], &[face], None);
    let miss = Pose::at([1.212133, 0., 1.212133].into());
    queries(&world, miss, dir, &[], &[], 0, None);
}

fn move_cap(mut w: PhysicsWorld, pose: Pose, dir: [f32; 3]) -> sapphire_physics::MoveOutcome {
    w.add_body(BodyDesc {
        id: BodyId(1),
        shape: CAP,
        pose,
        groups: CollisionGroups::new(GroupMask::ALL, GroupMask::ALL),
    })
    .unwrap();
    w.move_and_collide(BodyId(1), dir.into(), &MoveOptions::default())
        .unwrap()
}

fn ties() {
    #[rustfmt::skip]
    let casts = [
        hit(1, [0.25000006, 0.33333325, -7.4505806e-8], [-1., 5.9604645e-8, 1.1920929e-7]),
        hit(2, [-7.4505806e-8, 0.33333325, -0.25000006], [1.1920929e-7, 5.9604645e-8, 1.]),
    ];
    let moved = |index: usize, point: [f32; 3], normal: [f32; 3], fraction| MoveHit {
        target: casts[index].target,
        point: point.into(),
        normal: normal.into(),
        fraction,
        started_overlapping: false,
    };
    #[rustfmt::skip]
    let moves = [
        [
            moved(0, [0.25, 0., 0.05000019], [-0.99999994, 0., 0.], 0.),
            moved(1, [-0.059999913, -2.9802322e-8, -0.25], [-1.9868219e-7, 3.9736437e-7, 1.], 7.770825e-8),
        ], [
            moved(1, [-0.05000019, 0., -0.25], [0., 0., 0.99999994], 0.),
            moved(0, [0.25, -2.9802322e-8, 0.059999913], [-1., 3.9736437e-7, 1.9868219e-7], 0.),
        ],
    ];
    let dir = [1., 0., -1.];
    let pair = [cube(1, [1.25, 0., 0.]), cube(2, [0., 0., -1.25])];
    let deepest = |winner| Some((winner, 0.049999952));
    for (b, cast) in pair.iter().zip(casts) {
        let w = PhysicsWorld::new(vec![b.clone()], 0).unwrap();
        queries(
            &w,
            Pose::IDENTITY,
            dir,
            &[cast.target],
            &[cast],
            0,
            deepest(0),
        );
    }
    let ids = casts.map(|h| h.target);
    // The third box changes traversal without becoming a hit. Insertion order has no effect.
    for extra in [false, true] {
        let mut boxes = pair.to_vec();
        if extra {
            boxes.push(cube(3, [3., 0., 0.]));
        }
        let winner = usize::from(extra);
        for _ in 0..2 {
            let w = PhysicsWorld::new(boxes.clone(), 1).unwrap();
            queries(
                &w,
                Pose::IDENTITY,
                dir,
                &ids,
                &casts,
                winner,
                deepest(winner),
            );
            let result = move_cap(w, Pose::IDENTITY, dir);
            assert_eq!(result.hits(), moves[winner]);
            boxes.reverse();
        }
    }
}

fn split_tie() {
    let boxes = vec![
        cube(1, [2., 0., 0.5]),
        cube(2, [2., 0., -0.5]),
        cube(3, [2., 0., -1.4]),
    ];
    let w = PhysicsWorld::new(boxes, 1).unwrap();
    let at = Pose::at([2., 0., 0.].into());
    let dir = [1., 0., 0.];
    let casts = [
        hit(1, [2., 0., -0.5], [0., 0., -1.]),
        hit(2, [2., 0., 0.5], [0., 0., 1.]),
    ];
    // The single cast chooses #1. Penetration chooses #2 in this same world.
    let ids = casts.map(|h| h.target);
    queries(&w, at, dir, &ids, &casts, 0, Some((1, 0.8)));
    let result = move_cap(w, at, dir);
    assert!(result.hits().is_empty());
    assert_eq!(result.overlap_push.to_array(), [0., 0., 1.81]);
}

fn main() {
    assert!(cfg!(target_arch = "aarch64") && is_installed());
    sharp_box();
    ties();
    split_tie();
    let dir = Path::new("tests/replays");
    let checks =
        ChecksumFile::parse(&fs::read_to_string(dir.join("checksums.aarch64.txt")).unwrap())
            .unwrap();
    let files: BTreeSet<_> = fs::read_dir(dir)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "sreplay"))
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    assert_eq!(checks.architecture(), "aarch64");
    assert_eq!(files, checks.names().map(str::to_owned).collect());
    assert_eq!(files.len(), 52);
    let (mut ticks, mut eligible_ticks, mut total) = (0u64, 0u64, [0u64; 7]);
    for name in checks.names() {
        let replay =
            Replay::decode(&fs::read(dir.join(format!("{name}.sreplay"))).unwrap()).unwrap();
        let mut player = Player::new(replay, &sapphire_replay::SCENARIOS).unwrap();
        take_probe(); // Exclude initialization and the standalone sharp-box checks.
        while player.step() {
            let step = take_probe();
            ticks += 1;
            eligible_ticks += u64::from(step[4] != 0);
            for (slot, n) in total.iter_mut().zip(step) {
                *slot += n;
            }
        }
        let played = player.finish();
        played.allocation_gate().unwrap();
        assert!(
            checks
                .get(name)
                .unwrap()
                .first_difference(&played.trail)
                .is_none()
        );
    }
    println!("ticks={ticks} identity_pair_ticks={eligible_ticks}");
    println!(
        "deepest, capsule_mover, static_cap_box, positive, both_identity, identity_positive, boolean_static_cap_box = {total:?}"
    );
    assert_eq!((ticks, eligible_ticks), (90558, 17));
    assert_eq!(total, [258227, 258227, 5293, 5, 17, 0, 0]);
}
