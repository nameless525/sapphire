//! How far each segment turns against its parent: the ragdoll's limits where it has a joint, seeds where it has
//! none (a clavicle, a neck, a wrist), and wider where the kind's own clips go further, up to what a body can do.
//!
//! **A clip can be wrong.** A pose can turn a head past its neck and a hand that holds a spear can lie along its
//! forearm, and a limit that took all of it in would stop nothing. So a clip widens a bound to [`Bound::most`] at
//! most: how far a healthy joint goes (`human`), and `ACROBAT` more. What a clip does past that is kept as
//! [`Past`], for the report. A limit a document sets stays as it is, past that too.
//!
//! **Where a joint's angles start.** A swing past a half turn's end has no direction, and close to it the least
//! change of a pose turns the twist right round. So a shoulder and a hip are measured from the `middle` of where
//! they go, not from the T-pose: nothing allowed is more than `FARTHEST` from it.

use std::f64::consts::PI;

use glam::{DQuat, DVec3};
use sapphire_assets::clip::ArchivedClip;
use sapphire_assets::physique::{LimitOverride, segment_of};
use sapphire_assets::ragdoll::{CookedLimit, CookedRagdoll, RagdollOverride};
use sapphire_assets::skeleton::{ArchivedSkeleton, NO_PARENT};
use sapphire_body::{JointLimit, SegmentId, Turn, across, swing_excess, swing_sides};

use super::rig::{Body, Frame, Moves, SEGMENTS};

/// How far past what a clip reaches a widened bound goes.
const ROOM: f64 = degrees(3.0);
/// How far before a bound a segment starts to resist.
const MARGIN: f64 = degrees(5.0);
/// How far past [`human`] a clip may take a joint that turns every way: an acrobat's split, a wrist on a hilt.
const ACROBAT: f64 = degrees(25.0);
/// The same of an elbow or a knee, which ends on bone or on flesh.
const HINGE: f64 = degrees(10.0);
/// The furthest a swing may be from its middle.
const FARTHEST: f64 = degrees(115.0);
/// How far a hinge strays off its axis before its clips say more, and the most they can say. A shin turns a little
/// under a bent knee. A forearm rolls, and where no joint of its own does that the clips give the elbow up to 0.6 of
/// a radian of it.
const SLACK: f64 = degrees(5.0);
const SHIN_SLACK: f64 = degrees(15.0);
const FOREARM_SLACK: f64 = degrees(45.0);

const fn degrees(degrees: f64) -> f64 {
    degrees * PI / 180.0
}

/// A limit under work: [`JointLimit`] in `f64`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    Swing { twist_axis: DVec3, swing_axis: DVec3, swing: [f64; 4], twist: [f64; 2] },
    Hinge { axis: DVec3, range: [f64; 2], slack: f64 },
    Free,
}

/// A segment's limit and what is known of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bound {
    pub limit: Limit,
    /// The furthest a clip can widen it to.
    pub most: Limit,
    /// The segment's turn in its parent's frame where every angle is 0: at rest, or in the `middle`.
    pub reference: DQuat,
    /// A document set it, so no clip widens it.
    pub locked: bool,
    /// The segment rides its parent, and never turns.
    pub rides: bool,
}

/// Which way a segment points in the middle of where its joint goes, in the model's space, where that isn't how it
/// rests. The same directions serve every skeleton, whichever pose it rests in.
///
/// An arm goes from straight up to straight down, and from beside its back to across the chest: its middle is out
/// to its side and 15° forward. From one that hangs, the arm overhead is 150° and more away. A thigh goes 120°
/// forward and little back, so its middle is 20° forward.
fn middle(id: SegmentId) -> Option<DVec3> {
    let toward = |ahead: f64, from: DVec3| {
        let (sine, cosine) = libm::sincos(degrees(ahead));
        from * cosine + DVec3::Z * sine
    };
    match id {
        SegmentId::LeftUpperArm => Some(toward(15.0, DVec3::X)),
        SegmentId::RightUpperArm => Some(toward(15.0, -DVec3::X)),
        SegmentId::LeftThigh | SegmentId::RightThigh => Some(toward(20.0, -DVec3::Y)),
        _ => None,
    }
}

/// A way a joint turns, in the model's space.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// The segment's far end goes this way.
    Swing(DVec3),
    /// It rolls about itself, and what faced forward, or up on a foot, goes this way.
    Twist(DVec3),
}

/// How far a healthy adult's joint goes that way from how it stands in a T-pose, in degrees. None where no table
/// says, and no clip widens that.
///
/// The limbs' and the neck's are the American Academy of Orthopaedic Surgeons' (*Joint Motion: Method of Measuring
/// and Recording*, Chicago, 1965), as goniometry tables quote them: shoulder flexion 180, abduction 180, internal
/// rotation 70, external 90; elbow 0 to 150; forearm pronation and supination 80; wrist flexion 80, extension 70,
/// radial deviation 20, ulnar 30; hip flexion 120, extension 30, abduction 45, adduction 30, rotation 45; knee 0
/// to 135; ankle dorsiflexion 20, plantarflexion 50, inversion 35, eversion 15; neck 45 every way, rotation 60.
/// The back's are 38 CFR § 4.71a's, plate V: flexion 90, extension, side and rotation 30.
fn human(body: &Body, id: SegmentId, way: Way) -> Option<f64> {
    use SegmentId as S;
    let (Way::Swing(toward) | Way::Twist(toward)) = way;
    // Out from the body, on a limb's own side.
    let out = if body.pivot(id).x < body.landmarks.sockets.x { -toward.x } else { toward.x };
    let up = toward.y > 0.0;
    let ahead = toward.z > 0.0;
    let most = toward.abs().max_element();
    let (sideways, upright) = (toward.x.abs() == most, toward.y.abs() == most);
    // A back's or a neck's joints share what the whole of it does.
    let share = |ids: [SegmentId; 2]| {
        let moves = ids.iter().filter(|&&id| body.segment(id).moves != Moves::Parent).count();
        1.0 / moves.max(1) as f64
    };
    let of = |[forward, back, side, twist]: [f64; 4]| match way {
        Way::Twist(_) => twist,
        Way::Swing(_) if sideways => side,
        Way::Swing(_) => {
            if ahead {
                forward
            } else {
                back
            }
        }
    };
    Some(match id {
        S::Pelvis | S::LeftClavicle | S::RightClavicle => return None,
        S::Abdomen | S::Chest => of([90.0, 30.0, 30.0, 30.0]) * share([S::Abdomen, S::Chest]),
        S::Neck | S::Head => of([45.0, 45.0, 45.0, 60.0]) * share([S::Neck, S::Head]),
        // From straight out: overhead and hanging are each a quarter turn away, and so is straight ahead.
        S::LeftUpperArm | S::RightUpperArm => match way {
            Way::Twist(_) => {
                if up {
                    90.0
                } else {
                    70.0
                }
            }
            Way::Swing(_) if upright || ahead => 90.0,
            Way::Swing(_) => return None,
        },
        S::LeftForearm | S::RightForearm => 150.0,
        // By its palm and its thumb, however the arm rests. A wrist's twist is its forearm's roll, since the elbow is a
        // hinge.
        S::LeftHand | S::RightHand => match (way, toward.dot(body.palm(id))) {
            (Way::Twist(_), _) => 80.0,
            (Way::Swing(_), facing) if facing > 0.7 => 80.0,
            (Way::Swing(_), facing) if facing < -0.7 => 70.0,
            (Way::Swing(_), _) => {
                if toward.dot(body.thumb(id)) > 0.0 {
                    20.0
                } else {
                    30.0
                }
            }
        },
        S::LeftThigh | S::RightThigh => match way {
            Way::Swing(_) if sideways => {
                if out > 0.0 {
                    45.0
                } else {
                    30.0
                }
            }
            _ => of([120.0, 30.0, 0.0, 45.0]),
        },
        S::LeftShin | S::RightShin => 135.0,
        S::LeftFoot | S::RightFoot => match way {
            // Its top goes in as its sole turns out.
            Way::Twist(_) => {
                if out > 0.0 {
                    35.0
                } else {
                    15.0
                }
            }
            Way::Swing(_) if sideways => return None,
            Way::Swing(_) => {
                if up {
                    20.0
                } else {
                    50.0
                }
            }
        },
    })
}

/// The limits of `body` before any clip: `locked` says which the ragdoll's own document set.
pub fn seeds(body: &Body, ragdoll: &CookedRagdoll, rest: &[Frame], locked: &[SegmentId]) -> Vec<Bound> {
    SegmentId::ALL
        .iter()
        .map(|&id| {
            let segment = body.segment(id);
            let locked = locked.contains(&id);
            let Some(parent) = id.parent() else {
                return Bound {
                    limit: Limit::Free,
                    most: Limit::Free,
                    reference: segment.frame.rotation,
                    locked: false,
                    rides: false,
                };
            };
            let parent = body.segment(parent).frame.rotation.conjugate();
            let resting = (parent * segment.frame.rotation).normalize();
            let (from, to) = body.bone(id);
            let along = (to - from).try_normalize().unwrap_or(DVec3::Y);
            let ball = |axis: DVec3, swing: [f64; 4], twist: [f64; 2]| {
                Ball::new(body, id, axis).bound(body, resting, parent, swing, twist, locked)
            };
            let cone = |swing: f64, twist: f64| {
                let (swing, twist) = (degrees(swing), degrees(twist));
                ball(along, [-swing, swing, -swing, swing], [-twist, twist])
            };
            let Moves::Joint { joint, .. } = segment.moves else {
                return Bound { locked: true, rides: true, ..cone(0.0, 0.0) }.held();
            };
            let link =
                ragdoll.joints.iter().find(|link| ragdoll.bodies[usize::from(link.child)].joint == joint);
            match (id, link) {
                (_, Some(link)) => {
                    // The ragdoll's axis, out of its body's frame.
                    let turn = DQuat::from_array(ragdoll.bodies[usize::from(link.child)].turn.map(f64::from));
                    let axis = glam::Vec3::from(link.axis_in_child).as_dvec3();
                    let axis = (rest[usize::from(joint)].rotation * (turn * axis)).normalize();
                    match link.limit {
                        CookedLimit::ConeTwist { swing, twist_min, twist_max } => {
                            let swing = f64::from(swing);
                            let twist = [f64::from(twist_min), f64::from(twist_max)];
                            ball(axis, [-swing, swing, -swing, swing], twist)
                        }
                        CookedLimit::Hinge { min, max } => {
                            let range = [f64::from(min), f64::from(max)];
                            let local = |v: DVec3| segment.frame.local_direction(v).normalize();
                            let limit = Limit::Hinge { axis: local(axis), range, slack: SLACK };
                            // The table's zero is a straight limb, and some rest with theirs a little bent.
                            let above = id.parent().map_or(along, |above| {
                                let (from, to) = body.bone(above);
                                (to - from).normalize()
                            });
                            let bent = libm::atan2(axis.dot(above.cross(along)), above.dot(along));
                            let far = human(body, id, Way::Swing(DVec3::Z)).map_or(0.0, degrees);
                            let shin = matches!(id, SegmentId::LeftShin | SegmentId::RightShin);
                            let most = Limit::Hinge {
                                axis: local(axis),
                                range: [range[0].min(-bent - HINGE), range[1].max(far - bent + HINGE)],
                                slack: if shin { SHIN_SLACK } else { FOREARM_SLACK },
                            };
                            Bound { limit, most, reference: resting, locked, rides: false }.held()
                        }
                    }
                }
                // A palm bends to its forearm and back, and less from side to side. The forearm's own roll is the
                // wrist's twist, since the elbow is a hinge.
                (SegmentId::LeftHand | SegmentId::RightHand, None) => {
                    ball(along, [-75.0, 75.0, -35.0, 35.0].map(degrees), [-85.0, 85.0].map(degrees))
                }
                (SegmentId::Neck, None) => cone(30.0, 30.0),
                // A clavicle.
                _ => cone(25.0, 15.0),
            }
        })
        .collect()
}

/// A joint that turns every way, in the middle of where it goes.
struct Ball {
    id: SegmentId,
    /// The segment's own rotation there, and its axes there: all in the model's space.
    rotation: DQuat,
    twist: DVec3,
    /// What the swing's two parts are about.
    swing: [DVec3; 2],
}

impl Ball {
    /// Of segment `id`, which twists about `axis` as it rests.
    fn new(body: &Body, id: SegmentId, axis: DVec3) -> Self {
        let (from, to) = body.bone(id);
        let twist = match middle(id) {
            // The ragdoll's axis can run up a thigh as well as down it.
            Some(middle) => middle * if axis.dot(to - from) < 0.0 { -1.0 } else { 1.0 },
            None => axis,
        };
        let turn = DQuat::from_rotation_arc(axis, twist);
        // The body leans about its side to side, and an arm that lies along that swings about front to back. A hand
        // bends about what its palm lies across, or a wrist's limits would turn with how far down the arm rests.
        let first = match id {
            SegmentId::LeftHand => body.palm(id).cross(twist).normalize(),
            SegmentId::RightHand => twist.cross(body.palm(id)).normalize(),
            _ => across(if twist.x.abs() < 0.7 { DVec3::X } else { DVec3::Z }, twist),
        };
        let rotation = (turn * body.segment(id).frame.rotation).normalize();
        Self { id, rotation, twist, swing: [first, twist.cross(first)] }
    }

    /// Its limit of `swing` and `twist` from how it rests, `resting` against its parent, whose rotation back is
    /// `parent`.
    fn bound(
        &self,
        body: &Body,
        resting: DQuat,
        parent: DQuat,
        swing: [f64; 4],
        twist: [f64; 2],
        locked: bool,
    ) -> Bound {
        let local = |v: DVec3| (self.rotation.conjugate() * v).normalize();
        let (twist_axis, swing_axis) = (local(self.twist), local(self.swing[0]));
        let reference = (parent * self.rotation).normalize();
        // Where the joint rests, from the middle: the cone around it becomes the ellipse that reaches as far each way.
        let Turn { swing: rest_swing, twist: rest_twist } =
            Turn::new((reference.conjugate() * resting).normalize(), twist_axis, swing_axis);
        let swing: [f64; 4] = std::array::from_fn(|side| {
            least_or_most(side, swing[side] + rest_swing[side / 2]).clamp(-FARTHEST, FARTHEST)
        });
        let twist: [f64; 2] = std::array::from_fn(|side| least_or_most(side, twist[side] + rest_twist));
        // The same from the table, whose zero is the T-pose.
        let sign = |side: usize| if side.is_multiple_of(2) { -1.0 } else { 1.0 };
        let bone = if self.twist.dot(body.bone(self.id).1 - body.bone(self.id).0) < 0.0 {
            -self.twist
        } else {
            self.twist
        };
        let most_swing = std::array::from_fn(|side| {
            let toward = self.swing[side / 2].cross(bone) * sign(side);
            // How far forward the middle already is.
            let ahead = if toward.z.abs() > 0.7 && middle(self.id).is_some() {
                libm::asin(bone.z) * toward.z.signum()
            } else {
                0.0
            };
            let far = human(body, self.id, Way::Swing(toward));
            let far = far.map_or(0.0, |far| (degrees(far) + ACROBAT - ahead).min(FARTHEST));
            sign(side) * far.max(swing[side].abs())
        });
        let most_twist = std::array::from_fn(|side| {
            let faces = if matches!(self.id, SegmentId::LeftFoot | SegmentId::RightFoot) {
                DVec3::Y
            } else {
                DVec3::Z
            };
            let toward = self.twist.cross(faces) * sign(side);
            let far = human(body, self.id, Way::Twist(toward)).map_or(0.0, |far| degrees(far) + ACROBAT);
            sign(side) * far.max(twist[side].abs())
        });
        Bound {
            limit: Limit::Swing { twist_axis, swing_axis, swing, twist },
            most: Limit::Swing { twist_axis, swing_axis, swing: most_swing, twist: most_twist },
            reference,
            locked,
            rides: false,
        }
        .held()
    }
}

/// `value` as a bound on side `side`, whose even ones are a least, 0 at most, and whose odd ones are a most, 0 at
/// least.
fn least_or_most(side: usize, value: f64) -> f64 {
    // Which zero `min` and `max` give of two is the processor's choice, and adding one makes it the plain one.
    0.0 + if side.is_multiple_of(2) { value.min(0.0) } else { value.max(0.0) }
}

/// The segments whose limits a ragdoll's document sets.
pub fn locked_by(document: &RagdollOverride) -> Vec<SegmentId> {
    document.joints.keys().filter_map(|&bone| segment_of(bone)).collect()
}

impl Bound {
    /// It, where a limit that a document set takes in no clip.
    fn held(self) -> Self {
        Self { most: if self.locked { self.limit } else { self.most }, ..self }
    }

    /// Sets its bounds to a document's, which no clip then widens. The error is what is wrong with them.
    pub fn set(&mut self, wanted: &LimitOverride) -> Result<(), &'static str> {
        let radians = |degrees: f32| self::degrees(f64::from(degrees));
        if self.rides {
            return Err("the skeleton has no such joint, so it can't turn");
        }
        match (&mut self.limit, *wanted) {
            (Limit::Swing { swing, twist, .. }, LimitOverride::SwingTwist { swing: a, twist: b }) => {
                (*swing, *twist) = (a.map(radians), b.map(radians));
            }
            (Limit::Hinge { range, .. }, LimitOverride::Hinge { range: wanted }) => {
                *range = wanted.map(radians);
            }
            (Limit::Swing { .. }, _) => return Err("this joint swings and twists: it takes a `SwingTwist`"),
            _ => return Err("this joint is a hinge: it takes a `Hinge`"),
        }
        self.locked = true;
        *self = self.held();
        Ok(())
    }
}

/// How far clips turn a segment: its limit's angles, least and most.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reach {
    /// As [`JointLimit::SwingTwist`]'s swing, or a hinge's range and, twice, how far off its axis it strays.
    pub swing: [f64; 4],
    pub twist: [f64; 2],
}

/// A pose's turns against the parents, segment by segment, as `Widening::add` takes them. A reader's come from
/// `sapphire_body::Body::segments_from_joints`, and `a_reader_finds_a_clip_within_the_limits_it_widened` holds the two
/// together.
pub fn turns(body: &Body, joints: &[DQuat]) -> [DQuat; SEGMENTS] {
    let mut model = [DQuat::IDENTITY; SEGMENTS];
    for (index, segment) in body.segments.iter().enumerate() {
        model[index] = match segment.moves {
            Moves::Joint { joint, .. } => joints[usize::from(joint)],
            Moves::Parent => {
                let parent = SegmentId::ALL[index].parent().expect("only segments with a parent ride one");
                // Its axes are its parent's.
                model[parent.index()]
            }
        };
    }
    std::array::from_fn(|index| match SegmentId::ALL[index].parent() {
        Some(parent) => (model[parent.index()].conjugate() * model[index]).normalize(),
        None => model[index],
    })
}

/// What a kind's clips reach, against its limits.
pub struct Widening {
    bounds: Vec<Bound>,
    reach: Vec<Reach>,
    /// Every swing outside its ellipse, brought back to the widest there can be: what it is widened by.
    swings: Vec<Vec<[f64; 2]>>,
    /// By segment, each clip's worst of each part.
    past: Vec<Vec<Past>>,
    clips: usize,
}

/// Which part of a joint's turn goes too far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Swing,
    Twist,
    Bend,
    /// Off a hinge's axis.
    Slack,
}

/// Where a clip takes a joint further than any limit follows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Past {
    pub part: Part,
    /// The clip's place among those played, and the tick where it goes furthest.
    pub clip: usize,
    pub tick: u16,
    pub angle: f64,
    /// The furthest a limit goes that way.
    pub most: f64,
}

/// One segment's limit after its clips.
#[derive(Clone, Debug, PartialEq)]
pub struct Widened {
    pub bound: Bound,
    /// The limit it started with.
    pub seed: Limit,
    pub reach: Reach,
    pub past: Vec<Past>,
}

impl Widened {
    /// Whether a clip goes outside the limit it started with.
    pub fn passed(&self) -> bool {
        !self.past.is_empty() || self.bound.limit != self.seed
    }
}

impl Widening {
    pub fn new(bounds: Vec<Bound>) -> Self {
        let count = bounds.len();
        Self {
            bounds,
            reach: vec![Reach::default(); count],
            swings: vec![Vec::new(); count],
            past: vec![Vec::new(); count],
            clips: 0,
        }
    }

    /// Takes in every tick of `clip`, which is `skeleton`'s. Its keys sit on ticks, so none is missed.
    pub fn play(&mut self, body: &Body, skeleton: &ArchivedSkeleton, clip: &ArchivedClip) {
        let quat = |rotation: [f32; 4]| DQuat::from_array(rotation.map(f64::from)).normalize();
        let rest: Vec<DQuat> = skeleton.rest.iter().map(|rest| quat(rest.to_native().rotation)).collect();
        let mut pose = rest.clone();
        for tick in 0..=clip.ticks.to_native() {
            pose.copy_from_slice(&rest);
            for track in clip.rotations.iter() {
                pose[usize::from(track.joint.to_native())] = quat(clip.rotation(track, f32::from(tick)));
            }
            for joint in 0..pose.len() {
                let parent = skeleton.parents[joint].to_native();
                if parent != NO_PARENT {
                    pose[joint] = (pose[usize::from(parent)] * pose[joint]).normalize();
                }
            }
            self.add(&turns(body, &pose), tick);
        }
        self.clips += 1;
    }

    /// Takes in one pose of the clip that plays.
    fn add(&mut self, turns: &[DQuat; SEGMENTS], tick: u16) {
        for (index, bound) in self.bounds.iter().enumerate() {
            let r = (bound.reference.conjugate() * turns[index]).normalize();
            let reach = &mut self.reach[index];
            let mut take = |least: usize, value: f64| {
                reach.swing[least] = reach.swing[least].min(value);
                reach.swing[least + 1] = reach.swing[least + 1].max(value);
            };
            let clip = self.clips;
            let all = &mut self.past[index];
            let mut past = |part: Part, angle: f64, most: f64| {
                // What a document holds at 0 is past by any angle at all.
                if angle.abs() <= most.abs() + 1e-6 {
                    return;
                }
                let found = Past { part, clip, tick, angle, most };
                match all.iter_mut().find(|past| (past.part, past.clip) == (part, clip)) {
                    Some(worst) if angle.abs() - most.abs() > worst.angle.abs() - worst.most.abs() => {
                        *worst = found
                    }
                    Some(_) => {}
                    None => all.push(found),
                }
            };
            match (bound.limit, bound.most) {
                (
                    Limit::Swing { twist_axis, swing_axis, swing, .. },
                    Limit::Swing { swing: most, twist: rolls, .. },
                ) => {
                    let turn = Turn::new(r, twist_axis, swing_axis);
                    let Turn { swing: turned, twist } = turn;
                    take(0, turned[0]);
                    take(2, turned[1]);
                    reach.twist = [reach.twist[0].min(twist), reach.twist[1].max(twist)];
                    past(Part::Twist, twist, rolls[usize::from(twist > 0.0)]);
                    let over = swing_excess(turned, most).max(1.0);
                    let angle = turn.swung();
                    past(Part::Swing, angle, angle / over);
                    if swing_excess(turned, swing) > 1.0 {
                        self.swings[index].push(turned.map(|part| part / over));
                    }
                }
                (Limit::Hinge { axis, .. }, Limit::Hinge { range: most, slack: strays, .. }) => {
                    let turn = Turn::of_hinge(r, axis);
                    let (off, turn) = (turn.swung(), turn.twist);
                    take(0, turn);
                    take(2, off);
                    past(Part::Bend, turn, most[usize::from(turn > 0.0)]);
                    past(Part::Slack, off, strays);
                }
                _ => {}
            }
        }
    }

    /// The limits, wide enough for everything taken in and `ROOM` more, as far as each can go.
    pub fn widened(self) -> Vec<Widened> {
        let wide = |bound: f64, reached: f64, most: f64| {
            if reached * most.signum() > bound.abs() {
                (reached.abs() + ROOM).min(most.abs()) * most.signum()
            } else {
                bound
            }
        };
        let parts = self.bounds.into_iter().zip(self.reach).zip(self.swings).zip(self.past);
        parts
            .map(|(((bound, reach), swings), past)| {
                let limit = match (bound.limit, bound.most) {
                    (
                        Limit::Swing { twist_axis, swing_axis, swing, twist },
                        Limit::Swing { swing: most, twist: rolls, .. },
                    ) => {
                        let mut wider: [f64; 4] =
                            std::array::from_fn(|side| wide(swing[side], reach.swing[side], most[side]));
                        // Two axes at once can still leave the ellipse: both its bounds there grow alike.
                        let mut grow = [1.0_f64; 4];
                        for &swing in &swings {
                            let over = swing_excess(swing, wider);
                            if over > 1.0 {
                                for side in swing_sides(swing) {
                                    grow[side] = grow[side].max(over);
                                }
                            }
                        }
                        for (side, bound) in wider.iter_mut().enumerate() {
                            if grow[side] > 1.0 {
                                *bound = wide(0.0, *bound * grow[side], most[side]);
                            }
                        }
                        // Where one of the two could go no further, the other has to.
                        for swing in swings {
                            if swing_excess(swing, wider) > 1.0 {
                                for side in swing_sides(swing) {
                                    wider[side] = most[side];
                                }
                            }
                        }
                        let twist =
                            std::array::from_fn(|side| wide(twist[side], reach.twist[side], rolls[side]));
                        Limit::Swing { twist_axis, swing_axis, swing: wider, twist }
                    }
                    (
                        Limit::Hinge { axis, range, slack },
                        Limit::Hinge { range: most, slack: strays, .. },
                    ) => {
                        let range =
                            std::array::from_fn(|side| wide(range[side], reach.swing[side], most[side]));
                        Limit::Hinge { axis, range, slack: wide(slack, reach.swing[3], strays) }
                    }
                    (limit, _) => limit,
                };
                let seed = bound.limit;
                Widened { bound: Bound { limit, ..bound }, seed, reach, past }
            })
            .collect()
    }
}

impl Bound {
    /// It, as a profile holds it.
    pub fn cooked(&self) -> JointLimit {
        let v = |v: DVec3| v.as_vec3().to_array();
        let reference = self.reference.to_array().map(|part| part as f32);
        match self.limit {
            Limit::Swing { twist_axis, swing_axis, swing, twist } => JointLimit::SwingTwist {
                twist_axis: v(twist_axis),
                swing_axis: v(swing_axis),
                reference,
                swing: swing.map(|bound| bound as f32),
                twist: twist.map(|bound| bound as f32),
                margin: MARGIN as f32,
            },
            Limit::Hinge { axis, range, slack } => JointLimit::Hinge {
                axis: v(axis),
                reference,
                range: range.map(|bound| bound as f32),
                slack: slack as f32,
                margin: MARGIN as f32,
            },
            Limit::Free => JointLimit::Free,
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::clip::{Clip, PackedRotation, RotationTrack};
    use sapphire_assets::physique::body_on;
    use sapphire_assets::rig::HumanBone;
    use sapphire_assets::skeleton::Skeleton;
    use sapphire_math::{Quat, Transform};
    use sapphire_serialize::cooked::AlignedVec;

    use super::*;
    use crate::clip::hinge::Limb;
    use crate::clip::retarget::{HumanMap, Rig};
    use crate::physique::figure::{Figure, RIG, Shape, figure, figure_of};

    /// A clip that turns `bone` by `turn` in the model's space and back.
    fn clip(figure: &Figure, bone: HumanBone, turn: DQuat) -> AlignedVec {
        let skeleton = Skeleton::read(&figure.skeleton).expect("reads");
        let joint = figure.bones.iter().find(|(named, _)| *named == bone).expect("mapped").1;
        let parent = usize::from(skeleton.parents[joint].to_native());
        let above = figure.rest[parent].rotation.conjugate();
        let key = |turn: DQuat| {
            let local = (above * turn * figure.rest[joint].rotation).normalize();
            PackedRotation::encode(local.to_array().map(|part| part as f32))
        };
        Clip {
            skeleton: Some(RIG),
            joint_count: skeleton.len() as u32,
            rate: 60,
            ticks: 20,
            rotations: vec![RotationTrack { joint: joint as u16, count: 3, first: 0 }],
            rotation_ticks: vec![0, 10, 20],
            rotation_keys: vec![key(DQuat::IDENTITY), key(turn), key(DQuat::IDENTITY)],
            ..Clip::default()
        }
        .to_cooked()
        .expect("cooks")
    }

    #[test]
    fn a_limit_widens_to_what_a_clip_reaches_and_three_degrees() {
        let figure = figure();
        let still = figure.make(&[], &[]);
        assert!(still.limits.iter().all(|limit| !limit.passed()));
        let Limit::Hinge { range, .. } = still.limits[SegmentId::LeftForearm.index()].bound.limit else {
            panic!("an elbow is a hinge")
        };
        // The left elbow bends its hand forward, about the model's -Y.
        let far = range[1] + degrees(2.0);
        let elbow = clip(&figure, HumanBone::LeftLowerArm, DQuat::from_axis_angle(-DVec3::Y, far));
        // A wrist bent sideways and down at once, each alone within its bounds.
        let axis = DVec3::new(0.0, -degrees(30.0), -degrees(70.0));
        let wrist = clip(&figure, HumanBone::RightHand, DQuat::from_scaled_axis(axis));
        let clips = [&elbow, &wrist].map(|clip| Clip::read(clip).expect("reads"));
        let near = |a: f64, b: f64| (a - b).abs() < degrees(0.05);
        for locked in [&[][..], &[SegmentId::LeftForearm, SegmentId::RightHand]] {
            let made = figure.make(locked, &clips);
            for (&id, (now, before)) in SegmentId::ALL.iter().zip(made.limits.iter().zip(&still.limits)) {
                let moved = [SegmentId::LeftForearm, SegmentId::RightHand].contains(&id);
                // One that a document set stays, and what goes past it is told.
                assert_eq!(now.passed(), moved, "{id:?}");
                assert_eq!(!now.past.is_empty(), moved && !locked.is_empty(), "{id:?}");
                if !moved || !locked.is_empty() {
                    assert_eq!(now.bound.limit, before.bound.limit, "{id:?}");
                    continue;
                }
                match (now.bound.limit, before.bound.limit) {
                    (Limit::Hinge { range: now, .. }, _) => {
                        assert_eq!(now[0], range[0]);
                        assert!(near(now[1], far + ROOM), "{now:?}");
                    }
                    (Limit::Swing { swing, twist, .. }, Limit::Swing { swing: was, twist: twisted, .. }) => {
                        assert_eq!(twist, twisted);
                        let reach = now.reach.swing;
                        let pose = [reach[0] + reach[1], reach[2] + reach[3]];
                        assert!(
                            swing_excess(pose, was) > 1.0 && swing_excess(pose, swing) < 1.0,
                            "{pose:?} {swing:?}"
                        );
                        assert_eq!(swing.iter().zip(was).filter(|(now, was)| **now != *was).count(), 2);
                    }
                    limits => panic!("{id:?} {limits:?}"),
                }
            }
        }
    }

    /// What a limit was widened to in `f64`, a reader finds in the same clip in `f32`: from the pose's joints, by the
    /// cooked profile alone. And its segments rest where the cook had them.
    #[test]
    fn a_reader_finds_a_clip_within_the_limits_it_widened() {
        let figure = figure();
        let skeleton = Skeleton::read(&figure.skeleton).expect("reads");
        let elbow = clip(&figure, HumanBone::LeftLowerArm, DQuat::from_axis_angle(-DVec3::Y, degrees(150.0)));
        let axis = DVec3::new(0.0, -degrees(30.0), -degrees(70.0));
        let wrist = clip(&figure, HumanBone::RightHand, DQuat::from_scaled_axis(axis));
        let clips = [&elbow, &wrist].map(|clip| Clip::read(clip).expect("reads"));
        let body = |clips: &[&ArchivedClip]| {
            let physique = figure.make(&[], clips).physique;
            body_on(physique, RIG, skeleton).expect("its own skeleton").expect("a body")
        };
        let (still, widened) = (body(&[]), body(&clips));
        let mut passed = Vec::new();
        for clip in clips {
            for tick in 0..=20_u8 {
                let mut pose: Vec<Transform> = skeleton
                    .rest
                    .iter()
                    .map(|rest| {
                        let rest = rest.to_native();
                        let turn = Quat::from_array(rest.rotation);
                        Transform::from_translation_rotation(rest.translation.into(), turn)
                    })
                    .collect();
                for track in clip.rotations.iter() {
                    let turn = clip.rotation(track, f32::from(tick));
                    pose[usize::from(track.joint.to_native())].rotation = Quat::from_array(turn);
                }
                let mut model: Vec<DQuat> = Vec::new();
                for (joint, local) in pose.iter().enumerate() {
                    let local = local.rotation.as_dquat().normalize();
                    model.push(skeleton.parent(joint).map_or(local, |parent| model[parent] * local));
                }
                let turns = turns(&figure.body, &model);
                for (&id, frame) in SegmentId::ALL.iter().zip(widened.segments_from_joints(&pose)) {
                    // The way both came: the cook by the model's rotations, the reader joint by joint.
                    let off = turns[id.index()].dot(frame.rotation.as_dquat()).abs();
                    assert!((1.0 - off).abs() < 1e-6, "{id:?} is turned another way: {off}");
                    let past = |body: &sapphire_body::Body| {
                        body.segment(id).limit.read(frame.rotation).map_or(0.0, |reading| reading.past())
                    };
                    assert!(past(&widened) < 1e-5, "{id:?} is {} past at {tick}", past(&widened));
                    if past(&still) > 0.01 && !passed.contains(&id) {
                        passed.push(id);
                    }
                }
            }
        }
        assert_eq!(passed, [SegmentId::LeftForearm, SegmentId::RightHand]);
        for (&id, rest) in SegmentId::ALL.iter().zip(widened.rest()) {
            let cooked = figure.body.segment(id).frame;
            let off = (cooked.position - rest.translation.as_dvec3()).length();
            let turned = 1.0 - cooked.rotation.dot(rest.rotation.as_dquat()).abs();
            assert!(off < 1e-5 && turned < 1e-6, "{id:?} rests {off} m and {turned} off");
        }
    }

    /// A joint turned by a limit's axis bends as far forward by the rule that keeps a retarget's knees and elbows
    /// from bending back ([`Limb`]).
    #[test]
    fn a_retarget_and_a_limit_bend_a_hinge_one_way() {
        use HumanBone::{LeftFoot, LeftHand, RightFoot, RightHand};
        for arms_down in [0.0, 45.0, 90.0] {
            let figure = figure_of(Shape { arms_down, ..Shape::T_POSE });
            let limits = figure.make(&[], &[]).limits;
            let skeleton = Skeleton::from_cooked(&figure.skeleton).expect("reads");
            let map = figure.bones.iter().map(|&(bone, joint)| (bone, joint as u16)).collect();
            let rig = Rig { skeleton: &skeleton, map: &HumanMap::from_joints(map) };
            for (id, limb) in [
                (SegmentId::LeftForearm, Limb::arm(rig, LeftHand)),
                (SegmentId::RightForearm, Limb::arm(rig, RightHand)),
                (SegmentId::LeftShin, Limb::leg(rig, LeftFoot)),
                (SegmentId::RightShin, Limb::leg(rig, RightFoot)),
            ] {
                let limb = limb.expect("a limb");
                let Limit::Hinge { axis, .. } = limits[id.index()].bound.limit else {
                    panic!("{id:?} is a hinge")
                };
                let axis = figure.body.segment(id).frame.rotation * axis;
                for bend in [-0.3, 0.6, 1.2] {
                    let at = |joint: usize| {
                        let (hinge, at) = (figure.rest[limb.lower].position, figure.rest[joint].position);
                        let turn = if joint == limb.end { bend } else { 0.0 };
                        (hinge + DQuat::from_axis_angle(axis, turn) * (at - hinge)).as_vec3()
                    };
                    let found =
                        limb.bend(at, figure.rest[limb.upper].rotation.as_quat()).expect("it has a length");
                    let off = f64::from(found.angle() - limb.rest) - bend;
                    assert!(off.abs() < 0.01, "{arms_down} {id:?} by {bend}: {found:?}");
                }
            }
        }
    }

    /// A positive turn bends every hinge: an elbow brings its hand forward and a knee its foot back, however far down
    /// the arms rest. The two elbows' axes are opposite in a T-pose, a quarter turn apart halfway down and the same
    /// where the arms hang. The knees' are always the same.
    #[test]
    fn a_hinge_bends_by_a_positive_turn() {
        for (arms_down, apart) in [(0.0, 180.0), (45.0, 90.0), (90.0, 0.0)] {
            let figure = figure_of(Shape { arms_down, ..Shape::T_POSE });
            let limits = figure.make(&[], &[]).limits;
            let axis = |id: SegmentId, toward: DVec3| {
                let Limit::Hinge { axis, range, .. } = limits[id.index()].bound.limit else {
                    panic!("{id:?} is a hinge")
                };
                assert!(range[1] > degrees(90.0) && range[0] <= 0.0, "{arms_down} {id:?}: {range:?}");
                let axis = figure.body.segment(id).frame.rotation * axis;
                let (from, to) = figure.body.bone(id);
                let off = axis.cross((to - from).normalize());
                assert!(off.dot(toward) > 0.99, "{arms_down} {id:?}: {axis}");
                axis
            };
            let elbows = [SegmentId::LeftForearm, SegmentId::RightForearm].map(|id| axis(id, DVec3::Z));
            let knees = [SegmentId::LeftShin, SegmentId::RightShin].map(|id| axis(id, -DVec3::Z));
            for ([left, right], apart) in [(elbows, apart), (knees, 0.0)] {
                let found = left.dot(right);
                assert!((found - degrees(apart).cos()).abs() < 0.01, "{arms_down}: {left} and {right}");
            }
        }
    }

    /// Whichever zero a joint rests at, its bound there is the plain one: a processor's `min` may give the other.
    #[test]
    fn a_bound_of_nothing_is_the_plain_zero() {
        for side in 0..4 {
            for zero in [0.0, -0.0] {
                assert_eq!(least_or_most(side, zero).to_bits(), 0.0_f64.to_bits(), "{side} {zero:?}");
            }
        }
        assert_eq!([0, 1, 2, 3].map(|side| least_or_most(side, 0.5)), [0.0, 0.5, 0.0, 0.5]);
        assert_eq!([0, 1, 2, 3].map(|side| least_or_most(side, -0.5)), [-0.5, 0.0, -0.5, 0.0]);
    }

    /// A knee bent backward and a wrist folded onto its forearm widen their limits to what a body does, and are told
    /// by the clip and the tick.
    #[test]
    fn a_clip_past_what_a_body_does_is_a_finding() {
        let figure = figure();
        let nod = clip(&figure, HumanBone::Head, DQuat::from_rotation_x(degrees(10.0)));
        let knee = clip(&figure, HumanBone::LeftLowerLeg, DQuat::from_rotation_x(-degrees(34.0)));
        let wrist = clip(&figure, HumanBone::RightHand, DQuat::from_rotation_z(degrees(168.0)));
        let clips = [&nod, &knee, &wrist].map(|clip| Clip::read(clip).expect("reads"));
        let made = figure.make(&[], &clips);
        let near = |a: f64, b: f64| (a - b).abs() < degrees(0.05);

        let shin = &made.limits[SegmentId::LeftShin.index()];
        let Limit::Hinge { range, .. } = shin.bound.limit else { panic!("a knee is a hinge") };
        assert!(near(range[0], -HINGE), "{range:?}");
        let [past] = shin.past[..] else { panic!("{:?}", shin.past) };
        assert_eq!((past.part, past.clip, past.tick), (Part::Bend, 1, 10));
        assert!(near(past.angle, degrees(-34.0)) && near(past.most, -HINGE), "{past:?}");

        let hand = &made.limits[SegmentId::RightHand.index()];
        let [past] = hand.past[..] else { panic!("{:?}", hand.past) };
        assert_eq!((past.part, past.clip, past.tick), (Part::Swing, 2, 10));
        assert!(near(past.angle, degrees(168.0)) && past.most <= FARTHEST, "{past:?}");
        for limit in &made.limits {
            if let Limit::Swing { swing, twist, .. } = limit.bound.limit {
                assert!(swing.iter().all(|bound| bound.abs() <= FARTHEST + 1e-9), "{swing:?}");
                assert!(twist.iter().all(|bound| bound.abs() <= degrees(115.0) + 1e-9), "{twist:?}");
            }
        }
    }

    /// An arm overhead, hanging or across the chest is well inside a half turn of its middle, so that a degree more
    /// of swing is no jump of its twist. From the T-pose's own arm across the chest it would be.
    #[test]
    fn a_pose_near_a_ranges_end_has_a_steady_twist() {
        let figure = figure();
        let made = figure.make(&[], &[]);
        for (id, sign) in [(SegmentId::LeftUpperArm, 1.0), (SegmentId::RightUpperArm, -1.0)] {
            let bound = made.limits[id.index()].bound;
            let Limit::Swing { twist_axis, swing_axis, .. } = bound.limit else {
                panic!("a shoulder swings")
            };
            let rest =
                turns(&figure.body, &figure.rest.iter().map(|joint| joint.rotation).collect::<Vec<_>>());
            let parent = figure.body.segment(id.parent().expect("a clavicle")).frame.rotation;
            // The arm's way in the model's space, from the shortest turn there out of the T-pose.
            let twist = |toward: DVec3| {
                let turn = DQuat::from_rotation_arc(DVec3::X * sign, toward.normalize());
                let q = parent.conjugate() * turn * parent * rest[id.index()];
                let Turn { swing: [one, other], twist } =
                    Turn::new(bound.reference.conjugate() * q, twist_axis, swing_axis);
                ((one * one + other * other).sqrt(), twist)
            };
            for (name, toward) in [
                ("overhead", DVec3::new(0.1, 1.0, 0.0)),
                ("hanging", DVec3::new(0.1, -1.0, 0.0)),
                ("across the chest", DVec3::new(-0.6, 0.0, 1.0)),
            ] {
                let toward = toward * DVec3::new(sign, 1.0, 1.0);
                let (swing, still) = twist(toward);
                assert!(swing < degrees(120.0), "{id:?} {name}: {}", swing.to_degrees());
                for nudge in [DVec3::X, DVec3::Y, DVec3::Z].map(|axis| axis * degrees(1.0)) {
                    for nudge in [nudge, -nudge] {
                        let moved = twist(toward + nudge).1;
                        let jump = (moved - still).abs();
                        assert!(jump < degrees(3.0), "{id:?} {name}: {} degrees", jump.to_degrees());
                    }
                }
            }
        }
    }

    /// [`human`]'s table, a way at a time: every row that a joint here is asked for, and the ones no table has. A
    /// right joint goes as far as its left one, mirrored.
    #[test]
    fn the_table_of_what_a_body_does_is_the_published_one() {
        use SegmentId as S;
        let (out, up, front) = (DVec3::X, DVec3::Y, DVec3::Z);
        let (swing, twist) = (Way::Swing, Way::Twist);
        let whole = figure().body;
        let shape = |lacks| Shape { lacks: Some(lacks), ..Shape::T_POSE };
        let chestless = figure_of(shape(HumanBone::Chest)).body;
        let neckless = figure_of(shape(HumanBone::Neck)).body;
        for (body, id, way, degrees) in [
            // A back's two joints share its 90, 30, 30 and 30, and a neck's its 45, 45, 45 and 60.
            (&whole, S::Abdomen, swing(front), Some(45.0)),
            (&whole, S::Chest, swing(-front), Some(15.0)),
            (&whole, S::Chest, swing(out), Some(15.0)),
            (&whole, S::Abdomen, twist(out), Some(15.0)),
            (&chestless, S::Abdomen, swing(front), Some(90.0)),
            (&whole, S::Neck, swing(front), Some(22.5)),
            (&whole, S::Head, swing(-front), Some(22.5)),
            (&whole, S::Head, swing(out), Some(22.5)),
            (&whole, S::Head, twist(out), Some(30.0)),
            (&neckless, S::Head, twist(out), Some(60.0)),
            // From straight out to overhead, to the side and ahead. Turned out, the forearm goes up.
            (&whole, S::LeftUpperArm, swing(up), Some(90.0)),
            (&whole, S::LeftUpperArm, swing(-up), Some(90.0)),
            (&whole, S::LeftUpperArm, swing(front), Some(90.0)),
            (&whole, S::LeftUpperArm, swing(-front), None),
            (&whole, S::LeftUpperArm, twist(up), Some(90.0)),
            (&whole, S::LeftUpperArm, twist(-up), Some(70.0)),
            (&whole, S::LeftForearm, swing(front), Some(150.0)),
            // Its palm is down.
            (&whole, S::LeftHand, swing(-up), Some(80.0)),
            (&whole, S::LeftHand, swing(up), Some(70.0)),
            (&whole, S::LeftHand, swing(front), Some(20.0)),
            (&whole, S::LeftHand, swing(-front), Some(30.0)),
            (&whole, S::LeftHand, twist(up), Some(80.0)),
            (&whole, S::LeftHand, twist(-up), Some(80.0)),
            (&whole, S::LeftThigh, swing(front), Some(120.0)),
            (&whole, S::LeftThigh, swing(-front), Some(30.0)),
            (&whole, S::LeftThigh, swing(out), Some(45.0)),
            (&whole, S::LeftThigh, swing(-out), Some(30.0)),
            (&whole, S::LeftThigh, twist(out), Some(45.0)),
            (&whole, S::LeftThigh, twist(-out), Some(45.0)),
            (&whole, S::LeftShin, swing(-front), Some(135.0)),
            (&whole, S::LeftFoot, swing(up), Some(20.0)),
            (&whole, S::LeftFoot, swing(-up), Some(50.0)),
            (&whole, S::LeftFoot, swing(out), None),
            // The sole turns in, then out.
            (&whole, S::LeftFoot, twist(out), Some(35.0)),
            (&whole, S::LeftFoot, twist(-out), Some(15.0)),
            (&whole, S::Pelvis, swing(front), None),
            (&whole, S::LeftClavicle, swing(up), None),
        ] {
            assert_eq!(human(body, id, way), degrees, "{id:?} {way:?}");
            let flip = |way: DVec3| DVec3::new(-way.x, way.y, way.z);
            let mirrored = match way {
                Way::Swing(way) => swing(flip(way)),
                Way::Twist(way) => twist(flip(way)),
            };
            assert_eq!(human(body, id.mirror(), mirrored), degrees, "{:?} {mirrored:?}", id.mirror());
        }
    }

    /// A wrist bends as far to its palm, to its back and to either side, whether the arms rest straight out, hang or
    /// point ahead.
    #[test]
    fn a_wrists_limits_turn_with_its_palm() {
        // Each pose, and the left palm and thumb in it.
        let (inside, under, front) = (-DVec3::X, -DVec3::Y, DVec3::Z);
        let hanging = |arms_down: f64| {
            let (sine, cosine) = degrees(arms_down).sin_cos();
            (arms_down, 0.0, inside * sine + under * cosine, front)
        };
        let ahead = |arms_ahead: f64| {
            let (sine, cosine) = degrees(arms_ahead).sin_cos();
            (0.0, arms_ahead, under, inside * sine + front * cosine)
        };
        for (arms_down, arms_ahead, palm, thumb) in
            [0.0, 44.0, 46.0, 60.0, 85.0, 90.0].map(hanging).into_iter().chain([85.0, 95.0].map(ahead))
        {
            let figure = figure_of(Shape { arms_down, arms_ahead, ..Shape::T_POSE });
            let made = figure.make(&[], &[]);
            let rest =
                turns(&figure.body, &figure.rest.iter().map(|joint| joint.rotation).collect::<Vec<_>>());
            for (id, side) in [(SegmentId::LeftHand, 1.0), (SegmentId::RightHand, -1.0)] {
                let bound = made.limits[id.index()].bound;
                let (Limit::Swing { twist_axis, swing_axis, swing, .. }, Limit::Swing { swing: most, .. }) =
                    (bound.limit, bound.most)
                else {
                    panic!("a wrist swings")
                };
                let (wrist, tips) = figure.body.bone(id);
                let along = (tips - wrist).normalize();
                let [palm, thumb] = [palm, thumb].map(|way| way * DVec3::new(side, 1.0, 1.0));
                let parent = figure.body.segment(id.parent().expect("a forearm")).frame.rotation;
                for (way, toward, now, widest) in [
                    ("palm", palm, 75.0, 105.0),
                    ("back", -palm, 75.0, 95.0),
                    ("thumb", thumb, 35.0, 45.0),
                    ("little finger", -thumb, 35.0, 55.0),
                ] {
                    let turn = DQuat::from_axis_angle(along.cross(toward), degrees(30.0));
                    let q = parent.conjugate() * turn * parent * rest[id.index()];
                    let Turn { swing: bent, .. } =
                        Turn::new((bound.reference.conjugate() * q).normalize(), twist_axis, swing_axis);
                    let one = usize::from(bent[1].abs() > bent[0].abs());
                    assert!(
                        (bent[one].abs() - degrees(30.0)).abs() < 1e-6,
                        "{arms_down} {arms_ahead} {id:?} {way}: {bent:?}"
                    );
                    let bound = one * 2 + usize::from(bent[one] > 0.0);
                    let found = [swing, most].map(|bounds| bounds[bound].abs().to_degrees());
                    let near = (found[0] - now).abs() < 1e-6 && (found[1] - widest).abs() < 1e-6;
                    assert!(near, "{arms_down} {arms_ahead} {id:?} {way}: {found:?}");
                }
            }
        }
    }

    /// A chest, a neck or a clavicle that the skeleton lacks can't turn, whatever its clips do.
    #[test]
    fn a_segment_that_rides_its_parent_never_turns() {
        let figure = figure();
        let made = figure.make(&[], &[]);
        for id in [SegmentId::LeftClavicle, SegmentId::RightClavicle] {
            let Widened { bound, past, .. } = &made.limits[id.index()];
            assert!(bound.locked && bound.rides && past.is_empty());
            let Limit::Swing { swing, twist, .. } = bound.limit else { panic!("it swings by nothing") };
            // Not by a negative zero either, which not every processor would give.
            assert!(swing.iter().chain(&twist).all(|bound| bound.to_bits() == 0), "{swing:?} {twist:?}");
        }
    }
}
