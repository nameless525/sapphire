//! All the groups there are: their keys, who is in which, and how many there may be.

use std::sync::Arc;

use sapphire_body::{Blow, Body};
use sapphire_contact::{Budget, ContactSet, GroupKey, MemberKey, Source};
use sapphire_contact_solver::Room;

use crate::counts::GroupCounts;
use crate::event::{Ending, GroupEvent, HoldEvent, NoHold, Who};
use crate::goals;
use crate::group::{Group, Work};
use crate::hold::{Hold, HoldKey};
use crate::leave::{Kept, Torn};
use crate::push::Pushes;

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

    /// The most that may stand around a group ([`Group::stand_among`]), of any size.
    pub const MOST_AROUND: usize = Room::SIX.obstacles;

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
    pub(crate) responses: Vec<Pushes>,
    /// What those who have left since the last [`Self::settle`] are drawn on with.
    kept: Vec<(Who, Kept)>,
    events: Vec<GroupEvent>,
    news: Vec<HoldEvent>,
    /// What was refused since the last [`Self::take_counts`].
    refused: GroupCounts,
}

impl Groups {
    /// None yet. `run` is the game's, and part of every key ([`GroupKey::run`]).
    #[must_use]
    pub fn new(run: u64, caps: Caps) -> Self {
        let most = usize::from(caps.groups);
        // Where this machine has no solver there are none, and nobody gives way.
        let response = |_| Pushes::new(caps.size.members());
        Self {
            run,
            caps,
            groups: Vec::with_capacity(most),
            generations: vec![0; most],
            responses: (0..caps.responses).filter_map(response).collect(),
            kept: Vec::with_capacity(caps.all_members.into()),
            events: Vec::with_capacity(most * ContactSet::MAX_ROWS),
            news: Vec::with_capacity(most * ContactSet::MAX_ROWS),
            refused: GroupCounts::default(),
        }
    }

    /// Has people take hold of each other: `who` in the hold's order, each with their body. Whoever is in no group joins the
    /// one that the others are in, or a new one, and is drawn as their own clip has them until a solve with them is good.
    ///
    /// It stays until it's [let go of](Self::let_go) or one of them is torn out, however often it opens meanwhile, and
    /// [`Self::hold_events`] says what becomes of it. **The newest goes first** where two need one hand, the game's before a
    /// scene's, and the other comes back.
    ///
    /// Each contact comes at least as long as its hands have a way, at about 25 mm a tick, however short the hold says.
    ///
    /// With an error nothing has changed: nobody has joined, and no ghost has made room.
    pub fn hold(&mut self, hold: &Hold, who: &[(Who, &Arc<Body>)], by: Source) -> Result<HoldKey, NoHold> {
        let begun = self.begin(hold, who, by);
        self.refused.holds_without_room += u32::from(begun == Err(NoHold::NoRoom));
        begun
    }

    fn begin(&mut self, hold: &Hold, who: &[(Who, &Arc<Body>)], by: Source) -> Result<HoldKey, NoHold> {
        let is_twice = |place: usize| who[..place].iter().any(|(other, _)| *other == who[place].0);
        if who.len() != hold.people() || (0..who.len()).any(is_twice) {
            return Err(NoHold::WrongPeople);
        }
        let Caps { size, all_members, .. } = self.caps;
        let (all_members, contacts) = (usize::from(all_members), hold.contacts().len());
        if who.len() > size.members().min(all_members) {
            return Err(NoHold::TooMany);
        }
        let can_hold = |contact: &crate::HoldContact| {
            let ends = [contact.from, contact.to];
            goals::can_hold(ends.map(|(place, _)| &**who[place].1), ends.map(|(_, anchor)| anchor))
        };
        if !hold.contacts().iter().all(can_hold) {
            return Err(NoHold::NoAnchor);
        }
        let mut theirs = who.iter().filter_map(|&(one, _)| Some(self.seat(one)?.0));
        let group = theirs.next();
        if group.is_some_and(|group| theirs.any(|other| other != group)) {
            return Err(NoHold::TwoGroups);
        }
        let all = self.groups.iter().map(|group| group.members().count()).sum::<usize>();
        let joining = who.iter().filter(|(one, _)| self.seat(*one).is_none()).count();
        let (there, has_room) = group
            .and_then(|group| self.group(group))
            .map_or((0, true), |group| (group.members().count(), group.holds.have_room(contacts)));
        if !has_room || there + joining > size.members() || all + joining > all_members {
            return Err(NoHold::NoRoom);
        }
        let key = match group {
            Some(key) => key,
            None => self.create_group().ok_or(NoHold::NoRoom)?,
        };
        let group = self.group(key).expect("it's there or was just made");
        let members =
            who.iter().map(|&(one, body)| group.seat_of(one).unwrap_or_else(|| group.add(one, body)));
        let members = members.collect();
        Ok(group.hold(hold, members, by))
    }

    /// Ends a hold, at the pace that it says. Whoever is in no other leaves the group once they've let go, and another hold
    /// until then finds them there. False if it's over already.
    pub fn let_go(&mut self, hold: HoldKey) -> bool {
        self.group(hold.group).is_some_and(|group| group.end_hold(hold, Ending::LetGo))
    }

    /// A group with nobody in it. None if there are as many as there may be.
    pub(crate) fn create_group(&mut self) -> Option<GroupKey> {
        let is_free = |slot: &u8| self.groups.iter().all(|group| group.key().slot != *slot);
        let slot = (0..self.caps.groups).find(is_free)?;
        let generation = &mut self.generations[usize::from(slot)];
        *generation = generation.checked_add(1)?;
        let key = GroupKey { run: self.run, slot, generation: *generation };
        let place = self.groups.partition_point(|group| group.key().slot < slot);
        self.groups.insert(place, Group::new(key, self.caps.size));
        Some(key)
    }

    /// Takes somebody out at once, whatever holds them: they may join another group right away. Every hold they're in ends,
    /// and partners let go of them at their hands' pace, over 18 ticks at most, as if whoever is gone still stood there,
    /// but for [`Torn::Moved`].
    pub fn tear(&mut self, who: Who, why: Torn) {
        if let Some((group, member)) = self.find(who) {
            let left = group.tear(member, why);
            self.kept.extend(left);
        }
    }

    /// Somebody was hit, and stands through it: with their group's next tick `blow`, along the world's axes, goes into their
    /// bodies. They give way, whoever they hold or are held by gives way with them, and they come back. Several before that
    /// tick add up. False if they're drawn as if nothing had hit them: they're in no group, they still wait to come in, or as
    /// many groups as may be are at it ([`Caps::responses`]).
    ///
    /// **True is said of that tick, and only whoever is still there takes the blow.** If they're out before it, by
    /// [`Self::tear`] or with their last hold, it's gone, and what they keep has nothing of it.
    pub fn strike(&mut self, who: Who, blow: Blow) -> bool {
        let Some((key, member)) = self.seat(who) else { return false };
        let Self { groups, responses, refused, .. } = self;
        let Some(group) = groups.iter_mut().find(|group| group.key() == key) else { return false };
        let is_answered = group.strike(member, blow, responses);
        // Whoever still waits to come in is hit like anybody who's in no group.
        refused.blows_without_bodies += u32::from(!is_answered && group.poses(member));
        is_answered
    }

    /// Which group somebody is in, and the key that its contacts name them by.
    #[must_use]
    pub fn seat(&self, who: Who) -> Option<(GroupKey, MemberKey)> {
        self.groups.iter().find_map(|group| Some((group.key(), group.seat_of(who)?)))
    }

    /// What became of holds in the last frame that was closed, and in the calls before it, group by group.
    #[must_use]
    pub fn hold_events(&self) -> &[HoldEvent] {
        &self.news
    }

    /// What happened to single contacts and members in that time.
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

    /// The same to look at, between two frames too.
    #[must_use]
    pub fn all(&self) -> &[Group] {
        &self.groups
    }

    /// What the frame did, once all groups have solved and before [`Self::close`]: in `works`, which are all that they were
    /// solved in, in the groups as they are now, and in the calls since this was called last. Which group was solved in which
    /// of them changes nothing.
    pub fn take_counts<'a>(&mut self, works: impl IntoIterator<Item = &'a mut Work>) -> GroupCounts {
        let mut all = std::mem::take(&mut self.refused);
        works.into_iter().for_each(|work| all.add(&std::mem::take(&mut work.counts)));
        self.groups.iter().for_each(|group| all.add(&group.counts()));
        all
    }

    /// All groups have solved, and what's drawn has been read. Whoever has no hold left and has let go leaves, a group
    /// without anybody goes, and the frame's events are there to read.
    pub fn close(&mut self) {
        let Self { groups, responses, kept, events, news, .. } = self;
        events.clear();
        news.clear();
        groups.retain_mut(|group| {
            let goes = group.end_frame(|left| kept.push(left));
            events.append(&mut group.events);
            news.append(&mut group.news);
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
        self.news.clear();
        self.refused = GroupCounts::default();
    }

    pub(crate) fn group(&mut self, key: GroupKey) -> Option<&mut Group> {
        self.groups.iter_mut().find(|group| group.key() == key)
    }

    fn find(&mut self, who: Who) -> Option<(&mut Group, MemberKey)> {
        let (key, member) = self.seat(who)?;
        Some((self.group(key)?, member))
    }
}
