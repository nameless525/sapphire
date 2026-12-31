//! Parts made of capsules that lie anywhere in them: that they're as thick and where they're said to be, that both of two
//! meet, and what one that gets thinner keeps.

use glam::{Quat, Vec3};
use sapphire_math::det::{quat_from_axis_angle, quat_rotate};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    Ball, Figure, FigureDesc, FigureError, FigureRoom, FigureStep, GroundPiece, Joint, JointLimit, Led, Limb,
    Met, Part, PartShape, PartState, REACH,
};

const FLOOR: GroundPiece = GroundPiece::Plane { normal: Vec3::Y, offset: 0.0 };
/// As flesh has it: thick at one end, and heavier there.
const THIGH: Limb = [ball(0.0, 0.18, 0.0, 0.08), ball(0.0, -0.22, 0.0, 0.05)];

const fn ball(x: f32, y: f32, z: f32, radius: f32) -> Ball {
    Ball { center: Vec3::new(x, y, z), radius }
}

fn part(shape: PartShape) -> Option<Part> {
    Some(Part { shape, mass: 2.0, inertia: Vec3::new(0.03, 0.02, 0.03) })
}

fn at(position: Vec3) -> PartState {
    PartState { position, ..PartState::default() }
}

fn desc<'a>(parts: &'a [Option<Part>], joints: &'a [Option<Joint>]) -> FigureDesc<'a> {
    FigureDesc {
        parts,
        joints,
        friction: 0.5,
        restitution: 0.0,
        overlap: 0.001,
        parting: 0.0,
        max_speed: 40.0,
        max_spin: 47.0,
    }
}

fn step(gravity: f32, led: &[Led]) -> FigureStep<'_> {
    let gravity = Vec3::NEG_Y * gravity;
    FigureStep { seconds: 1.0 / 120.0, gravity, velocity_passes: 10, position_passes: 2, led, reach: REACH }
}

/// Parts that lie apart at rest and begin at `states`.
fn figure(parts: &[Option<Part>], states: &[PartState]) -> Figure {
    let rest: Vec<_> = (0..parts.len()).map(|place| at(Vec3::X * 10.0 * place as f32)).collect();
    let mut figure = Figure::new(&desc(parts, &[]), &rest).expect("they're right");
    figure.start(&desc(parts, &[]), states).expect("they're right");
    figure
}

/// How high over the floor each ball's surface is.
fn heights(limb: &Limb, state: &PartState) -> [f32; 2] {
    limb.map(|ball| (state.position + quat_rotate(state.rotation, ball.center)).y - ball.radius)
}

/// It lies on both of its balls, wherever its centre of mass is, and one in the middle and as thick at both ends does what a
/// capsule does.
#[test]
fn a_limb_lies_on_both_its_balls() {
    let tilted = quat_from_axis_angle(Vec3::X, 1.4);
    let states = [PartState { rotation: tilted, ..at(Vec3::Y * 0.5) }];
    let run = |shape: PartShape| {
        let parts = [part(shape)];
        let (mut figure, mut states) = (figure(&parts, &states), states);
        figure.set_ground([FLOOR].into_iter()).unwrap();
        let played: Vec<_> = (0..360)
            .map(|_| {
                figure.step(&step(9.81, &[]), &mut states, None).unwrap();
                states[0].position
            })
            .collect();
        (played, states[0])
    };
    let (_, state) = run(PartShape::Limbs(THIGH, None));
    for height in heights(&THIGH, &state) {
        assert!(height.abs() < 0.0015, "a ball is {height} m over the floor");
    }
    let straight = [ball(0.0, 0.15, 0.0, 0.05), ball(0.0, -0.15, 0.0, 0.05)];
    let (as_limb, _) = run(PartShape::Limbs(straight, None));
    let (as_capsule, _) = run(Shape::Capsule { half_height: 0.15, radius: 0.05 }.into());
    // The one is a capsule and the other holds one, so they don't fall alike to the bit.
    for (tick, (a, b)) in as_limb.iter().zip(&as_capsule).enumerate() {
        assert!(a.distance(*b) < 1e-3, "at step {tick}: {a} and {b}");
    }
}

/// A trunk of a wide chest over a narrow one, led. A ball that falls comes to lie on whichever it's over, and passes where
/// neither is.
#[test]
fn each_of_two_capsules_holds() {
    let chest = PartShape::Limbs(
        [ball(-0.2, 0.1, 0.0, 0.08), ball(0.2, 0.1, 0.0, 0.08)],
        Some([ball(-0.05, -0.1, 0.3, 0.06), ball(0.05, -0.1, 0.3, 0.04)]),
    );
    let small = Shape::Sphere { radius: 0.03 }.into();
    let parts = [part(chest), part(small), part(small), part(small)];
    let over = [Vec3::new(0.2, 0.4, 0.0), Vec3::new(-0.05, 0.2, 0.3), Vec3::new(0.0, 0.4, 0.6)];
    let mut states = vec![PartState::default()];
    states.extend(over.map(at));
    let led = [Led { part: 0, position: Vec3::ZERO, rotation: Quat::IDENTITY }];
    let mut figure = figure(&parts, &states);
    for _ in 0..24 {
        figure.step(&step(9.81, &led), &mut states, None).unwrap();
    }
    // They've begun to roll off by then.
    let [on_the_wide, on_the_narrow, past] = [1, 2, 3].map(|place| states[place].position);
    assert!(on_the_wide.y > 0.1 + 0.08 + 0.03 - 0.01, "{on_the_wide}");
    assert!(on_the_narrow.y > -0.1 + 0.06 + 0.03 - 0.01, "{on_the_narrow}");
    assert!(past.y < 0.25, "{past}");
}

/// Two that are 2 cm in each other push. The one gets thinner by that, and from then on neither moves, to the bit. It keeps
/// its joint, and whom it doesn't meet.
#[test]
fn one_that_gets_thinner_keeps_all_else() {
    let limb = |radius| [ball(0.0, 0.2, 0.0, radius), ball(0.0, -0.2, 0.0, radius)];
    let parts = [0.06, 0.05, 0.05].map(|radius| part(PartShape::Limbs(limb(radius), None)));
    let states = [at(Vec3::ZERO), at(Vec3::X * 0.09), at(Vec3::NEG_X * 0.05)];
    let joint = Joint {
        parent: 0,
        child: 1,
        anchor: [Vec3::X * 0.045, Vec3::NEG_X * 0.045],
        axis: [Vec3::X; 2],
        reference: [Vec3::Y; 2],
        limit: JointLimit::Ball { swing: [-1.0, 1.0, -1.0, 1.0], twist: [-1.0, 1.0] },
    };
    let mut pushes = Vec::new();
    let mut play = |figure: &mut Figure, states: &mut [PartState]| {
        for _ in 0..12 {
            figure.step(&step(0.0, &[]), states, Some(&mut pushes)).unwrap();
        }
        pushes.iter().filter(|push| push.met == Met::Part(1)).count()
    };

    let mut thick = figure(&parts[..2], &states[..2]);
    let mut moved = states;
    play(&mut thick, &mut moved[..2]);
    assert!(moved[1].position.x > 0.095, "two that are in each other part: {}", moved[1].position);

    let mut thin = figure(&parts[..2], &states[..2]);
    thin.set_limbs(0, &limb(0.04), None).unwrap();
    let mut moved = states;
    play(&mut thin, &mut moved[..2]);
    assert_eq!(moved[..2], states[..2], "nobody is in anybody");

    // Three: the second by a joint, the third as one it doesn't meet.
    let rest: Vec<_> = (0..3).map(|place| at(Vec3::X * 10.0 * place as f32)).collect();
    let mut three = Figure::new(&desc(&parts, &[Some(joint)]), &rest).unwrap();
    three.start(&desc(&parts, &[Some(joint)]), &states).unwrap();
    three.set_apart([[0, 2]].into_iter()).unwrap();
    // Thicker, so that either would be thrown if it forgot.
    three.set_limbs(0, &limb(0.08), None).unwrap();
    let mut moved = states;
    play(&mut three, &mut moved);
    for (state, was) in moved.iter().zip(&states) {
        assert!(state.position.distance(was.position) < 1e-5, "{} from {}", state.position, was.position);
    }
}

/// What moves faster in a step than it's thick stops at a limb all the same.
#[test]
fn nothing_gets_through_a_limb() {
    let wrist = PartShape::Limbs([ball(0.0, 0.3, 0.0, 0.025), ball(0.0, -0.3, 0.0, 0.02)], None);
    let parts = [part(wrist); 2];
    let across = quat_from_axis_angle(Vec3::X, std::f32::consts::FRAC_PI_2);
    let mut states = [
        PartState::default(),
        PartState { rotation: across, velocity: Vec3::X * 30.0, ..at(Vec3::NEG_X * 0.4) },
    ];
    let led = [Led { part: 0, position: Vec3::ZERO, rotation: Quat::IDENTITY }];
    let mut figure = figure(&parts, &states);
    for _ in 0..12 {
        figure.step(&step(0.0, &led), &mut states, None).unwrap();
    }
    assert!(states[1].position.x < -0.03, "it's at {}", states[1].position);
}

#[test]
fn a_limb_that_cant_be_is_refused_and_nothing_changes() {
    let limbs = PartShape::Limbs(THIGH, None);
    let parts = [part(limbs), part(Shape::Sphere { radius: 0.05 }.into())];
    let states = [at(Vec3::ZERO), at(Vec3::X)];
    let room = FigureRoom::of(&desc(&parts, &[]));
    assert_eq!(room.limbs, 1);
    let made = |room: FigureRoom, parts: &[Option<Part>]| Figure::with_room(room, &desc(parts, &[]), &states);
    assert!(made(room, &parts).is_ok());
    assert_eq!(made(FigureRoom { limbs: 0, ..room }, &parts).err(), Some(FigureError::Invalid), "no room");
    assert_eq!(made(FigureRoom { limbs: 3, ..room }, &parts).err(), Some(FigureError::Invalid));
    let swapped = [parts[1], parts[0]];
    assert_eq!(made(room, &swapped).err(), Some(FigureError::Invalid), "no room in that place");
    for (of, which) in [(0.0, "no size"), (f32::NAN, "no number"), (101.0, "too large")] {
        let wrong = [ball(0.0, 0.1, 0.0, 0.05), ball(0.0, 0.0, 0.0, of)];
        let first = [part(PartShape::Limbs(wrong, None)), parts[1]];
        let second = [part(PartShape::Limbs(THIGH, Some(wrong))), parts[1]];
        for parts in [first, second] {
            assert_eq!(made(room, &parts).err(), Some(FigureError::Invalid), "{which}");
        }
    }

    let mut figure = made(room, &parts).unwrap();
    let thinner = THIGH.map(|ball| Ball { radius: ball.radius - 0.01, ..ball });
    assert_eq!(figure.set_limbs(1, &thinner, None), Err(FigureError::Invalid), "a ball in its middle");
    assert_eq!(figure.set_limbs(2, &thinner, None), Err(FigureError::Invalid), "nobody");
    assert_eq!(figure.set_limbs(0, &[ball(0.0, 0.0, 0.0, 0.0); 2], None), Err(FigureError::Invalid));
    figure.change(&desc(&parts, &[]), &states, &[None, None]).unwrap();
    figure.set_limbs(0, &thinner, None).unwrap();
    let is = [part(PartShape::Limbs(thinner, None)), parts[1]];
    assert_eq!(
        figure.change(&desc(&parts, &[]), &states, &[None, None]),
        Err(FigureError::Invalid),
        "it was"
    );
    figure.change(&desc(&is, &[]), &states, &[None, None]).unwrap();
}
