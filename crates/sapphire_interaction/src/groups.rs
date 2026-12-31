//! All the groups there are: their keys, who is in which, and how many there may be.

use std::sync::Arc;

use sapphire_body::{Blow, Body};
use sapphire_contact::{Budget, ContactId, ContactSet, GroupKey, MemberKey, Request, Source};
use sapphire_contact_solver::Room;
use sapphire_response::Response;

use crate::event::{GroupError, GroupEvent, Who};
use crate::goals;
use crate::group::Group;
use crate::leave::{Kept, Torn};

/// How large a group may get. All its memory goes by this, and how many contacts it can have.
///
/// A group has two places more than members, for ghosts. Where there's none left, the oldest ghost is let go of at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupSize {
    /// Four members, on a phone.
    Four,
    /// Six, on a desktop.
    Six,
}

impl GroupSize {
    #[must_use]
    pub const fn members(self) -> usize {
        match self {
            Self::Four => Room::FOUR.members,
            Self::Six => Room::SIX.members,
        }
    }

    pub(crate) const fn seats(self) -> usize {
        self.members() + 2
    }

    /// What a solve of such a group needs. The ghosts add a place each and no more: they stand on nothing, and what holds
    /// them is within the [`Self::budget`].
    pub(crate) const fn room(self) -> Room {
        let of_members = match self {
            Self::Four => Room::FOUR,
            Self::Six => Room::SIX,
        };
        // Every contact there may be, and four soles a member.
        let goals = ContactSet::MAX_ROWS + 4 * self.members();
        Room { members: self.seats(), goals, ..of_members }
    }

    /// What its contacts may cost for a solve to have room for them all, with everybody on both feet.
    pub(crate) const fn budget(self) -> Budget {
        Budget { most: self.room().rows_beside_soles(self.members()), cost: goals::rows }
    }
}

const _: () = assert!(GroupSize::Six.seats() <= MemberKey::SLOTS);

/// How many groups there may be, and how many characters in them. It's the stage's to say, by how fast the machine is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub groups: u8,
    pub size: GroupSize,
    /// In all groups together.
    pub all_members: u8,
    /// In how many groups at once somebody can be off their pose from a blow ([`Groups::strike`]).
    pub responses: u8,
}

/// Every group of characters, by its key. The crate's page has the order of a frame.
#[derive(Debug)]
pub struct Groups {
    run: u64,
    caps: Caps,
    /// By slot.
    groups: Vec<Group>,
    /// How often each slot has been taken, in every run.
    generations: Vec<u32>,
    /// Those that no group has.
    pub(crate) responses: Vec<Response>,
    /// What those who have left since the last [`Self::settle`] are drawn on with.
    kept: Vec<(Who, Kept)>,
    events: Vec<GroupEvent>,
}

impl Groups {
    /// None yet. `run` is the game's, and part of every key ([`GroupKey::run`]).
    #[must_use]
    pub fn new(run: u64, caps: Caps) -> Self {
        let most = usize::from(caps.groups);
        // Where this machine has no solver there are none, and nobody gives way.
        let response = |_| Response::new(caps.size.members()).ok();
        Self {
            run,
            caps,
            groups: Vec::with_capacity(most),
            generations: vec![0; most],
            responses: (0..caps.responses).filter_map(response).collect(),
            kept: Vec::with_capacity(caps.all_members.into()),
            events: Vec::with_capacity(most * ContactSet::MAX_ROWS),
        }
    }

    /// A group with nobody in it. It's kept until somebody has been in it and the last one has gone.
    pub fn create_group(&mut self) -> Result<GroupKey, GroupError> {
        let is_free = |slot: &u8| self.groups.iter().all(|group| group.key().slot != *slot);
        let slot = (0..self.caps.groups).find(is_free).ok_or(GroupError::TooManyGroups)?;
        let generation = &mut self.generations[usize::from(slot)];
        *generation = generation.checked_add(1).ok_or(GroupError::OutOfNumbers)?;
        let key = GroupKey { run: self.run, slot, generation: *generation };
        let place = self.groups.partition_point(|group| group.key().slot < slot);
        self.groups.insert(place, Group::new(key, self.caps.size));
        Ok(key)
    }

    /// Takes somebody into a group. They're drawn as their own clip has them until a solve with them in it is good, and
    /// what's wanted of them begins then.
    pub fn add_member(
        &mut self,
        group: GroupKey,
        who: Who,
        body: &Arc<Body>,
    ) -> Result<MemberKey, GroupError> {
        if let Some((already, _)) = self.seat(who) {
            return Err(GroupError::AlreadyInGroup(already));
        }
        let all = self.groups.iter().map(|group| group.members().count()).sum::<usize>();
        let Caps { size, all_members, .. } = self.caps;
        let group = self.group(group)?;
        if group.members().count() >= size.members() {
            return Err(GroupError::GroupIsFull);
        }
        if all >= usize::from(all_members) {
            return Err(GroupError::TooManyMembers);
        }
        group.add(who, body)
    }

    /// Everything `source` wants from now on, in place of what it wanted before. What isn't there any more lets go, and
    /// turns round if it's wanted again before it has. So each source has one writer, who keeps the list, and a contact's
    /// number is one source's for as long as its list has it.
    ///
    /// A ramp takes at least as long as its hands have a way, at about 25 mm a tick, however short it's asked, and also where
    /// another contact waits for the hand. That one gets it later than its own ramp says. Up to five seconds may be asked.
    ///
    /// **A new generation** ([`Self::next_generation`]) is needed for a contact that has ended for any reason but
    /// [`crate::Why::GaveWay`], and for a number that another source has used. Without one the wish does nothing, and nobody is
    /// told.
    ///
    /// With an error nothing has changed, for the whole list: also where one wish was withdrawn, wanted again, and another
    /// source has taken its number meanwhile ([`GroupError::AnothersNumber`]). A wish on somebody who isn't there is dropped
    /// with an event, and the others stand. A mandatory one that others keep out is said to be refused, and comes in once it
    /// can.
    pub fn want(&mut self, group: GroupKey, source: Source, contacts: &[Request]) -> Result<(), GroupError> {
        self.group(group)?.want(source, contacts)
    }

    /// The first generation of a contact's number that hasn't been in force: see
    /// [`sapphire_contact::ContactSet::next_generation`].
    #[must_use]
    pub fn next_generation(&self, group: GroupKey, contact: ContactId) -> Option<u32> {
        self.groups.iter().find(|other| other.key() == group)?.next_generation(contact)
    }

    /// Lets go of somebody, who leaves once the last contact on them has let go. Each goes at the pace of its hands, in two
    /// seconds at most, however slowly it was asked to. Every wish on them is dropped, and a new one is refused. Whoever is in no group is left alone.
    pub fn part(&mut self, who: Who) {
        if let Some((group, member)) = self.find(who) {
            let left = group.part(member);
            self.kept.extend(left);
        }
    }

    /// Takes somebody out at once, whatever holds them: they may join another group right away. Partners let go of them
    /// at their hands' pace, over 18 ticks at most, as if whoever is gone still stood there, but for [`Torn::Moved`].
    pub fn tear(&mut self, who: Who, why: Torn) {
        if let Some((group, member)) = self.find(who) {
            let left = group.tear(member, why);
            self.kept.extend(left);
        }
    }

    /// Somebody was hit, and stands through it: with their group's next tick `blow`, along the world's axes, goes into their
    /// bodies. They give way, what they hold stays held, and they come back. Several before that tick add up. False if they're
    /// drawn as if nothing had hit them: they're in no group, they still wait to come in, or as many groups as may be are at
    /// it ([`Caps::responses`]).
    ///
    /// **True is said of that tick, and only whoever is still there takes the blow.** If they're out before it, by
    /// [`Self::tear`], or by [`Self::part`] with nothing holding them, it's gone, and what they keep has nothing of it.
    pub fn strike(&mut self, who: Who, blow: Blow) -> bool {
        let Some((key, member)) = self.seat(who) else { return false };
        let Self { groups, responses, .. } = self;
        let group = groups.iter_mut().find(|group| group.key() == key);
        group.is_some_and(|group| group.strike(member, blow, responses))
    }

    /// Which group somebody is in, and the key that its contacts name them by.
    #[must_use]
    pub fn seat(&self, who: Who) -> Option<(GroupKey, MemberKey)> {
        self.groups.iter().find_map(|group| Some((group.key(), group.seat_of(who)?)))
    }

    /// What happened in the last frame that was closed, and in the calls before it, group by group.
    #[must_use]
    pub fn events(&self) -> &[GroupEvent] {
        &self.events
    }

    /// A frame begins, `span` subticks of the world's clock after the last ([`Group::pose`] has each member's own). Hands over
    /// what those keep who have left since then and were drawn away from their clip.
    pub fn settle(&mut self, span: u64, mut kept: impl FnMut(Who, Kept)) {
        for (who, left) in self.kept.drain(..) {
            kept(who, left);
        }
        for group in &mut self.groups {
            self.responses.extend(group.done_with());
            group.begin(span);
        }
    }

    /// The groups, by slot. They share nothing, so each may be solved on a thread of its own.
    #[must_use]
    pub fn groups(&mut self) -> &mut [Group] {
        &mut self.groups
    }

    /// All groups have solved, and what's drawn has been read. Whoever has let go leaves, a group without anybody goes, and
    /// the frame's events are there to read.
    pub fn close(&mut self) {
        let Self { groups, responses, kept, events, .. } = self;
        events.clear();
        groups.retain_mut(|group| {
            let goes = group.end_frame(|left| kept.push(left));
            events.append(group.events());
            if goes {
                responses.extend(group.give_back());
            }
            !goes
        });
    }

    /// Everything goes, with no events: a restart, a load, a trip to another zone. No old key fits a new group, even if
    /// `run` is what it was.
    pub fn restart(&mut self, run: u64) {
        self.run = run;
        self.responses.extend(self.groups.iter_mut().filter_map(Group::give_back));
        self.groups.clear();
        self.kept.clear();
        self.events.clear();
    }

    fn group(&mut self, key: GroupKey) -> Result<&mut Group, GroupError> {
        self.groups.iter_mut().find(|group| group.key() == key).ok_or(GroupError::NoGroup)
    }

    fn find(&mut self, who: Who) -> Option<(&mut Group, MemberKey)> {
        let (key, member) = self.seat(who)?;
        Some((self.group(key).ok()?, member))
    }
}
