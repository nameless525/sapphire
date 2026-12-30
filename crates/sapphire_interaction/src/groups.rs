//! All the groups there are: their keys, who is in which, and how many there may be.

use std::sync::Arc;

use sapphire_body::Body;
use sapphire_contact::{ContactId, GroupKey, MemberKey, Request, Source};

use crate::event::{GroupError, GroupEvent, Who};
use crate::group::Group;
use crate::leave::{Kept, Torn};

/// How many groups there may be, and how many characters in them. It's the stage's to say, by how fast the machine is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub groups: u8,
    /// In one group, eight at most. A group has two places more for ghosts, as far as eight go. Where there's none left, the
    /// oldest ghost is let go of at once.
    pub members: u8,
    /// In all groups together.
    pub all_members: u8,
}

impl Caps {
    /// How many places a group has: for its members and two ghosts, and eight at most.
    pub(crate) fn seats(self) -> usize {
        (usize::from(self.members) + 2).min(MemberKey::SLOTS)
    }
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
    /// What those who have left since the last [`Self::settle`] are drawn on with.
    kept: Vec<(Who, Kept)>,
    events: Vec<GroupEvent>,
}

impl Groups {
    /// None yet. `run` is the game's, and part of every key ([`GroupKey::run`]).
    #[must_use]
    pub fn new(run: u64, caps: Caps) -> Self {
        let most = usize::from(caps.groups);
        Self {
            run,
            caps,
            groups: Vec::with_capacity(most),
            generations: vec![0; most],
            kept: Vec::new(),
            events: Vec::new(),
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
        self.groups.insert(place, Group::new(key, self.caps.seats()));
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
        let Caps { members, all_members, .. } = self.caps;
        let group = self.group(group)?;
        if group.members().count() >= usize::from(members) {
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

    /// A frame begins. Hands over what those keep who have left since the last one and were drawn away from their clip.
    pub fn settle(&mut self, mut kept: impl FnMut(Who, Kept)) {
        for (who, left) in self.kept.drain(..) {
            kept(who, left);
        }
        self.groups.iter_mut().for_each(Group::begin);
    }

    /// The groups, by slot. They share nothing, so each may be solved on a thread of its own.
    #[must_use]
    pub fn groups(&mut self) -> &mut [Group] {
        &mut self.groups
    }

    /// All groups have solved, and what's drawn has been read. Whoever has let go leaves, a group without anybody goes, and
    /// the frame's events are there to read.
    pub fn close(&mut self) {
        let Self { groups, kept, events, .. } = self;
        events.clear();
        groups.retain_mut(|group| {
            let goes = group.end_frame(|left| kept.push(left));
            events.append(group.events());
            !goes
        });
    }

    /// Everything goes, with no events: a restart, a load, a trip to another zone. No old key fits a new group, even if
    /// `run` is what it was.
    pub fn restart(&mut self, run: u64) {
        self.run = run;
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
