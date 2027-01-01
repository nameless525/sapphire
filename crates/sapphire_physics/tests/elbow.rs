//! A joint that bends, strays a little and turns about its length, as an elbow does ([`JointLimit::LooseHinge`]): one
//! arm on a part that's held. Read as a body's own limits are ([`Turn::of_hinge`]), it keeps to its range, its slack
//! and its turn, comes back to the nearer end of each from past it, and nothing in it flips where it bends furthest.

use glam::{DQuat, DVec3, Quat, Vec3};
use sapphire_body::Turn;
use sapphire_math::det::{quat_from_axis_angle, quat_mul, quat_normalize, quat_rotate};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    Figure, FigureDesc, FigureStep, Joint, JointLimit, Led, MOST_SLACK, Part, PartSet, PartState, REACH,
};

/// The upper arm hangs down, and the elbow bends the forearm forward, to +Z, about −X.
const AXIS: Vec3 = Vec3::NEG_X;
const ALONG: Vec3 = Vec3::NEG_Y;
/// From the elbow to the middle of either part.
const HALF: f32 = 0.14;

/// How far the elbow bends, strays and turns, in degrees.
#[derive(Clone, Copy, Debug)]
struct Limits {
    bend: [f32; 2],
    slack: f32,
    turn: [f32; 2],
}

/// The widest of the shipped elbows', and of their knees, which turn further out than in.
const ELBOW: Limits = Limits { bend: [-5.0, 157.0], slack: 5.0, turn: [-80.0, 80.0] };
/// That elbow, opened as far as any may be.
const OPENED: Limits = Limits { slack: MOST_SLACK.to_degrees(), ..ELBOW };
const KNEE: Limits = Limits { bend: [-5.0, 150.0], slack: 5.0, turn: [-11.0, 22.0] };

/// The forearm turned about its length by `turn`, then strayed toward the axis by `stray`, then bent by `bend`.
fn posed([bend, stray, turn]: [f32; 3]) -> Quat {
    let by = |axis: Vec3, degrees: f32| quat_from_axis_angle(axis, degrees.to_radians());
    quat_mul(by(AXIS, bend), quat_mul(by(ALONG.cross(AXIS), stray), by(ALONG, turn)))
}

struct Arm {
    parts: [Option<Part>; 2],
    joints: [Option<Joint>; 1],
    states: [PartState; 2],
    figure: Figure,
}

impl Arm {
    fn new(Limits { bend, slack, turn }: Limits) -> Self {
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
            reference: [ALONG; 2],
            limit: JointLimit::LooseHinge {
                min: bend[0].to_radians(),
                max: bend[1].to_radians(),
                slack: slack.to_radians(),
                turn: turn.map(f32::to_radians),
            },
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

    /// Starts it still, its forearm at `pose`.
    fn start(&mut self, pose: [f32; 3]) {
        let rotation = quat_normalize(posed(pose));
        let position = Vec3::NEG_Y * HALF + quat_rotate(rotation, Vec3::NEG_Y * HALF);
        self.states = [PartState::default(), PartState { position, rotation, ..PartState::default() }];
        self.figure.start(&Self::desc(&self.parts, &self.joints), &self.states).unwrap();
    }

    /// Steps it with the forearm set turning at `spin`.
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

    /// How far it bends, strays and turns, in degrees.
    fn read(&self) -> [f32; 3] {
        let wide = |v: Vec3| DVec3::new(v.x.into(), v.y.into(), v.z.into());
        let turned = DQuat::from_array(self.states[1].rotation.to_array().map(f64::from)).normalize();
        let Turn { swing: [bend, stray], twist } = Turn::of_hinge(turned, wide(AXIS), wide(ALONG));
        [bend, stray, twist].map(|angle| angle.to_degrees() as f32)
    }
}

/// How far apart two poses are, in degrees, part by part.
fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

/// Every pose within the limits, but for the solver's mix of a stray with a turn, is left where it is.
#[test]
fn it_is_left_alone_within_its_limits() {
    for limits in [ELBOW, KNEE] {
        let mut arm = Arm::new(limits);
        let Limits { bend, slack, turn } = limits;
        let mut asked = 0;
        for bend in (0..=9).map(|part| bend[0] + 1.0 + (bend[1] - bend[0] - 2.0) * part as f32 / 9.0) {
            for turn in (0..=6).map(|part| turn[0] + 1.0 + (turn[1] - turn[0] - 2.0) * part as f32 / 6.0) {
                // Straight or bent as far as it goes, a stray at a full turn reads as more bend than there is.
                let free = (limits.bend[0] + 5.0..=limits.bend[1] - 5.0).contains(&bend);
                for stray in if free { vec![-0.6, 0.0, 0.6] } else { vec![0.0] } {
                    let pose = [bend, stray * slack, turn];
                    arm.start(pose);
                    assert!(apart(arm.read(), pose) < 0.01, "a body reads {pose:?} as {:?}", arm.read());
                    (0..10).for_each(|_| arm.step(Vec3::ZERO));
                    assert!(apart(arm.read(), pose) < 0.05, "{limits:?}: {pose:?} went to {:?}", arm.read());
                    asked += 1;
                }
            }
        }
        assert!(asked > 150);
    }
}

/// From past one limit it goes back to that one, and not round to the other: from as far as 25° past the most it bends,
/// which is 2° over a half turn from how it rests.
#[test]
fn it_comes_back_to_the_nearer_end_from_past_a_limit() {
    for limits in [ELBOW, KNEE] {
        let mut arm = Arm::new(limits);
        let Limits { bend: [least, most], slack, turn: [inward, outward] } = limits;
        for (from, to) in [
            ([least - 20.0, 0.0, 0.0], [least, 0.0, 0.0]),
            ([most + 10.0, 0.0, 0.0], [most, 0.0, 0.0]),
            ([most + 25.0, 0.0, 0.0], [most, 0.0, 0.0]),
            ([70.0, slack + 10.0, 0.0], [70.0, slack, 0.0]),
            ([70.0, -slack - 10.0, 0.0], [70.0, -slack, 0.0]),
            ([70.0, 0.0, inward - 15.0], [70.0, 0.0, inward]),
            ([70.0, 0.0, outward + 15.0], [70.0, 0.0, outward]),
            ([most + 10.0, 0.0, outward + 10.0], [most, 0.0, outward]),
        ] {
            arm.start(from);
            (0..240).for_each(|_| arm.step(Vec3::ZERO));
            assert!(apart(arm.read(), to) < 0.75, "{limits:?}: from {from:?} to {:?}", arm.read());
        }
    }
}

/// Pushed for two seconds, whichever way and from however far a bend, it goes past a limit by no more than it's pushed in
/// a step, and never turns faster than it's pushed: nothing in it flips. Let go, its stray and its turn are within their
/// limits, and its bend is too but for the solver's mix of the three, 2.5° in the corner where it's turned furthest. That
/// is half of however far it may stray, and grows no faster up to 40°. At 45° it goes round.
#[test]
fn it_stops_at_its_limits_however_it_is_pushed() {
    const PUSH: f32 = 4.0;
    let pushed_in_a_step = PUSH.to_degrees() / 120.0;
    // What the mix adds to its bend and to its turn.
    for (limits, mix) in [(ELBOW, [2.5, 0.0]), (KNEE, [2.5, 0.0]), (OPENED, [15.0, 2.5])] {
        let mut arm = Arm::new(limits);
        let Limits { bend, slack, turn } = limits;
        let mut reached = [[f32::INFINITY, f32::NEG_INFINITY]; 3];
        for from in [0.0, 70.0, 145.0] {
            for number in 0..27 {
                let way = [number % 3, number / 3 % 3, number / 9].map(|part| part as f32 - 1.0);
                arm.start([from, 0.0, 0.0]);
                for step in 0..360 {
                    let before = arm.states[1].rotation;
                    // The three it's pushed by, as they stand now: the parent's axis, the way it strays and its length.
                    let along = quat_rotate(before, ALONG);
                    let push =
                        AXIS * way[0] + along.cross(AXIS).normalize_or_zero() * way[1] + along * way[2];
                    let pushed = step < 240;
                    arm.step(if pushed { push * PUSH } else { Vec3::ZERO });
                    let at = arm.read();
                    for (reached, at) in reached.iter_mut().zip(at) {
                        *reached = [reached[0].min(at), reached[1].max(at)];
                    }
                    let past = [[at[0], bend[0], bend[1]], [at[1], -slack, slack], [at[2], turn[0], turn[1]]]
                        .map(|[at, least, most]| (least - at).max(at - most));
                    let settled = step == 359;
                    if pushed || settled {
                        let more = if pushed { pushed_in_a_step } else { 0.1 };
                        let kept = past[0] < mix[0] + more && past[1] < more && past[2] < mix[1] + more;
                        assert!(kept, "{limits:?}: pushed {way:?} from {from}, at {step} it is at {at:?}");
                    }
                    let moved = sapphire_math::det::quat_angle_between(before, arm.states[1].rotation);
                    assert!(moved.to_degrees() < 6.0, "{limits:?}: it turned {moved} at {at:?}");
                }
            }
        }
        // It gets to each, so none of them holds it back early.
        for ([low, high], [least, most]) in reached.into_iter().zip([bend, [-slack, slack], turn]) {
            assert!(low < least + 0.75 && high > most - 0.75, "{limits:?}: only {reached:?}");
        }
    }
}
