//! What a hold is, before anybody is in it: how many take part, and who takes whom by what.

use sapphire_body::{AnchorId, EffectorId};
use sapphire_contact::{
    Contact, ContactEnd, ContactError, ContactFlags, ContactId, ContactKind, ContactLoad, ContactSet,
    ContactSpec, Endpoint, GroupKey, MemberKey, SupportMode,
};
use thiserror::Error;

use crate::groups::GroupSize;

/// The most ticks a hand may take, five seconds. One that goes that slowly already looks as if it stood still, and whoever
/// waits for it to let go waits as long.
const SLOWEST: u16 = 300;

/// A hold, as somebody wrote it down. Whoever asks for one says who its people are ([`crate::Groups::hold`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Hold {
    people: usize,
    contacts: Vec<HoldContact>,
}

/// One hand or foot of a hold, and what it takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoldContact {
    /// Whose it is, by their place among the hold's people, and the anchor it acts by.
    pub from: (usize, AnchorId),
    /// Whom it takes, themselves perhaps, and where.
    pub to: (usize, AnchorId),
    pub kind: ContactKind,
    /// Whether the two places are to face each other, as palms do.
    pub facing: bool,
    /// How far from its place it may lie, in metres. It lies where in that its clip has it.
    pub slide: f32,
    /// Over how many ticks it comes, and lets go. It takes longer where its way is long, so 0 is as fast as it may.
    pub comes: u16,
    pub goes: u16,
    /// Whether there's no hold without it. Whatever is said here, it has no more right to a hand than another.
    pub required: bool,
}

/// What's wrong with a hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum HoldFault {
    #[error("it has contacts of people it hasn't got")]
    NoSuchPerson,
    #[error("no hand or foot acts by that anchor")]
    NothingActs,
    #[error("two bodies can't be told to keep apart yet")]
    KeepOut,
    #[error("it would take over five seconds to come or to let go")]
    TooSlow,
    #[error("one hand would hold two things, or the same one twice")]
    Exclude,
    #[error("it has more people, contacts, supports or grips than the largest group has room for")]
    TooMany,
    #[error("it requires no contact, so it would be held with nobody's hand on anybody")]
    NothingRequired,
    #[error(transparent)]
    Contact(#[from] ContactError),
}

impl Hold {
    pub fn new(people: usize, contacts: Vec<HoldContact>) -> Result<Self, HoldFault> {
        if people > GroupSize::Six.members() || contacts.len() > ContactSet::MAX_ROWS {
            return Err(HoldFault::TooMany);
        }
        let mut made = Vec::with_capacity(contacts.len());
        for contact in &contacts {
            if contact.from.0 >= people || contact.to.0 >= people {
                return Err(HoldFault::NoSuchPerson);
            }
            if contact.kind == ContactKind::KeepOut {
                return Err(HoldFault::KeepOut);
            }
            if EffectorId::standard(contact.from.1).is_none() {
                return Err(HoldFault::NothingActs);
            }
            if contact.comes.max(contact.goes) > SLOWEST {
                return Err(HoldFault::TooSlow);
            }
            let person = |place: usize| MemberKey::new(place as u8, 1).ok_or(HoldFault::NoSuchPerson);
            let number = ContactId::new(1).expect("not 0");
            made.push(Contact::new(contact.between(person(contact.from.0)?, person(contact.to.0)?, number))?);
        }
        if (1..made.len()).any(|at| made[..at].iter().any(|one| ContactSet::always_exclude(one, &made[at]))) {
            return Err(HoldFault::Exclude);
        }
        let of = |person: usize| contacts.iter().filter(move |it| it.from.0 == person || it.to.0 == person);
        let supports =
            |person| of(person).filter(|it| it.from.0 == person && it.kind == ContactKind::Support).count();
        if contacts.iter().filter(|it| it.kind == ContactKind::Grip).count() > ContactSet::MAX_GRIPS
            || (0..people).any(|person| of(person).count() > ContactSet::MAX_MEMBER_ROWS)
            || (0..people).any(|person| supports(person) > ContactSet::MAX_MEMBER_SUPPORTS)
        {
            return Err(HoldFault::TooMany);
        }
        if !contacts.iter().any(|contact| contact.required) {
            return Err(HoldFault::NothingRequired);
        }
        Ok(Self { people, contacts })
    }

    /// One that has so many people together and nobody's hand on anybody.
    #[cfg(test)]
    pub(crate) fn company(people: usize) -> Self {
        Self { people, contacts: Vec::new() }
    }

    /// How many take part.
    #[must_use]
    pub fn people(&self) -> usize {
        self.people
    }

    #[must_use]
    pub fn contacts(&self) -> &[HoldContact] {
        &self.contacts
    }
}

impl HoldContact {
    /// The contact it makes between two members, under a number.
    pub(crate) fn between(&self, from: MemberKey, to: MemberKey, id: ContactId) -> ContactSpec {
        ContactSpec {
            id,
            generation: 0,
            a: ContactEnd::Anchor { member: from, anchor: self.from.1 },
            b: ContactEnd::Anchor { member: to, anchor: self.to.1 },
            kind: self.kind,
            effector_end: Some(Endpoint::A),
            support_modes: [SupportMode::Free; 2],
            gap: 0.0,
            tolerance: 0.0,
            slide: self.slide,
            weight: ContactLoad::FULL,
            priority: 0,
            flags: if self.facing { ContactFlags::ALIGN_NORMAL } else { ContactFlags::NONE },
            breaks: None,
        }
    }
}

/// One hold that somebody asked for, until it has ended. A group never gives one out twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HoldKey {
    pub(crate) group: GroupKey,
    pub(crate) number: u32,
}
