//! Solids come and go by their numbers, meet what their groups say, and slide over triangles as over one surface.

mod common;

use std::ptr;

use common::solids::*;
use common::{Held, Random, World, at, body, memory};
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
                let cosine = (1.0 - sine * sine).sqrt();
                let half = ((1.0 + cosine) / 2.0).sqrt();
                let over = thick + 0.005;
                let mut pose = at(-before * cosine - over * sine, high - before * sine + over * cosine, 0.0);
                pose.rotation = [0.0, 0.0, (sine / (2.0 * half)) as f32, half as f32];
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
    let refused = |config: &WorldConfig, count| Solids::try_new(config, count, &statics).err();
    assert_eq!(refused(&config(2), 2), Some(Status::WORLD_FULL), "two and the ground don't fit two");
    assert_eq!(refused(&config(2), 0), Some(Status::INVALID_VALUE));
    let nowhere = [(&slab, place([f32::NAN; 3]), GROUND)];
    assert_eq!(Solids::try_new(&config(2), 1, &nowhere).err(), Some(Status::INVALID_VALUE));

    // Solids, a figure and a world's own bodies keep to themselves.
    let plain = World::try_new(&config(4)).unwrap();
    // SAFETY: a null pointer to no statics is allowed.
    let create = |world: &World| unsafe { sj_solids_create(world.0, 1, ptr::null(), 0) };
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
    let before = solids.world.state();
    for bad in [
        Solid { motion: MOTION_STATIC, ..good },
        Solid { motion: 3, ..good },
        Solid { shape: 3, ..good },
        Solid { size: [0.5, 0.5, 0.0], ..good },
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
        assert_eq!(sj_solids_create(world, 1, ptr::null(), 1), Status::NULL_POINTER);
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
