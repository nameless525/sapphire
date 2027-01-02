//! Solids come and go by their numbers, meet what their groups say, and slide over triangles as over one surface.

mod common;

use std::ptr;

use common::solids::*;
use common::{Held, Random, UPRIGHT, World, at, body, memory};
use sapphire_jolt_sys::*;

const BOX: [f32; 3] = [0.5; 3];

fn ground() -> (Held, Place) {
    (floor(), place([0.0, -0.5, 0.0]))
}

/// Room for `count` on a slab whose top is at 0.
fn on_a_slab(count: u32) -> Solids {
    let (slab, under) = ground();
    Solids::new(count, &[(&slab, under, GROUND)])
}

fn settle(solids: &Solids) {
    for _ in 0..600 {
        if solids.world.step().active_bodies == 0 {
            return;
        }
    }
    panic!("still awake after ten seconds");
}

fn height(solid: &Moved) -> f64 {
    solid.pose.position[1]
}

/// Turned about z by the angle of this sine, and its cosine.
fn leaning(sine: f64) -> ([f32; 4], f64) {
    let cosine = (1.0 - sine * sine).sqrt();
    let half = ((1.0 + cosine) / 2.0).sqrt();
    ([0.0, 0.0, (sine / (2.0 * half)) as f32, half as f32], cosine)
}

/// What happens to one body changes no other that it doesn't touch, to the bit.
#[test]
fn a_stack_ends_the_same_whatever_happens_far_away() {
    const STACK: u32 = 8;
    let (slab, under) = ground();
    let tile = Held::convex(SHAPE_BOX, [1.0, 0.5, 1.0]).unwrap();
    let there = place([40.0, 0.5, 40.0]);
    let far = falling(SHAPE_BOX, BOX, at(40.0, 0.6, 0.0));
    let walker = character(at(-40.0, 0.95, 0.0));
    let run = |happens: &dyn Fn(&Solids, u32)| {
        let solids = Solids::new(STACK + 2, &[(&slab, under, GROUND), (&tile, there, GROUND)]);
        for i in 0..STACK {
            let place = at(0.04 * f64::from(i % 2), 0.55 + 1.02 * f64::from(i), 0.0);
            assert_eq!(solids.put(i, &falling(SHAPE_BOX, BOX, place)), Status::OK);
        }
        assert_eq!(solids.put(STACK, &far), Status::OK);
        assert_eq!(solids.put(STACK + 1, &walker), Status::OK);
        let mut stack = Vec::new();
        for step in 0..120 {
            if step % 10 == 5 {
                happens(&solids, step);
            }
            solids.world.step();
            stack.extend(solids.moved().into_iter().filter(|solid| solid.number < STACK));
        }
        assert!(stack.iter().all(|solid| height(solid) > 0.4));
        stack
    };
    let alone = run(&|_, _| {});
    for (what, happens) in [
        (
            "a prop goes and comes",
            &(|solids: &Solids, _| {
                assert_eq!(solids.take(STACK), Status::OK);
                assert_eq!(solids.put(STACK, &far), Status::OK);
            }) as &dyn Fn(&Solids, u32),
        ),
        ("a character's groups change", &|solids, step| {
            let filter = if step % 20 == 5 { GROUND } else { GROUND | PROP };
            assert_eq!(solids.set_groups(STACK + 1, CHARACTER, filter), Status::OK);
        }),
        ("a character goes and comes", &|solids, _| {
            assert_eq!(solids.take(STACK + 1), Status::OK);
            assert_eq!(solids.put(STACK + 1, &walker), Status::OK);
        }),
        ("a static changes", &|solids, _| {
            assert_eq!(solids.set_static(1, (&tile, there, GROUND)), Status::OK);
        }),
    ] {
        assert!(run(happens) == alone, "{what}");
    }
}

/// 90 of every shape, dropped in a heap: more contacts than Jolt keeps in one island before it would split it.
fn heap(solids: &Solids, order: impl Iterator<Item = u32>) {
    for number in order {
        let mut random = Random(u64::from(number) + 7);
        let mut pose = at(
            f64::from(number % 3) * 0.9 + random.between(-0.1, 0.1),
            0.6 + f64::from(number / 9) * 0.9,
            f64::from(number / 3 % 3) * 0.9 + random.between(-0.1, 0.1),
        );
        pose.rotation = random.rotation();
        let (shape, size) = match number % 3 {
            0 => (SHAPE_BOX, [0.35, 0.25, 0.3]),
            1 => (SHAPE_SPHERE, [0.32, 0.0, 0.0]),
            _ => (SHAPE_CAPSULE, [0.2, 0.22, 0.0]),
        };
        assert_eq!(solids.put(number, &falling(shape, size, pose)), Status::OK);
    }
}

/// However much room there is for others, a heap that a walker goes through ends the same, to the bit.
#[test]
fn room_that_goes_unused_changes_nothing() {
    const COUNT: u32 = 90;
    const FIRST_STATIC: u32 = 128;
    let (slab, under) = ground();
    let walker = character(at(-3.0, 0.9, 0.0));
    let run = |falling, driven| {
        let room = Room { falling, first_static: FIRST_STATIC, driven, wholes: 0 };
        let solids = Solids::try_new(&config(FIRST_STATIC + 1 + driven), &room, &[(&slab, under, GROUND)]);
        let solids = solids.unwrap();
        let number = FIRST_STATIC + 1;
        heap(&solids, 0..COUNT);
        assert_eq!(solids.put(number, &walker), Status::OK);
        let mut told = Vec::new();
        for step in 0..240 {
            let there = at(-3.0 + f64::from(step) * 0.05, 0.9, 0.0);
            assert_eq!(solids.drive(number, &there, [3.0, 0.0, 0.0]), Status::OK);
            solids.world.step();
            told.extend(solids.moved());
        }
        told
    };
    let expected = run(COUNT, 1);
    for (falling, driven) in [(FIRST_STATIC, 1), (COUNT, 60), (COUNT + 7, 9)] {
        assert!(run(falling, driven) == expected, "room for {falling} and {driven}");
    }
}

/// Crates drift down on a slab, more than there's room for, so slowly that Jolt would take them for still. One gets no
/// contact. Once others have left and there's room, the next step holds it, and not only when it's 1 mm in.
#[test]
fn a_contact_that_had_no_room_is_back_in_the_next_step() {
    const ROOM: u32 = 16;
    const DOWN: f32 = -0.03;
    let (slab, under) = ground();
    let config = WorldConfig { max_contact_constraints: ROOM, gravity: [0.0; 3], ..config(ROOM + 2) };
    let solids = Solids::try_new(&config, &falling_only(ROOM + 1), &[(&slab, under, GROUND)]).unwrap();
    for number in 0..=ROOM {
        let place = at(1.5 * f64::from(number) - 12.0, 0.5, 0.0);
        let solid = falling(SHAPE_BOX, BOX, place);
        assert_eq!(solids.put(number, &solid), Status::OK);
        assert_eq!(solids.push(number, [0.0, solid.mass * DOWN, 0.0], place.position), Status::OK);
    }
    let falls = |solids: &Solids| -> Vec<u32> {
        let moved = solids.moved().into_iter();
        moved.filter(|solid| solid.velocity.linear[1] < 0.5 * DOWN).map(|solid| solid.number).collect()
    };
    assert_eq!(solids.world.step_for(1.0 / 60.0).0, Status::STEP_OVERFLOW);
    let lost = falls(&solids);
    assert_eq!(lost.len(), 1, "one had no room: {lost:?}");
    for number in (0..=ROOM).filter(|number| !lost.contains(number)).take(4) {
        assert_eq!(solids.take(number), Status::OK);
    }
    solids.world.step();
    assert_eq!(falls(&solids), [0; 0], "still falls through the slab");
}

#[test]
fn a_number_is_for_one_kind_of_body() {
    let (slab, under) = ground();
    let room = Room { falling: 2, first_static: 4, driven: 2, wholes: 0 };
    let full = Solids::try_new(&config(6), &room, &[(&slab, under, GROUND)]);
    assert_eq!(full.err(), Some(Status::WORLD_FULL));
    let early = Room { first_static: 1, ..room };
    let early = Solids::try_new(&config(7), &early, &[(&slab, under, GROUND)]);
    assert_eq!(early.err(), Some(Status::INVALID_VALUE));

    let solids = Solids::try_new(&config(7), &room, &[(&slab, under, GROUND)]).unwrap();
    let falls = falling(SHAPE_BOX, BOX, at(0.0, 0.5, 0.0));
    let walker = |x| character(at(x, 0.9, 0.0));
    for nobodys in [2, 3, 7, u32::MAX] {
        assert_eq!(solids.put(nobodys, &walker(9.0)), Status::BAD_BODY, "{nobodys}");
    }
    assert_eq!(solids.put(4, &walker(9.0)), Status::BAD_BODY, "the ground's");
    assert_eq!(solids.put(5, &falls), Status::BAD_BODY, "a driven one's");
    assert_eq!([solids.put(5, &walker(5.0)), solids.put(6, &walker(7.0))], [Status::OK; 2]);
    assert_eq!([solids.put(0, &falls), solids.put(1, &walker(3.0))], [Status::OK; 2]);
    solids.world.step();
    assert_eq!(solids.moved().iter().map(|solid| solid.number).collect::<Vec<_>>(), [0]);
    assert_eq!(
        [solids.take(5), solids.take(5), solids.take(4)],
        [Status::OK, Status::BAD_BODY, Status::BAD_BODY]
    );
}

#[test]
fn what_was_there_before_changes_nothing() {
    const COUNT: u32 = 90;
    let run = |solids: &Solids| {
        let mut states = Vec::new();
        for step in 0..300 {
            solids.world.step();
            if step % 50 == 49 {
                states.push(solids.world.state());
            }
        }
        states
    };
    let fresh = on_a_slab(COUNT);
    heap(&fresh, 0..COUNT);
    let expected = run(&fresh);

    // Others of the same numbers, that fell and were pushed about, a character among them, and went.
    let used = on_a_slab(COUNT);
    let mut random = Random(3);
    for round in 0..4 {
        heap(&used, (0..COUNT).filter(|number| number % 4 != round));
        assert_eq!(used.put(round, &character(at(0.0, 0.9, 0.0))), Status::OK);
        for step in 0..100 {
            let walked = at(f64::from(step) * 0.05, 0.9, 0.0);
            assert_eq!(used.drive(round, &walked, [3.0, 0.0, 0.0]), Status::OK);
            let blow = std::array::from_fn(|_| random.between(-40.0, 40.0) as f32);
            assert_eq!(used.push(round + 5, blow, [0.3, 0.5, 0.2]), Status::OK);
            used.world.step();
        }
        for number in 0..COUNT {
            let there = number % 4 != round || number == round;
            assert_eq!(used.take(number) == Status::OK, there);
        }
    }
    // And no step in between, with the last of their contacts still known.
    heap(&used, (0..COUNT).rev());
    assert!(expected == run(&used));
}

#[test]
fn solids_that_come_and_go_match_a_plain_list() {
    const COUNT: u32 = 24;
    let solids = on_a_slab(COUNT);
    let mut random = Random(11);
    let mut there = [None::<u32>; COUNT as usize];
    for step in 0..3000 {
        for _ in 0..4 {
            let number = (random.unit() * f64::from(COUNT)) as u32;
            let place = at(random.between(-3.0, 3.0), random.between(0.5, 3.0), random.between(-3.0, 3.0));
            let slot = &mut there[number as usize];
            let kinematic = number.is_multiple_of(6);
            match *slot {
                None => {
                    let solid =
                        if kinematic { character(place) } else { falling(SHAPE_BOX, [0.3; 3], place) };
                    assert_eq!(solids.take(number), Status::BAD_BODY);
                    assert_eq!(solids.push(number, [0.0; 3], [0.0; 3]), Status::BAD_BODY);
                    assert_eq!(solids.put(number, &solid), Status::OK);
                    *slot = Some(solid.motion);
                }
                Some(motion) if random.unit() < 0.4 => {
                    assert_eq!(
                        solids.put(number, &falling(SHAPE_BOX, BOX, place)),
                        Status::TAKEN,
                        "{motion}"
                    );
                    assert_eq!(solids.take(number), Status::OK);
                    *slot = None;
                }
                Some(MOTION_KINEMATIC) => {
                    assert_eq!(solids.push(number, [1.0; 3], place.position), Status::BAD_BODY);
                    assert_eq!(solids.drive(number, &place, [1.0, 0.0, 0.0]), Status::OK);
                }
                Some(_) => {
                    assert_eq!(solids.drive(number, &place, [0.0; 3]), Status::BAD_BODY);
                    assert_eq!(solids.push(number, [0.0, 20.0, 5.0], place.position), Status::OK);
                }
            }
        }
        if step % 3 != 0 {
            solids.world.step();
        }
        for moved in solids.moved() {
            assert_eq!(there[moved.number as usize], Some(MOTION_DYNAMIC));
        }
    }
}

#[test]
fn a_sleeper_is_told_of_once_and_wakes_for_what_changes_under_it() {
    let (slab, under) = ground();
    let shelf = Held::convex(SHAPE_BOX, [1.0, 0.5, 1.0]).unwrap();
    let solids = Solids::new(4, &[(&slab, under, GROUND), (&shelf, place([10.0, 0.5, 0.0]), GROUND)]);
    let crate_at = |x, y| falling(SHAPE_BOX, BOX, at(x, y, 0.0));
    // Two stacked, one on the shelf, and one that stands apart.
    for (number, x, y) in [(0, 0.0, 0.5), (1, 0.0, 1.5), (2, 10.0, 1.5), (3, -10.0, 0.5)] {
        assert_eq!(solids.put(number, &crate_at(x, y)), Status::OK);
    }
    settle(&solids);
    let asleep = solids.moved();
    assert_eq!(
        asleep.iter().map(|m| (m.number, m.awake)).collect::<Vec<_>>(),
        [(0, 0), (1, 0), (2, 0), (3, 0)]
    );
    assert!(asleep.iter().all(|m| m.velocity == Velocity::default()));
    assert!(solids.moved().is_empty(), "nothing has moved since");
    let awake = || solids.moved().iter().filter(|m| m.awake == 1).map(|m| m.number).collect::<Vec<_>>();

    // The lower one goes, and the upper one falls.
    assert_eq!(solids.take(0), Status::OK);
    assert_eq!(awake(), [1]);
    settle(&solids);
    let fallen = solids.moved();
    assert_eq!(fallen.len(), 1);
    assert!((height(&fallen[0]) - 0.5).abs() < 0.03, "{fallen:?}");

    // The shelf is lowered.
    assert_eq!(solids.set_static(1, (&shelf, place([10.0, 0.0, 0.0]), GROUND)), Status::OK);
    assert_eq!(awake(), [2]);
    settle(&solids);
    assert!((height(&solids.moved()[0]) - 1.0).abs() < 0.03);

    assert_eq!(solids.push(3, [0.0, 30.0, 0.0], [-10.0, 0.5, 0.0]), Status::OK);
    let pushed = solids.moved();
    assert_eq!((pushed.len(), pushed[0].number, pushed[0].awake), (1, 3, 1));
    assert!((pushed[0].velocity.linear[1] - 3.0).abs() < 1.0e-5, "30 N s on 10 kg: {pushed:?}");
}

#[test]
fn a_driven_solid_carries_and_lets_go() {
    let solids = on_a_slab(2);
    let stand = at(0.0, 2.0, 0.0);
    let lift = Solid { shape: SHAPE_BOX, size: [1.0, 0.1, 1.0], friction: 0.5, ..character(stand) };
    assert_eq!(solids.put(0, &lift), Status::OK);
    assert_eq!(solids.put(1, &falling(SHAPE_BOX, BOX, at(0.0, 2.6, 0.0))), Status::OK);
    // Driven to where it is, at rest, it lets what's on it sleep.
    for _ in 0..200 {
        assert_eq!(solids.drive(0, &stand, [0.0; 3]), Status::OK);
        solids.world.step();
    }
    assert_eq!(solids.world.step().active_bodies, 0);
    solids.moved();
    // It rises at 1 m/s, each step's end the next one's start.
    for step in 0..60 {
        let now = at(0.0, 2.0 + f64::from(step) / 60.0, 0.0);
        assert_eq!(solids.drive(0, &now, [0.0, 1.0, 0.0]), Status::OK);
        solids.world.step();
    }
    let up = solids.moved();
    assert!((height(&up[0]) - 3.6).abs() < 0.03, "{up:?}");
    // Set down asleep, and gone from under it.
    for _ in 0..200 {
        assert_eq!(solids.drive(0, &at(0.0, 3.0, 0.0), [0.0; 3]), Status::OK);
        solids.world.step();
    }
    solids.moved();
    assert_eq!(solids.drive(0, &at(20.0, 3.0, 0.0), [0.0; 3]), Status::OK);
    assert_eq!(solids.moved()[0].awake, 1);
}

/// A stack that a walker pushes along on a platform keeps to it when it starts to go up or down.
#[test]
fn a_crate_that_is_pushed_on_a_platform_goes_up_and_down_with_it() {
    for (rise, stacked) in [(3.0_f32, 1), (3.0, 3), (-3.0, 1), (-3.0, 3)] {
        let solids = on_a_slab(5);
        let platform = Solid {
            shape: SHAPE_BOX,
            size: [6.0, 0.1, 6.0],
            friction: 0.5,
            memberships: GROUND,
            filter: !0,
            ..character(at(0.0, 9.9, 0.0))
        };
        assert_eq!(solids.put(3, &platform), Status::OK);
        for i in 0..stacked {
            let there = at(-3.0, 10.2 + 0.4 * f64::from(i), 0.0);
            assert_eq!(solids.put(i, &falling(SHAPE_BOX, [0.2; 3], there)), Status::OK);
        }
        let cylinder =
            Solid { shape: SHAPE_CYLINDER, size: [0.8, 0.3, 0.0], ..character(at(-4.0, 10.81, 0.0)) };
        assert_eq!(solids.put(4, &cylinder), Status::OK);
        let (mut top, mut from) = (10.0, -4.0);
        let (mut sunk, mut over) = (0.0_f64, 0.0_f64);
        let mut last = Vec::new();
        for step in 0..130 {
            let up = if step < 30 { 0.0 } else { rise };
            assert_eq!(solids.drive(3, &at(0.0, top - 0.1, 0.0), [0.0, up, 0.0]), Status::OK);
            assert_eq!(solids.drive(4, &at(from, top + 0.81, 0.0), [2.0, up, 0.0]), Status::OK);
            solids.world.step();
            top += f64::from(up) / 60.0;
            from += 2.0 / 60.0;
            for solid in solids.moved() {
                last.retain(|was: &Moved| was.number != solid.number);
                let lies = top + 0.2 + if stacked > 1 { 0.4 * f64::from(solid.number) } else { 0.0 };
                sunk = sunk.max(lies - height(&solid));
                over = over.max(height(&solid) - lies);
                last.push(solid);
            }
        }
        // Down it's left behind at first, by as much as it falls while it gains the platform's speed.
        let behind = if rise < 0.0 { 0.5 * f64::from(rise * rise) / 9.81 } else { 0.0 };
        assert!(sunk < 0.05 && over < behind + 0.02, "{stacked} at {rise} m/s: {sunk} m in, {over} m over");
        for solid in last {
            let lies = 0.2 + if stacked > 1 { 0.4 * f64::from(solid.number) } else { 0.0 };
            assert!((height(&solid) - top - lies).abs() < 0.05, "{stacked} at {rise} m/s: {solid:?}, {top}");
        }
    }
}

/// A driven cylinder pushes a crate all the way down its side, so it slides, and one that comes down on a crate pushes it
/// aside. A capsule's round foot turns the first over and presses the second into the ground.
#[test]
fn a_driven_cylinder_pushes_level() {
    let run = |shape, size, from: Pose, linear: [f32; 3], steps: u32| {
        let solids = on_a_slab(2);
        assert_eq!(solids.put(0, &falling(SHAPE_BOX, [0.2; 3], at(0.0, 0.2, 0.0))), Status::OK);
        settle(&solids);
        assert_eq!(solids.put(1, &Solid { shape, size, ..character(from) }), Status::OK);
        let (mut pose, mut last, mut upright) = (from, Moved::default(), 1.0_f64);
        for _ in 0..steps {
            assert_eq!(solids.drive(1, &pose, linear), Status::OK);
            solids.world.step();
            for (place, speed) in pose.position.iter_mut().zip(linear) {
                *place += f64::from(speed) / 60.0;
            }
            if let Some(&moved) = solids.moved().first() {
                last = moved;
                let [x, _, z, _] = moved.pose.rotation.map(f64::from);
                upright = upright.min(1.0 - 2.0 * (x * x + z * z));
            }
        }
        (last, upright)
    };
    let (capsule, cylinder) = ((SHAPE_CAPSULE, [0.5, 0.3, 0.0]), (SHAPE_CYLINDER, [0.8, 0.3, 0.0]));
    let ahead = |(shape, size)| run(shape, size, at(-1.0, 0.81, 0.0), [6.0, 0.0, 0.0], 60);
    let (slid, upright) = ahead(cylinder);
    assert!(upright > 0.999 && (height(&slid) - 0.2).abs() < 0.01, "{upright}, {slid:?}");
    assert!(slid.pose.position[0] > 5.0, "{slid:?}");
    assert!(ahead(capsule).1 < 0.0, "a capsule turns it over");

    let down = |(shape, size)| run(shape, size, at(0.05, 1.7, 0.0), [0.0, -2.0, 0.0], 26);
    let (pushed, _) = down(cylinder);
    assert!((height(&pushed) - 0.2).abs() < 0.01, "{pushed:?}");
    assert!(pushed.pose.position[0] < -0.4, "{pushed:?}");
    assert!(height(&down(capsule).0) < 0.15, "a capsule presses it down");
}

/// Over the whole of a run, how high the middle of a crate of this half-size goes over where it lay. A cylinder 0.6 m wide
/// comes at it from 1.5 m away, and stops at the wall if there's one at `wall`.
fn hop(half: f32, pose: Pose, speed: f64, wall: Option<f64>) -> f64 {
    let (slab, under) = ground();
    let side = Held::convex(SHAPE_BOX, [0.5, 2.0, 20.0]).unwrap();
    let wall = wall.unwrap_or(30.0);
    let statics = [(&slab, under, GROUND), (&side, place([wall as f32 + 0.5, 0.0, 0.0]), GROUND)];
    let solids = Solids::new(2, &statics);
    assert_eq!(solids.put(0, &falling(SHAPE_BOX, [half; 3], pose)), Status::OK);
    settle(&solids);
    let mut from = pose.position[0] - 1.5;
    let cylinder = Solid { shape: SHAPE_CYLINDER, size: [0.8, 0.3, 0.0], ..character(at(from, 0.81, 0.0)) };
    assert_eq!(solids.put(1, &cylinder), Status::OK);
    let mut highest = 0.0_f64;
    for _ in 0..(180.0 / speed) as u32 + 30 {
        let to = (from + speed / 60.0).min(wall - 0.3);
        let velocity = [((to - from) * 60.0) as f32, 0.0, 0.0];
        assert_eq!(solids.drive(1, &at(from, 0.81, 0.0), velocity), Status::OK);
        solids.world.step();
        from = to;
        highest = solids.moved().iter().map(height).fold(highest, f64::max);
    }
    highest - f64::from(half)
}

/// About y.
fn turned(angle: f64) -> [f32; 4] {
    [0.0, (angle / 2.0).sin() as f32, 0.0, (angle / 2.0).cos() as f32]
}

/// Edge to edge Jolt gives one point, at any height, and pushed there crates went up to 1.2 m up.
#[test]
fn a_driven_cylinder_throws_no_crate_it_meets_by_the_corner() {
    for half in [0.2_f32, 0.4] {
        for speed in [6.0, 8.0] {
            let up = |start: u8| {
                let mut pose = at(0.01 * f64::from(start), f64::from(half), 0.0);
                pose.rotation = turned(std::f64::consts::FRAC_PI_4);
                hop(half, pose, speed, None)
            };
            let most = (0..40).map(up).fold(0.0, f64::max);
            assert!(most < 0.01, "{half} at {speed} m/s: {most} m up");
        }
    }
}

/// Neither the cylinder nor the wall gives way, so the crate has to go along the wall.
#[test]
fn a_driven_cylinder_throws_no_crate_that_a_wall_holds() {
    let mut random = Random(11);
    for speed in [2.0, 8.0] {
        let mut most = 0.0_f64;
        for _ in 0..200 {
            let half = random.between(0.1, 0.4);
            let mut pose = at(0.0, half, random.between(-0.9, 0.9) * (half + 0.3));
            pose.rotation = turned(random.between(0.0, std::f64::consts::PI));
            most = most.max(hop(half as f32, pose, speed, Some(random.between(1.5, 2.5) * half)));
        }
        assert!(most < 0.01, "at {speed} m/s: {most} m up");
    }
}

/// Between a kerb and the cylinder the solver sent a lying barrel off half as fast again as it was pushed.
#[test]
fn a_driven_cylinder_makes_no_barrel_faster_than_itself() {
    let (slab, under) = ground();
    let kerb = Held::convex(SHAPE_BOX, [0.5, 0.1, 20.0]).unwrap();
    let mut random = Random(11);
    for speed in [2.0_f32, 4.0, 8.0] {
        for _ in 0..200 {
            let (radius, angle) = (random.between(0.1, 0.4), random.between(0.0, std::f64::consts::PI));
            let edge = place([(radius * random.between(1.5, 2.5)) as f32 + 0.5, 0.0, 0.0]);
            let solids = Solids::new(2, &[(&slab, under, GROUND), (&kerb, edge, GROUND)]);
            let mut pose = at(0.0, radius, random.between(-0.9, 0.9) * (radius + 0.3));
            pose.rotation = lying(angle);
            let size = [(radius * random.between(0.3, 1.5)) as f32, radius as f32, 0.0];
            assert_eq!(solids.put(0, &falling(SHAPE_CAPSULE, size, pose)), Status::OK);
            for _ in 0..30 {
                solids.world.step();
            }
            let (mut from, mut was) = (-1.5, 0.0);
            let cylinder =
                Solid { shape: SHAPE_CYLINDER, size: [0.8, 0.3, 0.0], ..character(at(from, 0.81, 0.0)) };
            assert_eq!(solids.put(1, &cylinder), Status::OK);
            for _ in 0..(180.0 / speed) as u32 {
                assert_eq!(solids.drive(1, &at(from, 0.81, 0.0), [speed, 0.0, 0.0]), Status::OK);
                solids.world.step();
                from += f64::from(speed) / 60.0;
                let Some(barrel) = solids.moved().first().copied() else { continue };
                let goes = pace(&barrel);
                // Its own is what it had and what gravity gave it. Once the cylinder lets go of it, its spin may add to that.
                let pushed = (barrel.pose.position[0] - from).hypot(barrel.pose.position[2]) < 0.3 + radius;
                let most = speed.max(was + 9.81 / 60.0) * 1.0001;
                assert!(!pushed || goes <= most, "{goes} m/s, pushed at {speed}, and it went at {was}");
                was = goes;
            }
        }
    }
}

fn pace(solid: &Moved) -> f32 {
    solid.velocity.linear.iter().map(|along| along * along).sum::<f32>().sqrt()
}

/// On its side, and turned about y.
fn lying(angle: f64) -> [f32; 4] {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let (sine, cosine) = ((angle / 2.0).sin(), (angle / 2.0).cos());
    [half * cosine, half * sine, -half * sine, half * cosine].map(|part| part as f32)
}

/// One that stands 1 cm from a solid touches it, as Jolt has it, and changes no bit of what a blow or a fall gives the
/// solid, and hardly what it gets from something that runs into it. It does hold back a blow that comes through a third
/// body, which was still at rest when the bound was set.
#[test]
fn a_cylinder_beside_a_solid_changes_nothing_else_it_meets() {
    let (slab, under) = ground();
    for shape in [(SHAPE_BOX, [0.2; 3]), (SHAPE_SPHERE, [0.2, 0.0, 0.0]), (SHAPE_CYLINDER, [0.2, 0.2, 0.0])] {
        for restitution in [0.0, 0.5, 1.0] {
            for what in ["hit", "falls", "is run into", "is swept off"] {
                let run = |beside: bool| {
                    let solids = Solids::new(3, &[(&slab, under, GROUND)]);
                    let from = if what == "falls" { 4.0 } else { 0.5 };
                    let solid = Solid { restitution, ..falling(shape.0, shape.1, at(0.0, from, 0.0)) };
                    assert_eq!(solids.put(0, &solid), Status::OK);
                    if beside {
                        let stands = at(0.0, 1.0, -0.51);
                        let cylinder = Solid {
                            shape: SHAPE_CYLINDER,
                            size: [4.0, 0.3, 0.0],
                            filter: PROP,
                            ..character(stands)
                        };
                        assert_eq!(solids.put(1, &cylinder), Status::OK);
                        assert_eq!(solids.drive(1, &stands, [0.0, 0.0, 0.0]), Status::OK);
                    }
                    // End on, or with an end that comes round. It isn't the cylinder's to push.
                    let beam = |middle| Solid {
                        mass: 100.0,
                        filter: GROUND | PROP,
                        memberships: PROP,
                        ..falling(SHAPE_BOX, [0.5, 0.1, 0.1], middle)
                    };
                    match what {
                        "hit" => assert_eq!(solids.push(0, [200.0, 0.0, 20.0], [0.0, 0.5, 0.0]), Status::OK),
                        "is run into" => {
                            assert_eq!(solids.put(2, &beam(at(-0.75, 0.5, 0.0))), Status::OK);
                            assert_eq!(solids.push(2, [900.0, 0.0, 0.0], [-0.75, 0.5, 0.0]), Status::OK);
                        }
                        "is swept off" => {
                            assert_eq!(solids.put(2, &beam(at(0.45, 0.5, -0.33))), Status::OK);
                            for (along, push) in [(-0.4, 180.0), (0.4, -180.0)] {
                                assert_eq!(
                                    solids.push(2, [0.0, 0.0, push], [0.45 + along, 0.5, -0.33]),
                                    Status::OK
                                );
                            }
                        }
                        _ => {}
                    }
                    let mut all = Vec::new();
                    // Till it has fallen, or been run into.
                    for _ in 0..if what == "falls" { 50 } else { 4 } {
                        solids.world.step();
                        all.extend(solids.moved().into_iter().filter(|moved| moved.number == 0));
                    }
                    all
                };
                let (beside, alone) = (run(true), run(false));
                let fastest = alone.iter().map(pace).fold(0.0, f32::max);
                assert!(fastest > 5.0, "{shape:?} {what}: {fastest} m/s");
                for (one, other) in beside.iter().zip(&alone) {
                    // Beside a cylinder what its own spin would add to its speed is lost.
                    let same = if what.starts_with("is") {
                        (pace(one) - pace(other)).abs() < 0.01 * pace(other)
                    } else {
                        one == other
                    };
                    assert!(same, "{shape:?} {what}, restitution {restitution}: {one:?}, alone {other:?}");
                }
            }
        }
    }
}

/// A ramp of 35 degrees isn't a wall: a crate is pushed up it.
#[test]
fn a_driven_cylinder_pushes_a_crate_up_a_ramp() {
    let (slab, under) = ground();
    let (rotation, cosine) = leaning(0.574);
    let sine = 0.574;
    // Its upper face goes up from the origin along X.
    let ramp = Held::convex(SHAPE_BOX, [5.0, 0.5, 5.0]).unwrap();
    let middle = [5.0 * cosine + 0.5 * sine, 5.0 * sine - 0.5 * cosine, 0.0].map(|along| along as f32);
    let leans = Place { rotation, ..place(middle) };
    let solids = Solids::new(2, &[(&slab, under, GROUND), (&ramp, leans, GROUND)]);
    assert_eq!(solids.put(0, &falling(SHAPE_BOX, [0.2; 3], at(-0.5, 0.2, 0.0))), Status::OK);
    settle(&solids);
    let cylinder = Solid { shape: SHAPE_CYLINDER, size: [0.8, 0.3, 0.0], ..character(at(-1.5, 0.81, 0.0)) };
    assert_eq!(solids.put(1, &cylinder), Status::OK);
    let mut from = [-1.5, 0.81];
    for _ in 0..90 {
        let way = if from[0] < 0.0 { [3.0, 0.0] } else { [3.0 * cosine, 3.0 * sine] };
        let velocity = [way[0] as f32, way[1] as f32, 0.0];
        assert_eq!(solids.drive(1, &at(from[0], from[1], 0.0), velocity), Status::OK);
        solids.world.step();
        from = [from[0] + way[0] / 60.0, from[1] + way[1] / 60.0];
    }
    let crate_ = solids.moved()[0].pose.position;
    assert!(crate_[1] > 1.2 && crate_[0] > from[0], "at {crate_:?}, pushed from {from:?}");
}

#[test]
fn groups_meet_by_the_rule_of_two() {
    let falls_to = |solid: Solid, ground_is: u32| {
        let (slab, under) = ground();
        let solids = Solids::new(1, &[(&slab, under, ground_is)]);
        assert_eq!(solids.put(0, &solid), Status::OK);
        for _ in 0..60 {
            solids.world.step();
        }
        height(&solids.moved()[0])
    };
    let crate_ = falling(SHAPE_BOX, BOX, at(0.0, 0.6, 0.0));
    let on_it = |height: f64| (height - 0.5).abs() < 0.03;
    assert!(on_it(falls_to(crate_, GROUND)));
    assert!(on_it(falls_to(Solid { filter: GROUND, ..crate_ }, GROUND | 1 << 31)));
    assert!(on_it(falls_to(Solid { memberships: 1 << 31, filter: 1 << 31, ..crate_ }, 1 << 31)));
    assert!(falls_to(Solid { filter: PROP, ..crate_ }, GROUND) < -2.0, "it filters the ground out");
    assert!(falls_to(Solid { memberships: 0, ..crate_ }, GROUND) < -2.0, "it's in no group");

    // One that lies there and stops meeting what holds it falls, and is held again as soon as it meets it.
    let solids = on_a_slab(1);
    assert_eq!(solids.put(0, &crate_), Status::OK);
    settle(&solids);
    assert_eq!(solids.set_groups(0, PROP, PROP), Status::OK);
    for _ in 0..6 {
        solids.world.step();
    }
    let sunk = height(&solids.moved()[0]);
    assert!((0.4..0.47).contains(&sunk), "{sunk}");
    assert_eq!(solids.set_groups(0, PROP, GROUND), Status::OK);
    settle(&solids);
    assert_eq!(solids.set_groups(1, PROP, PROP), Status::BAD_BODY);

    // Two props, of which one filters the other out.
    let solids = on_a_slab(2);
    assert_eq!(solids.put(0, &crate_), Status::OK);
    assert_eq!(solids.put(1, &Solid { pose: at(0.0, 2.0, 0.0), filter: GROUND, ..crate_ }), Status::OK);
    settle(&solids);
    assert!(solids.moved().iter().all(|m| on_it(height(m))));
}

/// Pushed along a floor of triangles, at a walk and at 35 m/s, where Jolt sweeps it: it goes as it does on a slab.
#[test]
fn a_solid_slides_over_seams_as_over_a_slab() {
    let slab = (floor(), place([0.0, -0.5, 0.0]));
    let corner = place([-20.0, 0.0, -20.0]);
    let grounds = [
        ("a metre mesh", (sheet(40, 1.0), place([0.0; 3]))),
        ("a fine mesh", (sheet(160, 0.25), place([0.0; 3]))),
        ("a metre field", (flat(40, 1.0), corner)),
        ("a fine field", (flat(160, 0.25), corner)),
    ];
    for (shape, size, up) in [
        (SHAPE_BOX, BOX, 0.5),
        (SHAPE_BOX, [0.8, 0.1, 0.8], 0.1),
        (SHAPE_BOX, [3.0, 0.4, 3.0], 0.4), // over 600 triangles of the fine ones at once
        (SHAPE_SPHERE, [0.3, 0.0, 0.0], 0.3),
    ] {
        for (speed, steps) in [(6.0, 150), (35.0, 50)] {
            let slide = |(ground, under): &(Held, Place)| {
                let solids = Solids::new(1, &[(ground, *under, GROUND)]);
                let start = at(-16.03, up, 0.37);
                let solid = Solid { friction: 0.02, linear_damping: 0.0, ..falling(shape, size, start) };
                assert_eq!(solids.put(0, &solid), Status::OK);
                assert_eq!(solids.push(0, [speed * 10.0, 0.0, 13.0], start.position), Status::OK);
                let mut top = 0.0_f64;
                for _ in 0..steps {
                    solids.world.step();
                    top = top.max(height(&solids.moved()[0]) - up);
                }
                (solids.moved()[0], top)
            };
            let (smooth, _) = slide(&slab);
            for (name, ground) in &grounds {
                let (end, top) = slide(ground);
                let off = (0..3)
                    .map(|i| (end.pose.position[i] - smooth.pose.position[i]).abs())
                    .fold(0.0, f64::max);
                assert!(top < 0.005 && off < 0.04, "{name}, {size:?} at {speed} m/s: {top} up and {off} off");
            }
        }
    }
}

/// A terrain is a field a cell, and what slides from one to the next doesn't catch on the seam between them.
#[test]
fn a_solid_crosses_from_field_to_field() {
    let cell = flat(16, 1.0);
    let cells: Vec<_> = [[0.0, 0.0], [-16.0, 0.0], [0.0, -16.0], [-16.0, -16.0]]
        .map(|[x, z]| (&cell, place([x, 0.0, z]), GROUND))
        .into();
    for (shape, size, up) in
        [(SHAPE_BOX, BOX, 0.5), (SHAPE_BOX, [0.8, 0.1, 0.8], 0.1), (SHAPE_SPHERE, [0.3, 0.0, 0.0], 0.3)]
    {
        for turn in 0..40_u8 {
            let speed = 4.0 + 0.9 * f32::from(turn);
            let solids = Solids::new(1, &cells);
            let start = at(-5.03, up, 0.37);
            let solid = Solid { friction: 0.02, linear_damping: 0.0, ..falling(shape, size, start) };
            assert_eq!(solids.put(0, &solid), Status::OK);
            assert_eq!(solids.push(0, [speed * 10.0, 0.0, -13.0], start.position), Status::OK);
            for _ in 0..(600.0 / speed) as u32 {
                solids.world.step();
                let hop = (height(&solids.moved()[0]) - up).abs();
                assert!(hop < 0.01, "{size:?} at {speed} m/s: {hop}");
            }
            let end = solids.moved()[0].pose.position[0];
            assert!(end > 1.0, "{size:?} at {speed} m/s is across: {end}");
        }
    }
}

/// 40 of a mesh's squares wide, the most there's room for. It meets 3,000 triangles at once.
#[test]
fn a_wide_solid_slides_over_a_fine_mesh() {
    for (size, fine, from) in
        [([2.0, 0.4, 2.0], sheet(160, 0.1), -5.03), ([0.8, 0.3, 0.8], sheet(250, 0.04), -4.03)]
    {
        let solids = Solids::new(1, &[(&fine, place([0.0; 3]), GROUND)]);
        let start = at(from, f64::from(size[1]), 0.37);
        let solid = Solid { friction: 0.02, linear_damping: 0.0, ..falling(SHAPE_BOX, size, start) };
        assert_eq!(solids.put(0, &solid), Status::OK);
        assert_eq!(solids.push(0, [80.0, 0.0, 2.0], start.position), Status::OK);
        for step in 0..60 {
            solids.world.step();
            let hop = (height(&solids.moved()[0]) - f64::from(size[1])).abs();
            assert!(hop < 0.005, "{size:?} is {hop} off after {step} steps");
        }
        assert!(solids.moved()[0].pose.position[0] > from + 7.0);
    }
}

/// A floor of many statics that lie flush is one floor to what's kicked across it, whatever they are.
#[test]
fn a_solid_slides_from_static_to_static() {
    const TILE: f32 = 2.0; // half a side
    let slab = floor();
    let tiles = [
        ("boxes", Held::convex(SHAPE_BOX, [TILE, 0.5, TILE]).unwrap(), -0.5),
        ("sheets", sheet(2, TILE), 0.0),
        ("mesh boxes", mesh_box([TILE, 0.5, TILE]), -0.5),
    ];
    let smooth = Solids::new(1, &[(&slab, place([0.0, -0.5, 0.0]), GROUND)]);
    for (name, tile, middle) in &tiles {
        let along = |i: u32| (i as f32 - 5.5) * 2.0 * TILE;
        let at_place = |i: u32| (tile, place([along(i % 12), *middle, along(i / 12)]), GROUND);
        let tiled = Solids::new(1, &(0..144).map(at_place).collect::<Vec<_>>());
        for (shape, size, up) in [
            (SHAPE_BOX, BOX, 0.5),
            (SHAPE_BOX, [0.8, 0.1, 0.8], 0.1),
            (SHAPE_CAPSULE, [0.3, 0.3, 0.0], 0.3),
            (SHAPE_SPHERE, [0.3, 0.0, 0.0], 0.3),
        ] {
            for speed in [2.0, 4.0, 8.0, 15.0] {
                let mut random = Random(41);
                for _ in 0..24 {
                    let start = at(random.between(-4.0, 4.0), up, random.between(-4.0, 4.0));
                    let turn = random.between(-1.0, 1.0);
                    let (turn, rest) = (turn as f32, (1.0 - turn * turn).sqrt() as f32);
                    let half = std::f32::consts::FRAC_1_SQRT_2;
                    let rotation = if shape == SHAPE_CAPSULE {
                        [rest * half, turn * half, -turn * half, rest * half] // on its side
                    } else {
                        [0.0, turn, 0.0, rest]
                    };
                    let pose = Pose { rotation, ..start };
                    let (x, z) = (random.between(-1.0, 1.0), random.between(-1.0, 1.0));
                    let by = speed * 10.0 / (x * x + z * z).sqrt();
                    let kick = [(x * by) as f32, 0.0, (z * by) as f32];
                    let slide = |solids: &Solids| {
                        assert_eq!(solids.put(0, &falling(shape, size, pose)), Status::OK);
                        assert_eq!(solids.push(0, kick, pose.position), Status::OK);
                        let (mut hop, mut last) = (0.0_f64, pose);
                        for _ in 0..90 {
                            solids.world.step();
                            let Some(now) = solids.moved().first().copied() else { break };
                            hop = hop.max(height(&now) - up);
                            last = now.pose;
                        }
                        assert_eq!(solids.take(0), Status::OK);
                        (hop, last.position[0] - pose.position[0], last.position[2] - pose.position[2])
                    };
                    let ((_, sx, sz), (hop, x, z)) = (slide(&smooth), slide(&tiled));
                    let off = ((x - sx) * (x - sx) + (z - sz) * (z - sz)).sqrt();
                    assert!(
                        hop < 0.01 && off < 0.2,
                        "{name}, {size:?} at {speed} m/s: {hop} up and {off} off"
                    );
                }
            }
        }
    }
}

/// Nor does it matter that it goes along the very edges of a mesh's triangles.
#[test]
fn a_ball_rolls_along_the_lines_of_a_mesh() {
    let tile = sheet(2, 2.0);
    let tiles: Vec<_> = (0..12)
        .map(|i| (&tile, place([(i % 6) as f32 * 4.0 - 2.0, 0.0, (i / 6) as f32 * 4.0]), GROUND))
        .collect();
    let solids = Solids::new(1, &tiles);
    for (radius, line) in [(0.3_f32, 0.0), (0.1, 0.0), (0.3, 2.0), (0.1, 2.0)] {
        for turn in 0..60_u8 {
            let (up, speed) = (f64::from(radius), 2.0 + 0.25 * f32::from(turn));
            let start = at(-0.7, up + 0.001, line);
            assert_eq!(solids.put(0, &falling(SHAPE_SPHERE, [radius, 0.0, 0.0], start)), Status::OK);
            assert_eq!(solids.push(0, [speed * 10.0, 0.0, 0.0], start.position), Status::OK);
            for _ in 0..60 {
                solids.world.step();
                let hop = solids.moved().first().map_or(0.0, |now| height(now) - up);
                assert!(hop < 0.015, "{radius} m along {line} at {speed} m/s: {hop} up");
            }
            assert_eq!(solids.take(0), Status::OK);
        }
    }
}

/// And what isn't one floor still stops them: a step of 5 cm, a floor's outer edge, and a thin wall that stands where two
/// tiles meet, whether it's a static of its own or belongs to a tile.
#[test]
fn a_step_an_edge_and_a_wall_on_a_seam_still_stop_a_solid() {
    let tile = Held::convex(SHAPE_BOX, [5.0, 0.5, 5.0]).unwrap();
    let thin = Held::convex(SHAPE_BOX, [0.005, 1.0, 5.0]).unwrap();
    let upright = |floor: bool| {
        let mut corners = vec![[0.0, 0.0, -5.0], [0.0, 2.0, -5.0], [0.0, 2.0, 5.0], [0.0, 0.0, 5.0]];
        let mut triangles = vec![[0, 2, 1], [0, 3, 2]];
        if floor {
            corners.extend([[10.0, 0.0, 5.0], [10.0, 0.0, -5.0]]);
            triangles.extend([[0, 3, 4], [0, 4, 5]]);
        }
        Held::mesh(&corners, &triangles).unwrap()
    };
    let (sheet_wall, room) = (upright(false), upright(true));
    let (left, right) = (place([-5.0, -0.5, 0.0]), place([5.0, -0.5, 0.0]));
    let meets = [
        ("a step of 5 cm", vec![(&tile, left, GROUND), (&tile, place([5.0, -0.45, 0.0]), GROUND)]),
        ("an outer edge", vec![(&tile, place([-5.0, -0.6, 0.0]), PROP), (&tile, right, GROUND)]),
        (
            "a wall",
            vec![(&tile, left, GROUND), (&thin, place([0.0, 1.0, 0.0]), GROUND), (&tile, right, GROUND)],
        ),
        (
            "a sheet",
            vec![(&tile, left, GROUND), (&sheet_wall, place([0.0; 3]), GROUND), (&tile, right, GROUND)],
        ),
        ("a room's wall", vec![(&tile, left, GROUND), (&room, place([0.0; 3]), GROUND)]),
    ];
    for (name, statics) in &meets {
        let solids = Solids::new(1, statics);
        for (size, speed) in
            [(BOX, 2.0), ([0.8, 0.02, 0.8], 2.0), ([0.8, 0.02, 0.8], 6.0), ([0.4, 0.002, 0.4], 6.0)]
        {
            // The edge has no ground before it: what meets it flies in, 4 cm under its top.
            let outer = *name == "an outer edge";
            let (up, z) = (f64::from(size[1]) - if outer { 0.04 } else { 0.0 }, 0.3);
            let start = at(-f64::from(size[0]) - 0.1, up, z);
            assert_eq!(solids.put(0, &falling(SHAPE_BOX, size, start)), Status::OK);
            assert_eq!(solids.push(0, [speed * 10.0, 0.0, 0.0], start.position), Status::OK);
            for step in 0..60 {
                solids.world.step();
                let Some(now) = solids.moved().first().copied() else { break };
                let front = now.pose.position[0] + f64::from(size[0]);
                let most = if size[1] < 0.01 { 0.03 } else { 0.12 };
                assert!(front < most, "{name}: {size:?} at {speed} m/s is {front} past after {step} steps");
            }
            assert_eq!(solids.take(0), Status::OK);
        }
    }
}

/// How far one that's let go falls below where it starts before it sleeps.
fn sinks(name: &str, statics: &[(&Held, Place, u32)], solid: &Solid) -> f64 {
    let solids = Solids::new(1, statics);
    assert_eq!(solids.put(0, solid), Status::OK);
    let mut low = solid.pose.position[1];
    for _ in 0..600 {
        solids.world.step();
        let Some(now) = solids.moved().first().copied() else { break };
        low = low.min(height(&now));
        if now.awake == 0 {
            return solid.pose.position[1] - low;
        }
    }
    panic!("{name}: still awake after ten seconds");
}

/// A crack between two boxes holds up what's wider, and so does one in a mesh.
#[test]
fn what_lies_over_a_crack_stays_up() {
    let tile = Held::convex(SHAPE_BOX, [5.0, 0.5, 5.0]).unwrap();
    let beside = |crack: f32| {
        [-1.0_f32, 1.0].map(|side| (&tile, place([side * (5.0 + crack / 2.0), -0.5, 0.0]), GROUND))
    };
    for crack in [0.002, 0.004, 0.006, 0.009] {
        for radius in [0.03_f32, 0.05, 0.1, 0.3] {
            let ball = falling(SHAPE_SPHERE, [radius, 0.0, 0.0], at(0.0002, f64::from(radius) + 0.001, 0.3));
            let sank = sinks("a ball", &beside(crack), &ball);
            assert!(sank < 0.002, "a ball of {radius} m sinks {sank} into a crack of {crack} m");
        }
    }
    // A cube that lands on its edge, along the crack.
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let pose = Pose { rotation: leaning(half).0, ..at(0.0, half + 2.01, 0.0) };
    let (slab, under) = ground();
    let dips = |statics: &[(&Held, Place, u32)]| {
        let solids = Solids::new(1, statics);
        assert_eq!(solids.put(0, &falling(SHAPE_BOX, BOX, pose)), Status::OK);
        assert_eq!(solids.push(0, [0.0, -200.0, 0.0], pose.position), Status::OK);
        let dip = |_| {
            solids.world.step();
            half - height(&solids.moved()[0])
        };
        (0..20).map(dip).fold(0.0, f64::max)
    };
    let (crack, whole) = (dips(&beside(0.005)), dips(&[(&slab, under, GROUND)]));
    assert!(crack < whole + 0.01, "a cube on its edge dips {crack} into a crack, and {whole} into a slab");

    let (left, right) = (-0.000_75, 0.000_75); // nearer than the two rays reach
    let corners = [left, right].map(|x| {
        let far = x * 1000.0;
        [[far, 0.0, 5.0], [x, 0.0, 5.0], [x, 0.0, -5.0], [far, 0.0, -5.0]]
    });
    let cracked = Held::mesh(corners.as_flattened(), &[[0, 1, 2], [0, 2, 3], [5, 4, 7], [5, 7, 6]]).unwrap();
    for radius in [0.01_f32, 0.02] {
        let ball = falling(SHAPE_SPHERE, [radius, 0.0, 0.0], at(0.0002, f64::from(radius) + 0.001, 0.3));
        let sank = sinks("a ball", &[(&cracked, place([0.0; 3]), GROUND)], &ball);
        assert!(sank < 0.002, "a ball of {radius} m sinks {sank} into a crack in a mesh");
    }
}

/// The crest where two slabs meet at an angle holds up what lies over it.
#[test]
fn what_lies_over_a_crest_stays_up() {
    let slab = Held::convex(SHAPE_BOX, [4.0, 0.5, 4.0]).unwrap();
    // The sines of 8 and 12.6 degrees, and of 5 and 25; and of the angle between, where the plank lies.
    for (size, [left, right], middle) in [
        ([1.5, 0.1, 0.5], [0.139_17, 0.218_14], 0.178_80),
        ([0.75, 0.03, 0.2], [0.087_16, 0.422_62], 0.258_82),
    ] {
        let sloping = |sine: f64, side: f64| {
            let (rotation, cosine) = leaning(-sine);
            let (x, y) = (side * 4.0 * cosine - 0.5 * sine, -side * 4.0 * sine - 0.5 * cosine);
            (&slab, Place { position: [x as f32, y as f32, 0.0], rotation }, GROUND)
        };
        let (rotation, cosine) = leaning(-middle);
        let up = f64::from(size[1]) + 0.003;
        let plank = falling(SHAPE_BOX, size, Pose { rotation, ..at(up * middle, up * cosine, 0.0) });
        let sank = sinks("a plank", &[sloping(left, -1.0), sloping(right, 1.0)], &plank);
        assert!(sank < 0.01, "{size:?} sinks {sank} onto the crest");
    }
}

/// A ball that creeps down a ramp is held up by the box that it leaves until it's on the next.
#[test]
fn a_slow_ball_does_not_dip_where_a_ramp_goes_on() {
    let tile = Held::convex(SHAPE_BOX, [1.0, 0.5, 4.0]).unwrap();
    let sine = 0.087_16; // of 5 degrees
    let (rotation, cosine) = leaning(-sine);
    // From along the ramp and over it.
    let on = |x: f64, up: f64| [x * cosine + up * sine, up * cosine - x * sine, 0.0];
    let ramp = [-3.0, -1.0, 1.0, 3.0]
        .map(|x| (&tile, Place { position: on(x, -0.5).map(|v| v as f32), rotation }, GROUND));
    let solids = Solids::new(1, &ramp);
    for from in 0..20_u8 {
        let pose = Pose { position: on(f64::from(from) * 0.02 - 0.3, 0.301), rotation: UPRIGHT };
        let ball = falling(SHAPE_SPHERE, [0.3, 0.0, 0.0], pose);
        let slow = Solid { linear_damping: 5.0, angular_damping: 50.0, ..ball };
        assert_eq!(solids.put(0, &slow), Status::OK);
        for step in 0..200 {
            solids.world.step();
            let Some([x, y, _]) = solids.moved().first().map(|now| now.pose.position) else { break };
            let up = x * sine + y * cosine;
            assert!(up > 0.295, "from {from}, {up} over the ramp after {step} steps");
        }
        assert_eq!(solids.take(0), Status::OK);
    }
}

/// A sill 3 cm high stops a plate on a seam as it does elsewhere, however thin it is.
#[test]
fn a_sill_on_a_seam_stops_a_plate() {
    let tile = Held::convex(SHAPE_BOX, [5.0, 0.5, 5.0]).unwrap();
    let tiles = [-5.0, 5.0].map(|x| (&tile, place([x, -0.5, 0.0]), GROUND));
    let (slab, under) = ground();
    let boxed = |thick: f32| {
        let shape = Held::convex(SHAPE_BOX, [thick / 2.0, 0.015, 4.0]).unwrap();
        (shape, place([thick / 2.0, 0.015, 0.0]))
    };
    let corners = [[0.0, 0.0, -4.0], [0.0, 0.0, 4.0], [0.0, 0.03, 4.0], [0.0, 0.03, -4.0]];
    let sheet = Held::mesh(&corners, &[[0, 1, 2], [0, 2, 3]]).unwrap();
    let sills = [
        ("5 mm", boxed(0.005)),
        ("1 cm", boxed(0.01)),
        ("3 cm", boxed(0.03)),
        ("a sheet", (sheet, place([0.0; 3]))),
    ];
    for (name, (sill, stands)) in &sills {
        let sill = (sill, *stands, GROUND);
        let passed = |statics: &[(&Held, Place, u32)]| {
            let solids = Solids::new(1, statics);
            let mut random = Random(31);
            let pass = |_: &u32| {
                let turn = random.between(-1.0, 1.0);
                let mut pose = at(random.between(-2.3, -2.0), 0.051, random.between(-1.0, 1.0));
                pose.rotation = [0.0, turn as f32, 0.0, (1.0 - turn * turn).sqrt() as f32];
                assert_eq!(solids.put(0, &falling(SHAPE_BOX, [0.4, 0.05, 0.4], pose)), Status::OK);
                assert_eq!(solids.push(0, [100.0, 0.0, 0.0], pose.position), Status::OK);
                let mut end = 0.0;
                for _ in 0..120 {
                    solids.world.step();
                    end = solids.moved().first().map_or(end, |now| now.pose.position[0]);
                }
                assert_eq!(solids.take(0), Status::OK);
                end > 0.05
            };
            (0..60).filter(pass).count()
        };
        let (on, off) = (passed(&[tiles[0], tiles[1], sill]), passed(&[(&slab, under, GROUND), sill]));
        assert!(on <= off + 3, "{name}: {on} of 60 pass it on a seam and {off} on a slab");
    }
}

/// A beam that a fast fall leaves deep in a floor of boxes comes out of it.
#[test]
fn a_beam_thrown_at_a_floor_of_boxes_ends_on_it() {
    let tile = Held::convex(SHAPE_BOX, BOX).unwrap();
    let along = |i: u32| i as f32 - 7.5;
    let tiles: Vec<_> =
        (0..256).map(|i| (&tile, place([along(i / 16), -0.5, along(i % 16)]), GROUND)).collect();
    let solids = Solids::new(1, &tiles);
    for (size, position, rotation, velocity) in [
        (
            [1.0769, 0.1177, 0.2154],
            [-1.7200, 1.0055, 0.7387],
            [-0.3842, -0.1589, -0.2799, 0.8653],
            [-1.855, -29.354, -7.674],
        ),
        (
            [1.0966, 0.1197, 0.2193],
            [-1.7398, 1.1925, -0.4440],
            [0.5503, 0.0023, 0.4487, -0.7042],
            [14.020, -56.450, -13.664],
        ),
        (
            [1.3357, 0.1436, 0.2671],
            [1.1664, 0.9102, -0.1619],
            [0.0782, 0.6473, 0.7578, -0.0262],
            [15.712, -50.134, -7.835],
        ),
        (
            [1.1775, 0.1277, 0.2355],
            [1.2082, 1.8197, 0.0519],
            [0.7209, -0.2789, -0.0494, 0.6325],
            [-8.159, -35.060, 9.363],
        ),
    ] {
        let beam = falling(SHAPE_BOX, size, Pose { position, rotation });
        assert_eq!(solids.put(0, &beam), Status::OK);
        assert_eq!(solids.push(0, velocity.map(|v: f32| v * beam.mass), position), Status::OK);
        let mut end = beam.pose;
        for _ in 0..240 {
            solids.world.step();
            end = solids.moved().first().map_or(end, |now| now.pose);
        }
        let [x, y, z, w] = end.rotation;
        let up = [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)];
        let reach: f32 = up.iter().zip(size).map(|(up, half)| up.abs() * half).sum();
        let under = end.position[1] - f64::from(reach);
        assert!(under > -0.05, "{size:?} ends {under} in the floor");
        assert_eq!(solids.take(0), Status::OK);
    }
}

/// A plank that leans on a kerb lies still, on a mesh as on a box.
#[test]
fn a_plank_on_a_kerb_lies_still() {
    let (slab, under) = ground();
    for (long, thick, high) in [(2.0, 0.05, 0.25), (3.0, 0.1, 0.3), (2.0, 0.03, 0.15), (1.0, 0.03, 0.12)] {
        let size = [1.0, high as f32 / 2.0, 3.0];
        for kerb in [Held::convex(SHAPE_BOX, size).unwrap(), mesh_box(size)] {
            let beside = place([1.0, high as f32 / 2.0, 0.0]);
            let solids = Solids::new(1, &[(&slab, under, GROUND), (&kerb, beside, GROUND)]);
            for share in [0.05, 0.27, 0.54, 0.81] {
                // Its lower end is on the ground, and it passes over the kerb's edge, which is over the origin.
                let before = share * long;
                let sine: f64 = high / (long + before);
                let (rotation, cosine) = leaning(sine);
                let over = thick + 0.005;
                let mut pose = at(-before * cosine - over * sine, high - before * sine + over * cosine, 0.0);
                pose.rotation = rotation;
                let plank = falling(SHAPE_BOX, [long as f32, thick as f32, 0.4], pose);
                assert_eq!(solids.put(0, &plank), Status::OK);
                for step in 0..300 {
                    solids.world.step();
                    let Some(now) = solids.moved().first().copied() else { break };
                    let off =
                        (0..3).map(|i| (now.pose.position[i] - pose.position[i]).abs()).fold(0.0, f64::max);
                    assert!(off < 0.03, "{long} m on {high} m, {before} before it: {off} off at {step}");
                }
                assert_eq!(solids.take(0), Status::OK);
            }
        }
    }
}

/// Jolt turns a body before it sweeps it. A barrel or a plate that lands on one end at 60 m/s turns the other through a
/// sheet in one step, and its middle would follow.
#[test]
fn what_lands_on_one_end_does_not_turn_through_a_sheet() {
    let corner = place([-80.0, 0.0, -80.0]);
    for (ground, under) in [(sheet(16, 10.0), place([0.0; 3])), (flat(32, 5.0), corner)] {
        let solids = Solids::new(1, &[(&ground, under, GROUND)]);
        let mut random = Random(5);
        for turn in 0..400 {
            let (shape, size) = [(SHAPE_CAPSULE, [0.2, 0.1, 0.0]), (SHAPE_BOX, [0.5, 0.05, 0.5])][turn % 2];
            let mut pose = at(random.between(-6.0, 6.0), random.between(0.8, 2.8), random.between(-6.0, 6.0));
            pose.rotation = random.rotation();
            assert_eq!(solids.put(0, &falling(shape, size, pose)), Status::OK);
            assert_eq!(solids.push(0, [0.0, -600.0, 0.0], pose.position), Status::OK);
            for step in 0..120 {
                solids.world.step();
                let low = solids.moved().first().map_or(1.0, height);
                assert!(low > 0.0, "{size:?} from {pose:?} is at {low} after {step} steps");
            }
            assert_eq!(solids.take(0), Status::OK);
        }
    }
}

/// Jolt's trees have room for a few bodies between two steps, and end the process past it.
#[test]
fn any_number_come_and_go_without_a_step() {
    let solids = on_a_slab(3);
    for turn in 0..20_000_u32 {
        let number = turn % 3;
        assert_eq!(solids.take(number) == Status::OK, turn >= 3);
        assert_eq!(
            solids.put(number, &falling(SHAPE_BOX, BOX, at(f64::from(turn % 7), 0.5, 0.0))),
            Status::OK
        );
        if turn % 11 == 0 {
            let (slab, under) = ground();
            assert_eq!(solids.set_static(0, (&slab, under, GROUND)), Status::OK);
        }
    }
    settle(&solids);
}

#[test]
fn what_is_wrong_is_refused_and_changes_nothing() {
    let (slab, under) = ground();
    let statics = [(&slab, under, GROUND)];
    let refused = |config: &WorldConfig, count| Solids::try_new(config, &falling_only(count), &statics).err();
    assert_eq!(refused(&config(2), 2), Some(Status::WORLD_FULL), "two and the ground don't fit two");
    assert_eq!(refused(&config(2), 0), Some(Status::INVALID_VALUE));
    let nowhere = [(&slab, place([f32::NAN; 3]), GROUND)];
    assert_eq!(Solids::try_new(&config(2), &falling_only(1), &nowhere).err(), Some(Status::INVALID_VALUE));

    // Solids, a figure and a world's own bodies keep to themselves.
    let plain = World::try_new(&config(4)).unwrap();
    // SAFETY: a room, and a null pointer to no statics is allowed.
    let create = |world: &World| unsafe { sj_solids_create(world.0, &falling_only(1), ptr::null(), 0) };
    // SAFETY: takes no pointer.
    assert_eq!(unsafe { sj_solids_take(plain.0, 0) }, Status::NO_SOLIDS);
    let own = plain.add(&body(SHAPE_BOX, BOX, MOTION_STATIC, at(0.0, 0.0, 0.0)));
    assert!(own.is_ok());
    assert_eq!(create(&plain), Status::WORLD_FULL);
    let solids = Solids::new(2, &statics);
    assert_eq!(create(&solids.world), Status::WORLD_FULL);
    let one_more = body(SHAPE_BOX, BOX, MOTION_STATIC, at(0.0, 0.0, 0.0));
    assert_eq!(solids.world.add(&one_more), Err(Status::WORLD_FULL));
    // SAFETY: an empty ground may be null.
    assert_eq!(unsafe { sj_figure_ground(solids.world.0, ptr::null(), 0) }, Status::NO_FIGURE);

    let good = falling(SHAPE_BOX, BOX, at(0.0, 0.5, 0.0));
    let walker = character(at(5.0, 0.9, 0.0));
    assert_eq!(solids.put(0, &good), Status::OK);
    // SAFETY: a `Solid`, valid for the call.
    let check = |solid: &Solid| unsafe { sj_solid_check(solid) };
    assert_eq!([&good, &walker].map(check), [Status::OK; 2]);
    let before = solids.world.state();
    for bad in [
        Solid { motion: MOTION_STATIC, ..good },
        Solid { motion: 3, ..good },
        Solid { shape: 3, ..good },
        Solid { size: [0.5, 0.5, 0.0], ..good },
        Solid { shape: SHAPE_CYLINDER, size: [0.5; 3], ..good },
        Solid { shape: SHAPE_CYLINDER, size: [0.5, 0.0, 0.0], ..good },
        Solid { size: [0.5, 0.5, 100.1], ..good },
        Solid { size: [1.0e-3; 3], mass: 0.5, ..good }, // too small for Jolt to turn
        Solid { mass: 0.0, ..good },
        Solid { mass: f32::NAN, ..good },
        Solid { mass: 0.09, ..good },
        Solid { mass: 1.0e7, ..good },
        Solid { mass: 1.0, ..walker },
        Solid { friction: -0.1, ..good },
        Solid { restitution: 1.1, ..good },
        Solid { linear_damping: f32::INFINITY, ..good },
        Solid { angular_damping: -1.0, ..good },
        Solid { pose: at(2.0e6, 0.0, 0.0), ..good },
        Solid { pose: Pose { rotation: [0.0; 4], ..good.pose }, ..good },
    ] {
        assert_eq!(solids.put(1, &bad), Status::INVALID_VALUE, "{bad:?}");
        assert_eq!(check(&bad), Status::INVALID_VALUE, "{bad:?}");
    }
    assert_eq!(solids.put(0, &good), Status::TAKEN);
    assert_eq!(solids.put(2, &good), Status::BAD_BODY, "there's room for two");
    assert_eq!(solids.put(u32::MAX, &good), Status::BAD_BODY);
    assert_eq!(solids.take(1), Status::BAD_BODY);
    assert_eq!(solids.push(0, [f32::NAN, 0.0, 0.0], [0.0; 3]), Status::INVALID_VALUE);
    assert_eq!(solids.push(0, [1.0; 3], [f64::INFINITY, 0.0, 0.0]), Status::INVALID_VALUE);
    assert_eq!(solids.set_static(1, statics[0]), Status::BAD_BODY);
    assert_eq!(solids.set_static(0, nowhere[0]), Status::INVALID_VALUE);
    assert!(solids.world.state() == before);

    assert_eq!(solids.put(1, &walker), Status::OK);
    let before = solids.world.state();
    assert_eq!(solids.drive(1, &at(f64::NAN, 0.0, 0.0), [0.0; 3]), Status::INVALID_VALUE);
    assert_eq!(solids.drive(1, &walker.pose, [501.0, 0.0, 0.0]), Status::INVALID_VALUE);
    assert_eq!(solids.drive(0, &walker.pose, [0.0; 3]), Status::BAD_BODY, "it falls");
    assert_eq!(solids.push(1, [1.0; 3], [0.0; 3]), Status::BAD_BODY, "it doesn't");
    assert!(solids.world.state() == before);

    let mut short = [Moved::default(); 1];
    let mut count = 7;
    let (world, room) = (solids.world.0, short.as_mut_ptr());
    // SAFETY: each pointer is null or to its type, valid for the call, the room as long as its capacity says.
    unsafe {
        assert_eq!(sj_solids_moved(world, room, 1, &mut count), Status::BUFFER_TOO_SMALL);
        assert_eq!((count, short[0]), (7, Moved::default()));
        assert_eq!(sj_solids_moved(world, ptr::null_mut(), 2, &mut count), Status::NULL_POINTER);
        assert_eq!(sj_solids_put(world, 1, ptr::null()), Status::NULL_POINTER);
        assert_eq!(sj_solids_push(world, 0, ptr::null(), [0.0; 3].as_ptr()), Status::NULL_POINTER);
        assert_eq!(sj_solids_drive(world, 1, &walker.pose, ptr::null()), Status::NULL_POINTER);
        assert_eq!(sj_solids_static(world, 0, ptr::null()), Status::NULL_POINTER);
        assert_eq!(sj_solids_create(world, &falling_only(1), ptr::null(), 1), Status::NULL_POINTER);
        assert_eq!(sj_solids_create(world, ptr::null(), ptr::null(), 0), Status::NULL_POINTER);
    }
}

/// A world's bytes tell what its solids are made of, where Jolt's own state doesn't.
#[test]
fn a_solid_shows_in_the_bytes() {
    let state = |solid: &Solid| {
        let solids = on_a_slab(2);
        assert_eq!(solids.put(0, solid), Status::OK);
        solids.world.step();
        solids.world.state()
    };
    let base = falling(SHAPE_BOX, BOX, at(0.0, 5.0, 0.0));
    assert_eq!(state(&base), state(&base));
    assert_ne!(state(&base), state(&Solid { filter: GROUND, ..base }));
    assert_ne!(state(&base), state(&Solid { mass: 11.0, ..base }));
    assert_ne!(state(&base), state(&Solid { friction: 0.6, ..base }));
}

#[test]
fn a_world_of_solids_gives_everything_back() {
    common::start();
    let run = || {
        let solids = on_a_slab(30);
        heap(&solids, 0..30);
        let shelf = Held::convex(SHAPE_BOX, BOX).unwrap();
        assert_eq!(solids.set_static(0, (&shelf, place([0.0; 3]), GROUND)), Status::OK);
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
