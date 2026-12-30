//! What a group says: what happened in it, and why a call did nothing.

use sapphire_contact::{Cap, ContactId, ContactKey, GroupKey, LeftOut, MemberKey, Source};
use thiserror::Error;

use crate::leave::Torn;

/// Who somebody is, as the stage numbers them. A character that swaps its body is somebody else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Who {
    pub number: u64,
    pub body: u32,
}

/// Something that happened in a group. **The simulation reads none of these:** what's judged by a pose is judged once a
/// frame, so another frame rate can say it a few ticks sooner or later, or not at all. Nor does it read what hangs on
/// that: [`Groups::seat`](crate::Groups::seat), [`Groups::next_generation`](crate::Groups::next_generation) and the errors
/// of [`Groups::add_member`](crate::Groups::add_member). Those are for scenes and the stage.
///
/// So the simulation never learns that a hold of its own has ended here, and needn't: a hand that couldn't reach is a matter
/// of the picture. It takes a new generation when it decides on a new grab, and its wishes reach the stage as data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupEvent {
    pub group: GroupKey,
    /// The group's tick it happened in, or the next one if it happened between two.
    pub tick: u64,
    pub what: What,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// Somebody new can't be posed with the others yet, so nothing that's wanted of them begins. It's tried again, and
    /// said once.
    Waits(MemberKey),
    /// A wish of this source's can't be had.
    Refused(ContactKey, Source, Refusal),
    /// It's held, and as close as it should be. Said once until it ends.
    Met(ContactKey),
    /// It was in force, and has let go. For good, but for [`Why::GaveWay`].
    Ended(ContactKey, Why),
    /// Out of the group, and free for another. None if they were told to part, and else how they were torn out: by the
    /// game's word, or by the group itself ([`Torn::Unread`], [`Torn::TooFar`]).
    Left(MemberKey, Who, Option<Torn>),
    /// The last one of the group, whose key names nothing now.
    GroupEnded,
}

/// Why a wish can't be had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It's on somebody who isn't in the group, or who's on the way out. It was dropped, and does nothing until it's asked
    /// for again.
    NotHere,
    /// It's mandatory, and other mandatory ones keep it out. It stays on its list, and comes in once it can. Said once
    /// until then.
    Mandatory(LeftOut),
    /// There's no room for it: those that go before it fill a limit. It stays on its list, and comes in once there is. Said
    /// once until then, and not of one that has [given way](Why::GaveWay).
    NoRoom(Cap),
}

/// Why a contact ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Nobody asks for it any more.
    Asked,
    /// Another went first, or there was no room, also for the dearer facing that was asked of it. It may come back under the
    /// same key.
    GaveWay,
    /// It stayed open: whoever should hold it can't reach.
    Open,
    /// The group couldn't be posed as it was for a quarter of a second, so all its holds were let go.
    Deep,
    /// One of the two was torn out.
    Torn,
}

/// Why a call did nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum GroupError {
    #[error("the key names no group")]
    NoGroup,
    #[error("there are as many groups as there may be")]
    TooManyGroups,
    #[error("the group has as many members as it may")]
    GroupIsFull,
    #[error("all groups together have as many members as they may")]
    TooManyMembers,
    /// Somebody who was told to part is in the group until their last contact has let go.
    #[error("they're in a group already: {0:?}")]
    AlreadyInGroup(GroupKey),
    #[error("the place has had every number there is")]
    OutOfNumbers,
    #[error("{0:?} asks for more contacts than a group holds")]
    TooMany(Source),
    #[error("one generation of contact {} is asked for twice, differently", .0.number())]
    AskedTwice(ContactId),
    /// Whatever the generation. It's free again once the other's list hasn't got it any more.
    #[error("contact {} is another source's: {of:?}'s", contact.number())]
    AnothersNumber { contact: ContactId, of: Source },
    #[error("contact {} can't be asked of a group: {why}", contact.number())]
    CantHold { contact: ContactId, why: Unfit },
}

/// What makes a contact one that no group holds, whoever is in it. The first three are still to be built (M7 I5's third
/// part and I10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum Unfit {
    #[error("two bodies can't be told to keep apart yet")]
    KeepOut,
    #[error("nobody finds a place in the world for it yet")]
    World,
    #[error("a group knows no props yet")]
    Prop,
    /// Only what's at its full weight is met or found open, so an arm would hang half-way for good. It ramps through a part
    /// weight, or follows its caller's curve through it.
    #[error("it would stay at part weight, where nobody judges it")]
    PartWeight,
    #[error("it would take over five seconds to come in or to let go")]
    TooSlow,
    #[error("the body has no such anchor, or none that can act")]
    NoAnchor,
}
