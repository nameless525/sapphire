//! The holds that are asked of a group, and the life of each. The [`Hold`] says what's to be, the `ContactSet` what is, and
//! what's between the two is here: when a hold is asked for, and what its asker is told.
//!
//! | What happens | The hold | What's said |
//! |---|---|---|
//! | Somebody new can't be posed yet, there's no room, or a hold that goes before it has the hand | It's asked for every tick | [`HoldNews::Waits`], once until it has begun |
//! | All it requires is met | It's held, and its waits begin afresh | [`HoldNews::Begun`], each time |
//! | Something it requires is open, or the group can't be posed | All of it lets go, and is tried again after a wait ([`Turns`]) | [`HoldNews::Opened`] if it had begun, else as above |
//! | Another hold takes a hand that it requires | The same, and it comes back once the hand is free | The same |
//! | Something else of it is open | That alone lets go and is tried again | Nothing |
//! | [`crate::Groups::let_go`], or one of its people is torn out | It's over | [`HoldNews::Ended`] |
//!
//! **The newest goes first,** the game's before a scene's, and nothing else decides. So every contact is asked for as one
//! that may be left out. Where one that a hold requires is, the hold's others are taken back too, and the tick is decided
//! anew: for the newest such hold alone, as an older one may have what that gives back.
//!
//! **Between two tries a hold keeps its hands** from older ones, which would only lose them again. While it isn't to be tried
//! at all, for being out of reach or because nobody has moved, it gives them back.
//!
//! **Every other try begins at the clips,** the second first, for whoever nothing else holds. A hand that went the wrong
//! way round somebody would go it again from where it ended. Those between go on from there, as some arms get round only
//! so.

use sapphire_contact::{
    Batch, Cap, Contact, ContactId, ContactKey, ContactSet, ContactSpec, GroupKey, LeftOut, MemberKey,
    Motion, Request, Row, Source,
};
use sapphire_math::Vec3;

use crate::approach::ramp_ticks;
use crate::event::{Ending, HoldEvent, HoldNews};
use crate::goals::{self, Figures};
use crate::group::{ELSEWHERE, Group, Places, Seat, Standing, have_moved, key_of, others_around};
use crate::hold::{Hold, HoldKey};
use crate::judge::{Notes, WAITS};
use crate::leave::Pose;

const SOURCES: usize = 3;

/// Everybody in the group, and where a tick finds them.
#[derive(Clone, Copy)]
pub(crate) struct Present<'a> {
    pub seats: &'a [Option<Seat>],
    pub poses: &'a [Pose],
    pub figures: &'a Figures<'a>,
}

impl Present<'_> {
    /// Where the others are against somebody.
    fn around(&self, member: MemberKey) -> Places {
        others_around(self.seats, self.poses, member)
    }
}

/// What becomes of a hold in a tick, or of a contact that it can do without.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turn {
    /// It's asked for.
    Now,
    /// It will be soon, and its hands are its own until then.
    Soon,
    /// Nothing says when.
    Rests,
}

/// How it stands with something that's asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Off,
    /// It has begun, and isn't held yet.
    Tried,
    Held,
}

/// When something that was open is tried again: after [`WAITS`], from the first on once it's been held.
#[derive(Clone, Copy, Debug, Default)]
struct Turns {
    state: State,
    /// How many tries have failed since it was held, and when the last one did.
    failed: usize,
    failed_at: Option<u64>,
    /// Whether a try began with the last tick, unless that was taken back.
    begins: bool,
    /// Whether somebody has moved since the last try began, though they're back by now: what was in its way may have been
    /// just that.
    has_moved: bool,
}

impl Turns {
    /// What `tick` has for it. A try begins and goes on only while it's `in_reach`: a hand would go after somebody who has
    /// run off for as long as its ramp takes. After the longest wait one begins only if somebody has moved since the last
    /// began, or their clip has: it would come out as that did. What's held and drawn apart is found by how far it's open.
    fn next(&mut self, tick: u64, in_reach: impl Fn() -> bool) -> Turn {
        if self.state == State::Held {
            return Turn::Now;
        }
        if !in_reach() {
            if self.state == State::Tried {
                self.has_failed(tick);
            }
            return Turn::Rests;
        }
        if self.state == State::Off
            && let Some(failed_at) = self.failed_at
        {
            let place = self.failed.clamp(1, WAITS.len()) - 1;
            if tick < failed_at + WAITS[place] {
                return Turn::Soon;
            }
            if place + 1 == WAITS.len() && !self.has_moved {
                return Turn::Rests;
            }
        }
        self.begins = self.state == State::Off;
        self.state = State::Tried;
        Turn::Now
    }

    /// Whether the last tick had a new try, and nothing took it back. From then on it counts who moves.
    fn has_begun(&mut self) -> bool {
        let has_begun = std::mem::take(&mut self.begins) && self.is_on();
        self.has_moved &= !has_begun;
        has_begun
    }

    /// Whether the next try begins at the clips.
    fn begin_at_clips(&self) -> bool {
        !self.failed.is_multiple_of(2)
    }

    fn is_on(&self) -> bool {
        self.state != State::Off
    }

    fn has_failed(&mut self, tick: u64) {
        (self.state, self.failed, self.failed_at) = (State::Off, self.failed + 1, Some(tick));
    }

    /// Another has what it needs, so it's no fault of its own.
    fn gives_way(&mut self) {
        self.state = State::Off;
    }

    fn is_held(&mut self) {
        *self = Self { state: State::Held, ..Self::default() };
    }
}

/// One contact of a hold.
#[derive(Clone, Copy, Debug)]
struct Part {
    /// It has one number while the hold lasts, and another generation each time it begins.
    spec: ContactSpec,
    comes: u16,
    goes: u16,
    is_required: bool,
    /// Its own, if the hold can do without it.
    turns: Turns,
    /// Where its place was from its hand in the clips, as its last try began.
    then: Option<Vec3>,
    /// Whether the last tick asked for it.
    is_asked: bool,
    /// Whether it was said that there's no room for it.
    lacks_room: bool,
}

/// What the asker of a hold was told last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    Nothing,
    Waits,
    Begun,
}

/// How somebody is to those who ask something of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Readiness {
    Ready,
    /// They've just come, and may be in with this very frame.
    Soon,
    /// They can't be posed with the others.
    Waits,
}

impl Readiness {
    fn of(seat: &Seat) -> Self {
        match seat.standing {
            Standing::New { told: false, .. } => Self::Soon,
            Standing::New { .. } => Self::Waits,
            _ if seat.is_let_go => Self::Waits,
            _ => Self::Ready,
        }
    }
}

/// A hold, from the call that asks for it until it has ended.
#[derive(Debug)]
struct Held {
    key: HoldKey,
    source: Source,
    members: Vec<MemberKey>,
    parts: Vec<Part>,
    turns: Turns,
    /// Where the others were against the first of its people as the last try began, its own or of something of it.
    then: Places,
    told: Told,
    /// Whether everybody was ready in the last tick.
    readiness: Readiness,
}

impl Held {
    fn names(&self, member: MemberKey) -> bool {
        self.members.contains(&member)
    }

    fn part(&self, contact: ContactId) -> Option<&Part> {
        self.parts.iter().find(|part| part.spec.id == contact)
    }

    /// Whether the last tick asked for all that it requires.
    fn is_asked(&self) -> bool {
        self.parts.iter().all(|part| !part.is_required || part.is_asked)
    }

    /// Adds what a tick asks for to `asks`, which has that of the holds that go before this one.
    fn choose(
        &mut self,
        tick: u64,
        present: &Present<'_>,
        contacts: &ContactSet,
        asks: &mut Asks,
        priority: u8,
    ) {
        let Self { members, parts, turns, then, readiness, .. } = self;
        let Asks { by_source, kept } = asks;
        let asked = &mut by_source[self.source as usize];
        let before = asked.len();
        let seats = present.seats.iter().flatten().filter(|seat| members.contains(&seat.key));
        *readiness = seats.map(Readiness::of).max().unwrap_or(Readiness::Ready);
        let around = present.around(members[0]);
        let has_begun = turns.has_begun();
        for part in &mut *parts {
            if part.turns.has_begun() || has_begun {
                (part.then, *then) = (goals::apart(&part.spec, present.figures), around);
            }
        }
        // Whoever holds only themselves has nobody to wait for.
        let has_moved = members.len() == 1 || have_moved(present.seats, then, &around);
        for part in &mut *parts {
            // Arms that a clip brings round somebody may be all that a hold waits for, while everybody stands still.
            let now = goals::apart(&part.spec, present.figures);
            let is_elsewhere = part.then.zip(now).is_some_and(|(then, now)| then.distance(now) > ELSEWHERE);
            part.turns.has_moved |= has_moved || is_elsewhere;
            turns.has_moved |= has_moved || is_elsewhere && part.is_required;
        }
        let in_reach = |part: &Part| !goals::is_out_of_reach(&part.spec, present.figures);
        let turn = match readiness {
            Readiness::Ready => {
                let all_in_reach = || parts.iter().filter(|part| part.is_required).all(in_reach);
                turns.next(tick, all_in_reach)
            }
            Readiness::Soon | Readiness::Waits => Turn::Rests,
        };
        for part in &mut *parts {
            part.begin_anew_if_over(contacts);
            part.spec.priority = priority;
            let turn = if turn == Turn::Now && !part.is_required {
                let in_reach = in_reach(part);
                part.turns.next(tick, || in_reach)
            } else {
                turn
            };
            let contact = Contact::new(part.spec).expect("Hold::new has tried it");
            let is_kept = kept.iter().any(|kept| contacts.exclude(kept, &contact));
            part.is_asked = turn == Turn::Now && !is_kept;
            if part.is_asked {
                asked.push(part.asks(contact, present.figures));
            }
            if turn == Turn::Soon {
                kept.push(contact);
            }
        }
        if turn == Turn::Now && !self.is_asked() {
            asked.truncate(before);
            self.takes_back();
        }
    }

    /// Asks for nothing in this tick, and is tried again in the next.
    fn takes_back(&mut self) {
        self.parts.iter_mut().for_each(|part| part.is_asked = false);
        self.turns.gives_way();
    }

    /// Its hands are off for now, and whoever asked for it is told if they weren't.
    fn is_off(&mut self, tick: u64, news: &mut Vec<HoldEvent>) {
        let what = match std::mem::replace(&mut self.told, Told::Waits) {
            Told::Waits => return,
            Told::Nothing => HoldNews::Waits,
            Told::Begun => HoldNews::Opened,
        };
        news.push(HoldEvent { hold: self.key, tick, what });
    }
}

impl Part {
    /// One that isn't in force, or lets go, begins as another use of its number. It goes on from the weight there is.
    fn begin_anew_if_over(&mut self, contacts: &ContactSet) {
        let is_it = |row: &&Row| {
            let key = row.key();
            (key.contact, key.generation) == (self.spec.id, self.spec.generation) && !row.is_leaving()
        };
        if contacts.rows().iter().find(is_it).is_none()
            && let Some(next) = contacts.next_generation(self.spec.id)
        {
            self.spec.generation = next;
        }
    }

    /// The contact with ramps as long as its hands need. One that has begun keeps the length it began with.
    fn asks(&self, contact: Contact, figures: &Figures<'_>) -> Request {
        let way = goals::way(&self.spec, figures);
        Request {
            contact,
            motion: Motion::Ramp { ticks: ramp_ticks(self.comes, way) },
            let_go_ticks: ramp_ticks(self.goes, way),
            make_way_ticks: ramp_ticks(0, way),
        }
    }
}

/// What one tick asks for. It's made up anew for each, so every group of a job has the same.
#[derive(Debug)]
pub(crate) struct Asks {
    by_source: [Vec<Request>; SOURCES],
    /// What holds between two tries keep their hands for.
    kept: Vec<Contact>,
}

impl Asks {
    pub(crate) fn new() -> Self {
        Self {
            by_source: std::array::from_fn(|_| Vec::with_capacity(ContactSet::MAX_ROWS)),
            kept: Vec::with_capacity(ContactSet::MAX_ROWS),
        }
    }

    pub(crate) fn batch(&self) -> Batch<'_> {
        let [runtime, authored, automatic] = &self.by_source;
        Batch { runtime, authored, automatic }
    }
}

/// For how many of the contacts that `is_it` picks a proposal had no room.
pub(crate) fn without_room(left_out: &[(ContactKey, LeftOut)], is_it: impl Fn(ContactId) -> bool) -> u32 {
    let had_none =
        |(key, why): &&(ContactKey, LeftOut)| matches!(why, LeftOut::NoRoom(_)) && is_it(key.contact);
    left_out.iter().filter(had_none).count() as u32
}

/// What a group is asked for: a list of holds, each before those that it goes before.
#[derive(Debug)]
pub(crate) struct Holds {
    list: Vec<Held>,
    /// How many there have been.
    count: u32,
}

impl Holds {
    pub(crate) fn new() -> Self {
        Self { list: Vec::with_capacity(ContactSet::MAX_ROWS), count: 0 }
    }

    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }

    /// Whether so many more contacts can be asked for. All sources together have as many as a batch takes of one, far more
    /// than a solve has room for.
    pub(crate) fn have_room(&self, contacts: usize) -> bool {
        self.list.iter().map(|held| held.parts.len()).sum::<usize>() + contacts <= ContactSet::MAX_ROWS
    }

    /// Whether anybody has asked for a hold that somebody is in.
    pub(crate) fn name(&self, member: MemberKey) -> bool {
        self.list.iter().any(|held| held.names(member))
    }

    /// Whether a contact is of a hold on the list, whatever becomes of it now.
    pub(crate) fn have(&self, contact: ContactId) -> bool {
        self.list.iter().any(|held| held.part(contact).is_some())
    }

    /// Whether `other` goes if `contact` is open: it's the same one, or that's required and they're of one hold.
    pub(crate) fn go_together(&self, contact: ContactId, other: ContactId) -> bool {
        let is_required = |held: &Held| held.part(contact).is_some_and(|part| part.is_required);
        let have_both = |held: &Held| is_required(held) && held.part(other).is_some();
        contact == other || self.list.iter().any(have_both)
    }

    /// Whether a contact is of a hold that one of `people` is in.
    pub(crate) fn is_of(&self, contact: ContactId, people: &[Option<MemberKey>]) -> bool {
        let is_theirs = |held: &&Held| people.iter().flatten().any(|&one| held.names(one));
        self.list.iter().filter(is_theirs).any(|held| held.part(contact).is_some())
    }

    /// Makes up what `tick` asks for.
    pub(crate) fn choose(
        &mut self,
        tick: u64,
        present: &Present<'_>,
        contacts: &ContactSet,
        asks: &mut Asks,
    ) {
        asks.by_source.iter_mut().for_each(Vec::clear);
        asks.kept.clear();
        for place in 0..self.list.len() {
            let (held, others) = self.list[place..].split_first_mut().expect("it's within the list");
            let later = others.iter().take_while(|other| other.source == held.source).count();
            held.choose(tick, present, contacts, asks, later as u8);
        }
    }

    /// Takes back the first hold that lacks something it requires, by what a proposal has `left_out`, and says for how many of
    /// its contacts there was no room. None if no hold does. One that only waits for a hand to be let go of has it.
    pub(crate) fn take_back(&mut self, left_out: &[(ContactKey, LeftOut)], asks: &mut Asks) -> Option<u32> {
        let lacks = |held: &Held| {
            left_out.iter().any(|&(key, why)| {
                let is_required = || held.part(key.contact).is_some_and(|part| part.is_required);
                why != LeftOut::Waiting && is_required()
            })
        };
        let held = self.list.iter_mut().find(|held| lacks(held))?;
        held.takes_back();
        let is_anothers = |request: &Request| held.part(request.contact.spec().id).is_none();
        asks.by_source[held.source as usize].retain(is_anothers);
        Some(without_room(left_out, |contact| held.part(contact).is_some()))
    }

    /// Notes for which contacts a tick had no room, and gives those of which that's news.
    pub(crate) fn note_room(
        &mut self,
        left_out: &[(ContactKey, LeftOut)],
        mut is_news: impl FnMut(ContactKey, Cap),
    ) {
        for part in self.list.iter_mut().flat_map(|held| &mut held.parts) {
            let short = left_out.iter().find_map(|&(key, why)| match why {
                LeftOut::NoRoom(cap) if key.contact == part.spec.id => Some((key, cap)),
                _ => None,
            });
            let was_short = std::mem::replace(&mut part.lacks_room, short.is_some());
            if let Some((key, cap)) = short.filter(|_| !was_short) {
                is_news(key, cap);
            }
        }
    }

    /// A tick is decided, and whoever isn't asked for in it is off. Of those who have just come nobody knows yet.
    pub(crate) fn say_who_waits(&mut self, tick: u64, news: &mut Vec<HoldEvent>) {
        let waits = |held: &&mut Held| !held.is_asked() && held.readiness != Readiness::Soon;
        self.list.iter_mut().filter(waits).for_each(|held| held.is_off(tick, news));
    }

    /// Says which have all they require by now, as it's noted of their contacts.
    pub(crate) fn say_who_is_held(
        &mut self,
        group: GroupKey,
        notes: &Notes,
        tick: u64,
        news: &mut Vec<HoldEvent>,
    ) {
        for held in &mut self.list {
            let is_met = |part: &Part| part.is_asked && notes.is_met(key_of(group, &part.spec));
            held.parts.iter_mut().filter(|part| is_met(part)).for_each(|part| part.turns.is_held());
            let has_all = held.parts.iter().filter(|part| part.is_required).all(is_met);
            if held.turns.is_on() && has_all && held.told != Told::Begun {
                held.told = Told::Begun;
                held.turns.is_held();
                news.push(HoldEvent { hold: held.key, tick, what: HoldNews::Begun });
            }
        }
    }

    /// A contact is let go of for being open, and what goes with it is tried again later. Gives whether that begins at the
    /// clips.
    pub(crate) fn has_opened(&mut self, contact: ContactId, tick: u64, news: &mut Vec<HoldEvent>) -> bool {
        let Some(held) = self.list.iter_mut().find(|held| held.part(contact).is_some()) else {
            return false;
        };
        let part = held.parts.iter_mut().find(|part| part.spec.id == contact).expect("it's of this hold");
        if !part.is_required {
            part.turns.has_failed(tick);
            return part.turns.begin_at_clips();
        }
        if held.turns.is_on() {
            held.turns.has_failed(tick);
            held.is_off(tick, news);
        }
        held.turns.begin_at_clips()
    }

    /// Whoever can't be posed is let go of, and every hold that they're in is tried again later.
    pub(crate) fn have_opened(&mut self, people: &[Option<MemberKey>], tick: u64, news: &mut Vec<HoldEvent>) {
        let is_theirs = |held: &&mut Held| people.iter().flatten().any(|&one| held.names(one));
        for held in self.list.iter_mut().filter(is_theirs).filter(|held| held.turns.is_on()) {
            held.turns.has_failed(tick);
            held.is_off(tick, news);
        }
    }

    /// Every hold that's asked for, whoever asks, with its people and its contacts as they were begun last.
    #[cfg(test)]
    pub(crate) fn listed(&self) -> impl Iterator<Item = (HoldKey, &[MemberKey], Vec<ContactSpec>)> {
        let specs = |held: &Held| held.parts.iter().map(|part| part.spec).collect();
        self.list.iter().map(move |held| (held.key, &held.members[..], specs(held)))
    }
}

/// What the game and scenes do to a group's list.
impl Group {
    /// Puts a hold on it, whose `members` are here and have what it takes: [`crate::Groups::hold`] has seen to that.
    pub(crate) fn hold(&mut self, hold: &Hold, members: Vec<MemberKey>, source: Source) -> HoldKey {
        let Self { key: group, contacts, holds, .. } = self;
        let is_free =
            |id: &ContactId| !holds.have(*id) && contacts.rows().iter().all(|row| row.key().contact != *id);
        let mut numbers = (1..).map_while(ContactId::new).filter(is_free);
        let part = |contact: &crate::HoldContact| Part {
            spec: {
                let id = numbers.next().expect("there are more numbers than contacts");
                contact.between(members[contact.from.0], members[contact.to.0], id)
            },
            comes: contact.comes,
            goes: contact.goes,
            is_required: contact.required,
            turns: Turns::default(),
            then: None,
            is_asked: false,
            lacks_room: false,
        };
        let parts = hold.contacts().iter().map(part).collect();
        holds.count += 1;
        let key = HoldKey { group: *group, number: holds.count };
        let place = holds.list.partition_point(|held| held.source < source);
        let (turns, told, readiness) = (Turns::default(), Told::Nothing, Readiness::Soon);
        let then = Places::default();
        holds.list.insert(place, Held { key, source, members, parts, turns, then, told, readiness });
        key
    }

    /// Takes a hold off it. What's in force of that lets go from the next tick on.
    pub(crate) fn end_hold(&mut self, hold: HoldKey, how: Ending) -> bool {
        let is_there = self.holds.list.iter().any(|held| held.key == hold);
        if is_there {
            self.holds.list.retain(|held| held.key != hold);
            self.news.push(HoldEvent { hold, tick: self.clock.tick(), what: HoldNews::Ended(how) });
        }
        is_there
    }

    /// Ends every hold of somebody who's gone.
    pub(crate) fn end_holds_of(&mut self, member: MemberKey) {
        while let Some(hold) = self.holds.list.iter().find(|held| held.names(member)).map(|held| held.key) {
            self.end_hold(hold, Ending::Left);
        }
    }
}
