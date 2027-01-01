//! A figure through the safe API: it lands on what it's given, says what touched, and refuses what makes no sense.

#[path = "common/chain.rs"]
mod chain;

use chain::{Chain, FLOOR, sheet, step};
use glam::{Quat, Vec3};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    Figure, FigureError, FigureStep, FigureWork, GroundPiece, JointLimit, MAX_PARTS, PartSet, PartState,
};

/// Steps `figure` from `chain`'s start, damped so that it comes to rest, and returns the last step's work.
fn fall(figure: &mut Figure, chain: &Chain, states: &mut [PartState], steps: u32) -> FigureWork {
    states.copy_from_slice(&chain.states);
    figure.start(&chain.desc(), states).unwrap();
    let mut work = FigureWork::default();
    for _ in 0..steps {
        work = figure.step(&step(&[]), states, None).unwrap();
        assert!(!work.overflowed && work.memory_used <= work.memory, "{work:?}");
        for state in &mut *states {
            state.velocity *= 0.99;
            state.spin *= 0.98;
        }
    }
    work
}

#[test]
fn a_figure_lands_on_its_ground_and_says_which_parts_touch() {
    let chain = Chain::new(1.0);
    let mut states = chain.states.clone();
    let mut figure = Figure::new(&chain.desc(), &states).unwrap();
    assert_eq!(
        fall(&mut figure, &chain, &mut states, 60).touching,
        PartSet::default(),
        "it stands in no ground"
    );
    assert!(states.iter().all(|state| state.position.y < 0.0));
    let floor = GroundPiece::Box {
        center: Vec3::NEG_Y,
        rotation: Quat::IDENTITY,
        half_extents: Vec3::new(50.0, 1.0, 50.0),
    };
    for ground in [vec![FLOOR], vec![floor], sheet(8)] {
        figure.set_ground(ground.into_iter()).unwrap();
        assert_eq!(
            fall(&mut figure, &chain, &mut states, 20).touching,
            PartSet::default(),
            "still in the air"
        );
        let work = fall(&mut figure, &chain, &mut states, 400);
        assert!(work.touching.len() >= 3 && work.contacts >= 3, "{work:?}");
        // Lying on a side: a capsule's radius and a box's half width up.
        assert!(states.iter().all(|state| (0.03..0.2).contains(&state.position.y)), "{states:?}");
    }
}

/// Parts meet each other, unless they're jointed or overlap in the pose the figure is made in.
#[test]
fn parts_meet_but_not_what_they_overlap_as_they_are_made() {
    let mut chain = Chain::new(1.0);
    chain.joints.clear();
    let ball = Shape::Sphere { radius: 0.1 };
    chain.parts.truncate(2);
    chain.parts.iter_mut().flatten().for_each(|part| part.shape = ball.into());
    chain.states.truncate(2);
    for (apart, meets) in [(1.0, true), (0.15, false)] {
        let at = |x: f32, speed: f32| PartState {
            position: Vec3::X * x,
            velocity: Vec3::X * speed,
            ..PartState::default()
        };
        let mut states = [at(0.0, 1.0), at(apart, 0.0)];
        let mut figure = Figure::new(&chain.desc(), &states).unwrap();
        states[1].position.x = 0.5;
        figure.start(&chain.desc(), &states).unwrap();
        for _ in 0..120 {
            figure.step(&FigureStep { gravity: Vec3::ZERO, ..step(&[]) }, &mut states, None).unwrap();
        }
        assert_eq!(states[1].velocity.x > 0.1, meets, "{apart} apart as made: {states:?}");
    }
}

/// One ball, thrown so fast that only its sweep meets the ground, has room for that contact.
#[test]
fn a_figure_of_one_part_has_room_for_what_it_runs_into() {
    let mut chain = Chain::new(1.0);
    chain.joints.clear();
    chain.parts.truncate(1);
    chain.parts[0].as_mut().unwrap().shape = Shape::Sphere { radius: 0.05 }.into();
    let mut states =
        [PartState { position: Vec3::Y, velocity: Vec3::new(1.0, -60.0, 0.0), ..PartState::default() }];
    let desc = sapphire_physics::dynamics::FigureDesc { max_speed: 100.0, ..chain.desc() };
    let mut figure = Figure::new(&desc, &states).unwrap();
    figure.set_ground([FLOOR].into_iter()).unwrap();
    figure.start(&desc, &states).unwrap();
    let mut met = 0;
    for _ in 0..30 {
        let work = figure.step(&step(&[]), &mut states, None).unwrap();
        assert!(!work.overflowed, "{work:?}");
        met += work.contacts;
    }
    assert!(met > 0 && states[0].position.y > 0.04, "{states:?}");
}

#[test]
fn a_figure_not_started_yet_stands_as_it_was_made() {
    let chain = Chain::new(1.0);
    let mut states = chain.states.clone();
    let mut figure = Figure::new(&chain.desc(), &states).unwrap();
    figure.step(&step(&[]), &mut states, None).unwrap();
    for (state, made) in states.iter().zip(&chain.states) {
        assert!(state.position.distance(made.position) < 0.05, "{state:?}, made at {made:?}");
    }
}

/// What a part rested on before has no say in how the next ground, in the same place in the list, holds it.
#[test]
fn new_ground_starts_with_no_friction_from_the_old() {
    let mut chain = Chain::new(1.0);
    chain.joints.clear();
    chain.parts.truncate(1);
    chain.parts[0].as_mut().unwrap().shape = Shape::Box { half_extents: Vec3::splat(0.1) }.into();
    let resting = PartState { position: Vec3::Y * 0.1, ..PartState::default() };
    let mut figure = Figure::new(&chain.desc(), &[resting]).unwrap();
    let mut slid = |shoves: u32| {
        figure.set_ground([FLOOR].into_iter()).unwrap();
        figure.start(&chain.desc(), &[resting]).unwrap();
        for _ in 0..shoves {
            // Shoved each step, so that the floor's friction pushes back.
            figure.step(&step(&[]), &mut [PartState { velocity: Vec3::X, ..resting }], None).unwrap();
        }
        figure.start(&chain.desc(), &[resting]).unwrap();
        let mut states = [resting];
        for _ in 0..shoves {
            states[0].velocity = Vec3::X;
            figure.step(&step(&[]), &mut states, None).unwrap();
        }
        let ground = GroundPiece::Box {
            center: Vec3::NEG_Y,
            rotation: Quat::IDENTITY,
            half_extents: Vec3::new(50.0, 1.0, 50.0),
        };
        figure.set_ground([ground].into_iter()).unwrap();
        states[0].velocity = Vec3::ZERO;
        states[0].spin = Vec3::ZERO;
        figure
            .step(&FigureStep { velocity_passes: 2, position_passes: 0, ..step(&[]) }, &mut states, None)
            .unwrap();
        states[0].velocity.x
    };
    let (never, shoved) = (slid(0), slid(5));
    assert!((never - shoved).abs() < 1e-4, "{never} m/s, and after shoves {shoved} m/s");
}

/// A figure held to what already holds it goes on as if nobody asked, to the bit. Held to something else, only the joints
/// that differ are made anew, and a start gives it back what the start says.
#[test]
fn only_a_joint_whose_limits_change_is_made_anew() {
    let mut chain = Chain::new(1.0);
    let made = chain.joints.clone();
    let mut states = chain.states.clone();
    let mut figure = Figure::new(&chain.desc(), &states).unwrap();
    figure.set_ground([FLOOR].into_iter()).unwrap();
    let mut played = |figure: &mut Figure, chain: &Chain, hold: &[usize]| {
        states.copy_from_slice(&chain.states);
        figure.start(&chain.desc(), &states).unwrap();
        for number in 0..120 {
            if number % 4 == 1 {
                let mut joints = chain.joints.clone();
                for &joint in hold {
                    if number == 61 {
                        joints[joint].as_mut().unwrap().anchor[0].y += 1e-3;
                    }
                }
                // Changed at one step and back at the next time it's asked.
                let differ = if number == 61 || number == 65 { hold.len() as u32 } else { 0 };
                assert_eq!(figure.set_joints(&joints), Ok(differ), "at {number}");
            }
            figure.step(&step(&[]), &mut states, None).unwrap();
        }
        states.clone()
    };
    let alone = played(&mut figure, &chain, &[]);
    let held = played(&mut figure, &chain, &[1, 4]);
    assert_ne!(alone, held);
    assert_eq!(played(&mut figure, &chain, &[]), alone, "a start forgets it");

    // A wrong one leaves them all, those before it too.
    chain.joints[0].as_mut().unwrap().limit =
        JointLimit::Ball { swing: [-0.1, 0.1, -0.1, 0.1], twist: [0.0, 0.0] };
    let mut wrong = chain.joints.clone();
    wrong[2].as_mut().unwrap().limit = JointLimit::Hinge { min: 0.0, max: 1.0 };
    assert_eq!(figure.set_joints(&wrong), Err(FigureError::Invalid), "another kind");
    assert_eq!(figure.set_joints(&chain.joints[1..]), Err(FigureError::Invalid), "one too few");
    assert_eq!(figure.set_joints(&made), Ok(0));
    assert_eq!(figure.set_joints(&chain.joints), Ok(1));
}

#[test]
fn a_figure_that_makes_no_sense_is_refused() {
    let chain = Chain::new(1.0);
    let mut states = chain.states.clone();
    let refused = |chain: &Chain| Figure::new(&chain.desc(), &chain.states).err();
    // So small that the solver would take it for a point.
    assert_eq!(refused(&Chain::new(0.001)), Some(FigureError::Invalid));
    let mut long = Chain::new(1.0);
    long.parts = vec![chain.parts[0]; MAX_PARTS + 1];
    long.states = vec![chain.states[0]; MAX_PARTS + 1];
    assert_eq!(refused(&long), Some(FigureError::Invalid));
    long.parts.pop();
    assert_eq!(refused(&long), Some(FigureError::Invalid), "a state too many");
    long.states.pop();
    assert_eq!(refused(&long), None);

    let mut figure = Figure::new(&chain.desc(), &states).unwrap();
    assert_eq!(figure.start(&long.desc(), &long.states), Err(FigureError::Invalid), "another figure's parts");
    assert_eq!(figure.set_ground(vec![FLOOR; 129].into_iter()), Err(FigureError::Invalid));
    let slanted = GroundPiece::Plane { normal: Vec3::ONE, offset: 0.0 };
    assert_eq!(figure.set_ground([slanted].into_iter()), Err(FigureError::Invalid));
    assert_eq!(figure.step(&step(&[]), &mut states[1..], None), Err(FigureError::Invalid));
    assert_eq!(
        figure.step(&FigureStep { seconds: 0.0, ..step(&[]) }, &mut states, None),
        Err(FigureError::Invalid)
    );
    assert_eq!(states, chain.states, "a refused step moves nothing");
    figure.step(&step(&[]), &mut states, None).unwrap();
}
