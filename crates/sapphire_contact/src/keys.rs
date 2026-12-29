//! The names contacts go by: groups, members, props, anchors and the contacts themselves.
//!
//! A key that names something which can go away carries a generation, so a slot used again never answers to
//! its former owner's key. A key with a range is checked once, when it's made, and nothing downstream has to
//! check it again.

/// One run of one contact group. A group's slot is used again after it dissolves, with a higher generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupKey {
    /// The run of the game the group belongs to, so a key kept across a restart names nothing.
    pub run: u64,
    /// The group's slot in its owner.
    pub slot: u8,
    /// Which use of that slot this is.
    pub generation: u32,
}

/// A member's place in its group and which occupant of that place it is. A character that leaves and comes back
/// takes a higher generation, so contacts made with the first don't hold the second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MemberKey {
    slot: u8,
    generation: u32,
}

impl MemberKey {
    /// How many places a group has, those of members on their way in or out included. A member's
    /// slot is also its lane in the buffer its pose is solved in, which is this wide.
    pub const SLOTS: usize = 8;

    /// None for a slot past the group's places.
    #[must_use]
    pub const fn new(slot: u8, generation: u32) -> Option<Self> {
        if (slot as usize) < Self::SLOTS { Some(Self { slot, generation }) } else { None }
    }

    /// Always under [`Self::SLOTS`].
    #[must_use]
    pub const fn slot(self) -> usize {
        self.slot as usize
    }

    #[must_use]
    pub const fn generation(self) -> u32 {
        self.generation
    }
}

/// A prop's place in its group, and which prop there it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PropKey {
    slot: u8,
    generation: u32,
}

impl PropKey {
    /// How many props a group holds.
    pub const SLOTS: usize = 8;

    /// None for a slot past the group's places.
    #[must_use]
    pub const fn new(slot: u8, generation: u32) -> Option<Self> {
        if (slot as usize) < Self::SLOTS { Some(Self { slot, generation }) } else { None }
    }

    /// Always under [`Self::SLOTS`].
    #[must_use]
    pub const fn slot(self) -> usize {
        self.slot as usize
    }

    #[must_use]
    pub const fn generation(self) -> u32 {
        self.generation
    }
}

/// A named point on a body, such as a palm or a heel, by its number in the body profile: 0 to 66 are the
/// standard ones and 72 to 103 a body's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AnchorId(u8);

impl AnchorId {
    /// One past the highest number.
    pub const LIMIT: usize = 104;
    /// The first of a body's own anchors.
    pub(crate) const FIRST_CUSTOM: u8 = 72;
    /// The numbers from here to the first custom one are kept for standard anchors still to come.
    const FIRST_RESERVED: u8 = 67;

    /// None for a reserved number (67 to 71) or one past the last.
    #[must_use]
    pub const fn new(number: u8) -> Option<Self> {
        let standard = number < Self::FIRST_RESERVED;
        let custom = number >= Self::FIRST_CUSTOM && (number as usize) < Self::LIMIT;
        if standard || custom { Some(Self(number)) } else { None }
    }

    #[must_use]
    pub const fn number(self) -> u8 {
        self.0
    }

    pub(crate) const fn index(self) -> usize {
        self.0 as usize
    }
}

/// A flat patch of a prop that can carry weight, such as a seat, by its place in the prop's profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PatchId(u8);

impl PatchId {
    /// How many patches a prop has at most.
    pub const LIMIT: u8 = 16;

    /// None past the last patch a prop can have.
    #[must_use]
    pub const fn new(number: u8) -> Option<Self> {
        if number < Self::LIMIT { Some(Self(number)) } else { None }
    }

    #[must_use]
    pub const fn number(self) -> u8 {
        self.0
    }
}

/// A named point on a prop, such as a cup's handle, by its place in the prop's profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PropAnchorId(u8);

impl PropAnchorId {
    /// How many anchors a prop has at most.
    pub const LIMIT: u8 = 32;

    /// None past the last anchor a prop can have.
    #[must_use]
    pub const fn new(number: u8) -> Option<Self> {
        if number < Self::LIMIT { Some(Self(number)) } else { None }
    }

    #[must_use]
    pub const fn number(self) -> u8 {
        self.0
    }
}

/// A contact's number in its group, unique among the contacts in force. A number is used again with a higher
/// generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContactId(u16);

impl ContactId {
    /// How many numbers a group has. It remembers the last generation of each, so that an old key never names a
    /// new contact.
    pub const LIMIT: usize = 512;

    /// None past the group's last number.
    #[must_use]
    pub const fn new(number: u16) -> Option<Self> {
        if (number as usize) < Self::LIMIT { Some(Self(number)) } else { None }
    }

    #[must_use]
    pub const fn number(self) -> u16 {
        self.0
    }

    pub(crate) const fn index(self) -> usize {
        self.0 as usize
    }
}

/// What a solver keys a contact's history by inside its group: a pinned point, a warm start. A key can come back
/// after its contact has gone, so the history is dropped as soon as the key has nothing in force, unless another
/// contact in force says that it took over from this one and so has it now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LatchKey {
    pub group_generation: u32,
    pub contact: ContactId,
    pub generation: u32,
}

/// One contact as whoever asked for it knows it: its number and which use of the number it is. It names nothing
/// while that contact isn't in force, even if the same hand or number is in use again. One that only made way for
/// another comes back under the same key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContactKey {
    pub group: GroupKey,
    pub contact: ContactId,
    pub generation: u32,
}

impl ContactKey {
    /// The key without its run and slot, for tables that live inside the group.
    #[must_use]
    pub const fn latch(self) -> LatchKey {
        LatchKey {
            group_generation: self.group.generation,
            contact: self.contact,
            generation: self.generation,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_number_is_in_its_range_or_refused() {
        for number in 0..=u8::MAX {
            let anchor = number <= 66 || (72..=103).contains(&number);
            assert_eq!(AnchorId::new(number).map(AnchorId::number), anchor.then_some(number));
            assert_eq!(PatchId::new(number).is_some(), number < 16);
            assert_eq!(PropAnchorId::new(number).is_some(), number < 32);
            assert_eq!(MemberKey::new(number, 7).map(MemberKey::slot), (number < 8).then_some(number.into()));
            assert_eq!(PropKey::new(number, 7).map(PropKey::slot), (number < 8).then_some(number.into()));
        }
    }

    #[test]
    fn a_contact_number_is_one_of_512() {
        assert_eq!(ContactId::new(511).map(ContactId::number), Some(511));
        assert_eq!((ContactId::new(512), ContactId::new(u16::MAX)), (None, None));
    }

    #[test]
    fn a_latch_forgets_only_the_run_and_the_slot() {
        const SEVEN: ContactId = ContactId(7);
        let group = GroupKey { run: 4, slot: 1, generation: 2 };
        let key = ContactKey { group, contact: SEVEN, generation: 1 };
        assert_eq!(key.latch(), LatchKey { group_generation: 2, contact: SEVEN, generation: 1 });
        let elsewhere = ContactKey { group: GroupKey { slot: 2, ..group }, ..key };
        assert_ne!(key, elsewhere);
        assert_eq!(key.latch(), elsewhere.latch());
        assert_ne!(key.latch(), ContactKey { generation: 2, ..key }.latch());
    }
}
