//! A group's active contacts, decided once per owed tick.
//!
//! # A tick
//!
//! Each tick the caller hands over everything that's wanted now ([`Batch`]), and [`ContactSet::propose`] works
//! out what's in force: which contacts are new, which carry on, which are letting go, and how firm each is. The
//! answer is a [`Proposal`]. Nothing about the group changes until it's committed, so what a tick works out
//! from it moves nothing twice. A solve that fails doesn't take it back: contacts follow from time, so they're
//! committed all the same (`docs/adr/0006-how-subsystems-join.md`, section 3).
//!
//! # The rules
//!
//! A tick is decided in two steps. First, who may hold, from the requests alone and not from what's in force:
//!
//! - **What can't be had is left out:** a contact whose generation is over, one with an end that's gone, and one
//!   that changed what it joins or how, under its generation, while it's in force.
//! - **The rest are taken one by one:** the mandatory ones first ([`ContactFlags::REQUIRED`] and
//!   [`ContactFlags::LOAD_BEARING`]), then the game's before the scene's before the engine's ([`Source`]), then
//!   the higher priority, then the lower number. Each is accepted unless one accepted before it joins the same
//!   two ends by the same part, or grips something else with the same hand, or those before it fill a limit.
//! - **A mandatory contact that isn't accepted refuses the batch**, and the group stays as it was. But mandatory
//!   contacts of one kind that join the same ends by the same part are one: the first stands for them all and
//!   holds with their flags together and the greatest of their weights. Of the [`Budget`] it keeps what the dearest of them
//!   may come to alone. An optional contact is left out, and said to be.
//!
//! Then it's carried out:
//!
//! - **A contact in force that wasn't accepted lets go,** over the ticks it was asked with
//!   ([`Request::let_go_ticks`]). Where an accepted contact waits for its number or for what the two can't both
//!   have, it goes over that one's ramp if it's shorter, but not under its own [`Request::make_way_ticks`]: a quick grab
//!   has the hand soon, and a gentle one parts it gently. The newcomer starts once it's gone. So a hand that has far to go
//!   gets there later than the newcomer's own ramp says, and is never pulled two ways meanwhile. One whose place is only wanted under a limit keeps its own pace.
//!   Until its weight is zero it keeps out what it would exclude if it were held, and keeps its number and its
//!   place under each limit. An accepted contact that needs one of them waits, and those that wait get their
//!   places in the order they were accepted.
//! - **The same contact under another key is the same contact.** An accepted one that joins what one in force
//!   joins, in the same way, takes over its weight, and its history too if it was still held
//!   ([`Row::took_over`]).
//! - **What a contact costs can change while it's in force,** with its facing and its slide. Like any other it's accepted
//!   for what it costs now. If it isn't, it lets go, though what it had would still fit. If it is, and others that let
//!   go still take too much of the [`Budget`], it keeps the facing and the slide it had until there's enough. What it lacks
//!   is kept for it, so nobody new starts with that meanwhile, however often others come and go.
//! - **What's letting go doesn't turn back while a mandatory contact waits for its place** under a limit, unless
//!   it's mandatory too. Otherwise two that are asked for by turns could keep the place between them for good.
//! - **Weights move by at most a sixth a tick**, both ways, and what's new starts from zero.
//!
//! A generation is over once its contact is gone and nobody asked for it in the tick it went, or once it was told
//! to let go, ended or lost an end while it was in force. Asking for it then does nothing, since whoever asks may not have heard. One
//! that only made way for others, or had no room, isn't over: asked for again and accepted, it comes back.
//!
//! So a batch that's taken once is taken for as long as it's asked, whatever is released or ended meanwhile, until
//! a member or a prop joins. Held, it settles: all it accepts comes into force once what was there has let go. No
//! answer, an error included, depends on the order the requests came in.

use std::cmp::Reverse;

use sapphire_body::{AnchorId, EffectorId, EffectorMap};
use thiserror::Error;

use crate::clock::{GroupClock, GroupTick};
use crate::contact::{Contact, ContactEnd, ContactFlags, ContactKind, ContactSpec, Owner};
use crate::keys::{ContactId, ContactKey, Effector, GroupKey, MemberKey, PropKey};
use crate::load::{ContactLoad, Ramp};

#[cfg(test)]
mod model;
#[cfg(test)]
mod tests;

/// How long a contact takes to let go where whoever asks for it has no wish of their own: long enough for a smooth
/// curve to stay under a sixth a tick.
pub const DEFAULT_RAMP_TICKS: u16 = 9;

/// Who asks for a contact. An earlier one wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    /// The game, now.
    Runtime,
    /// The scene, as it was written.
    Authored,
    /// The engine, such as a foot that a clip plants.
    Automatic,
}

/// How a wanted contact's weight gets to where it's asked to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// Straight to the asked weight, as fast as a weight may move: for a caller whose weights already follow a
    /// curve. A weight of zero is letting go: once it gets there the generation is over, so a curve that only
    /// touches zero ends its contact.
    Follow,
    /// In even steps over this many ticks, or as many as the change needs. It starts over from where the weight
    /// is when the asked weight changes, and only then.
    Ramp { ticks: u16 },
    /// As [`Self::Follow`], but on the way out: the weight only falls. Whoever asks must bring it to zero, since
    /// the contacts that need its hand or foot wait until then.
    Release,
}

/// A contact wanted this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    pub contact: Contact,
    pub motion: Motion,
    /// How many ticks it takes to let go once it's no longer asked for or is left out, or as many as a sixth a tick
    /// needs. What was asked last counts, and a ramp that has begun keeps its length, unless something quicker waits
    /// for what it has (the module's rules).
    pub let_go_ticks: u16,
    /// How few ticks it may be hurried to where something quicker waits for what it has: as many as its hands need for
    /// their way. Under [`DEFAULT_RAMP_TICKS`] counts as that. It's remembered as `let_go_ticks` is, and makes nothing take
    /// longer than that, or than a release or a ramp that has begun.
    pub make_way_ticks: u16,
}

impl Request {
    /// Over how many ticks it comes in. One whose weight follows the caller's own curve may come at once.
    fn comes_over(&self) -> u16 {
        match self.motion {
            Motion::Ramp { ticks } => ticks,
            Motion::Follow | Motion::Release => 0,
        }
    }

    /// Whether it wants a hold at all. One that doesn't competes with nothing and starts nothing.
    fn wants_hold(&self) -> bool {
        self.motion != Motion::Release && self.contact.spec().weight > ContactLoad::ZERO
    }

    /// Whether the batch is refused rather than leave it out.
    fn is_mandatory(&self) -> bool {
        let flags = self.contact.spec().flags;
        let mandatory = flags.contains(ContactFlags::REQUIRED) || flags.contains(ContactFlags::LOAD_BEARING);
        mandatory && self.wants_hold()
    }

    /// The same wish, left out rather than refused where it can't be had.
    #[must_use]
    pub fn as_optional(self) -> Self {
        let spec = self.contact.spec();
        let flags = spec.flags.without(ContactFlags::REQUIRED | ContactFlags::LOAD_BEARING);
        Self { contact: self.contact.with(spec.weight, flags), ..self }
    }
}

/// Everything wanted in one tick, by who wants it. What isn't here lets go.
#[derive(Clone, Copy, Debug, Default)]
pub struct Batch<'a> {
    pub runtime: &'a [Request],
    pub authored: &'a [Request],
    pub automatic: &'a [Request],
}

impl<'a> Batch<'a> {
    fn of(&self, source: Source) -> &'a [Request] {
        match source {
            Source::Runtime => self.runtime,
            Source::Authored => self.authored,
            Source::Automatic => self.automatic,
        }
    }
}

/// The part a contact acts by, and what that's on: whose body or prop, and which part of a body.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Grasp {
    effector: Option<Effector>,
    target: Option<(Owner, Option<AnchorId>)>,
}

impl Grasp {
    /// None if it acts by an anchor that `part_of` gives no part.
    fn of(contact: &Contact, part_of: impl Fn(MemberKey, AnchorId) -> Option<EffectorId>) -> Option<Self> {
        let Some([acting, target]) = contact.acting_and_target() else { return Some(Self::default()) };
        let effector = match acting {
            ContactEnd::Anchor { member, anchor } => {
                Some(Effector { member, part: part_of(member, anchor)? })
            }
            _ => None,
        };
        let on = match target {
            // An anchor its body gives no part is a place of its own.
            ContactEnd::Anchor { member, anchor } => {
                Some(part_of(member, anchor).map_or(anchor, EffectorId::anchor))
            }
            _ => None,
        };
        Some(Self { effector, target: Some((target.owner(), on)) })
    }
}

/// Whether both contacts can't be had: they join the same things by the same part, or one hand would grip two
/// things.
fn exclude((a, on): (&Contact, Grasp), (b, other): (&Contact, Grasp)) -> bool {
    let grips = || a.spec().kind == ContactKind::Grip && b.spec().kind == ContactKind::Grip;
    on.effector == other.effector && (a.joins_the_same(b) || on.target != other.target && grips())
}

/// The same for two contacts of whoever `part_of` knows the parts of.
fn exclude_by(
    [one, other]: [&Contact; 2],
    part_of: impl Fn(MemberKey, AnchorId) -> Option<EffectorId> + Copy,
) -> bool {
    let (on, on_other) = (Grasp::of(one, part_of), Grasp::of(other, part_of));
    on.zip(on_other).is_some_and(|(on, on_other)| exclude((one, on), (other, on_other)))
}

/// A contact in force.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    contact: Contact,
    key: ContactKey,
    source: Source,
    grasp: Grasp,
    took_over: Option<ContactKey>,
    weight: ContactLoad,
    /// Where the weight is going. A row going to zero is on its way out.
    goal: ContactLoad,
    ramp: Option<Ramp>,
    /// As it was last asked for ([`Request::let_go_ticks`]).
    let_go_ticks: u16,
    /// The same for [`Request::make_way_ticks`].
    make_way_ticks: u16,
    /// The ticks it was told to let go over ([`ContactSet::release`]), which no later request takes back.
    released: Option<u16>,
}

impl Row {
    /// A contact at zero, before its first step.
    fn start(key: ContactKey, wanted: &Wanted, contact: Contact) -> Self {
        Self {
            contact,
            key,
            source: wanted.source,
            grasp: wanted.grasp,
            took_over: None,
            weight: ContactLoad::ZERO,
            goal: ContactLoad::ZERO,
            ramp: None,
            let_go_ticks: DEFAULT_RAMP_TICKS,
            make_way_ticks: DEFAULT_RAMP_TICKS,
            released: None,
        }
    }

    #[must_use]
    pub const fn contact(&self) -> &Contact {
        &self.contact
    }

    #[must_use]
    pub const fn key(&self) -> ContactKey {
        self.key
    }

    #[must_use]
    pub const fn source(&self) -> Source {
        self.source
    }

    /// The hand, foot or other part that acts, for a contact that has one.
    #[must_use]
    pub const fn effector(&self) -> Option<Effector> {
        self.grasp.effector
    }

    /// The contact it took over from this tick, whose pins, count of overloads and warm start are this one's now:
    /// the same one under another key, which was still held. None if that was letting go before this tick. Then only
    /// the weight carries on, since it may be a new step on the same floor, which holds where it is now. None again
    /// the tick after.
    #[must_use]
    pub const fn took_over(&self) -> Option<ContactKey> {
        self.took_over
    }

    /// Whether its weight goes on from that of `former`, a row of the tick before: the same contact, under its key or
    /// another. Unlike [`Self::took_over`] it's also so if that was letting go.
    #[must_use]
    pub fn goes_on_from(&self, former: &Self) -> bool {
        self.key == former.key || !former.is_over() && self.contact.continues(&former.contact)
    }

    /// How firm it is this tick. The contact's own weight ([`crate::ContactSpec::weight`]) is what was asked.
    #[must_use]
    pub const fn weight(&self) -> ContactLoad {
        self.weight
    }

    /// Whether it's letting go. Its last tick has a weight of zero.
    #[must_use]
    pub fn is_leaving(&self) -> bool {
        self.goal == ContactLoad::ZERO || self.released.is_some()
    }

    /// Whether it has let go: still listed for the tick that brought it to zero, and gone from the next.
    fn is_over(&self) -> bool {
        self.goal == ContactLoad::ZERO && self.weight == ContactLoad::ZERO
    }

    /// Whether it's letting go of something the newcomer needs: its number, or what the two can't both have.
    fn is_in_the_way_of(&self, contact: &Contact, grasp: Grasp) -> bool {
        self.is_leaving() && self.clashes_with(contact, grasp)
    }

    fn clashes_with(&self, contact: &Contact, grasp: Grasp) -> bool {
        self.key.contact == contact.spec().id || exclude((&self.contact, self.grasp), (contact, grasp))
    }

    /// Takes the row's one step of the tick. No request means it's no longer wanted. `newcomer` is how soon the
    /// quickest contact comes that waits for what this one has, if one does.
    fn step(&mut self, request: Option<&Request>, newcomer: Option<u16>) {
        if let Some(request) = request {
            self.let_go_ticks = request.let_go_ticks;
            self.make_way_ticks = request.make_way_ticks.max(DEFAULT_RAMP_TICKS);
        }
        let (goal, motion) = match (self.released, request) {
            (None, Some(request)) => (request.contact.spec().weight, request.motion),
            (released, _) => {
                (ContactLoad::ZERO, Motion::Ramp { ticks: released.unwrap_or(self.let_go_ticks) })
            }
        };
        let target = match motion {
            Motion::Follow => {
                self.ramp = None;
                self.goal = goal;
                goal
            }
            Motion::Release => {
                self.ramp = None;
                self.goal = ContactLoad::ZERO;
                goal.min(self.weight)
            }
            Motion::Ramp { ticks } => {
                let mut ramp =
                    self.ramp.filter(|ramp| ramp.to() == goal).unwrap_or(Ramp::new(self.weight, goal, ticks));
                // Only a row on its way out was released, and only for one does anybody wait.
                let newcomer = newcomer.map(|ticks| ticks.max(self.make_way_ticks));
                for ticks in self.released.into_iter().chain(newcomer) {
                    ramp = ramp.sooner(Ramp::new(self.weight, goal, ticks));
                }
                let target = ramp.step();
                self.ramp = Some(ramp);
                self.goal = goal;
                target
            }
        };
        self.weight = self.weight.stepped_towards(target);
    }
}

/// How many of `member`'s hands, feet and other parts carry its weight now: fully loaded, load-bearing supports
/// that `met` says are where they should be. Two contacts under one foot count once.
#[must_use]
pub fn loaded_supports(rows: &[Row], member: MemberKey, met: impl Fn(&Row) -> bool) -> usize {
    let mut slots = 0_u128;
    for row in rows {
        let counts = row.weight == ContactLoad::FULL
            && row.contact.spec().flags.contains(ContactFlags::LOAD_BEARING)
            && met(row);
        if let Some(effector) = row.effector().filter(|effector| counts && effector.member == member) {
            slots |= 1 << effector.part.anchor().index();
        }
    }
    slots.count_ones() as usize
}

const _: () = assert!(AnchorId::LIMIT <= u128::BITS as usize);

/// What a group's contacts may cost whoever poses them, all together. What lets go counts until it's gone.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub most: usize,
    /// What one contact costs. While it's in force, only [`ContactFlags::ALIGN_NORMAL`],
    /// [`ContactFlags::ALIGN_FRAME`] and [`ContactSpec::slide`] may change that, none of which may make it cost less, and
    /// [`ContactFlags::PIN_TANGENT`], with which it costs what one without a slide does.
    pub cost: fn(&ContactSpec) -> usize,
}

impl Budget {
    /// Nothing costs anything.
    pub const ENDLESS: Self = Self { most: usize::MAX, cost: |_| 0 };
}

/// A limit a contact ran into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    /// [`ContactSet::MAX_ROWS`].
    Rows,
    /// [`ContactSet::MAX_MEMBER_ROWS`], of the member in this slot.
    MemberRows(usize),
    /// [`ContactSet::MAX_MEMBER_SUPPORTS`], of the member in this slot.
    MemberSupports(usize),
    /// [`ContactSet::MAX_GRIPS`].
    Grips,
    /// The [`Budget`] that the set was made with.
    Budget,
}

impl Cap {
    const COUNT: usize = 3 + 2 * MemberKey::SLOTS;

    /// The limits a contact counts towards.
    fn of(contact: &Contact) -> impl Iterator<Item = Self> + use<> {
        let spec = contact.spec();
        let member = |end: ContactEnd| match end {
            ContactEnd::Anchor { member, .. } => Some(member.slot()),
            _ => None,
        };
        let (a, b) = (member(spec.a), member(spec.b));
        let supported = contact.acting_and_target().filter(|_| spec.kind == ContactKind::Support);
        [
            Some(Self::Rows),
            a.map(Self::MemberRows),
            b.filter(|_| a != b).map(Self::MemberRows),
            supported.and_then(|[acting, _]| member(acting)).map(Self::MemberSupports),
            (spec.kind == ContactKind::Grip).then_some(Self::Grips),
            Some(Self::Budget),
        ]
        .into_iter()
        .flatten()
    }

    const fn most(self, budget: Budget) -> usize {
        match self {
            Self::Rows => ContactSet::MAX_ROWS,
            Self::MemberRows(_) => ContactSet::MAX_MEMBER_ROWS,
            Self::MemberSupports(_) => ContactSet::MAX_MEMBER_SUPPORTS,
            Self::Grips => ContactSet::MAX_GRIPS,
            Self::Budget => budget.most,
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Rows => 0,
            Self::Grips => 1,
            Self::Budget => 2,
            Self::MemberRows(slot) => 3 + slot,
            Self::MemberSupports(slot) => 3 + MemberKey::SLOTS + slot,
        }
    }
}

/// Why a wanted contact isn't in force this tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// Its generation let go while nobody asked for it, or was ended or told to let go, or the batch asks for a
    /// later one. To have the contact again, ask with [`ContactSet::next_generation`].
    Over,
    /// One of its ends isn't in the group any more.
    StaleEnd,
    /// It changed what it joins or how, under the generation that's in force. What was in force lets go.
    Changed,
    /// It acts by an anchor its body gives no part.
    NoEffector,
    /// Another contact goes first: one that joins the same things, a grip of something else by the same hand, or a
    /// mandatory one that waits for the place this one was giving up.
    Outranked { by: ContactId },
    /// Those that go before it fill a limit.
    NoRoom(Cap),
    /// It's accepted, and starts once what it needs has been let go.
    Waiting,
}

/// Why a batch was refused. The group is as it was, and the tick is still owed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum BatchError {
    #[error("the tick is another group's")]
    OtherGroup,
    #[error("tick {got} isn't the group's next, {expected}")]
    WrongTick { expected: u64, got: u64 },
    #[error("{0:?} asks for more contacts than a group holds")]
    TooMany(Source),
    #[error("one generation of contact {} is asked for twice, differently", .0.number())]
    TwoOfOne(ContactId),
    /// It would have been left out, were it optional: for [`LeftOut::Outranked`], [`LeftOut::NoRoom`] or
    /// [`LeftOut::NoEffector`]. The other reasons never refuse a batch. Asked [`Request::as_optional`], it's left out.
    #[error("mandatory contact {} can't be had: {why:?}", contact.contact.number())]
    Mandatory { contact: ContactKey, why: LeftOut },
}

/// Why a key did nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum KeyError {
    /// The contact isn't in force: it's over, or it was left out and may still come back if it's asked for.
    #[error("the key names nothing in force")]
    Stale,
    #[error("the key names a contact that isn't a grip")]
    NotAGrip,
}

/// Why a member or a prop couldn't take its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum BindError {
    #[error("the place is taken")]
    Taken,
    #[error("the place has had this generation or a later one")]
    Stale,
}

/// One place of a group, and who has it.
#[derive(Clone, Debug)]
struct Place<T> {
    /// The highest generation that has had it.
    last: Option<u32>,
    held: Option<T>,
}

impl<T> Place<T> {
    const EMPTY: Self = Self { last: None, held: None };

    fn take(&mut self, generation: u32, holder: T) -> Result<(), BindError> {
        if self.held.is_some() {
            return Err(BindError::Taken);
        }
        if self.last.is_some_and(|last| generation <= last) {
            return Err(BindError::Stale);
        }
        *self = Self { last: Some(generation), held: Some(holder) };
        Ok(())
    }

    fn holder(&self, generation: u32) -> Option<&T> {
        self.held.as_ref().filter(|_| self.last == Some(generation))
    }
}

/// A request being decided.
#[derive(Clone, Copy, Debug)]
struct Wanted {
    source: Source,
    /// Where it is in its source's list.
    place: u16,
    /// The row it steps, by its place among those in force.
    row: Option<usize>,
    grasp: Grasp,
    /// The greatest of its own and those of the mandatory contacts it stands for.
    weight: ContactLoad,
    /// Its own, and those of the same contacts.
    flags: ContactFlags,
    /// The longest that any of them slides.
    slide: f32,
}

impl Wanted {
    fn request<'a>(&self, batch: &Batch<'a>) -> &'a Request {
        &batch.of(self.source)[usize::from(self.place)]
    }

    fn spec<'a>(&self, batch: &Batch<'a>) -> &'a ContactSpec {
        self.request(batch).contact.spec()
    }

    /// Later generations first, which is the order [`ContactSet::sift`] wants.
    fn key(&self, batch: &Batch<'_>) -> (ContactId, Reverse<u32>) {
        let spec = self.spec(batch);
        (spec.id, Reverse(spec.generation))
    }

    /// The request as it'll hold, for all it stands for.
    fn held(&self, batch: &Batch<'_>) -> Request {
        let request = *self.request(batch);
        Request { contact: request.contact.with(self.weight, self.flags), ..request }
    }

    /// The dearest that it may come to hold as. If one of those it stands for is over, the others go on without what that
    /// one asked, and may be free to slide then.
    fn dearest(&self, batch: &Batch<'_>) -> Contact {
        self.held(batch).contact.free_to_slide(self.slide)
    }

    fn excludes(&self, other: &Self, batch: &Batch<'_>) -> bool {
        let of = |wanted: &Self| &wanted.request(batch).contact;
        exclude((of(self), self.grasp), (of(other), other.grasp))
    }
}

/// How much of each limit is taken, those a place is kept for included: one a contact, and of the budget what it
/// costs.
struct Room {
    taken: [usize; Cap::COUNT],
    budget: Budget,
}

impl Room {
    fn new(budget: Budget) -> Self {
        Self { taken: [0; Cap::COUNT], budget }
    }

    fn share(&self, cap: Cap, contact: &Contact) -> usize {
        if cap == Cap::Budget { (self.budget.cost)(contact.spec()) } else { 1 }
    }

    fn take(&mut self, contact: &Contact) {
        for cap in Cap::of(contact) {
            self.taken[cap.index()] += self.share(cap, contact);
        }
    }

    /// The limits that one more contact would go over.
    fn short_of(&self, contact: &Contact) -> impl Iterator<Item = Cap> {
        let left = |cap: Cap| cap.most(self.budget).saturating_sub(self.taken[cap.index()]);
        Cap::of(contact).filter(move |&cap| self.share(cap, contact) > left(cap))
    }

    /// Counts a contact that has its place as `now`. False, and nothing changes, if that costs too much.
    fn change(&mut self, from: &Contact, now: &Contact) -> bool {
        let [from, now] = [from, now].map(|contact| self.share(Cap::Budget, contact));
        let taken = &mut self.taken[Cap::Budget.index()];
        let changed = *taken - from + now;
        let fits = changed <= self.budget.most;
        if fits {
            *taken = changed;
        }
        fits
    }
}

/// What a contact number has been used for.
#[derive(Clone, Copy, Debug, Default)]
struct Past {
    /// One past the last generation that has been in force.
    used: u64,
    /// One past the last generation that's over, so the last one used or the one after it.
    over: u64,
}

impl Past {
    fn end(&mut self, generation: u32) {
        self.over = u64::from(generation) + 1;
    }
}

/// The memory that deciding a tick takes, for any number of groups that take turns. It holds nothing from one tick to the
/// next, and allocates only when it's made.
#[derive(Debug)]
pub struct Draft {
    /// The next rows, until they're committed or dropped.
    rows: Vec<Row>,
    wanted: Vec<Wanted>,
    left_out: Vec<(ContactKey, LeftOut)>,
}

impl Draft {
    /// How many requests one batch holds.
    const MAX_WANTED: usize = 3 * ContactSet::MAX_ROWS;

    #[must_use]
    pub fn new() -> Self {
        Self {
            rows: Vec::with_capacity(ContactSet::MAX_ROWS),
            wanted: Vec::with_capacity(Self::MAX_WANTED),
            left_out: Vec::with_capacity(Self::MAX_WANTED),
        }
    }
}

impl Default for Draft {
    fn default() -> Self {
        Self::new()
    }
}

/// A group's contacts in force. It allocates when it's made and never again. The module's documentation has the rules.
#[derive(Debug)]
pub struct ContactSet {
    group: GroupKey,
    budget: Budget,
    members: [Place<EffectorMap>; MemberKey::SLOTS],
    props: [Place<()>; PropKey::SLOTS],
    next_tick: u64,
    /// Sorted by kind, then priority from low to high, then number.
    rows: Vec<Row>,
    /// By number.
    past: Vec<Past>,
}

impl ContactSet {
    /// How many contacts a group has in force at once, those letting go included. Also the most each
    /// [`Source`] may ask for in a tick.
    pub const MAX_ROWS: usize = 96;
    /// How many of them are on one member. A contact between two members counts for both.
    pub const MAX_MEMBER_ROWS: usize = 24;
    /// How many supports hold up one member.
    pub const MAX_MEMBER_SUPPORTS: usize = 12;
    /// How many grips a group has.
    pub const MAX_GRIPS: usize = 16;

    /// A group with nobody in it, whose first tick is the clock's next.
    #[must_use]
    pub fn new(clock: GroupClock) -> Self {
        Self::within(clock, Budget::ENDLESS)
    }

    /// The same for a group that can't pose all it may ask for: the budget is one more limit.
    #[must_use]
    pub fn within(clock: GroupClock, budget: Budget) -> Self {
        Self {
            group: clock.group(),
            budget,
            members: [const { Place::EMPTY }; MemberKey::SLOTS],
            props: [const { Place::EMPTY }; PropKey::SLOTS],
            next_tick: clock.tick(),
            rows: Vec::with_capacity(Self::MAX_ROWS),
            past: vec![Past::default(); ContactId::LIMIT],
        }
    }

    /// The number of the tick to propose next. After a refusal partway through an interval, its ticks from
    /// this one on are the ones still to run.
    #[must_use]
    pub const fn next_tick(&self) -> u64 {
        self.next_tick
    }

    /// The first generation of a number that has never been in force, for a new acquisition. None when the number
    /// has had them all. While a number is in force, a newer generation of it has to wait: take another.
    #[must_use]
    pub fn next_generation(&self, contact: ContactId) -> Option<u32> {
        u32::try_from(self.past[contact.index()].used).ok()
    }

    /// Takes a member in, with its body's parts. A member that comes back after leaving takes a higher
    /// generation than its slot has had.
    pub fn bind_member(&mut self, member: MemberKey, parts: EffectorMap) -> Result<(), BindError> {
        self.members[member.slot()].take(member.generation(), parts)
    }

    /// Takes a prop in, as [`Self::bind_member`] does a member.
    pub fn bind_prop(&mut self, prop: PropKey) -> Result<(), BindError> {
        self.props[prop.slot()].take(prop.generation(), ())
    }

    /// Lets a member go, ending every contact on it at once. To let go gently, release them first.
    pub fn unbind_member(&mut self, member: MemberKey) -> Result<(), KeyError> {
        let place = &mut self.members[member.slot()];
        place.holder(member.generation()).ok_or(KeyError::Stale)?;
        place.held = None;
        self.end_all_on(Owner::Member(member));
        Ok(())
    }

    /// Lets a prop go, ending every contact on it at once.
    pub fn unbind_prop(&mut self, prop: PropKey) -> Result<(), KeyError> {
        let place = &mut self.props[prop.slot()];
        place.holder(prop.generation()).ok_or(KeyError::Stale)?;
        place.held = None;
        self.end_all_on(Owner::Prop(prop));
        Ok(())
    }

    fn end_all_on(&mut self, owner: Owner) {
        self.end_rows(|row| {
            let spec = row.contact.spec();
            spec.a.owner() == owner || spec.b.owner() == owner
        });
    }

    fn end_rows(&mut self, ends: impl Fn(&Row) -> bool) {
        for row in self.rows.extract_if(.., |row| ends(row)) {
            self.past[row.key.contact.index()].end(row.key.generation);
        }
    }

    /// The contacts in force since the last committed tick: by kind, then priority from low to high, then
    /// number. One that has just let go is listed with a weight of zero until the next tick.
    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The contact a key names, unless it has let go or ended.
    #[must_use]
    pub fn get(&self, key: ContactKey) -> Option<&Row> {
        self.rows.iter().find(|row| row.key == key && !row.is_over())
    }

    /// Lets a contact in force go over `ramp_ticks`, or as many as a sixth a tick needs, from the next tick on. From here
    /// no request holds it. Told again, or already on a ramp to zero, it takes whichever ends sooner.
    pub fn release(&mut self, key: ContactKey, ramp_ticks: u16) -> Result<(), KeyError> {
        let row = self.live(key)?;
        row.released = Some(row.released.map_or(ramp_ticks, |ticks| ticks.min(ramp_ticks)));
        Ok(())
    }

    /// As [`Self::release`], refusing a key that isn't a grip's.
    pub fn release_grip(&mut self, key: ContactKey, ramp_ticks: u16) -> Result<(), KeyError> {
        if self.live(key)?.contact.spec().kind != ContactKind::Grip {
            return Err(KeyError::NotAGrip);
        }
        self.release(key, ramp_ticks)
    }

    /// Ends a contact in force now, with no ramp: a cut, a permission withdrawn, a grip that broke. Its hand or
    /// foot is free for the next tick. One that was left out isn't in force: to stop that, stop asking for it.
    pub fn end(&mut self, key: ContactKey) -> Result<(), KeyError> {
        self.live(key)?;
        self.end_rows(|row| row.key == key);
        Ok(())
    }

    fn live(&mut self, key: ContactKey) -> Result<&mut Row, KeyError> {
        self.rows.iter_mut().find(|row| row.key == key && !row.is_over()).ok_or(KeyError::Stale)
    }

    /// Decides what's in force in `tick`, the one after the last committed. The group changes only when the
    /// proposal is committed. Asked again for the same tick, it starts over from the same weights. What `draft` held before
    /// is nothing to it.
    pub fn propose<'a>(
        &'a mut self,
        tick: GroupTick,
        batch: &Batch<'_>,
        draft: &'a mut Draft,
    ) -> Result<Proposal<'a>, BatchError> {
        if tick.group() != self.group {
            return Err(BatchError::OtherGroup);
        }
        if tick.number() != self.next_tick {
            return Err(BatchError::WrongTick { expected: self.next_tick, got: tick.number() });
        }
        draft.left_out.clear();
        Self::gather(batch, draft)?;
        self.sift(batch, draft)?;
        self.choose(batch, draft)?;
        self.carry_out(batch, draft);
        draft.rows.sort_unstable_by_key(|row| {
            let spec = row.contact.spec();
            (spec.kind, spec.priority, spec.id)
        });
        draft.left_out.sort_unstable_by_key(|&(key, _)| key);
        Ok(Proposal { set: self, draft })
    }

    /// Lists the batch's requests by number and generation, each once.
    fn gather(batch: &Batch<'_>, Draft { wanted, .. }: &mut Draft) -> Result<(), BatchError> {
        wanted.clear();
        for source in [Source::Runtime, Source::Authored, Source::Automatic] {
            if batch.of(source).len() > Self::MAX_ROWS {
                return Err(BatchError::TooMany(source));
            }
            wanted.extend(batch.of(source).iter().zip(0..).map(|(request, place)| Wanted {
                source,
                place,
                row: None,
                grasp: Grasp::default(),
                weight: request.contact.spec().weight,
                flags: request.contact.spec().flags,
                slide: request.contact.slides(),
            }));
        }
        wanted.sort_unstable_by_key(|wanted| (wanted.key(batch), wanted.source));
        let mut twice = None;
        wanted.dedup_by(|later, first| {
            let same_key = later.key(batch) == first.key(batch);
            if same_key && later.request(batch) != first.request(batch) {
                twice.get_or_insert(first.spec(batch).id);
            }
            same_key
        });
        twice.map_or(Ok(()), |id| Err(BatchError::TwoOfOne(id)))
    }

    /// Finds each request's row, and drops what can't be had whoever else asks.
    fn sift(&self, batch: &Batch<'_>, draft: &mut Draft) -> Result<(), BatchError> {
        let Draft { wanted, left_out, .. } = draft;
        for (place, row) in self.rows.iter().enumerate().filter(|(_, row)| !row.is_over()) {
            let key = (row.key.contact, Reverse(row.key.generation));
            if let Ok(found) = wanted.binary_search_by_key(&key, |wanted| wanted.key(batch)) {
                wanted[found].row = Some(place);
            }
        }
        let (mut latest, mut refused) = (None, None);
        wanted.retain_mut(|wanted| {
            let request = wanted.request(batch);
            let (id, wants_hold) = (request.contact.spec().id, request.wants_hold());
            if !wants_hold && wanted.row.is_none() {
                return false;
            }
            let checked = if wants_hold && latest.replace(id) == Some(id) {
                Err(LeftOut::Over)
            } else {
                self.check(wanted, &request.contact)
            };
            let Err(why) = checked else { return true };
            if request.is_mandatory() && why == LeftOut::NoEffector {
                refused.get_or_insert(BatchError::Mandatory { contact: self.key(&request.contact), why });
            }
            if wants_hold {
                left_out.push((self.key(&request.contact), why));
            }
            false
        });
        refused.map_or(Ok(()), Err)
    }

    /// Checks a request against the group, and finds the part it acts by and what that's on.
    fn check(&self, wanted: &mut Wanted, contact: &Contact) -> Result<(), LeftOut> {
        let spec = contact.spec();
        let row = wanted.row.map(|row| &self.rows[row]);
        let over = match row {
            Some(row) => row.released.is_some(),
            None => u64::from(spec.generation) < self.past[spec.id.index()].over,
        };
        if over {
            return Err(LeftOut::Over);
        }
        if !self.has(spec.a) || !self.has(spec.b) {
            return Err(LeftOut::StaleEnd);
        }
        if row.is_some_and(|row| !contact.continues(&row.contact)) {
            return Err(LeftOut::Changed);
        }
        wanted.grasp = Grasp::of(contact, |member, anchor| self.parts(member)?.part(anchor))
            .ok_or(LeftOut::NoEffector)?;
        Ok(())
    }

    /// Whether two contacts on those who are in can't both be had: the same hand would grip two things, or they'd be one
    /// contact twice. False for one that nobody can act by, which is never had.
    #[must_use]
    pub fn exclude(&self, one: &Contact, other: &Contact) -> bool {
        exclude_by([one, other], |member, anchor| self.parts(member)?.part(anchor))
    }

    /// The same for standard bodies, whoever they'll be.
    #[must_use]
    pub fn always_exclude(one: &Contact, other: &Contact) -> bool {
        exclude_by([one, other], |_, anchor| EffectorId::standard(anchor))
    }

    fn parts(&self, member: MemberKey) -> Option<&EffectorMap> {
        self.members[member.slot()].holder(member.generation())
    }

    fn has(&self, end: ContactEnd) -> bool {
        match end.owner() {
            Owner::Member(member) => self.parts(member).is_some(),
            Owner::Prop(prop) => self.props[prop.slot()].holder(prop.generation()).is_some(),
            Owner::World => true,
        }
    }

    fn key(&self, contact: &Contact) -> ContactKey {
        let spec = contact.spec();
        ContactKey { group: self.group, contact: spec.id, generation: spec.generation }
    }

    /// Accepts the contacts that may hold, and leaves the others out. What only lets go comes after them.
    fn choose(&self, batch: &Batch<'_>, draft: &mut Draft) -> Result<(), BatchError> {
        let Draft { wanted: all, left_out, .. } = draft;
        all.sort_unstable_by_key(|wanted| {
            let (request, spec) = (wanted.request(batch), wanted.spec(batch));
            let rank = (wanted.source, Reverse(spec.priority), spec.id);
            (!request.wants_hold(), !request.is_mandatory(), rank)
        });
        let mut room = Room::new(self.budget);
        let mut accepted = 0;
        for place in 0..all.len() {
            let wanted = all[place];
            let request = wanted.request(batch);
            if request.wants_hold() {
                let first = all[..accepted].iter_mut().find(|first| first.excludes(&wanted, batch));
                let why = match &first {
                    Some(first) => Some(LeftOut::Outranked { by: first.spec(batch).id }),
                    None => room.short_of(&request.contact).next().map(LeftOut::NoRoom),
                };
                if let Some(why) = why {
                    if request.is_mandatory() {
                        // Mandatory ones go first, so the one in its way is mandatory too.
                        let same = |first: &&mut Wanted| {
                            first.request(batch).contact.is_the_same_job_as(&request.contact)
                        };
                        let Some(first) = first.filter(same) else {
                            return Err(BatchError::Mandatory { contact: self.key(&request.contact), why });
                        };
                        let before = first.dearest(batch);
                        first.weight = first.weight.max(wanted.weight);
                        first.flags = first.flags | wanted.flags;
                        first.slide = first.slide.max(wanted.slide);
                        if !room.change(&before, &first.dearest(batch)) {
                            let (contact, why) = (self.key(&request.contact), LeftOut::NoRoom(Cap::Budget));
                            return Err(BatchError::Mandatory { contact, why });
                        }
                    }
                    left_out.push((self.key(&request.contact), why));
                    continue;
                }
                room.take(&request.contact);
            }
            all[accepted] = wanted;
            accepted += 1;
        }
        all.truncate(accepted);
        Ok(())
    }

    /// Steps what's in force, and starts what was accepted and has all it needs.
    fn carry_out(&self, batch: &Batch<'_>, draft: &mut Draft) {
        let Draft { rows: next, wanted: all, left_out } = draft;
        let mut heirs = [None; Self::MAX_ROWS];
        for wanted in &mut *all {
            if wanted.row.is_none() {
                wanted.row = taken_over(&self.rows, &wanted.request(batch).contact);
            }
            if let Some(row) = wanted.row {
                // Those that want a hold come first, so a row taken over no longer hears of its own release.
                heirs[row].get_or_insert(*wanted);
            }
        }
        self.make_way(batch, all, left_out, &mut heirs);
        next.clear();
        let mut room = Room::new(self.budget);
        for former in self.rows.iter().filter(|row| !row.is_over()) {
            room.take(&former.contact);
        }
        // What those lack that are to cost more and have to wait for it.
        let mut lacking = 0;
        for (former, heir) in self.rows.iter().zip(heirs).filter(|(row, _)| !row.is_over()) {
            let mut row = Row { took_over: None, ..*former };
            let request = heir.map(|wanted| wanted.held(batch));
            if let (Some(wanted), Some(Request { mut contact, .. })) = (heir, request) {
                if !room.change(&former.contact, &contact) {
                    let [had, wanted] =
                        [&former.contact, &contact].map(|contact| room.share(Cap::Budget, contact));
                    lacking += wanted - had;
                    contact = contact.as_exact_as(&former.contact);
                }
                let key = self.key(&contact);
                if key != row.key {
                    let (weight, took_over) = (row.weight, (!former.is_leaving()).then_some(row.key));
                    row = Row { weight, took_over, ..Row::start(key, &wanted, contact) };
                }
                (row.contact, row.source) = (contact, wanted.source);
            }
            // What isn't held on to makes way as soon as what takes its place comes.
            let is_held = request.is_some_and(|request| request.wants_hold());
            let newcomers = all.iter().filter(|wanted| {
                let contact = &wanted.request(batch).contact;
                !is_held && wanted.row.is_none() && former.clashes_with(contact, wanted.grasp)
            });
            let newcomer = newcomers.map(|wanted| wanted.request(batch).comes_over()).min();
            row.step(request.as_ref(), newcomer);
            next.push(row);
        }
        room.taken[Cap::Budget.index()] += lacking;
        for wanted in all.iter().filter(|wanted| wanted.row.is_none()) {
            let request = wanted.held(batch);
            let contact = request.contact;
            let key = self.key(&contact);
            let waits = room.short_of(&contact).next().is_some()
                || next.iter().any(|row| row.is_in_the_way_of(&contact, wanted.grasp));
            // One that waits has its place all the same, so none that comes after it can take it.
            room.take(&contact);
            if waits {
                left_out.push((key, LeftOut::Waiting));
            } else {
                let mut row = Row::start(key, wanted, contact);
                row.step(Some(&request), None);
                next.push(row);
            }
        }
    }

    /// Takes back the optional requests for rows that were letting go already, where a mandatory contact waits for
    /// a place such a row has under a limit. Limits are all it has to look at: a contact that the waiting one
    /// excludes wasn't accepted, and one that takes over a row with the waiting one's number frees that number.
    fn make_way(
        &self,
        batch: &Batch<'_>,
        wanted: &[Wanted],
        left_out: &mut Vec<(ContactKey, LeftOut)>,
        heirs: &mut [Option<Wanted>; Self::MAX_ROWS],
    ) {
        let mut room = Room::new(self.budget);
        for row in self.rows.iter().filter(|row| !row.is_over()) {
            room.take(&row.contact);
        }
        let waiting = |wanted: &&Wanted| wanted.row.is_none() && wanted.request(batch).is_mandatory();
        for first in wanted.iter().filter(waiting) {
            let contact = &first.held(batch).contact;
            for (row, heir) in self.rows.iter().zip(&mut *heirs).filter(|(row, _)| row.is_leaving()) {
                let Some(request) = heir.map(|wanted| wanted.request(batch)) else { continue };
                let has_its_place =
                    || room.short_of(contact).any(|cap| Cap::of(&row.contact).any(|other| other == cap));
                if request.wants_hold() && !request.is_mandatory() && has_its_place() {
                    *heir = None;
                    let why = LeftOut::Outranked { by: contact.spec().id };
                    left_out.push((self.key(&request.contact), why));
                }
            }
            room.take(contact);
        }
    }
}

/// The row that a contact with none of its own carries on. Not while its number is still another row's, since a
/// number names one contact at a time.
fn taken_over(rows: &[Row], contact: &Contact) -> Option<usize> {
    let mut live = rows.iter().enumerate().filter(|(_, row)| !row.is_over());
    let (place, _) = live.clone().find(|(_, row)| contact.continues(&row.contact))?;
    let number_is_free = live.all(|(other, row)| other == place || row.key.contact != contact.spec().id);
    number_is_free.then_some(place)
}

/// One tick's contacts, decided and not yet in force. Dropping it leaves the group as it was.
#[derive(Debug)]
#[must_use = "a proposal does nothing until it's committed"]
pub struct Proposal<'a> {
    set: &'a mut ContactSet,
    draft: &'a Draft,
}

impl Proposal<'_> {
    /// What the tick solves: as [`ContactSet::rows`] will list it.
    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.draft.rows
    }

    /// The wanted contacts that aren't in force, by number and generation, and why.
    #[must_use]
    pub fn left_out(&self) -> &[(ContactKey, LeftOut)] {
        &self.draft.left_out
    }

    /// Puts the tick's contacts in force. The next proposal is for the next tick.
    pub fn commit(self) {
        let Self { set, draft } = self;
        // What was in force and what is are over when they go, unless somebody asks for them and is left out.
        for row in set.rows.iter().filter(|row| !row.is_over()).chain(&draft.rows) {
            let past = &mut set.past[row.key.contact.index()];
            past.end(row.key.generation);
            past.used = past.over;
        }
        for &(key, why) in &draft.left_out {
            // One that's waiting has nothing in force that could go.
            if matches!(why, LeftOut::Outranked { .. } | LeftOut::NoRoom(_)) {
                let past = &mut set.past[key.contact.index()];
                past.over = past.over.min(key.generation.into());
            }
        }
        set.rows.clone_from(&draft.rows);
        set.next_tick += 1;
    }
}
