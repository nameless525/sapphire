//! A joint that a weight holds past its limit. Whoever hangs together with it gets more passes over what's still apart
//! until it's back ([`FigureStep::position_passes`](sapphire_physics::dynamics::FigureStep::position_passes)), and nobody
//! else does.

#[path = "common/people.rs"]
mod people;

use std::f32::consts::FRAC_PI_4;

use glam::{Quat, Vec3};
use people::{Crowd, FLOOR, JOINTS, PERSON, part, step};
use sapphire_math::det::{cos, quat_angle_between, quat_from_axis_angle, quat_rotate, sin};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{Figure, FigureDesc, Joint, JointLimit, PartState};

/// The passes of [`step`], and those while a joint is past its limit.
const FEW: usize = 2;
const MANY: usize = 12;

/// Half a trestle's board.
const HALF: Vec3 = Vec3::new(0.01, 0.15, 0.1);

/// Trestles at each `x`: two boards hinged along the top, which lean out by `lean` and may open to 45° each. A plank of
/// 400 kg lies over the first two.
struct Trestles {
    states: Vec<PartState>,
    figure: Figure,
}

impl Trestles {
    fn new(trestles: &[(f32, f32)]) -> Self {
        let board = part((Vec3::ZERO, Shape::Box { half_extents: HALF }, 1.5));
        let plank = Shape::Box { half_extents: Vec3::new(0.5, 0.03, 0.1) };
        let (mut parts, mut states) =
            (vec![Some(part((Vec3::ZERO, plank, 400.0)))], vec![PartState::default()]);
        let mut joints = Vec::new();
        for &(x, lean) in trestles {
            let first = parts.len();
            for side in [-1.0, 1.0] {
                let up = HALF.y * cos(lean) + HALF.x * sin(lean);
                parts.push(Some(board));
                states.push(PartState {
                    position: Vec3::new(x + side * HALF.y * sin(lean), up, 0.0),
                    rotation: quat_from_axis_angle(Vec3::Z, side * lean),
                    ..PartState::default()
                });
                states[0].position.y = states[0].position.y.max(2.0 * up + 0.03);
            }
            joints.push(Some(Joint {
                parent: first,
                child: first + 1,
                anchor: [Vec3::Y * HALF.y; 2],
                axis: [Vec3::Z; 2],
                reference: [Vec3::Y; 2],
                limit: JointLimit::Hinge { min: 0.0, max: 2.0 * FRAC_PI_4 },
            }));
        }
        let desc = FigureDesc {
            parts: &parts,
            joints: &joints,
            friction: 0.5,
            restitution: 0.0,
            overlap: 0.001,
            parting: 0.0,
            max_speed: 12.0,
            max_spin: 30.0,
        };
        let mut figure = Figure::new(&desc, &states).unwrap();
        figure.set_ground([FLOOR].into_iter()).unwrap();
        Self { states, figure }
    }

    /// Steps it, and returns its joints' passes.
    fn step(&mut self) -> usize {
        self.figure.step(&step(&[]), &mut self.states, None).unwrap().joint_passes as usize
    }

    /// How far past its limit a trestle has opened, in degrees.
    fn past(&self, trestle: usize) -> f32 {
        let [left, right] = [1, 2].map(|board| self.states[2 * trestle + board].rotation);
        (quat_angle_between(left, right) - 2.0 * FRAC_PI_4).to_degrees()
    }
}

/// Two trestles that a plank presses open, begun 10° past what they may, and one that stands apart. While either is past it, the
/// two that the plank joins get the many passes, and the third never does. With the few for good, they stay up to 5° past.
#[test]
fn a_joint_held_past_its_limit_by_a_weight_comes_back() {
    let open = FRAC_PI_4 + 5.0_f32.to_radians();
    let mut trestles = Trestles::new(&[(-0.35, open), (0.35, open), (3.0, 0.7)]);
    let mut most = 0.0_f32;
    for number in 0..480 {
        let past = trestles.past(0).max(trestles.past(1));
        let passes = trestles.step();
        // At 3° itself it's the solver's to say.
        if (past - 3.0).abs() > 0.1 {
            let of_the_two = if past > 3.0 { MANY } else { FEW };
            assert_eq!(passes, 2 * of_the_two + FEW, "step {number}, {past}° past");
        }
        if number >= 240 {
            most = most.max(past);
        }
    }
    assert!(most < 3.5, "{most}° past after 2 s");
}

/// Past any bound of any kind of joint, by the nearer way back, 3° is where the many passes begin.
#[test]
fn every_bound_counts_from_3_degrees_past_it() {
    let ball = JointLimit::Ball { swing: [-0.3, 0.5, -0.4, 0.6], twist: [-0.2, 0.7] };
    let hinge = JointLimit::Hinge { min: -0.4, max: 1.2 };
    let loose = JointLimit::LooseHinge { min: -0.1, max: 2.6, slack: 0.1, turn: [-0.3, 0.9] };
    // The axis a hinge bends about and a ball turns about, the reference, and the third.
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let bounds = [
        (ball, vec![(0, -0.2_f32), (0, 0.7), (1, -0.3), (1, 0.5), (2, -0.4), (2, 0.6)]),
        (hinge, vec![(0, -0.4), (0, 1.2)]),
        (loose, vec![(0, -0.1), (0, 2.6), (1, -0.3), (1, 0.9), (2, -0.1), (2, 0.1)]),
    ];
    let limb = Some(part((Vec3::ZERO, Shape::Sphere { radius: 0.05 }, 2.0)));
    for (limit, bounds) in bounds {
        for (axis, bound) in bounds {
            for (past, passes) in [(-2.0_f32, FEW), (2.5, FEW), (3.5, MANY), (40.0, MANY)] {
                let turn = quat_from_axis_angle(axes[axis], bound + past.to_radians() * bound.signum());
                let anchor = [Vec3::NEG_Y * 0.1, Vec3::Y * 0.1];
                let child = Vec3::NEG_Y * 0.1 - quat_rotate(turn, anchor[1]);
                let joint =
                    Joint { parent: 0, child: 1, anchor, axis: [axes[0]; 2], reference: [axes[1]; 2], limit };
                let mut states = [
                    PartState::default(),
                    PartState { position: child, rotation: turn, ..PartState::default() },
                ];
                let desc = FigureDesc {
                    parts: &[limb; 2],
                    joints: &[Some(joint)],
                    friction: 0.5,
                    restitution: 0.0,
                    overlap: 0.005,
                    parting: 0.0,
                    max_speed: 12.0,
                    max_spin: 30.0,
                };
                let mut figure = Figure::new(&desc, &states).unwrap();
                let work = figure.step(&step(&[]), &mut states, None).unwrap();
                // Within it there may be nothing left to put right after the first.
                let took = work.joint_passes as usize;
                let right = if past < 0.0 { took <= FEW } else { took == passes };
                assert!(right, "{limit:?}: {past}° past {bound} about {:?}: {took} passes", axes[axis]);
            }
        }
    }
}

/// Six people, `apart` from one to the next, and the first one's elbow bent 17° further than it goes.
fn six(apart: f32) -> (Crowd, Figure) {
    let mut crowd = Crowd::new(6, 0);
    for seat in 0..6 {
        crowd.sit(seat, Vec3::X * (apart * seat as f32), Quat::IDENTITY, Vec3::ZERO);
    }
    let (elbow, turn) = (Vec3::new(0.22, 1.14, 0.0), quat_from_axis_angle(Vec3::X, 1.5));
    for forearm in 7..9 {
        let state = &mut crowd.states[forearm];
        state.position = elbow + quat_rotate(turn, state.position - elbow);
        state.rotation = turn;
    }
    let mut figure = Figure::new(&crowd.desc(), &crowd.rest).unwrap();
    figure.set_ground([FLOOR].into_iter()).unwrap();
    figure.start(&crowd.desc(), &crowd.states).unwrap();
    (crowd, figure)
}

/// One elbow past its limit is paid for by whoever its owner touches: all six where they stand shoulder to shoulder, one
/// where they stand apart.
#[test]
fn a_joint_past_its_limit_costs_those_who_touch() {
    for (apart, paying) in [(1.5, 1), (0.51, 6)] {
        let (mut crowd, mut figure) = six(apart);
        let work = figure.step(&step(&[]), &mut crowd.states, None).unwrap();
        assert_eq!(
            work.joint_passes as usize,
            (paying * MANY + (6 - paying) * FEW) * JOINTS,
            "{apart} m apart"
        );
    }
}

/// Where everybody stands decides, and nothing else: one started from the middle of another's fall takes as many passes as it.
#[test]
fn how_they_stand_decides_the_passes() {
    let (mut crowd, mut figure) = six(1.5);
    let mut counts = Vec::new();
    for number in 0..120 {
        let states = crowd.states.clone();
        let passes = figure.step(&step(&[]), &mut crowd.states, None).unwrap().joint_passes;
        if number % 10 == 0 {
            let mut again = Figure::new(&crowd.desc(), &crowd.rest).unwrap();
            again.set_ground([FLOOR].into_iter()).unwrap();
            again.start(&crowd.desc(), &states).unwrap();
            let work = again.step(&step(&[]), &mut states.clone(), None).unwrap();
            assert_eq!(work.joint_passes, passes, "step {number}");
            counts.push(passes);
        }
    }
    counts.dedup();
    assert!(counts.len() > 1, "always {counts:?}");
    assert_eq!(crowd.parts.len(), 6 * PERSON);
}
