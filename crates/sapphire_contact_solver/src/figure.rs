//! A member as the solve holds it: its joints, its pose, and where that puts its segments.

use sapphire_body::{Frame, JointLimit, SegmentId};
use sapphire_math::Quat;

use crate::capsule::{CAPSULES, Capsule};
use crate::maths::{Axes, Rotation, Vector};
use crate::problem::Member;
use crate::real::Real;
use crate::tuning::{LEVER, ROOT_LEAN, ROOT_LEAN_HELD, ROOT_REACH, ROOT_REACH_HELD, ROOT_STOPPED};

pub(crate) const SEGMENTS: usize = SegmentId::COUNT;

/// The segment each hangs from. The pelvis has itself, which nobody asks for.
pub(crate) const PARENT: [usize; SEGMENTS] = {
    let mut parents = [0; SEGMENTS];
    let mut s = 1;
    while s < SEGMENTS {
        if let Some(parent) = SegmentId::ALL[s].parent() {
            parents[s] = parent.index();
        }
        s += 1;
    }
    parents
};

/// A bit for each segment from the pelvis to this one, both included.
pub(crate) const PATH: [u32; SEGMENTS] = {
    let mut paths = [1; SEGMENTS];
    let mut s = 1;
    while s < SEGMENTS {
        paths[s] = paths[PARENT[s]] | 1 << s;
        s += 1;
    }
    paths
};

/// The last segment that the paths to `a` and to `b` share.
pub(crate) fn fork(a: usize, b: usize) -> usize {
    // Parents come before children, so of a path the highest bit is its end.
    (PATH[a] & PATH[b]).ilog2() as usize
}

/// How a segment's joint turns.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Joint<R> {
    /// It doesn't: the segment stays as the target has it.
    Held,
    /// Any way.
    Ball,
    /// It bends about an axis of the parent's, and may turn about the segment's own length. A knee doesn't: what little
    /// a shin turns is the clip's.
    Hinge { axis: Vector<R>, along: Vector<R>, turns: bool, bent: Half<R>, turned: Half<R> },
}

/// A turn about a known axis since the target, as the cosine and sine of half its angle.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Half<R> {
    pub cos: R,
    pub sin: R,
}

impl<R: Real> Half<R> {
    const NONE: Self = Self { cos: R::ONE, sin: R::ZERO };

    /// Turned on by `more` radians, as long as they are few: a step's turn (Cayley's, as a ball's).
    fn on(self, more: R) -> Self {
        let half = more * R::of(0.5);
        let (cos, sin) = (self.cos - self.sin * half, self.sin + self.cos * half);
        Self { cos, sin }.normalized()
    }

    /// The turn about `axis` that takes `from` as near to `to` as it can.
    fn between(from: Vector<R>, to: Vector<R>, axis: Vector<R>) -> Self {
        let across = axis.cross(from);
        let (cos, sin) = (across.dot(axis.cross(to)), across.dot(to));
        Self { cos: cos + (cos * cos + sin * sin).sqrt(), sin }.normalized()
    }

    fn normalized(self) -> Self {
        let by = R::ONE / (self.cos * self.cos + self.sin * self.sin).sqrt();
        Self { cos: self.cos * by, sin: self.sin * by }
    }

    /// Turned by exactly `more` radians, however many.
    fn by(self, more: R) -> Self {
        let (sin, cos) = (more * R::of(0.5)).sin_cos();
        Self { cos: self.cos * cos - self.sin * sin, sin: self.sin * cos + self.cos * sin }
    }

    pub fn angle(self) -> R {
        let half = self.sin.atan2(self.cos);
        half + half
    }

    fn about(self, axis: Vector<R>) -> Rotation<R> {
        Rotation { v: axis.times(self.sin), w: self.cos }
    }
}

/// How far a joint has turned since the target.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Turned<R> {
    Held,
    /// The turn that goes before the target's own.
    Ball(Rotation<R>),
    /// How far it's bent, and turned.
    Hinge([Half<R>; 2]),
}

impl<R: Real> Turned<R> {
    /// The same in another number.
    pub fn to<S: Real>(self) -> Turned<S> {
        let of = |part: R| S::of(part.get());
        match self {
            Self::Held => Turned::Held,
            Self::Ball(turn) => Turned::Ball(Rotation { v: turn.v.to(), w: of(turn.w) }),
            Self::Hinge(halves) => {
                Turned::Hinge(halves.map(|half| Half { cos: of(half.cos), sin: of(half.sin) }))
            }
        }
    }
}

/// A number for each way a member can move: the root's move, and a joint's small turn. A ball's turn is a vector along
/// the group's axes. A hinge's is its bend and its turn, and a zero.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moves<R> {
    pub root: Vector<R>,
    pub turns: [Vector<R>; SEGMENTS],
}

impl<R: Real> Default for Moves<R> {
    fn default() -> Self {
        Self { root: Vector::default(), turns: [Vector::default(); SEGMENTS] }
    }
}

impl<R: Real> Moves<R> {
    /// The same in another number.
    pub fn to<S: Real>(&self) -> Moves<S> {
        Moves { root: self.root.to(), turns: self.turns.map(Vector::to) }
    }

    pub fn add(&mut self, other: &Self) {
        self.root = self.root + other.root;
        for (turn, more) in self.turns.iter_mut().zip(other.turns) {
            *turn = *turn + more;
        }
    }

    pub fn times(&self, by: R) -> Self {
        Self { root: self.root.times(by), turns: self.turns.map(|turn| turn.times(by)) }
    }

    /// `share` of the way from this to `other`.
    pub fn toward(&self, other: &Self, share: R) -> Self {
        let part = |from: Vector<R>, to: Vector<R>| from + (to - from).times(share);
        Self {
            root: part(self.root, other.root),
            turns: std::array::from_fn(|s| part(self.turns[s], other.turns[s])),
        }
    }

    /// The longest way that it moves anything, in metres, with a turn counted `arm` a radian.
    pub fn length(&self, arm: R) -> R {
        let turn = self.turns.iter().fold(R::ZERO, |most, turn| most.max(turn.squared()));
        self.root.length().max(turn.sqrt() * arm)
    }
}

/// How easily each of those moves: the metres that the root goes under a push of 1, and the radians that a joint turns
/// under a torque of 1.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Eases<R> {
    pub root: R,
    pub turns: [R; SEGMENTS],
}

impl<R: Real> Eases<R> {
    /// It, with each number's `share` left.
    pub fn shared(&self, share: &Self) -> Self {
        Self { root: self.root * share.root, turns: std::array::from_fn(|s| self.turns[s] * share.turns[s]) }
    }
}

/// How many hinges a body has: two elbows and two knees.
const HINGES: usize = 4;

/// What a step changes of a [`Figure`], and nothing that follows from it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pose<R> {
    root: Vector<R>,
    local: [Rotation<R>; SEGMENTS],
    /// How far each hinge is bent and turned.
    hinges: [[Half<R>; 2]; HINGES],
}

#[derive(Clone, Debug)]
pub(crate) struct Figure<R> {
    pub joints: [Joint<R>; SEGMENTS],
    /// A bit for each joint that turns.
    pub turning: u32,
    /// How easily each joint turns and the root moves, by the body's pose weights: zero for what is held.
    pub eases: Eases<R>,
    /// Its capsules, each in its own segment's space.
    pub capsules: [Capsule<R>; CAPSULES],
    target: [Rotation<R>; SEGMENTS],
    /// Each segment's joint in its parent's space. The pelvis's is where the target has the root.
    from_parent: [Vector<R>; SEGMENTS],
    root: Vector<R>,
    local: [Rotation<R>; SEGMENTS],
    /// Where each segment's joint is, and its axes, both in the group's frame. [`Self::place`] makes them.
    pub at: [Vector<R>; SEGMENTS],
    pub axes: [Axes<R>; SEGMENTS],
}

impl<R: Real> Figure<R> {
    /// `member` as its target has it.
    pub fn new(member: &Member<'_>, target: &[Frame; SEGMENTS]) -> Self {
        let mut joints = [Joint::Held; SEGMENTS];
        let mut turns = [R::ZERO; SEGMENTS];
        let mut turning = 0;
        for &id in SegmentId::ALL {
            // One that rides another has no joint of its own.
            if !member.free.turns(id) || member.body.ride(id).on != id {
                continue;
            }
            let segment = member.body.segment(id);
            joints[id.index()] = match segment.limit {
                JointLimit::Hinge { axis, along, reference, .. } => Joint::Hinge {
                    axis: Rotation::of(Quat::from_array(reference)).turn(Vector(axis.map(R::of))),
                    along: Vector(along.map(R::of)),
                    turns: id.parent().is_some_and(is_upper_arm),
                    bent: Half::NONE,
                    turned: Half::NONE,
                },
                JointLimit::SwingTwist { .. } | JointLimit::Wrist { .. } | JointLimit::Free => Joint::Ball,
            };
            turning |= 1 << id.index();
            turns[id.index()] = R::of(1.0 / (segment.pose_weight * LEVER * LEVER));
        }
        let root = if member.free.root_moves() {
            R::of(1.0 / member.body.segment(SegmentId::Pelvis).pose_weight)
        } else {
            R::ZERO
        };
        let from_parent = target.map(|frame| Vector::of(frame.translation));
        let target = target.map(|frame| Rotation::of(frame.rotation));
        let mut figure = Self {
            joints,
            turning,
            eases: Eases { root, turns },
            capsules: Capsule::all(member.body),
            target,
            from_parent,
            root: from_parent[0],
            local: target,
            at: [Vector::default(); SEGMENTS],
            axes: [Axes::default(); SEGMENTS],
        };
        figure.place();
        figure
    }

    pub fn root_moves(&self) -> bool {
        self.eases.root > R::ZERO
    }

    /// The segment whose joint moves segment `s`: its own, or the nearest above that turns. None where nothing does.
    pub fn moved_by(&self, s: usize) -> Option<usize> {
        let turning = self.turning & PATH[s];
        (turning != 0).then(|| turning.ilog2() as usize).or(self.root_moves().then_some(0))
    }

    /// Works out where the pose has each segment.
    pub fn place(&mut self) {
        (self.at[0], self.axes[0]) = (self.root, self.local[0].axes());
        for (s, &parent) in PARENT.iter().enumerate().skip(1) {
            self.at[s] = self.at[parent] + self.axes[parent].out(self.from_parent[s]);
            self.axes[s] = self.axes[parent].then(&self.local[s].axes());
        }
    }

    /// Whether every number of its pose is one.
    pub fn is_somewhere(&self) -> bool {
        let turns = self.local.iter().flat_map(|turn| turn.v.0.into_iter().chain([turn.w]));
        let numbers = self.at.iter().flat_map(|at| at.0).chain(turns);
        numbers.fold(R::ZERO, |sum, number| sum + number).get().is_finite()
    }

    /// `point` of segment `s`, in the group's frame.
    pub fn point(&self, s: usize, point: Vector<R>) -> Vector<R> {
        self.at[s] + self.axes[s].out(point)
    }

    /// Segment `s`'s joint from the pelvis.
    pub fn past_pelvis(&self, s: usize) -> Vector<R> {
        self.at[s] - self.at[0]
    }

    /// The pose's turn of segment `s` in its parent's frame.
    pub fn local(&self, s: usize) -> Rotation<R> {
        self.local[s]
    }

    /// The two axes that hinge `s` bends and turns about, in the group's frame.
    pub fn hinge_axes(&self, s: usize, axis: Vector<R>, along: Vector<R>) -> [Vector<R>; 2] {
        [self.axes[PARENT[s]].out(axis), self.axes[s].out(along)]
    }

    /// How far the pose is from its target, as [`Moves`]: of each turn, twice the sine of its half. That is what the
    /// pose's cost grows by as the joint turns on.
    pub fn offset(&self) -> Moves<R> {
        let mut offset = Moves { root: self.root - self.from_parent[0], ..Moves::default() };
        for (s, &parent) in PARENT.iter().enumerate() {
            offset.turns[s] = match self.joints[s] {
                Joint::Held => continue,
                Joint::Ball => {
                    let turn = self.since_target(s).twice_the_half_sine();
                    if s == 0 { turn } else { self.axes[parent].out(turn) }
                }
                Joint::Hinge { bent, turned, .. } => {
                    Vector([bent.sin + bent.sin, turned.sin + turned.sin, R::ZERO])
                }
            };
        }
        offset
    }

    /// What it costs to be this far from the target: half the square of each offset over its ease, and for a turn what
    /// that comes to on a sphere.
    pub fn cost(&self) -> R {
        let mut cost = R::ZERO;
        if self.root_moves() {
            cost = self.root_moved().squared() * R::of(0.5) / self.eases.root;
        }
        let offset = self.offset();
        for s in (0..SEGMENTS).filter(|s| self.turning >> s & 1 != 0) {
            // Of a half angle's sine: 4 (1 − cos) is 4 sin² / (1 + cos), which loses nothing where the angle is small.
            let of = |twice_sine: R, cos: R| twice_sine * twice_sine / (R::ONE + cos);
            let turned = match self.joints[s] {
                Joint::Held => continue,
                Joint::Ball => of(offset.turns[s].length(), self.since_target(s).w.abs()),
                Joint::Hinge { bent, turned, .. } => {
                    let [bend, turn, _] = offset.turns[s].0;
                    of(bend, bent.cos) + of(turn, turned.cos)
                }
            };
            cost = cost + turned / self.eases.turns[s];
        }
        cost
    }

    /// The turn that goes before the target's own at segment `s`, in its parent's axes.
    pub fn since_target(&self, s: usize) -> Rotation<R> {
        self.local[s].after(self.target[s].inverse())
    }

    /// How far the root has moved from its target.
    pub fn root_moved(&self) -> Vector<R> {
        self.root - self.from_parent[0]
    }

    /// How far the pelvis leans from its target, in radians, and about which axis.
    pub fn lean(&self) -> (R, Vector<R>) {
        let turn = self.since_target(0);
        let sine = turn.v.length();
        if sine < R::of(1e-9) {
            return (R::ZERO, Vector::default());
        }
        let half = sine.atan2(turn.w.abs());
        let by = R::ONE / sine;
        (half + half, turn.v.times(if turn.w < R::ZERO { -by } else { by }))
    }

    /// Whether the root is as far from its target as it may move or lean, or nearly.
    pub fn root_stopped(&self) -> bool {
        let near = |limit: f32| R::of(limit * ROOT_STOPPED);
        self.root_moved().length() > near(ROOT_REACH) || self.lean().0 > near(ROOT_LEAN)
    }

    /// Moves the pose by `scale` of `moves`, holds the root to its reach and its lean, and places the segments.
    pub fn step(&mut self, moves: &Moves<R>, scale: R) {
        if self.root_moves() {
            self.root = self.root + moves.root.times(scale);
        }
        for (s, &parent) in PARENT.iter().enumerate() {
            let turn = moves.turns[s].times(scale);
            match &mut self.joints[s] {
                Joint::Held => continue,
                Joint::Ball => {
                    let turn = if s == 0 { turn } else { self.axes[parent].own(turn) };
                    self.local[s] = Rotation::small(turn).after(self.local[s]).normalized();
                }
                Joint::Hinge { turns, bent, turned, .. } => {
                    *bent = bent.on(turn.0[0]);
                    if *turns {
                        *turned = turned.on(turn.0[1]);
                    }
                    self.set_hinge(s);
                }
            }
        }
        self.hold_root();
        self.place();
    }

    pub fn pose(&self) -> Pose<R> {
        let bent = self.joints.iter().filter_map(|joint| match joint {
            Joint::Hinge { bent, turned, .. } => Some([*bent, *turned]),
            _ => None,
        });
        let mut hinges = [[Half::NONE; 2]; HINGES];
        hinges.iter_mut().zip(bent).for_each(|(hinge, bent)| *hinge = bent);
        Pose { root: self.root, local: self.local, hinges }
    }

    /// Back to `pose`, and places the segments.
    pub fn go_back(&mut self, pose: &Pose<R>) {
        (self.root, self.local) = (pose.root, pose.local);
        let hinges = self.joints.iter_mut().filter_map(|joint| match joint {
            Joint::Hinge { bent, turned, .. } => Some([bent, turned]),
            _ => None,
        });
        for (now, then) in hinges.zip(pose.hinges) {
            now.into_iter().zip(then).for_each(|(now, then)| *now = then);
        }
        self.place();
    }

    /// Puts it at `pose`, each segment under its parent, as near as its joints come to that.
    pub fn put(&mut self, pose: &[Frame; SEGMENTS]) {
        self.root = Vector::of(pose[0].translation);
        for (s, frame) in pose.iter().enumerate() {
            let turn = Rotation::of(frame.rotation).after(self.target[s].inverse());
            match &mut self.joints[s] {
                Joint::Held => {}
                Joint::Ball => self.local[s] = Rotation::of(frame.rotation),
                Joint::Hinge { axis, along, bent, turned, .. } => {
                    // Only the bend moves the axis that it turns about, and what's left is the turn.
                    let own = self.target[s].turn(*along);
                    *bent = Half::between(own, turn.turn(own), *axis);
                    let left = bent.about(*axis).inverse().after(turn);
                    // Both signs are the same turn, and the short way round is the one that's told.
                    let sign = if left.w < R::ZERO { -R::ONE } else { R::ONE };
                    *turned = Half { cos: left.w * sign, sin: left.v.dot(own) * sign }.normalized();
                    self.set_hinge(s);
                }
            }
        }
        self.place();
    }

    /// How far the pose has segment `s`'s joint from its target.
    pub fn turned(&self, s: usize) -> Turned<R> {
        match self.joints[s] {
            Joint::Held => Turned::Held,
            Joint::Ball => Turned::Ball(self.since_target(s)),
            Joint::Hinge { bent, turned, .. } => Turned::Hinge([bent, turned]),
        }
    }

    /// Lays what an earlier solve added on this target, as far as its joints and its root still move, and places the
    /// segments.
    pub fn go_on(&mut self, root: Vector<R>, turns: &[Turned<R>; SEGMENTS]) {
        if self.root_moves() {
            self.root = self.from_parent[0] + root;
        }
        for (s, earlier) in turns.iter().enumerate() {
            match (&mut self.joints[s], earlier) {
                (Joint::Ball, Turned::Ball(turn)) => {
                    self.local[s] = turn.after(self.target[s]).normalized();
                }
                (Joint::Hinge { bent, turned, .. }, Turned::Hinge(halves)) => {
                    [*bent, *turned] = *halves;
                    self.set_hinge(s);
                }
                _ => {}
            }
        }
        self.place();
    }

    /// Bends hinge `s` by `more` radians and places the segments.
    pub fn bend(&mut self, s: usize, more: R) {
        if let Joint::Hinge { bent, .. } = &mut self.joints[s] {
            *bent = bent.by(more);
            self.set_hinge(s);
            self.place();
        }
    }

    fn set_hinge(&mut self, s: usize) {
        if let Joint::Hinge { axis, along, bent, turned, .. } = self.joints[s] {
            self.local[s] = bent.about(axis).after(self.target[s]).after(turned.about(along)).normalized();
        }
    }

    /// No step leaves the root more than a hair past its two limits, whatever its rows say.
    fn hold_root(&mut self) {
        let (moved, most) = (self.root_moved(), R::of(ROOT_REACH * ROOT_REACH_HELD));
        let far = moved.length();
        if far > most {
            self.root = self.from_parent[0] + moved.times(most / far);
        }
        let ((lean, axis), most) = (self.lean(), R::of(ROOT_LEAN * ROOT_LEAN_HELD));
        if lean > most {
            let (sin, cos) = (most * R::of(0.5)).sin_cos();
            self.local[0] = Rotation { v: axis.times(sin), w: cos }.after(self.target[0]).normalized();
        }
    }

    /// Each segment's frame under its parent, as the target was given.
    pub fn frames(&self) -> [Frame; SEGMENTS] {
        std::array::from_fn(|s| {
            let translation = if s == 0 { self.root } else { self.from_parent[s] };
            Frame { translation: translation.get(), rotation: self.local[s].get() }
        })
    }
}

fn is_upper_arm(segment: SegmentId) -> bool {
    matches!(segment, SegmentId::LeftUpperArm | SegmentId::RightUpperArm)
}
