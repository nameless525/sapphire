//! What a group says: what became of its holds, what happened to its contacts and members, and why a call did nothing.

use sapphire_contact::{Cap, ContactKey, GroupKey, MemberKey};
use thiserror::Error;

use crate::hold::HoldKey;
use crate::leave::Torn;

/// Who somebody is, as the stage numbers them. A character that swaps its body is somebody else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Who {
    pub number: u64,
    pub body: u32,
}

/// Something that happened to a hold. **The simulation reads none of these:** what's judged by a pose is judged once a frame,
/// so another frame rate can say it a few ticks sooner or later, or not at all. They're for scenes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoldEvent {
    pub hold: HoldKey,
    /// The group's tick it happened in, or the next one if it happened between two.
    pub tick: u64,
    pub what: HoldNews,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldNews {
    /// It can't be had yet, and is tried again until it can. Said once until it has begun.
    Waits,
    /// All that it requires is where it should be. Said again each time that it has opened and closes.
    Begun,
    /// It had begun, and has let go: somebody is out of reach, or a hold that goes before it has a hand. It's tried again.
    Opened,
    /// Nothing more comes of it. Said once of every hold, when that's decided and not when the last hand is home.
    Ended(Ending),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// Whoever asked for it said so.
    LetGo,
    /// One of its people is out of the group: gone, fallen, or somewhere else at once.
    Left,
}

/// Why there's no hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum NoHold {
    #[error("there are as many groups, or people in them, as there may be, or their contacts")]
    NoRoom,
    #[error("they're in two groups already")]
    TwoGroups,
    /// However many leave.
    #[error("it has more people or contacts than a group may have")]
    TooMany,
    #[error("it's a hold for another number of people, or somebody is in it twice")]
    WrongPeople,
    #[error("a body has no such anchor, or none that can act")]
    NoAnchor,
}

/// Something that happened in a group to one contact or member. It says more than whoever asks for a hold wants to know, and
/// the simulation reads none of it either.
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
    /// There's no room for it, as those that go before it fill a limit, and its hold does without. Said once until there is.
    NoRoom(ContactKey, Cap),
    /// It's held, and as close as it should be. Said once until it ends.
    Met(ContactKey),
    /// It was in force, and has let go. If its hold comes back it does under another key.
    Ended(ContactKey, Why),
    /// Out of the group, and free for another. None if no hold names them any more, and else how they were torn out: by the
    /// stage's word, or by the group itself ([`Torn::Unread`], [`Torn::TooFar`]).
    Left(MemberKey, Who, Option<Torn>),
    /// The last one of the group, whose key names nothing now.
    GroupEnded,
}

/// Why a contact ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Nobody asks for it any more.
    Asked,
    /// Another went first, or there was no room, also for the dearer facing that was asked of it. It's asked for again.
    GaveWay,
    /// It stayed open: whoever should hold it can't reach.
    Open,
    /// The group couldn't be posed as it was for a quarter of a second, so all its holds were let go.
    Deep,
    /// One of the two was torn out.
    Torn,
}
