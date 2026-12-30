//! A figure of several people: its room, its empty places, its led parts, and what it does whoever else is there.

#[path = "common/people.rs"]
mod people;

use glam::{Quat, Vec3};
use people::{CHEST, Crowd, FLOOR, FOOT, HAND, PELVIS, PERSON, step};
use sapphire_math::det::{quat_angle_between, quat_from_axis_angle, quat_mul, quat_rotate};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    Figure, FigureDesc, FigureError, FigureRoom, FigureStep, Led, MAX_JOINTS, MAX_PARTS, Part, PartState,
};

const WIDE: FigureRoom = FigureRoom { parts: MAX_PARTS, joints: MAX_JOINTS, pairs: 2048, contacts: 1024 };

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

/// All the states of `steps` steps.
fn played(figure: &mut Figure, crowd: &Crowd, steps: usize) -> Vec<Vec<PartState>> {
    let mut states = crowd.states.clone();
    let mut step_on = || {
        let work = figure.step(&step(&[]), &mut states).unwrap();
        assert!(!work.overflowed && work.memory_used <= work.memory, "{work:?}");
        states.clone()
    };
    (0..steps).map(|_| step_on()).collect()
}

#[test]
fn a_figure_in_a_larger_room_moves_the_same_to_the_bit() {
    let crowd = heap(3, &[0, 1, 2]);
    let own = FigureRoom::of(&crowd.desc());
    let first = played(&mut made(own, &crowd), &crowd, 300);
    let meets = |state: &[PartState]| state.iter().any(|part| part.velocity.y > 0.3);
    assert!(first.iter().any(|state| meets(state)), "nobody met anything");
    for room in [WIDE, FigureRoom { parts: own.parts + 1, ..own }, FigureRoom { contacts: 2048, ..own }] {
        assert!(played(&mut made(room, &crowd), &crowd, 300) == first, "in {room:?}");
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
    let ball = Part { shape: Shape::Sphere { radius: 0.1 }, mass: 1.0, inertia: Vec3::splat(0.004) };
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
        figure.step(&step(&[]), &mut states_now).unwrap();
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
        figure.step(&step(&led), &mut states).unwrap();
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
        figure.step(&step(&[]), &mut states).unwrap();
    }
    assert!(states[PERSON + CHEST].position.y < held - 0.3, "it doesn't fall");

    let refused = |figure: &mut Figure, led: &[Led]| {
        let mut states = states.clone();
        assert_eq!(figure.step(&step(led), &mut states), Err(FigureError::Invalid), "{led:?}");
    };
    let one = place(HAND, 1);
    refused(&mut figure, &[one, one]);
    refused(&mut figure, &[place(FOOT, 1), one]);
    refused(&mut figure, &[Led { part: 2 * PERSON, ..one }]);
    refused(&mut figure, &[Led { part: usize::MAX, ..one }]);
    refused(&mut figure, &[Led { position: Vec3::NAN, ..one }]);
    let mut alone = heap(2, &[0]);
    alone.leave(1);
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
        figure.step(&FigureStep { gravity: Vec3::ZERO, ..step(&[]) }, &mut states).unwrap();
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
