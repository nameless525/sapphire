//! A figure of several people: its room, its empty places, its led parts, and what it does whoever else is there.

#[path = "common/people.rs"]
mod people;

use std::iter::{empty, once};

use glam::{Quat, Vec3};
use people::{Crowd, FLOOR, JOINTS, PERSON, step};
use sapphire_math::det::{quat_angle_between, quat_from_axis_angle, quat_mul, quat_rotate};
use sapphire_physics::dynamics::{
    Figure, FigureDesc, FigureError, FigureRoom, FigureStep, GroundPiece, Joint, JointLimit, Led, MAX_JOINTS,
    MAX_PARTS, Met, Part, PartState, Push, REACH,
};
use sapphire_physics::{Shape, SolverCounts};

/// Parts of a person. The other hand is 3 on, and so is the other foot.
const PELVIS: usize = 0;
const CHEST: usize = 3;
const HAND: usize = 8;
const FOOT: usize = 14;

const WIDE: FigureRoom =
    FigureRoom { parts: MAX_PARTS, joints: MAX_JOINTS, limbs: 0, pairs: 2048, contacts: 1024 };

/// People in `seats`, thrown together from all sides, to fall in a heap.
fn heap(places: usize, seats: &[usize]) -> Crowd {
    let mut crowd = Crowd::new(places, 0);
    for &seat in seats {
        let around = quat_from_axis_angle(Vec3::Y, 2.1 * seat as f32);
        let out = quat_rotate(around, Vec3::Z);
        let lean = quat_from_axis_angle(Vec3::X, 0.2 * seat as f32 - 0.3);
        let turn = quat_mul(around, lean);
        crowd.sit(seat, out * 0.45 + Vec3::Y * (0.1 + 0.05 * seat as f32), turn, out * -1.5);
    }
    crowd
}

/// A figure in `room` on the floor, as `crowd` begins.
fn made(room: FigureRoom, crowd: &Crowd) -> Figure {
    let mut figure = Figure::with_room(room, &crowd.desc(), &crowd.rest).unwrap();
    figure.set_ground([FLOOR].into_iter()).unwrap();
    figure.start(&crowd.desc(), &crowd.states).unwrap();
    figure
}

/// All the states of `steps` steps, and who pushed whom.
fn told(figure: &mut Figure, crowd: &Crowd, steps: usize) -> Vec<(Vec<PartState>, Vec<Push>)> {
    let mut states = crowd.states.clone();
    let mut step_on = || {
        let mut pushes = Vec::new();
        let work = figure.step(&step(&[]), &mut states, Some(&mut pushes)).unwrap();
        assert!(!work.overflowed && work.memory_used <= work.memory, "{work:?}");
        (states.clone(), pushes)
    };
    (0..steps).map(|_| step_on()).collect()
}

/// The states alone.
fn played(figure: &mut Figure, crowd: &Crowd, steps: usize) -> Vec<Vec<PartState>> {
    told(figure, crowd, steps).into_iter().map(|(states, _)| states).collect()
}

#[test]
fn a_figure_in_a_larger_room_moves_the_same_to_the_bit() {
    let crowd = heap(3, &[0, 1, 2]);
    let own = FigureRoom::of(&crowd.desc());
    let first = told(&mut made(own, &crowd), &crowd, 300);
    let is_other = |push: &Push| matches!(push.met, Met::Part(other) if other / PERSON != push.part / PERSON);
    assert!(first.iter().flat_map(|(_, pushes)| pushes).any(is_other), "nobody met anybody");
    for room in [WIDE, FigureRoom { parts: own.parts + 1, ..own }, FigureRoom { contacts: 2048, ..own }] {
        assert!(told(&mut made(room, &crowd), &crowd, 300) == first, "in {room:?}");
    }
}

/// An empty seat before, between and after the others is as if its person were far away: the others keep their numbers.
#[test]
fn an_empty_place_changes_nothing() {
    for empty in 0..3 {
        let others: Vec<usize> = (0..3).filter(|&seat| seat != empty).collect();
        let without = heap(3, &others);
        let mut with = heap(3, &others);
        with.sit(empty, Vec3::new(300.0, 1.0, 0.0), Quat::IDENTITY, Vec3::ZERO);
        let first = played(&mut made(WIDE, &without), &without, 240);
        let second = played(&mut made(WIDE, &with), &with, 240);
        for (step, (a, b)) in first.iter().zip(&second).enumerate() {
            for part in others.iter().flat_map(|seat| seat * PERSON..(seat + 1) * PERSON) {
                assert_eq!(a[part], b[part], "part {part} at step {step}, seat {empty} empty");
            }
            let left = &a[empty * PERSON..][..PERSON];
            assert!(
                left == &without.states[empty * PERSON..][..PERSON],
                "an empty place's state was written"
            );
        }
        if empty == 2 {
            let two = heap(2, &others);
            let short = played(&mut made(WIDE, &two), &two, 240);
            assert!(short.iter().zip(&first).all(|(a, b)| a[..] == b[..2 * PERSON]), "with no third seat");
        }
    }
}

#[test]
fn parts_past_its_room_are_refused_and_nothing_moves() {
    let ball = Part { shape: Shape::Sphere { radius: 0.1 }.into(), mass: 1.0, inertia: Vec3::splat(0.004) };
    let parts = vec![Some(ball); MAX_PARTS + 1];
    let at = |number: usize| PartState { position: Vec3::X * number as f32, ..PartState::default() };
    let states: Vec<PartState> = (0..=MAX_PARTS).map(at).collect();
    let crowd = heap(1, &[0]);
    let desc = |count: usize| FigureDesc { parts: &parts[..count], joints: &[], ..crowd.desc() };
    let refused = |room: FigureRoom, count: usize| {
        Figure::with_room(room, &desc(count), &states[..count]).err() == Some(FigureError::Invalid)
    };
    assert!(!refused(WIDE, MAX_PARTS));
    assert!(refused(WIDE, MAX_PARTS + 1));
    assert!(refused(FigureRoom { parts: MAX_PARTS + 1, ..WIDE }, 1));
    assert!(refused(FigureRoom { joints: MAX_JOINTS + 1, ..WIDE }, 1));
    assert!(refused(FigureRoom { parts: 5, ..WIDE }, 6));
    assert!(refused(FigureRoom { parts: 0, ..WIDE }, 0));

    // The same figure twice. One is asked for what it can't do before every step.
    let room = FigureRoom::of(&crowd.desc());
    let first = played(&mut made(room, &crowd), &crowd, 60);
    let mut figure = made(room, &crowd);
    let mut states_now = crowd.states.clone();
    let mut fewer = heap(1, &[0]);
    fewer.parts[HAND] = None;
    let mut loose = heap(1, &[0]);
    loose.joints[0] = None;
    for expected in &first {
        let more = desc(PERSON + 1);
        assert_eq!(figure.start(&more, &states[..=PERSON]), Err(FigureError::Invalid), "past its room");
        assert_eq!(
            figure.start(&fewer.desc(), &fewer.states),
            Err(FigureError::Invalid),
            "a joint to nobody"
        );
        assert_eq!(figure.start(&loose.desc(), &loose.states), Err(FigureError::Invalid), "a joint less");
        assert_eq!(figure.set_joints(&loose.joints), Err(FigureError::Invalid), "a joint less");
        figure.step(&step(&[]), &mut states_now, None).unwrap();
        assert!(states_now == *expected);
    }
}

/// Any part may be led, more than one at a time, and somebody thrown against it doesn't move it. Let go, it falls.
#[test]
fn led_parts_go_where_they_are_told_whoever_pushes() {
    let crowd = heap(2, &[0, 1]);
    let mut figure = made(WIDE, &crowd);
    let mut states = crowd.states.clone();
    let parts = [HAND, FOOT, PERSON + CHEST];
    let place = |part: usize, step: usize| Led {
        part,
        position: crowd.states[part].position + Vec3::new(0.0, 0.3, 0.1) * (step as f32 / 120.0),
        rotation: crowd.states[part].rotation,
    };
    let mut others = 0.0_f32;
    for number in 1..=120 {
        let led = parts.map(|part| place(part, number));
        let before = states[PELVIS];
        figure.step(&step(&led), &mut states, None).unwrap();
        for Led { part, position, rotation } in led {
            let off = states[part].position.distance(position);
            assert!(off < 1e-4, "part {part} is {off} m from where it's led at step {number}");
            assert!(quat_angle_between(states[part].rotation, rotation) < 1e-3);
        }
        others = others.max((states[PELVIS].velocity - before.velocity).length());
    }
    assert!(others > 0.1, "nobody was pushed");
    let held = states[PERSON + CHEST].position.y;
    for _ in 0..60 {
        figure.step(&step(&[]), &mut states, None).unwrap();
    }
    assert!(states[PERSON + CHEST].position.y < held - 0.3, "it doesn't fall");

    let refused = |figure: &mut Figure, led: &[Led]| {
        let mut states = states.clone();
        assert_eq!(figure.step(&step(led), &mut states, None), Err(FigureError::Invalid), "{led:?}");
    };
    let one = place(HAND, 1);
    refused(&mut figure, &[one, one]);
    refused(&mut figure, &[place(FOOT, 1), one]);
    refused(&mut figure, &[Led { part: 2 * PERSON, ..one }]);
    refused(&mut figure, &[Led { part: usize::MAX, ..one }]);
    refused(&mut figure, &[Led { position: Vec3::NAN, ..one }]);
    let mut alone = heap(2, &[0]);
    alone.parts[PERSON..][..PERSON].fill(None);
    alone.joints[JOINTS..][..JOINTS].fill(None);
    refused(&mut made(WIDE, &alone), &[Led { part: PERSON, ..one }]);
}

/// Who never meets is told by everybody's own pose, set apart from the others', and not by where they begin.
#[test]
fn two_people_who_begin_in_an_embrace_still_meet() {
    let mut crowd = Crowd::new(2, 0);
    let around = quat_from_axis_angle(Vec3::Y, std::f32::consts::PI);
    crowd.sit(0, Vec3::ZERO, Quat::IDENTITY, Vec3::Z * 0.5);
    crowd.sit(1, Vec3::Z * 0.17, around, Vec3::Z * -0.5);
    let mut figure = Figure::with_room(WIDE, &crowd.desc(), &crowd.rest).unwrap();
    figure.start(&crowd.desc(), &crowd.states).unwrap();
    let mut states = crowd.states.clone();
    for _ in 0..60 {
        figure.step(&FigureStep { gravity: Vec3::ZERO, ..step(&[]) }, &mut states, None).unwrap();
    }
    let apart = states[PERSON + CHEST].position.z - states[CHEST].position.z;
    assert!(apart > 0.19, "their chests are {apart} m apart, and 0.2 m deep between them");
}

/// A group is one job, and a thread more or less is nothing to it.
#[test]
fn groups_step_the_same_alone_and_side_by_side() {
    let crowds = [heap(3, &[0, 1, 2]), heap(3, &[0, 2]), heap(2, &[0, 1]), heap(4, &[1, 2, 3])];
    let alone: Vec<_> = crowds.iter().map(|crowd| played(&mut made(WIDE, crowd), crowd, 240)).collect();
    let together: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> =
            crowds.iter().map(|crowd| scope.spawn(|| played(&mut made(WIDE, crowd), crowd, 240))).collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    });
    assert!(alone == together);
}

/// Two boxes 0.2 m wide with nothing to hold them, their middles `apart` along X, the first in the way of the second, which
/// comes at `speed`.
fn boxes(apart: f32, speed: f32) -> Crowd {
    let ball = Part {
        shape: Shape::Box { half_extents: Vec3::splat(0.1) }.into(),
        mass: 1.0,
        inertia: Vec3::splat(0.007),
    };
    let mut crowd = Crowd::new(0, 0);
    crowd.parts = vec![Some(ball); 2];
    let at = |x: f32, speed: f32| PartState {
        position: Vec3::X * x,
        velocity: Vec3::X * speed,
        ..PartState::default()
    };
    crowd.rest = vec![at(0.0, 0.0), at(10.0, 0.0)];
    crowd.states = vec![at(0.0, 0.0), at(apart, -speed)];
    crowd
}

fn adrift() -> FigureStep<'static> {
    FigureStep { gravity: Vec3::ZERO, ..step(&[]) }
}

/// How far `joint`'s two anchors are from each other.
fn gap(joint: &Joint, states: &[PartState]) -> f32 {
    let [a, b] = [(joint.parent, 0), (joint.child, 1)]
        .map(|(part, side)| states[part].position + quat_rotate(states[part].rotation, joint.anchor[side]));
    a.distance(b)
}

/// Takes a little speed from everybody, so that they come to rest.
fn damp(states: &mut [PartState]) {
    for state in states {
        state.velocity *= 0.99;
        state.spin *= 0.98;
    }
}

/// Somebody hangs from another's hand, whose arm is loose and who is led but for it. A third who sits between them is there,
/// goes, comes again and is led as a ghost, and the two move to the bit as if there had never been one. When the origin
/// moves, their grip holds.
#[test]
fn a_loaded_grip_opens_no_further_when_a_third_person_joins() {
    const THIRD: usize = PERSON;
    const HANGS: usize = 2 * PERSON;
    let mut two = Crowd::new(3, 1);
    two.sit(0, Vec3::Y * 3.0, Quat::IDENTITY, Vec3::ZERO);
    two.sit(2, Vec3::new(0.44, 3.0, 0.0), Quat::IDENTITY, Vec3::ZERO);
    let grip = Joint {
        parent: HAND,
        child: HANGS + HAND + 3,
        anchor: [Vec3::NEG_Y * 0.05; 2],
        axis: [Vec3::Y; 2],
        reference: [Vec3::X; 2],
        limit: JointLimit::Ball { swing: [-3.0, 3.0, -3.0, 3.0], twist: [-3.0, 3.0] },
    };
    *two.joints.last_mut().unwrap() = Some(grip);
    let mut three = two.clone();
    three.sit(1, Vec3::new(5.0, 1.0, 0.0), Quat::IDENTITY, Vec3::ZERO);
    let nobody = vec![None; 3 * PERSON];
    let mut third = nobody.clone();
    (THIRD..HANGS).for_each(|part| third[part] = Some(three.states[part]));

    let hold = |part: usize, by: Vec3| Led {
        part,
        position: three.states[part].position + by,
        rotation: three.states[part].rotation,
    };
    let stands = |by: Vec3| (0..HAND - 2).chain(HAND + 1..PERSON).map(move |part| hold(part, by));
    let play = |with_a_third: bool| {
        let mut figure = made(WIDE, if with_a_third { &three } else { &two });
        let mut states = three.states.clone();
        let mut all = Vec::new();
        for number in 0..840 {
            let mut led: Vec<Led> = stands(Vec3::ZERO).collect();
            match number {
                120 | 540 if with_a_third => figure.change(&two.desc(), &two.rest, &nobody).unwrap(),
                480 | 600 if with_a_third => figure.change(&three.desc(), &three.rest, &third).unwrap(),
                660.. if with_a_third => led.extend((THIRD..HANGS).map(|part| hold(part, Vec3::ZERO))),
                _ => {}
            }
            damp(&mut states);
            figure.step(&step(&led), &mut states, None).unwrap();
            all.push([&states[..THIRD], &states[HANGS..]].concat());
            // By then the swinging has died down.
            assert!(number < 360 || gap(&grip, &states) < 0.01, "it's torn at step {number}");
        }
        (figure, states, all)
    };
    let (mut figure, mut states, alone) = play(false);
    let (.., with_a_third) = play(true);
    let differs = alone.iter().zip(&with_a_third).position(|(a, b)| a != b);
    assert_eq!(differs, None, "the first step at which the two noticed the third");

    let before = gap(&grip, &states);
    assert!(before > 1e-3, "nothing hangs from it");
    // The origin moves, and the ground with it.
    let by = Vec3::new(-64.0, 0.0, 64.0);
    figure.shift(by).unwrap();
    let ground = GroundPiece::Plane { normal: Vec3::Y, offset: -0.25 };
    figure.set_ground([ground].into_iter()).unwrap();
    let led: Vec<Led> = stands(by).collect();
    for number in 0..120 {
        damp(&mut states);
        figure.step(&step(&led), &mut states, None).unwrap();
        let gap = gap(&grip, &states);
        assert!(gap < 1.1 * before, "{gap} m at step {number} after the shift, {before} m before");
    }
}

#[test]
fn changed_in_every_place_it_moves_as_a_new_one() {
    let (first, then) = (heap(4, &[0, 1, 3]), heap(3, &[0, 1, 2]));
    let expected = played(&mut made(WIDE, &then), &then, 200);
    let mut figure = made(WIDE, &first);
    for steps in [1, 90, 200] {
        figure.change(&first.desc(), &first.rest, &everybody(&first)).unwrap();
        played(&mut figure, &first, steps);
        figure.set_apart([[CHEST, PERSON + CHEST], [HAND, PERSON + HAND]].into_iter()).unwrap();
        figure.change(&then.desc(), &then.rest, &everybody(&then)).unwrap();
        assert!(played(&mut figure, &then, 200) == expected, "after {steps} steps of others");
    }
}

/// Everybody in `crowd` as new.
fn everybody(crowd: &Crowd) -> Vec<Option<PartState>> {
    crowd.parts.iter().zip(&crowd.states).map(|(part, state)| part.map(|_| *state)).collect()
}

/// Two with the same body: only the caller can say that the second is somebody else.
#[test]
fn the_same_body_with_somebody_new_in_it_starts_where_it_is_put() {
    let crowd = heap(2, &[0, 1]);
    let mut figure = made(WIDE, &crowd);
    let mut states = crowd.states.clone();
    for _ in 0..90 {
        figure.step(&step(&[]), &mut states, None).unwrap();
    }
    let first: Vec<_> = states[..PERSON].to_vec();
    let mut other = heap(2, &[0]);
    other.sit(1, Vec3::new(5.0, 2.0, 0.0), Quat::IDENTITY, Vec3::ZERO);
    let new: Vec<_> = (0..2 * PERSON).map(|part| (part >= PERSON).then(|| other.states[part])).collect();
    figure.change(&other.desc(), &other.rest, &new).unwrap();
    for state in &mut states {
        (state.velocity, state.spin) = (Vec3::ZERO, Vec3::ZERO);
    }
    figure.step(&adrift(), &mut states, None).unwrap();
    for part in 0..PERSON {
        let off = states[PERSON + part].position.distance(other.states[PERSON + part].position);
        assert!(off < 1e-4, "part {part} of the new one is {off} m from where it was put");
        let moved = states[part].position.distance(first[part].position);
        assert!(moved < 0.02, "part {part} of the one who stayed moved by {moved} m");
    }
}

#[test]
fn the_order_of_coming_and_going_doesnt_show() {
    let all = heap(3, &[0, 1, 2]);
    let mut at_once = made(WIDE, &all);
    let expected = played(&mut at_once, &all, 200);
    for order in [[2, 1, 0], [1, 0, 2]] {
        let mut seated = vec![order[0]];
        let mut figure = made(WIDE, &heap(3, &seated));
        for seat in [order[1], order[2], order[0]] {
            // The first goes for a while too, and comes last.
            seated.retain(|&other| other != seat);
            let without = heap(3, &seated);
            figure.change(&without.desc(), &without.rest, &vec![None; 3 * PERSON]).unwrap();
            played(&mut figure, &without, 20);
            seated.push(seat);
            let with = heap(3, &seated);
            let new = everybody(&with).into_iter().enumerate();
            let new: Vec<_> = new.map(|(part, state)| state.filter(|_| part / PERSON == seat)).collect();
            figure.change(&with.desc(), &with.rest, &new).unwrap();
            played(&mut figure, &with, 30);
        }
        figure.start(&all.desc(), &all.states).unwrap();
        assert!(played(&mut figure, &all, 200) == expected, "{order:?}");
    }
}

/// Two that were let through each other aren't thrown apart when that ends. They meet once they're clear, and two that only
/// lie against each other are clear at once.
#[test]
fn a_pair_that_may_meet_again_waits_until_its_clear() {
    let made = |crowd: &Crowd| {
        let mut figure = Figure::with_room(WIDE, &crowd.desc(), &crowd.rest).unwrap();
        figure.start(&crowd.desc(), &crowd.states).unwrap();
        figure
    };
    // Whether the first was pushed in a step: two that overlap are moved apart and gain no speed.
    let pushed = |figure: &mut Figure, states: &mut [PartState]| {
        states[0].velocity = Vec3::ZERO;
        let before = states[0].position;
        figure.step(&adrift(), states, None).unwrap();
        states[0].position.distance(before) > 1e-4
    };
    let deep = boxes(0.15, 0.0);
    assert!(pushed(&mut made(&deep), &mut deep.states.clone()), "two 5 cm deep, which nothing keeps apart");

    let mut held = boxes(0.15, 0.0);
    held.joints = vec![Some(Joint {
        parent: 0,
        child: 1,
        anchor: [Vec3::X * 0.075, Vec3::X * -0.075],
        axis: [Vec3::X; 2],
        reference: [Vec3::Y; 2],
        limit: JointLimit::Ball { swing: [-1.0, 1.0, -1.0, 1.0], twist: [-1.0, 1.0] },
    })];
    let mut loose = boxes(0.15, 0.0);
    loose.joints = vec![None];
    for by_a_joint in [false, true] {
        let mut figure = made(if by_a_joint { &held } else { &deep });
        let mut states = deep.states.clone();
        if !by_a_joint {
            figure.set_apart(once([1, 0])).unwrap();
        }
        assert!(!pushed(&mut figure, &mut states));
        if by_a_joint {
            figure.change(&loose.desc(), &loose.rest, &[None; 2]).unwrap();
        } else {
            figure.set_apart(empty()).unwrap();
        }
        for _ in 0..30 {
            assert!(!pushed(&mut figure, &mut states), "thrown apart, by a joint: {by_a_joint}");
        }
        // Out, and in again.
        states[1].velocity = Vec3::X;
        for _ in 0..12 {
            assert!(!pushed(&mut figure, &mut states));
        }
        states[1].velocity = Vec3::NEG_X;
        assert!((0..24).any(|_| pushed(&mut figure, &mut states)), "they no longer meet");
    }

    let against = boxes(0.196, 1.0);
    let mut figure = made(&against);
    figure.set_apart(once([0, 1])).unwrap();
    let mut states = against.states.clone();
    states[1].velocity = Vec3::ZERO;
    assert!(!pushed(&mut figure, &mut states));
    figure.set_apart(empty()).unwrap();
    states[1].velocity = Vec3::NEG_X;
    assert!(pushed(&mut figure, &mut states), "4 mm deep, which the solver leaves be, isn't clear");
}

/// With a speed to part at, two that begin in each other come out at it, neither faster, slower nor thrown, and then meet as
/// anybody does. What they do together stays, and one that's led gives way to nobody.
#[test]
fn two_that_begin_in_each_other_are_let_apart() {
    const PARTING: f32 = 0.5;
    let crowd = boxes(0.15, 0.0);
    let desc = FigureDesc { parting: PARTING, ..crowd.desc() };
    for is_led in [false, true] {
        let mut figure = Figure::with_room(WIDE, &desc, &crowd.rest).unwrap();
        figure.start(&desc, &crowd.states).unwrap();
        let mut states = crowd.states.clone();
        let led = [Led { part: 0, position: Vec3::ZERO, rotation: Quat::IDENTITY }];
        let mut step = || {
            let step = FigureStep { gravity: Vec3::ZERO, ..step(if is_led { &led } else { &[] }) };
            figure.step(&step, &mut states, None).unwrap();
            let [a, b] = [states[0], states[1]];
            assert!(is_led || (a.velocity + b.velocity).length() < 1e-5, "{a:?} and {b:?}");
            assert!(!is_led || a.position.length() < 1e-5, "{a:?}");
            (b.position.x - a.position.x, (b.velocity - a.velocity).length())
        };
        // 4.5 cm to go, at 0.5 m/s and 120 steps a second.
        for number in 1..=10 {
            let (apart, speed) = step();
            let expected = 0.15 + PARTING * number as f32 / 120.0;
            assert!((apart - expected).abs() < 1e-3 && (speed - PARTING).abs() < 1e-3, "{apart} m, {speed}");
        }
        for _ in 0..10 {
            step();
        }
        states[1].velocity = Vec3::NEG_X;
        let least = (0..24)
            .map(|_| {
                let step = FigureStep { gravity: Vec3::ZERO, ..self::step(if is_led { &led } else { &[] }) };
                figure.step(&step, &mut states, None).unwrap();
                states[1].position.x - states[0].position.x
            })
            .fold(f32::INFINITY, f32::min);
        assert!(least > 0.19, "they no longer meet: {least} m apart");
    }
}

/// Who begins clear of everybody does the same to the bit, at whatever speed others would be let apart.
#[test]
fn a_speed_to_part_at_is_nothing_to_whoever_begins_clear() {
    let crowd = heap(3, &[0, 1, 2]);
    let play = |parting: f32| {
        let desc = FigureDesc { parting, ..crowd.desc() };
        let mut figure = Figure::with_room(WIDE, &desc, &crowd.rest).unwrap();
        figure.set_ground([FLOOR].into_iter()).unwrap();
        figure.start(&desc, &crowd.states).unwrap();
        played(&mut figure, &crowd, 240)
    };
    assert!(play(0.0) == play(0.5));
}

/// A group whose ground is handed over anew each tick, though it's the same, forgets nothing.
#[test]
fn the_same_ground_again_is_no_new_ground() {
    let crowd = heap(2, &[0, 1]);
    let expected = played(&mut made(WIDE, &crowd), &crowd, 240);
    let mut figure = made(WIDE, &crowd);
    let mut states = crowd.states.clone();
    for expected in &expected {
        figure.set_ground([FLOOR].into_iter()).unwrap();
        figure.step(&step(&[]), &mut states, None).unwrap();
        assert!(states == *expected);
    }
}

/// A heavy stack, solved in few passes, stands by what it knows from the step before. A ball that rolls past
/// takes nothing of that from it. If all were forgotten at each tick, its top would sink by a metre.
#[test]
fn ground_that_changes_elsewhere_is_forgotten_by_nobody() {
    let mut stack = Crowd::new(0, 0);
    for number in 0..4 {
        let mass = 1.0 + 2.0 * number as f32;
        let shape = Shape::Box { half_extents: Vec3::splat(0.1) };
        stack.parts.push(Some(Part { shape: shape.into(), mass, inertia: Vec3::splat(mass * 0.0067) }));
        let position = Vec3::Y * (0.099 + 0.199 * number as f32);
        stack.states.push(PartState { position, ..PartState::default() });
        stack.rest.push(PartState { position: Vec3::X * number as f32, ..PartState::default() });
    }
    // How far the top sinks in 2 s.
    let sinks = |new_ground: fn(&mut Figure, [GroundPiece; 2])| {
        let mut figure = made(WIDE, &stack);
        let mut states = stack.states.clone();
        for number in 0..240 {
            let center = Vec3::new(2.0, 0.2, 0.01 * number as f32);
            new_ground(&mut figure, [FLOOR, GroundPiece::Sphere { center, radius: 0.2 }]);
            figure.step(&FigureStep { velocity_passes: 8, ..step(&[]) }, &mut states, None).unwrap();
        }
        stack.states[3].position.distance(states[3].position)
    };
    let still = sinks(|figure, _| figure.set_ground([FLOOR].into_iter()).unwrap());
    let kept = sinks(|figure, pieces| figure.set_ground(pieces.into_iter()).unwrap());
    assert!(kept < 1.1 * still && still < 0.002, "{kept} m, and {still} m on ground that stays");
}

/// A ball that closes in by 5 cm in a step on one 2.5 cm away is too slow to be swept. It's stopped if the step reaches that
/// far, also when the two have been looked at before and nothing was found between them.
#[test]
fn a_step_stops_what_it_reaches() {
    let ends = |reach: f32| {
        let mut crowd = loose(1, |_| Vec3::ZERO);
        crowd.parts.push(crowd.parts[0]);
        crowd.rest.push(PartState { position: Vec3::X, ..PartState::default() });
        // Aslant, so that their boxes overlap, and Jolt has looked at the two and found nothing.
        let way = Vec3::new(1.0, 0.0, 1.0).normalize();
        crowd.states.push(PartState { position: way * 0.225, ..PartState::default() });
        let mut figure = made(WIDE, &crowd);
        let mut states = crowd.states.clone();
        for _ in 0..3 {
            figure.step(&adrift(), &mut states, None).unwrap();
        }
        states[0].velocity = way * 6.0;
        figure.step(&FigureStep { reach, ..adrift() }, &mut states, None).unwrap();
        0.2 - states[0].position.distance(states[1].position)
    };
    let (short, far) = (ends(REACH), ends(0.05));
    assert!(short > 0.01 && far < 0.001, "{short} m deep, and {far} m");
}

/// Jolt takes a pair that hasn't moved as it was. New ground is found all the same by whoever lies still, beside a piece that
/// stays and in the place of one that goes.
#[test]
fn new_ground_is_found_by_whoever_lies_still() {
    let wall = GroundPiece::Sphere { center: Vec3::new(0.18, 0.1, 0.0), radius: 0.1 };
    let raised = GroundPiece::Plane { normal: Vec3::Y, offset: 0.02 };
    for (ground, way) in [(vec![FLOOR, wall], Vec3::NEG_X), (vec![raised], Vec3::Y)] {
        let crowd = loose(1, |_| Vec3::Y * 0.1);
        let mut figure = made(WIDE, &crowd);
        let mut states = crowd.states.clone();
        for _ in 0..30 {
            figure.step(&step(&[]), &mut states, None).unwrap();
        }
        let before = states[0].position;
        figure.set_ground(ground.iter().copied()).unwrap();
        figure.step(&step(&[]), &mut states, None).unwrap();
        let moved = (states[0].position - before).dot(way);
        assert!(moved > 1e-3, "{moved} m out of {ground:?}");
    }
}

/// Two who overlapped at rest never met. Who comes in one's place has a rest of their own.
#[test]
fn whoever_comes_meets_those_who_passed_through_the_one_before() {
    let mut first = boxes(0.4, 2.0);
    first.rest[1].position = Vec3::X * 0.1;
    let then = boxes(0.4, 2.0);
    for change in [false, true] {
        let mut figure = Figure::with_room(WIDE, &first.desc(), &first.rest).unwrap();
        figure.start(&first.desc(), &first.states).unwrap();
        if change {
            figure.change(&then.desc(), &then.rest, &[None, Some(then.states[1])]).unwrap();
        }
        let mut states = then.states.clone();
        for _ in 0..30 {
            figure.step(&adrift(), &mut states, None).unwrap();
        }
        assert_eq!(states[0].velocity.x < -0.5, change, "{states:?}");
    }
}

#[test]
fn a_change_that_makes_no_sense_changes_nothing() {
    let crowd = heap(2, &[0, 1]);
    let expected = played(&mut made(WIDE, &crowd), &crowd, 60);
    let mut figure = made(WIDE, &crowd);
    let mut states = crowd.states.clone();
    let nobody = vec![None; 2 * PERSON];
    for expected in &expected {
        let mut refused = |crowd: &Crowd, new: &[Option<PartState>], why: &str| {
            let done = figure.change(&crowd.desc(), &crowd.rest, new);
            assert_eq!(done, Err(FigureError::Invalid), "{why}");
        };
        let mut other = heap(2, &[0, 1]);
        other.parts[HAND].as_mut().unwrap().mass *= 2.0;
        refused(&other, &nobody, "another part that nobody calls new");
        let mut other = heap(2, &[0, 1]);
        other.parts[HAND] = None;
        refused(&other, &nobody, "a joint to an empty place");
        refused(&heap(3, &[0, 1, 2]), &vec![None; 3 * PERSON], "a part that nobody calls new");
        let mut new = nobody.clone();
        new[PERSON] = Some(PartState::default());
        refused(&heap(2, &[0]), &new, "somebody new in an empty place");
        new[PERSON] = Some(PartState { position: Vec3::NAN, ..PartState::default() });
        refused(&crowd, &new, "nowhere");
        refused(&crowd, &nobody[1..], "a place too few");
        for apart in [[HAND, HAND], [HAND, 2 * PERSON], [usize::MAX, HAND]] {
            let pairs = [[PELVIS, HAND], apart].into_iter();
            assert_eq!(figure.set_apart(pairs), Err(FigureError::Invalid), "{apart:?}");
        }
        for by in [Vec3::NAN, Vec3::X * 9.9999e3, Vec3::Y * f32::INFINITY] {
            assert_eq!(figure.shift(by), Err(FigureError::Invalid), "{by}");
        }
        figure.step(&step(&[]), &mut states, None).unwrap();
        assert!(states == *expected);
    }
}

/// Loose balls and boxes with no friction, about 0.2 m wide.
fn loose(count: usize, at: impl Fn(usize) -> Vec3) -> Crowd {
    let mut crowd = Crowd::new(0, 0);
    for index in 0..count {
        let shape = if index % 2 == 0 {
            Shape::Sphere { radius: 0.1 }
        } else {
            Shape::Box { half_extents: Vec3::splat(0.09) }
        };
        crowd.parts.push(Some(Part {
            shape: shape.into(),
            mass: 1.0 + index as f32,
            inertia: Vec3::splat(0.01),
        }));
        crowd.states.push(PartState { position: at(index), ..PartState::default() });
        crowd.rest.push(PartState { position: Vec3::X * index as f32, ..PartState::default() });
    }
    crowd
}

/// `crowd` in `room`, with no friction.
fn slippery(room: FigureRoom, crowd: &Crowd, ground: &[GroundPiece]) -> Figure {
    let desc = FigureDesc { friction: 0.0, ..crowd.desc() };
    let mut figure = Figure::with_room(room, &desc, &crowd.rest).unwrap();
    figure.set_ground(ground.iter().copied()).unwrap();
    figure.start(&desc, &crowd.states).unwrap();
    figure
}

/// A groove along Z, whose two sides face each other, each `up` of the way up.
fn groove(up: f32) -> [GroundPiece; 2] {
    let across = (1.0 - up * up).sqrt();
    [across, -across].map(|x| GroundPiece::Plane { normal: Vec3::new(x, up, 0.0), offset: 0.0 })
}

/// Balls and boxes that fall on each other in a groove: what changed each one's momentum is gravity and its pushes.
#[test]
fn pushes_add_up_to_what_stopped_the_fall() {
    let crowd = loose(8, |index| Vec3::new(0.02 * index as f32 - 0.05, 0.25 + 0.21 * index as f32, 0.0));
    let mut figure = slippery(WIDE, &crowd, &groove(0.8));
    let (mut states, mut pushes) = (crowd.states.clone(), Vec::new());
    let (mut pushed, mut impulses) = ([Vec3::ZERO; 8], [0.0_f32; 8]);
    let mut met = 0;
    for number in 1..=240 {
        let work = figure.step(&step(&[]), &mut states, Some(&mut pushes)).unwrap();
        assert!(!work.overflowed);
        assert!(pushes.is_sorted_by_key(|push| (push.part, push.met)));
        for &Push { part, met: other, push, impulse, .. } in &pushes {
            pushed[part] += push;
            impulses[part] += impulse;
            if let Met::Part(other) = other {
                assert!(other > part);
                pushed[other] -= push;
                impulses[other] += impulse;
                met += 1;
            }
        }
        for part in 0..8 {
            let mass = crowd.parts[part].unwrap().mass;
            let fallen = Vec3::NEG_Y * (9.81 * mass * number as f32 / 120.0);
            let off = (states[part].velocity * mass - fallen - pushed[part]).length();
            let most = 0.01 * impulses[part].max(0.1 * mass);
            assert!(off < most, "{off} N s of {} for part {part} by step {number}", impulses[part]);
        }
    }
    assert!(met > 100, "they hardly touch");
}

/// A push is told as everybody stood when it was found, however far a part turns in the step.
#[test]
fn a_spinning_ball_on_a_flat_floor_is_pushed_straight_up() {
    let crowd = loose(1, |_| Vec3::new(300.0, 0.1, -200.0));
    let mut figure = slippery(WIDE, &crowd, &[FLOOR]);
    let (mut states, mut pushes, mut held) = (crowd.states.clone(), Vec::new(), 0.0);
    for number in 0..60 {
        states[0].spin = Vec3::new(21.0, 0.0, 21.0);
        states[0].velocity.x = 1.0;
        let before = states[0].position;
        figure.step(&step(&[]), &mut states, Some(&mut pushes)).unwrap();
        let [Push { part: 0, met: Met::Ground, push, impulse, at }] = pushes[..] else {
            panic!("{pushes:?} at step {number}")
        };
        assert!(push.x.abs() < 1e-3 * impulse && push.z.abs() < 1e-3 * impulse && push.y > 0.0, "{push}");
        held += push.y;
        let off = at - (before - Vec3::Y * before.y);
        assert!(off.length() < 6e-3, "{off} from under it");
    }
    assert!((held - 0.5 * 9.81).abs() < 0.01 * held, "half a second of its weight: {held} N s");
}

/// What squeezes a part is told, though it goes nowhere: by two others, a line each, and by the ground's two sides in one.
#[test]
fn a_part_wedged_between_two_has_an_impulse_and_no_push() {
    let mut crowd = loose(3, |index| Vec3::new(0.196 * (index as f32 - 1.0), 0.0, 0.0));
    let jaw = Shape::Box { half_extents: Vec3::splat(0.1) };
    for part in [0, 2] {
        crowd.parts[part].as_mut().unwrap().shape = jaw.into();
    }
    crowd.parts[1].as_mut().unwrap().shape = Shape::Sphere { radius: 0.1 }.into();
    let mut figure = slippery(WIDE, &crowd, &[]);
    let (mut states, mut pushes) = (crowd.states.clone(), Vec::new());
    let led = [(0, 1.0), (2, -1.0)].map(|(part, way)| Led {
        part,
        position: crowd.states[part].position + Vec3::X * (way * 0.001),
        rotation: Quat::IDENTITY,
    });
    figure.step(&FigureStep { led: &led, ..adrift() }, &mut states, Some(&mut pushes)).unwrap();
    let [left, right] = pushes[..] else { panic!("{pushes:?}") };
    assert_eq!([(left.part, left.met), (right.part, right.met)], [(0, Met::Part(1)), (1, Met::Part(2))]);
    // The ball pushes the left one to the left, and the right one pushes the ball there too.
    assert!(left.push.x < -0.1 && right.push.x < -0.1, "{pushes:?}");
    let on_ball = right.push - left.push;
    assert!(on_ball.length() < 0.2 * (left.impulse + right.impulse), "{on_ball} on the ball: {pushes:?}");
    assert!((left.at.x + 0.1).abs() < 0.01 && (right.at.x - 0.1).abs() < 0.01, "{pushes:?}");

    let crowd = loose(1, |_| Vec3::Y * 0.497);
    let mut figure = slippery(WIDE, &crowd, &groove(0.2));
    let mut states = crowd.states.clone();
    for _ in 0..60 {
        figure.step(&step(&[]), &mut states, Some(&mut pushes)).unwrap();
    }
    let [Push { met: Met::Ground, push, impulse, .. }] = pushes[..] else { panic!("{pushes:?}") };
    assert!(push.x.abs() < 0.05 * impulse && impulse > 4.0 * push.length(), "{pushes:?}");
}

/// Every step that has to leave a contact out says so, also when nobody has moved since the one before. It has no pushes:
/// Jolt may have kept that contact's old one.
#[test]
fn as_many_contacts_as_there_is_room_for_and_one_more() {
    const ROOM: usize = 64;
    let room = FigureRoom { parts: ROOM + 1, joints: 0, limbs: 0, pairs: 512, contacts: ROOM };
    for (count, fits) in [(ROOM, true), (ROOM + 1, false)] {
        let crowd = loose(2 * count, |index| Vec3::new(0.25 * index as f32, 0.098, 0.0));
        let mut balls = Crowd::new(0, 0);
        balls.parts = crowd.parts.iter().step_by(2).copied().collect();
        balls.states = crowd.states.iter().step_by(2).copied().collect();
        balls.rest = crowd.rest.iter().step_by(2).copied().collect();
        let mut figure = slippery(room, &balls, &[FLOOR]);
        let mut pushes =
            vec![Push { part: 7, met: Met::Ground, push: Vec3::ONE, impulse: 1.0, at: Vec3::ONE }];
        let mut states = balls.states.clone();
        for _ in 0..10 {
            let work = figure.step(&step(&[]), &mut states, Some(&mut pushes)).unwrap();
            assert_eq!(work.overflowed, !fits, "{count} contacts: {work:?}");
            assert_eq!(pushes.len(), if fits { count } else { 0 });
            if fits {
                let each = count as u32;
                let counts = SolverCounts { awake: each, pairs: each, contacts: each };
                assert_eq!((figure.solver_counts(), work.contacts), (counts, each));
            }
        }
    }
}
