//! A joint that swings and turns, as a shoulder does ([`JointLimit::Ball`]): one arm on a part that's held. Read as a body's
//! own limits are ([`Turn::new`]), it keeps to each of its four swing bounds, to the ellipses between them and to its turn,
//! comes back to them from anywhere past, and takes new ones as it hangs.

use glam::{DQuat, DVec3, Quat, Vec2, Vec3};
use sapphire_body::Turn;
use sapphire_math::det::{
    quat_angle_between, quat_from_axis_angle, quat_mul, quat_normalize, quat_rotate, sin_cos,
};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    Figure, FigureDesc, FigureStep, Joint, JointLimit, Led, Part, PartSet, PartState, REACH,
};

/// The arm's length, and what the first part of its swing is about. The second is about `AXIS` × `ABOUT`.
const AXIS: Vec3 = Vec3::NEG_Y;
const ABOUT: Vec3 = Vec3::X;
/// From the joint to the middle of either part.
const HALF: f32 = 0.14;

/// In degrees, as [`JointLimit::Ball`] has them.
#[derive(Clone, Copy, Debug)]
struct Limits {
    swing: [f32; 4],
    twist: [f32; 2],
}

/// A shipped shoulder, hip and ankle, and one that hardly gives, the wrong way least of all.
const ALL: [Limits; 4] = [
    Limits { swing: [-115.0, 104.0, -115.0, 100.0], twist: [-95.0, 115.0] },
    Limits { swing: [-115.0, 98.0, -80.0, 80.0], twist: [-68.0, 70.0] },
    Limits { swing: [-45.0, 75.0, -35.0, 35.0], twist: [-47.0, 40.0] },
    Limits { swing: [-20.0, 60.0, -1.0, 15.0], twist: [-5.0, 30.0] },
];

fn length(x: f32, y: f32) -> f32 {
    Vec2::new(x, y).length()
}

impl Limits {
    fn limit(&self) -> JointLimit {
        JointLimit::Ball { swing: self.swing.map(f32::to_radians), twist: self.twist.map(f32::to_radians) }
    }

    /// How far past its bounds a swing or a twist in degrees is, whichever is further.
    fn past(&self, [one, other, twist]: [f32; 3]) -> f32 {
        let bound = |value: f32, pair: usize| self.swing[2 * pair + usize::from(value > 0.0)];
        let (first, second) = (bound(one, 0), bound(other, 1));
        let share = length(one / first, other / second);
        // The shortest way in, to the first order: straight on isn't it where one bound is next to nothing.
        let slope = length(one / (first * first), other / (second * second));
        let swung = if share > 1.0 { (share - 1.0) * share / slope } else { 0.0 };
        swung.max(self.twist[0] - twist).max(twist - self.twist[1])
    }

    /// `share` of the way to where it stops, swinging the way `way` says.
    fn swung(&self, way: f32, share: f32) -> [f32; 2] {
        let (sine, cosine) = sin_cos(way.to_radians());
        let bound = |value: f32, pair: usize| self.swing[2 * pair + usize::from(value > 0.0)];
        let edge = 1.0 / length(cosine / bound(cosine, 0), sine / bound(sine, 1));
        [cosine * edge * share, sine * edge * share]
    }
}

/// Turned by the last about its length, and then swung by the other two.
fn posed([one, other, twist]: [f32; 3]) -> Quat {
    let swing = ABOUT * one.to_radians() + AXIS.cross(ABOUT) * other.to_radians();
    let swung =
        swing.try_normalize().map_or(Quat::IDENTITY, |axis| quat_from_axis_angle(axis, swing.length()));
    quat_normalize(quat_mul(swung, quat_from_axis_angle(AXIS, twist.to_radians())))
}

struct Arm {
    parts: [Option<Part>; 2],
    joints: [Option<Joint>; 1],
    states: [PartState; 2],
    figure: Figure,
}

impl Arm {
    fn new(limits: &Limits) -> Self {
        let part = Part {
            shape: Shape::Capsule { half_height: 0.08, radius: 0.04 }.into(),
            mass: 1.5,
            inertia: Vec3::new(0.01, 0.007, 0.01),
        };
        let parts = [Some(part); 2];
        let joints = [Some(Joint {
            parent: 0,
            child: 1,
            anchor: [Vec3::NEG_Y * HALF, Vec3::Y * HALF],
            axis: [AXIS; 2],
            reference: [ABOUT; 2],
            limit: limits.limit(),
        })];
        let states = [PartState::default(); 2];
        let figure = Figure::new(&Self::desc(&parts, &joints), &states).unwrap();
        Self { parts, joints, states, figure }
    }

    fn desc<'a>(parts: &'a [Option<Part>], joints: &'a [Option<Joint>]) -> FigureDesc<'a> {
        let (friction, restitution, overlap) = (0.5, 0.0, 0.005);
        FigureDesc {
            parts,
            joints,
            friction,
            restitution,
            overlap,
            parting: 0.0,
            max_speed: 12.0,
            max_spin: 30.0,
        }
    }

    /// Starts it still, turned to `pose`.
    fn start(&mut self, pose: [f32; 3]) {
        let rotation = posed(pose);
        let position = Vec3::NEG_Y * HALF + quat_rotate(rotation, Vec3::NEG_Y * HALF);
        self.states = [PartState::default(), PartState { position, rotation, ..PartState::default() }];
        self.figure.start(&Self::desc(&self.parts, &self.joints), &self.states).unwrap();
    }

    /// Steps it with the arm set turning at `spin`.
    fn step(&mut self, spin: Vec3) {
        let arm = quat_rotate(self.states[1].rotation, Vec3::NEG_Y * HALF);
        (self.states[1].spin, self.states[1].velocity) = (spin, spin.cross(arm));
        let step = FigureStep {
            seconds: 1.0 / 120.0,
            gravity: Vec3::ZERO,
            velocity_passes: 10,
            position_passes: 3,
            reach: REACH,
            led: &[Led { part: 0, position: Vec3::ZERO, rotation: Quat::IDENTITY }],
        };
        assert_eq!(self.figure.step(&step, &mut self.states, None).unwrap().touching, PartSet::default());
    }

    /// Its swing's two parts and its twist, in degrees.
    fn read(&self) -> [f32; 3] {
        let wide = |v: Vec3| DVec3::new(v.x.into(), v.y.into(), v.z.into());
        let turned = DQuat::from_array(self.states[1].rotation.to_array().map(f64::from)).normalize();
        let Turn { swing: [one, other], twist } = Turn::new(turned, wide(AXIS), wide(ABOUT));
        [one, other, twist].map(|angle| angle.to_degrees() as f32)
    }
}

/// Every pose within its limits is left where it is, in the corners too.
#[test]
fn it_is_left_alone_within_its_limits() {
    for limits in ALL {
        let mut arm = Arm::new(&limits);
        for number in 0..24 * 4 * 5_u16 {
            let share = [0.2, 0.5, 0.8, 0.98][usize::from(number / 24 % 4)];
            let [one, other] = limits.swung(f32::from(number % 24) * 15.0 + 1.0, share);
            let twist = f32::from(number / 96) / 4.0 * 0.98 + 0.01;
            let pose = [one, other, limits.twist[0] + (limits.twist[1] - limits.twist[0]) * twist];
            arm.start(pose);
            let before = arm.states[1].rotation;
            (0..10).for_each(|_| arm.step(Vec3::ZERO));
            let moved = quat_angle_between(before, arm.states[1].rotation).to_degrees();
            assert!(moved < 0.05, "{limits:?}: {pose:?} went to {:?}", arm.read());
        }
    }
}

/// From anywhere past them, up to 5° short of a half turn's swing, it's back within half a second, and comes to rest where
/// it stops being held.
#[test]
fn it_comes_back_from_anywhere_past_its_limits() {
    for limits in ALL {
        let mut arm = Arm::new(&limits);
        let mut asked = 0;
        for (way, swing) in (0..24 * 12).map(|n| (n % 24, n / 24)).map(|(a, b)| (a as f32 * 15.0, b as f32)) {
            let (sine, cosine) = sin_cos(way.to_radians());
            let swing = 10.0 + 15.0 * swing;
            for twist in [limits.twist[0] - 25.0, 0.0, limits.twist[1] + 25.0] {
                let pose = [cosine * swing, sine * swing, twist];
                if limits.past(pose) < 1.0 {
                    continue;
                }
                arm.start(pose);
                (0..60).for_each(|_| arm.step(Vec3::ZERO));
                assert!(limits.past(arm.read()) < 0.5, "{limits:?}: {pose:?} went to {:?}", arm.read());
                asked += 1;
            }
        }
        assert!(asked > 500, "{asked}");
    }
}

/// Pushed for a second, every way and from every quarter, it goes past a limit by no more than it's pushed in a step and
/// gets to all of them, and it never turns faster than it's pushed: crossing from one side's bounds to the other's jolts
/// nothing.
#[test]
fn it_stops_at_its_limits_however_it_is_pushed() {
    const PUSH: f32 = 4.0;
    let in_a_step = PUSH.to_degrees() / 120.0;
    for limits in ALL {
        let mut arm = Arm::new(&limits);
        let mut reached = [[f32::INFINITY, f32::NEG_INFINITY]; 3];
        for number in 0..24 * 3_u16 {
            let (sine, cosine) = sin_cos((f32::from(number % 24) * 15.0).to_radians());
            let twist = f32::from(number / 24) - 1.0;
            for from in [0.0, 90.0, 180.0, 270.0] {
                let [one, other] = limits.swung(from + 7.0, 0.6);
                arm.start([one, other, 0.0]);
                for _ in 0..180 {
                    let before = arm.states[1].rotation;
                    let along = quat_rotate(before, AXIS);
                    let push = ABOUT * cosine + AXIS.cross(ABOUT) * sine;
                    arm.step(((push - along * push.dot(along)) + along * twist).clamp_length_max(1.0) * PUSH);
                    let at = arm.read();
                    for (reached, at) in reached.iter_mut().zip(at) {
                        *reached = [reached[0].min(at), reached[1].max(at)];
                    }
                    assert!(limits.past(at) < 1.5 * in_a_step, "{limits:?}: pushed to {at:?}");
                    let moved = quat_angle_between(before, arm.states[1].rotation).to_degrees();
                    assert!(moved < 2.0 * in_a_step, "{limits:?}: it turned {moved} at {at:?}");
                }
            }
        }
        let Limits { swing: [a, b, c, d], twist } = limits;
        for ([low, high], [least, most]) in reached.into_iter().zip([[a, b], [c, d], twist]) {
            assert!(low < least + 1.0 && high > most - 1.0, "{limits:?}: only {reached:?}");
        }
    }
}

/// Held to a narrower limit as it hangs it comes in to that, and with the wide one back it's left alone: no start, and
/// nothing thrown.
#[test]
fn it_takes_new_limits_as_it_hangs() {
    let [wide, _, narrow, _] = ALL;
    let mut arm = Arm::new(&wide);
    let pose = [60.0, 50.0, -60.0];
    arm.start(pose);
    let hold = |arm: &mut Arm, limits: &Limits| {
        arm.joints[0].as_mut().unwrap().limit = limits.limit();
        arm.figure.set_joints(&arm.joints).unwrap()
    };
    assert_eq!(hold(&mut arm, &wide), 0);
    assert_eq!(hold(&mut arm, &narrow), 1);
    (0..60).for_each(|_| arm.step(Vec3::ZERO));
    let came = arm.read();
    assert!(narrow.past(came).abs() < 0.5, "{came:?}");
    assert_eq!(hold(&mut arm, &wide), 1);
    (0..60).for_each(|_| arm.step(Vec3::ZERO));
    let moved = came.iter().zip(arm.read()).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(moved < 0.05, "{came:?} went to {:?}", arm.read());
}
