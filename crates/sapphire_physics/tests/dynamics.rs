//! A figure through the safe API: it lands on what it's given, says what touched, and refuses what makes no sense.

#[path = "common/chain.rs"]
mod chain;

use chain::{Chain, FLOOR, sheet, step};
use glam::{Quat, Vec3};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    Figure, FigureError, FigureStep, FigureWork, GroundPiece, MAX_PARTS, PartState,
};

/// Steps `figure` from `chain`'s start, damped so that it comes to rest, and returns the last step's work.
fn fall(figure: &mut Figure, chain: &Chain, states: &mut [PartState], steps: u32) -> FigureWork {
    states.copy_from_slice(&chain.states);
    figure.start(&chain.desc(), states).unwrap();
    let mut work = FigureWork::default();
    for _ in 0..steps {
        work = figure.step(&step(None), states).unwrap();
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
    assert_eq!(fall(&mut figure, &chain, &mut states, 60).touching, 0, "it stands in no ground");
    assert!(states.iter().all(|state| state.position.y < 0.0));
    let floor = GroundPiece::Box {
        center: Vec3::NEG_Y,
        rotation: Quat::IDENTITY,
        half_extents: Vec3::new(50.0, 1.0, 50.0),
    };
    for ground in [vec![FLOOR], vec![floor], sheet(8)] {
        figure.set_ground(ground.into_iter()).unwrap();
        assert_eq!(fall(&mut figure, &chain, &mut states, 20).touching, 0, "still in the air");
        let work = fall(&mut figure, &chain, &mut states, 400);
        assert!(work.touching.count_ones() >= 3 && work.contacts >= 3, "{work:?}");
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
    chain.parts.iter_mut().for_each(|part| part.shape = ball);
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
            figure.step(&FigureStep { gravity: Vec3::ZERO, ..step(None) }, &mut states).unwrap();
        }
        assert_eq!(states[1].velocity.x > 0.1, meets, "{apart} apart as made: {states:?}");
    }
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
    assert_eq!(figure.step(&step(None), &mut states[1..]), Err(FigureError::Invalid));
    assert_eq!(
        figure.step(&FigureStep { seconds: 0.0, ..step(None) }, &mut states),
        Err(FigureError::Invalid)
    );
    assert_eq!(states, chain.states, "a refused step moves nothing");
    figure.step(&step(None), &mut states).unwrap();
}
