//! Leaving a group: how somebody is torn out, and what they take along of how they were drawn.

use std::f32::consts::PI;

use sapphire_body::{Frame, SegmentId};
use sapphire_contact::{ContactSet, DEFAULT_RAMP_TICKS, GroupClock, MemberKey};
use sapphire_math::det::{quat_angle_between, quat_conjugate, quat_mul, quat_normalize, quat_slerp};
use sapphire_math::{Quat, Vec3};

use crate::event::{GroupEvent, Refusal, What, Who, Why};
use crate::group::{Group, Standing, has_let_go};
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

/// The most that what's kept fades in a tick, in metres and in radians a joint.
const FADE_WAY: f32 = 0.05;
const FADE_TURN: f32 = 10.0 * PI / 180.0;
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

    /// `target` with this added.
    pub(crate) fn on(&self, target: &Pose) -> Pose {
        let mut pose = *target;
        pose[0].translation += self.moved;
        for (frame, &turn) in pose.iter_mut().zip(&self.turned) {
            frame.rotation = quat_normalize(quat_mul(turn, frame.rotation));
        }
        pose
    }

    /// How many ticks it takes to fade.
    fn ticks_left(&self) -> f32 {
        let turn =
            self.turned.iter().map(|&turn| quat_angle_between(Quat::IDENTITY, turn)).fold(0.0, f32::max);
        let way = self.moved.length();
        if way < NOTHING_WAY && turn < NOTHING_TURN { 0.0 } else { (way / FADE_WAY).max(turn / FADE_TURN) }
    }

    pub(crate) fn is_nothing(&self) -> bool {
        self.ticks_left() == 0.0
    }

    /// Adds it to a pose's segments, and fades it by the time until the next: `span` subticks
    /// ([`GroupClock::SUBTICKS`] a tick). It fades as one, by at most 50 mm at the pelvis and 10° a joint a tick, so a hand
    /// goes straight home. A span of 0 keeps it whole, as somebody who falls needs until their ragdoll has begun. False
    /// once nothing is left.
    pub fn lay_on(&mut self, segments: &mut [Frame; SegmentId::COUNT], span: u64) -> bool {
        *segments = self.on(segments);
        let (left, gone) = (self.ticks_left(), span as f32 / GroupClock::SUBTICKS as f32);
        if gone >= left {
            *self = Self::NOTHING;
            return false;
        }
        let share = 1.0 - gone / left;
        self.moved *= share;
        for turn in &mut self.turned {
            *turn = quat_slerp(Quat::IDENTITY, *turn, share);
        }
        true
    }
}

/// Leaving. Whoever is told to part lets go first. Whoever is torn out leaves a ghost, which is a seat that nobody has:
/// where its owner was last drawn, for those who held them to let go of. No wish names either from the moment it's told.
impl Group {
    /// Lets go of a member who asked for it, and says what they leave with if nothing holds them.
    pub(crate) fn part(&mut self, member: MemberKey) -> Option<(Who, Kept)> {
        self.seat_mut(member)?.is_parting = true;
        self.drop_wishes(member);
        self.leave_if_free(member)
    }

    /// Takes a member out at once, and says what they leave with if they're drawn on from there.
    pub(crate) fn tear(&mut self, member: MemberKey, why: Torn) -> Option<(Who, Kept)> {
        self.drop_wishes(member);
        let now = self.clock.tick();
        let holds_somebody = self.is_held(member);
        let seat = self.seat_mut(member)?;
        let (who, kept) = (seat.who, seat.added.clone());
        seat.standing = Standing::Ghost { since: now };
        if holds_somebody && why.leaves_a_ghost() {
            let Self { contacts, holds, .. } = self;
            let mut picked = [None; ContactSet::MAX_ROWS];
            for (picked, row) in picked.iter_mut().zip(contacts.rows()) {
                *picked = names(row.contact().spec(), member).then_some(row.key());
            }
            for key in picked.into_iter().flatten() {
                if contacts.release(key, DEFAULT_RAMP_TICKS).is_ok() {
                    holds.let_go(key, Why::Torn);
                }
            }
        } else {
            self.empty(member, Why::Torn);
        }
        self.say(What::Left(member, who));
        (why.is_drawn_on() && !kept.is_nothing()).then_some((who, kept))
    }

    /// The frame is over: whoever has let go leaves, and so do ghosts. Hands over what each keeps, and says whether
    /// the group is to go.
    pub(crate) fn end_frame(&mut self, mut kept: impl FnMut((Who, Kept))) -> bool {
        for slot in 0..self.seats.len() {
            let Some(seat) = &self.seats[slot] else { continue };
            let member = seat.key;
            if self.is_over && !seat.is_ghost() {
                self.leave(member, Why::Cut).into_iter().for_each(&mut kept);
            } else if seat.is_parting && !seat.is_ghost() {
                self.leave_if_free(member).into_iter().for_each(&mut kept);
            } else if seat.is_ghost() && !self.is_held(member) {
                self.empty(member, Why::Torn);
            }
        }
        // Who was here and is gone took a number.
        let was_used = self.generations.iter().any(|&generation| generation > 0);
        self.is_over |= was_used && self.living().next().is_none();
        if self.is_over {
            for slot in 0..self.seats.len() {
                if let Some(ghost) = self.seats[slot].as_ref().map(|seat| seat.key) {
                    self.empty(ghost, Why::Cut);
                }
            }
            self.say(What::GroupEnded);
        }
        self.is_over
    }

    fn leave_if_free(&mut self, member: MemberKey) -> Option<(Who, Kept)> {
        if self.is_held(member) { None } else { self.leave(member, Why::Asked) }
    }

    fn leave(&mut self, member: MemberKey, because: Why) -> Option<(Who, Kept)> {
        let seat = self.seat_mut(member)?;
        let (who, kept) = (seat.who, seat.added.clone());
        self.drop_wishes(member);
        self.empty(member, because);
        self.say(What::Left(member, who));
        (!kept.is_nothing()).then_some((who, kept))
    }

    fn drop_wishes(&mut self, member: MemberKey) {
        let (group, tick) = (self.key, self.clock.tick());
        let Self { wishes, events, .. } = self;
        wishes.drop_on(member, |contact| {
            let what = What::Refused(contact, Refusal::NotHere);
            events.push(GroupEvent { group, tick, what });
        });
    }

    /// Clears a seat. What's still in force on it ends now.
    pub(crate) fn empty(&mut self, member: MemberKey, because: Why) {
        let (group, tick) = (self.key, self.clock.tick());
        let Self { contacts, holds, events, seats, .. } = self;
        for row in contacts.rows().iter().filter(|row| names(row.contact().spec(), member)) {
            let noted = holds.ended(row.key());
            if !has_let_go(row) {
                let what = What::Ended(row.key(), noted.unwrap_or(because));
                events.push(GroupEvent { group, tick, what });
            }
        }
        contacts.unbind_member(member).expect("whoever has a seat is bound");
        seats[member.slot()] = None;
    }

    /// Whether a contact in force is on a member.
    fn is_held(&self, member: MemberKey) -> bool {
        self.contacts.rows().iter().any(|row| !has_let_go(row) && names(row.contact().spec(), member))
    }
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec3;
    use sapphire_math::det::quat_from_axis_angle;

    use super::*;

    #[test]
    fn what_is_kept_fades_as_one_and_no_faster_than_it_may() {
        const TICK: u64 = GroupClock::SUBTICKS as u64;
        // The turn takes 9.4 ticks, and the way alone would take four.
        let mut kept = Kept { moved: Vec3::X * 0.2, ..Kept::NOTHING };
        kept.turned[SegmentId::Chest.index()] = quat_from_axis_angle(Vec3::Z, 94.0_f32.to_radians());
        for tick in 0..10 {
            let mut pose = [Frame::IDENTITY; SegmentId::COUNT];
            let goes_on = kept.lay_on(&mut pose, TICK);
            let left = 1.0 - tick as f32 / 9.4;
            let turn =
                quat_angle_between(Quat::IDENTITY, pose[SegmentId::Chest.index()].rotation).to_degrees();
            assert!((turn - 94.0 * left).abs() < 0.05, "{turn} degrees at tick {tick}");
            assert!((pose[0].translation.x - 0.2 * left).abs() < 1e-4, "{} m", pose[0].translation.x);
            assert_eq!(goes_on, tick < 9, "tick {tick}");
        }
        assert!(kept.is_nothing());
    }
}
