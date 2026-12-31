//! Leaving a group: how somebody is torn out, and what they take along of how they were drawn.

use sapphire_body::{Body, Frame, Offset, SegmentId};
use sapphire_contact::{GroupClock, MemberKey};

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

/// How a character was drawn when it left, against what its own clip gave: it lays this on its next poses, and it fades.
/// So nobody jumps back into their clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept(pub(crate) Offset);

impl Kept {
    /// Fades by the time since it was last drawn, `span` subticks ([`GroupClock::SUBTICKS`] a tick), and adds what's left to
    /// this frame's segments of the same body. No point of the body goes more than 50 mm a tick by it, nor any joint more
    /// than 10°. A span of 0 keeps it whole, as somebody who falls needs until their ragdoll has begun. False once nothing
    /// is left.
    pub fn lay_on(&mut self, body: &Body, segments: &mut [Frame; SegmentId::COUNT], span: u64) -> bool {
        if span > 0 {
            let ticks = span as f32 / GroupClock::SUBTICKS as f32;
            self.0 = self.0.toward(&Offset::NOTHING, ticks, body, segments);
        }
        *segments = self.0.on(segments);
        !self.0.is_nothing()
    }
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
        let (who, kept) = (seat.who, Kept(seat.added.clone()));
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
        (why.is_drawn_on() && !kept.0.is_nothing()).then_some((who, kept))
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
        let (who, kept) = (seat.who, Kept(seat.added.clone()));
        self.drop_wishes(member);
        self.empty(member, Why::Asked);
        self.say(What::Left(member, who, None));
        (!kept.0.is_nothing()).then_some((who, kept))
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
        self.is_stale = true;
        self.tries.begin_afresh();
    }

    /// Whether a contact in force is on a member.
    fn is_held(&self, member: MemberKey) -> bool {
        self.contacts.rows().iter().any(|row| !has_let_go(row) && names(row.contact().spec(), member))
    }
}
