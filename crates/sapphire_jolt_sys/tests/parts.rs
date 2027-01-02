//! A solid of several parts is one body: weighed about the middle of its mass, told of where its own space begins, and
//! the same whatever was there before it.

mod common;

use std::ptr;

use common::solids::*;
use common::{Random, UPRIGHT, at, memory};
use sapphire_jolt_sys::*;

const ROOM: Room = Room { falling: 24, first_static: 24, driven: 2, wholes: 20 };

fn part(shape: u32, size: [f32; 3], position: [f32; 3]) -> SolidPart {
    SolidPart { position, rotation: UPRIGHT, size, shape, share: 0.0 }
}

fn whole(pose: Pose) -> Solid {
    falling(SHAPE_PARTS, [0.0; 3], pose)
}

/// A post on one end of a plank, a knob on the post and a barrel under the other end.
fn odd() -> [SolidPart; 4] {
    [
        part(SHAPE_BOX, [0.6, 0.05, 0.2], [0.0; 3]),
        part(SHAPE_BOX, [0.05, 0.3, 0.05], [0.5, 0.35, 0.0]),
        part(SHAPE_SPHERE, [0.12, 0.0, 0.0], [0.5, 0.7, 0.0]),
        part(SHAPE_CAPSULE, [0.1, 0.1, 0.0], [-0.5, -0.2, 0.1]),
    ]
}

fn put(solids: &Solids, number: u32, solid: &Solid, parts: &[SolidPart]) -> Status {
    // SAFETY: a `Solid`, and as many parts as the count says, all valid for the call.
    unsafe { sj_solids_put_parts(solids.world.0, number, solid, parts.as_ptr(), parts.len() as u32) }
}

fn middle(solid: &Solid, parts: &[SolidPart]) -> Result<[f32; 3], Status> {
    common::start();
    let mut middle = [f32::NAN; 3];
    // SAFETY: a `Solid`, as many parts as the count says and three numbers, all valid for the call.
    match unsafe { sj_solid_check_parts(solid, parts.as_ptr(), parts.len() as u32, middle.as_mut_ptr()) } {
        Status::OK => Ok(middle),
        status => Err(status),
    }
}

fn on(ground: &common::Held, top: f32) -> Solids {
    Solids::try_new(&config(27), &ROOM, &[(ground, place([0.0, top, 0.0]), GROUND)]).unwrap()
}

/// As one body of Jolt's with the sum of its parts' mass and the turning of each about the middle of them all.
#[test]
fn the_middle_is_where_the_shares_say() {
    let solid = whole(at(0.0, 0.0, 0.0));
    let near = |found: [f32; 3], wanted: [f32; 3]| {
        assert!(found.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1.0e-5), "{found:?}, not {wanted:?}");
    };
    // By volume, one of eight times the other.
    let two = [part(SHAPE_BOX, [0.2; 3], [0.0; 3]), part(SHAPE_BOX, [0.1; 3], [0.9, 0.45, -0.9])];
    near(middle(&solid, &two).unwrap(), [0.1, 0.05, -0.1]);
    let given = [SolidPart { share: 30.0, ..two[0] }, SolidPart { share: 15.0, ..two[1] }];
    near(middle(&solid, &given).unwrap(), [0.3, 0.15, -0.3]);
}

/// A box in eight is a box: it weighs, turns and falls the same.
#[test]
fn a_box_in_pieces_turns_as_a_whole_one() {
    let size = [0.4_f32, 0.3, 0.2];
    let pieces: [SolidPart; 8] = std::array::from_fn(|i| {
        let side = |axis: usize| if i >> axis & 1 == 0 { -0.5 } else { 0.5 };
        part(SHAPE_BOX, size.map(|half| half / 2.0), std::array::from_fn(|axis| size[axis] * side(axis)))
    });
    let slab = floor();
    let solids = on(&slab, -0.5);
    let tilted = Pose { rotation: Random(4).rotation(), ..at(0.0, 30.0, 0.0) };
    assert_eq!(solids.put(0, &falling(SHAPE_BOX, size, tilted)), Status::OK);
    let apart = Pose { position: [9.0, 30.0, 0.0], ..tilted };
    assert_eq!(put(&solids, 1, &whole(apart), &pieces), Status::OK);
    for (number, x) in [(0, 0.0), (1, 9.0)] {
        assert_eq!(solids.push(number, [6.0, 2.0, -9.0], [x + 0.3, 30.2, -0.1]), Status::OK);
    }
    for _ in 0..100 {
        solids.world.step();
        let [one, other] = solids.moved()[..] else { panic!() };
        let gap = one.velocity.angular.iter().zip(other.velocity.angular).map(|(a, b)| (a - b).abs());
        assert!(gap.fold(0.0, f32::max) < 2.0e-3, "{one:?}, {other:?}");
        let turn: f32 = one.pose.rotation.iter().zip(other.pose.rotation).map(|(a, b)| a * b).sum();
        assert!(turn.abs() > 0.99999, "{turn}");
        assert!((other.pose.position[0] - one.pose.position[0] - 9.0).abs() < 1.0e-3);
    }
}

/// Every kind of part, on boxes, triangles and each other, comes to rest, and no part goes through the ground.
#[test]
fn a_heap_of_them_comes_to_rest() {
    for (ground, top) in [(floor(), -0.5), (sheet(40, 0.5), 0.0)] {
        let solids = on(&ground, top);
        for number in 0..20 {
            let mut random = Random(u64::from(number) + 3);
            let mut pose =
                at(random.between(-0.5, 0.5), 1.0 + 0.9 * f64::from(number), random.between(-0.5, 0.5));
            pose.rotation = random.rotation();
            assert_eq!(put(&solids, number, &whole(pose), &odd()), Status::OK);
        }
        let mut lies = solids.room();
        for _ in 0..1200 {
            let active = solids.world.step().active_bodies;
            for moved in solids.moved() {
                lies[moved.number as usize] = moved;
            }
            if active == 0 {
                break;
            }
        }
        assert!(lies[..20].iter().all(|solid| solid.awake == 0 && solid.pose.position[1] > 0.05), "{lies:?}");
    }
}

#[test]
fn what_was_there_before_changes_nothing() {
    let run = |solids: &Solids| {
        for number in 0..20 {
            let mut random = Random(u64::from(number) + 9);
            let pose = Pose { rotation: random.rotation(), ..at(0.1, 1.0 + 0.9 * f64::from(number), 0.0) };
            let parts = &odd()[..2 + number as usize % 3];
            assert_eq!(put(solids, number, &whole(pose), parts), Status::OK);
        }
        let mut states = Vec::new();
        for _ in 0..200 {
            solids.world.step();
            states.push(solids.world.state());
        }
        states
    };
    let ground = sheet(40, 0.5);
    let fresh = run(&on(&ground, 0.0));
    let used = on(&ground, 0.0);
    for round in 0..3 {
        for number in (0..20).rev().filter(|number| number % 3 != round) {
            let far =
                [SolidPart { position: [3.0, 0.2, 0.1], ..odd()[3] }, odd()[0], odd()[2], odd()[1], odd()[1]];
            assert_eq!(put(&used, number, &whole(at(0.0, 1.0 + f64::from(number), 0.0)), &far), Status::OK);
        }
        for _ in 0..50 {
            used.world.step();
        }
        for number in 0..20 {
            assert_eq!(used.take(number) == Status::OK, number % 3 != round);
        }
    }
    assert!(run(&used) == fresh);
}

/// A driven cylinder's own rules are for one shape, so this one is pushed as by any other: it's sent off and stays whole.
#[test]
fn a_driven_cylinder_meets_it() {
    let slab = floor();
    let solids = on(&slab, -0.5);
    let parts = [
        part(SHAPE_BOX, [0.3, 0.05, 0.3], [0.0, 0.4, 0.0]),
        part(SHAPE_BOX, [0.1, 0.2, 0.1], [0.0, 0.2, 0.0]),
    ];
    assert_eq!(put(&solids, 0, &whole(at(0.0, 0.0, 0.0)), &parts), Status::OK);
    let pusher = Solid { shape: SHAPE_CYLINDER, size: [0.9, 0.3, 0.0], ..character(at(-1.5, 0.95, 0.0)) };
    assert_eq!(solids.put(25, &pusher), Status::OK);
    for step in 0..90 {
        let pose = at(-1.5 + f64::from(step) / 60.0, 0.95, 0.0);
        assert_eq!(solids.drive(25, &pose, [1.0, 0.0, 0.0]), Status::OK);
        solids.world.step();
    }
    assert!(solids.moved()[0].pose.position[0] > 0.2);
}

#[test]
fn what_is_wrong_is_refused_and_changes_nothing() {
    let slab = floor();
    let solids = on(&slab, -0.5);
    let good = whole(at(0.0, 2.0, 0.0));
    let parts = odd();
    assert_eq!(put(&solids, 0, &good, &parts), Status::OK);
    let before = solids.world.state();
    let eight = [parts[0]; 8];
    assert!(middle(&good, &eight).is_ok());
    let refuse = |solid: &Solid, parts: &[SolidPart]| {
        assert_eq!(put(&solids, 1, solid, parts), Status::INVALID_VALUE, "{solid:?} of {parts:?}");
        assert_eq!(middle(solid, parts), Err(Status::INVALID_VALUE), "{solid:?} of {parts:?}");
    };
    refuse(&good, &parts[..1]);
    refuse(&good, &[parts[0]; 9]);
    for solid in [
        Solid { shape: SHAPE_BOX, size: [0.5; 3], ..good },
        Solid { size: [0.5; 3], ..good },
        Solid { mass: 0.0, ..good },
        Solid { friction: f32::NAN, ..good },
        Solid { shape: SHAPE_PARTS, size: [0.0; 3], ..character(good.pose) },
    ] {
        refuse(&solid, &parts);
    }
    for bad in [
        SolidPart { size: [0.0; 3], ..parts[1] },
        SolidPart { size: [0.1, 0.0005, 0.1], ..parts[1] },
        SolidPart { shape: SHAPE_CYLINDER, size: [0.1, 0.1, 0.0], ..parts[1] },
        SolidPart { shape: SHAPE_PARTS, size: [0.0; 3], ..parts[1] },
        SolidPart { position: [f32::NAN, 0.0, 0.0], ..parts[1] },
        SolidPart { position: [0.0, 99.8, 0.0], ..parts[1] },
        SolidPart { rotation: [0.0; 4], ..parts[1] },
        SolidPart { share: 1.0, ..parts[1] },
        SolidPart { share: -1.0, ..parts[1] },
    ] {
        refuse(&good, &[parts[0], bad]);
    }
    // Too light to turn.
    let small = [part(SHAPE_BOX, [1.0e-3; 3], [0.0; 3]); 2];
    refuse(&Solid { mass: 0.5, ..good }, &small);
    assert_eq!(solids.put(1, &good), Status::INVALID_VALUE, "parts that nobody gave");
    assert_eq!(put(&solids, 0, &good, &parts), Status::TAKEN);
    assert_eq!(put(&solids, 24, &good, &parts), Status::BAD_BODY);
    // SAFETY: null pointers are refused.
    unsafe {
        assert_eq!(sj_solids_put_parts(solids.world.0, 1, &good, ptr::null(), 2), Status::NULL_POINTER);
        assert_eq!(sj_solid_check_parts(&good, parts.as_ptr(), 4, ptr::null_mut()), Status::NULL_POINTER);
    }
    assert!(solids.world.state() == before);

    for number in 1..20 {
        assert_eq!(put(&solids, number, &good, &parts), Status::OK);
    }
    assert_eq!(put(&solids, 20, &good, &parts), Status::WORLD_FULL);
    assert_eq!(solids.put(20, &falling(SHAPE_BOX, [0.5; 3], good.pose)), Status::OK);
    assert_eq!(solids.take(7), Status::OK);
    assert_eq!(put(&solids, 21, &good, &parts), Status::OK);
    let more = Room { wholes: ROOM.falling + 1, ..ROOM };
    let refused = Solids::try_new(&config(27), &more, &[(&slab, place([0.0; 3]), GROUND)]).err();
    assert_eq!(refused, Some(Status::INVALID_VALUE));
}

#[test]
fn a_part_shows_in_the_bytes() {
    let slab = floor();
    let state = |parts: &[SolidPart]| {
        let solids = on(&slab, -0.5);
        assert_eq!(put(&solids, 0, &whole(at(0.0, 5.0, 0.0)), parts), Status::OK);
        solids.world.state()
    };
    let parts = odd();
    assert!(state(&parts) == state(&parts));
    assert!(state(&parts) != state(&parts[..3]));
    // Half round, so that no more shows than the bytes say.
    for turned in 0..parts.len() {
        let mut other = parts;
        other[turned].rotation = [0.0, 1.0, 0.0, 0.0];
        assert!(state(&parts) != state(&other), "{turned}");
    }
}

#[test]
fn a_world_of_them_gives_everything_back() {
    common::start();
    let slab = floor();
    let run = || {
        let solids = on(&slab, -0.5);
        for number in 0..20 {
            assert_eq!(put(&solids, number, &whole(at(0.0, f64::from(number), 0.0)), &odd()), Status::OK);
        }
        for _ in 0..30 {
            solids.world.step();
        }
    };
    let held = || {
        let memory = memory();
        memory.allocations - memory.frees
    };
    // Other tests of this binary hold blocks of their own meanwhile, so it's looked for more than once.
    let kept = (0..50).any(|_| {
        let before = held();
        run();
        held() == before
    });
    assert!(kept, "no run gave back what it took");
}
