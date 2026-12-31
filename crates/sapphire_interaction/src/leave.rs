//! Leaving a group: how somebody is torn out, and what they take along of how they were drawn.

use std::f32::consts::PI;

use sapphire_body::{Body, Frame, ProxyId, SegmentId};
use sapphire_contact::{GroupClock, MemberKey};
use sapphire_math::det::{quat_angle_between, quat_conjugate, quat_mul, quat_normalize, quat_slerp};
use sapphire_math::{Quat, Vec3};

use crate::event::{GroupEvent, Refusal, What, Who, Why};
use crate::group::{Group, Standing, has_let_go, key_of};
use crate::wishes::names;

/// A pose: a frame a segment under its parent's, and the pelvis's in the character's own space.
pub(crate) type Pose = [Frame; SegmentId::COUNT];

/// How somebody goes who has no time to part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Torn {
    /// Something else moves them now, such as a blow.
    Forced,
    /// They fell. Their ragdoll begins at the pose drawn.
    Fell,
    /// They're somewhere else at once: a teleport, a cut, a restart.
    Moved,
    /// They aren't there any more.
    Gone,
    /// Nobody can read how they stand. The group itself tears them out for it, after a quarter of a second.
    Unread,
    /// They're so far from most of the others that one solve can't reach both, 256 m. The group itself does this too.
    TooFar,
}

impl Torn {
    /// Whether partners let go over a few ticks, and don't just lose them.
    pub(crate) fn leaves_a_ghost(self) -> bool {
        self != Self::Moved
    }

    /// Whether they go on being drawn from where they were.
    pub(crate) fn is_drawn_on(self) -> bool {
        matches!(self, Self::Forced | Self::Fell)
    }
}

/// How far each joint may turn a tick where a pose fades, in radians.
const MOST_TURN: f32 = 10.0 * PI / 180.0;
/// Less than this can't be seen, in metres and in radians a joint.
const NOTHING_WAY: f32 = 1e-5;
const NOTHING_TURN: f32 = 1e-4;

/// How a character was drawn when it left, against what its own clip gave: it lays this on its next poses, and it fades.
/// So nobody jumps back into their clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    /// How far the pelvis was moved, in the character's own space.
    moved: Vec3,
    /// The turn that goes before each segment's own, in its parent's axes.
    turned: [Quat; SegmentId::COUNT],
}

impl Kept {
    /// How far anybody may be drawn elsewhere than they were in a tick, in metres, beyond what their clip and their own way
    /// do: this for the point of the body that goes farthest. A hand moves by all the joints above it, so a bound on the
    /// joints alone lets it jump. With half as much an arm that has to go round somebody comes too late.
    pub const MOST_WAY: f32 = 0.05;

    pub(crate) const NOTHING: Self = Self { moved: Vec3::ZERO, turned: [Quat::IDENTITY; SegmentId::COUNT] };

    /// What `drawn` adds to `target`.
    pub(crate) fn between(target: &Pose, drawn: &Pose) -> Self {
        Self {
            moved: drawn[0].translation - target[0].translation,
            turned: std::array::from_fn(|s| {
                quat_normalize(quat_mul(drawn[s].rotation, quat_conjugate(target[s].rotation)))
            }),
        }
    }

    /// The same for a body `by` times as large.
    #[must_use]
    pub fn at_size(&self, by: f32) -> Self {
        Self { moved: self.moved * by, ..self.clone() }
    }

    /// `target` with this added.
    pub(crate) fn on(&self, target: &Pose) -> Pose {
        let mut pose = *target;
        pose[0].translation += self.moved;
        for (frame, &turn) in pose.iter_mut().zip(&self.turned) {
            frame.rotation = quat_normalize(quat_mul(turn, frame.rotation));
        }
        pose
    }

    /// The largest turn between a joint's part of this and of `other`.
    fn turn_to(&self, other: &Self) -> f32 {
        let turns = self.turned.iter().zip(&other.turned).map(|(&one, &two)| quat_angle_between(one, two));
        turns.fold(0.0, f32::max)
    }

    pub(crate) fn is_nothing(&self) -> bool {
        self.moved.length() < NOTHING_WAY && self.turn_to(&Self::NOTHING) < NOTHING_TURN
    }

    /// As far from this toward `to` as may be drawn after `ticks`, for a body whose clip has it at `target`. All joints go the
    /// same share of their way, so a hand goes straight.
    pub(crate) fn toward(&self, to: &Self, ticks: f32, body: &Body, target: &Pose) -> Self {
        let part = |share: f32| Self {
            moved: self.moved.lerp(to.moved, share),
            turned: std::array::from_fn(|s| quat_slerp(self.turned[s], to.turned[s], share)),
        };
        let from = Body::in_model(&self.on(target));
        let is_too_far = |share: f32| {
            farthest(body, &from, &Body::in_model(&part(share).on(target))) > Self::MOST_WAY * ticks
        };
        let turn = self.turn_to(to);
        let mut share = if turn > MOST_TURN * ticks { MOST_TURN * ticks / turn } else { 1.0 };
        if is_too_far(share) {
            // The way grows with the share. Halved 16 times it's as good as exact, and never past the bound.
            let (mut near, mut far) = (0.0, share);
            for _ in 0..16 {
                let middle = (near + far) / 2.0;
                if is_too_far(middle) { far = middle } else { near = middle }
            }
            share = near;
        }
        if share < 1.0 { part(share) } else { to.clone() }
    }

    /// How far a point of a body goes at most from this to `other`, whose clip has it at `target`.
    pub(crate) fn way_to(&self, other: &Self, body: &Body, target: &Pose) -> f32 {
        farthest(body, &Body::in_model(&self.on(target)), &Body::in_model(&other.on(target)))
    }

    /// Fades by the time since it was last drawn, `span` subticks ([`GroupClock::SUBTICKS`] a tick), and adds what's left to
    /// this frame's segments of the same body. No point of the body goes more than 50 mm a tick by it, nor any joint more
    /// than 10°. A span of 0 keeps it whole, as somebody who falls needs until their ragdoll has begun. False once nothing
    /// is left.
    pub fn lay_on(&mut self, body: &Body, segments: &mut [Frame; SegmentId::COUNT], span: u64) -> bool {
        if span > 0 {
            *self = self.toward(&Self::NOTHING, span as f32 / GroupClock::SUBTICKS as f32, body, segments);
        }
        *segments = self.on(segments);
        !self.is_nothing()
    }
}

/// How far the point of a body goes that goes farthest between two poses, given in the character's own space.
fn farthest(body: &Body, from: &Pose, to: &Pose) -> f32 {
    let of_proxy = |&id: &ProxyId| {
        let proxy = body.proxy(id);
        let [from, to] = [from, to].map(|pose| pose[proxy.segment.index()]);
        let turn = quat_angle_between(from.rotation, to.rotation);
        // On a segment, what goes farthest is at one of the capsule's ends, and its skin goes by the turn beyond.
        let ends = [(proxy.a, proxy.radius_a), (proxy.b, proxy.radius_b)];
        let way = ends.map(|(end, radius)| {
            let end = Vec3::from_array(end);
            from.point(end).distance(to.point(end)) + turn * radius
        });
        way[0].max(way[1])
    };
    ProxyId::ALL.iter().map(of_proxy).fold(0.0, f32::max)
}

/// Leaving. Whoever is told to part lets go first. Whoever is torn out leaves a ghost, which is a seat that nobody has:
/// its owner with their last target, for those who held them to let go of. No wish names either from the moment it's told.
impl Group {
    /// Tells a member to go, and says what they leave with if nothing holds them. If something does, [`Self::solve`] lets go
    /// of it with the next tick.
    pub(crate) fn part(&mut self, member: MemberKey) -> Option<(Who, Kept)> {
        self.drop_wishes(member);
        if !self.is_held(member) {
            return self.leave(member);
        }
        self.seat_mut(member)?.standing = Standing::Parting;
        None
    }

    /// Takes a member out at once, and says what they leave with if they're drawn on from there.
    pub(crate) fn tear(&mut self, member: MemberKey, why: Torn) -> Option<(Who, Kept)> {
        self.drop_wishes(member);
        let now = self.clock.tick();
        let holds_somebody = self.is_held(member);
        let seat = self.seat_mut(member)?;
        let (who, kept) = (seat.who, seat.added.clone());
        seat.standing = Standing::Ghost { since: now };
        // What they gave for this frame isn't what was solved.
        seat.given_clip = seat.target;
        // What holds a ghost lets go with the next tick.
        if !holds_somebody || !why.leaves_a_ghost() {
            self.empty(member, Why::Torn);
        }
        // A ghost's soles are free, which its partners' hands may show.
        self.is_stale = true;
        self.say(What::Left(member, who, Some(why)));
        (why.is_drawn_on() && !kept.is_nothing()).then_some((who, kept))
    }

    /// The frame is over: whoever has let go leaves, and so do ghosts. Hands over what each keeps, and says whether
    /// the group is to go.
    pub(crate) fn end_frame(&mut self, mut kept: impl FnMut((Who, Kept))) -> bool {
        for slot in 0..self.seats.len() {
            let Some(seat) = &self.seats[slot] else { continue };
            let (member, standing) = (seat.key, seat.standing);
            if self.is_held(member) {
                continue;
            }
            match standing {
                Standing::Parting => self.leave(member).into_iter().for_each(&mut kept),
                Standing::Ghost { .. } => self.empty(member, Why::Torn),
                Standing::New { .. } | Standing::In => {}
            }
        }
        // Who was here and is gone took a number.
        let was_used = self.generations.iter().any(|&generation| generation > 0);
        let is_over = was_used && self.living().next().is_none();
        if is_over {
            for slot in 0..self.seats.len() {
                if let Some(ghost) = self.seats[slot].as_ref().map(|seat| seat.key) {
                    self.empty(ghost, Why::Torn);
                }
            }
            self.say(What::GroupEnded);
        }
        is_over
    }

    fn leave(&mut self, member: MemberKey) -> Option<(Who, Kept)> {
        let seat = self.seat_mut(member)?;
        let (who, kept) = (seat.who, seat.added.clone());
        self.drop_wishes(member);
        self.empty(member, Why::Asked);
        self.say(What::Left(member, who, None));
        (!kept.is_nothing()).then_some((who, kept))
    }

    fn drop_wishes(&mut self, member: MemberKey) {
        let (group, tick) = (self.key, self.clock.tick());
        let Self { wishes, events, .. } = self;
        wishes.drop_on(member, |source, spec| {
            let what = What::Refused(key_of(group, spec), source, Refusal::NotHere);
            events.push(GroupEvent { group, tick, what });
        });
    }

    /// Clears a seat. What's still in force on it ends now.
    pub(crate) fn empty(&mut self, member: MemberKey, because: Why) {
        let (group, tick) = (self.key, self.clock.tick());
        let Self { contacts, notes, events, seats, .. } = self;
        for row in contacts.rows().iter().filter(|row| names(row.contact().spec(), member)) {
            let noted = notes.ended(row.key());
            if !has_let_go(row) {
                let what = What::Ended(row.key(), noted.unwrap_or(because));
                events.push(GroupEvent { group, tick, what });
            }
        }
        contacts.unbind_member(member).expect("whoever has a seat is bound");
        seats[member.slot()] = None;
        self.is_stale = true;
        self.tries.begin_afresh();
    }

    /// Whether a contact in force is on a member.
    fn is_held(&self, member: MemberKey) -> bool {
        self.contacts.rows().iter().any(|row| !has_let_go(row) && names(row.contact().spec(), member))
    }
}
