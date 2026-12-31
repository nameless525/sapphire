//! What the set's answer has to be, said once more and slowly. Where [`super::ContactSet`] goes through a
//! sorted list and keeps count, this says of each contact alone what keeps it out, given the others that are
//! in, and looks for the one set of contacts that agrees with itself. `super::tests` holds the set to it.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use sapphire_body::{AnchorId, EffectorId, EffectorMap};

use super::tests::{GROUP, cost};
use super::{Batch, BatchError, Cap, LeftOut, Motion, Request, Source};
use crate::contact::{Contact, ContactEnd, ContactFlags, ContactKind, ContactSpec, Endpoint, Owner};
use crate::keys::{ContactId, ContactKey, MemberKey};

const FULL: u32 = 65_532;
const SIXTH: u32 = FULL / 6;

/// A contact's number and generation.
pub(super) type Key = (ContactId, u32);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ModelRow {
    pub(super) contact: Contact,
    pub(super) source: Source,
    pub(super) weight: u32,
    goal: u32,
    /// The weights still to come of the ramp it's on, the next one first.
    ramp: Option<Vec<u32>>,
    let_go_ticks: u16,
    make_way_ticks: u16,
    pub(super) released: Option<u16>,
    /// Whose weight it took over in the last tick.
    pub(super) took_over: Option<Key>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Model {
    /// What all contacts may cost together.
    pub(super) budget: usize,
    pub(super) members: BTreeMap<usize, (u32, EffectorMap)>,
    pub(super) props: BTreeMap<usize, u32>,
    pub(super) rows: Vec<ModelRow>,
    /// Every contact that has been in force, and whether it may be again, were it to go now.
    past: BTreeMap<Key, bool>,
}

type Ask = (Source, Request);

fn key(contact: &Contact) -> Key {
    (contact.spec().id, contact.spec().generation)
}

fn ramp(from: u32, to: u32, ticks: u16) -> Vec<u32> {
    let distance = u64::from(from.abs_diff(to));
    let mut count = u64::from(ticks).max(1);
    while count * u64::from(SIXTH) < distance {
        count += 1;
    }
    (1..=count)
        .map(|done| {
            let moved = (done * distance / count) as u32;
            if to > from { from + moved } else { from - moved }
        })
        .collect()
}

fn near(weight: u32, target: u32) -> u32 {
    if target > weight { target.min(weight + SIXTH) } else { target.max(weight.saturating_sub(SIXTH)) }
}

fn holds(request: &Request) -> bool {
    request.motion != Motion::Release && request.contact.spec().weight.units() > 0
}

fn mandatory(contact: &Contact) -> bool {
    let flags = contact.spec().flags;
    flags.contains(ContactFlags::REQUIRED) || flags.contains(ContactFlags::LOAD_BEARING)
}

fn rank((source, request): &Ask) -> impl Ord + use<> {
    let spec = request.contact.spec();
    (!mandatory(&request.contact), *source, Reverse(spec.priority), spec.id)
}

/// Both ends without where on them: `uv` and `reach` don't tell two contacts apart.
fn ends(contact: &Contact) -> [ContactEnd; 2] {
    [contact.spec().a, contact.spec().b].map(|end| match end {
        ContactEnd::PropPatch { prop, patch, .. } => ContactEnd::PropPatch { prop, patch, uv: None },
        ContactEnd::World { dir, .. } => ContactEnd::World { dir, reach: 0.0 },
        end => end,
    })
}

/// The acting end and the other one.
fn acting(contact: &Contact) -> Option<(ContactEnd, ContactEnd)> {
    let spec = contact.spec();
    Some(if spec.effector_end? == Endpoint::A { (spec.a, spec.b) } else { (spec.b, spec.a) })
}

fn on(slot: usize, end: ContactEnd) -> bool {
    matches!(end, ContactEnd::Anchor { member, .. } if member.slot() == slot)
}

/// Every limit there is, and how much it allows.
fn limits(budget: usize) -> impl Iterator<Item = (Cap, usize)> {
    let rows = (0..8).map(|slot| (Cap::MemberRows(slot), 24));
    let supports = (0..8).map(|slot| (Cap::MemberSupports(slot), 12));
    [(Cap::Rows, 96)].into_iter().chain(rows).chain(supports).chain([(Cap::Grips, 16), (Cap::Budget, budget)])
}

fn counts(cap: Cap, contact: &Contact) -> bool {
    let spec = contact.spec();
    match cap {
        Cap::Rows | Cap::Budget => true,
        Cap::MemberRows(slot) => on(slot, spec.a) || on(slot, spec.b),
        Cap::MemberSupports(slot) => {
            spec.kind == ContactKind::Support && acting(contact).is_some_and(|(end, _)| on(slot, end))
        }
        Cap::Grips => spec.kind == ContactKind::Grip,
    }
}

/// How much of a limit these take.
fn taken(cap: Cap, by: &[Contact]) -> usize {
    let of = |contact: &Contact| if cap == Cap::Budget { cost(contact.spec()) } else { 1 };
    by.iter().filter(|contact| counts(cap, contact)).map(of).sum()
}

/// The limits that have no place for `contact` beside `others`.
fn full(budget: usize, contact: Contact, others: &[Contact]) -> impl Iterator<Item = Cap> {
    limits(budget)
        .filter(move |&(cap, most)| {
            counts(cap, &contact) && taken(cap, others) + taken(cap, &[contact]) > most
        })
        .map(|(cap, _)| cap)
}

impl ModelRow {
    pub(super) fn is_over(&self) -> bool {
        self.goal == 0 && self.weight == 0
    }

    fn is_leaving(&self) -> bool {
        self.goal == 0 || self.released.is_some()
    }

    fn step(&mut self, request: Option<&Request>, newcomer: Option<u16>) {
        self.let_go_ticks = request.map_or(self.let_go_ticks, |request| request.let_go_ticks);
        self.make_way_ticks = request.map_or(self.make_way_ticks, |request| request.make_way_ticks);
        // Nobody is hurried to under nine ticks, nor to fewer than they say they need.
        let newcomer = newcomer.map(|ticks| ticks.max(9).max(self.make_way_ticks));
        let let_go = Motion::Ramp { ticks: self.released.unwrap_or(self.let_go_ticks) };
        let (goal, motion) = match request {
            Some(request) => (request.contact.spec().weight.units(), request.motion),
            None => (0, let_go),
        };
        match motion {
            Motion::Follow => {
                self.ramp = None;
                self.weight = near(self.weight, goal);
                self.goal = goal;
            }
            Motion::Release => {
                self.ramp = None;
                self.weight = near(self.weight, goal.min(self.weight));
                self.goal = 0;
            }
            Motion::Ramp { ticks } => {
                if self.ramp.is_none() || self.goal != goal {
                    self.ramp = Some(ramp(self.weight, goal, ticks));
                }
                for ticks in [self.released, newcomer].into_iter().flatten() {
                    let sooner = ramp(self.weight, goal, ticks);
                    self.ramp = self.ramp.take().filter(|left| left.len() <= sooner.len()).or(Some(sooner));
                }
                self.goal = goal;
                let left = self.ramp.as_mut().expect("just set");
                self.weight = if left.is_empty() { goal } else { left.remove(0) };
            }
        }
    }
}

impl Model {
    fn part_of(&self, member: MemberKey, anchor: AnchorId) -> Option<AnchorId> {
        let (_, parts) = self.members.get(&member.slot())?;
        parts.part(anchor).map(EffectorId::anchor)
    }

    /// The hand or foot that acts, as its member and the anchor that stands for it.
    fn part(&self, contact: &Contact) -> Option<(MemberKey, Option<AnchorId>)> {
        match acting(contact)?.0 {
            ContactEnd::Anchor { member, anchor } => Some((member, self.part_of(member, anchor))),
            _ => None,
        }
    }

    /// What a hand is on: a whole prop, the world, or one part of a body.
    fn held(&self, contact: &Contact) -> Option<(Owner, Option<AnchorId>)> {
        let (_, target) = acting(contact)?;
        let part = match target {
            ContactEnd::Anchor { member, anchor } => Some(self.part_of(member, anchor).unwrap_or(anchor)),
            _ => None,
        };
        Some((target.owner(), part))
    }

    fn has(&self, end: ContactEnd) -> bool {
        match end.owner() {
            Owner::World => true,
            Owner::Prop(prop) => self.props.get(&prop.slot()) == Some(&prop.generation()),
            Owner::Member(member) => self
                .members
                .get(&member.slot())
                .is_some_and(|(generation, _)| *generation == member.generation()),
        }
    }

    fn is_past(&self, (id, generation): Key) -> bool {
        let from_it_on = self.past.range((id, generation)..=(id, u32::MAX));
        from_it_on.into_iter().any(|(&(_, had), &may_return)| had > generation || !may_return)
    }

    pub(super) fn next_generation(&self, id: ContactId) -> u32 {
        self.past.range((id, 0)..=(id, u32::MAX)).next_back().map_or(0, |(&(_, last), _)| last + 1)
    }

    fn live(&self) -> impl Iterator<Item = &ModelRow> + Clone {
        self.rows.iter().filter(|row| !row.is_over())
    }

    /// What's wrong with a request, whoever else asks.
    fn fault(&self, request: &Request, asks: &[Ask]) -> Option<LeftOut> {
        let (contact, spec) = (&request.contact, request.contact.spec());
        let later = |ask: &Ask| {
            let other = ask.1.contact.spec();
            holds(&ask.1) && other.id == spec.id && other.generation > spec.generation
        };
        let row = self.live().find(|row| key(&row.contact) == key(contact));
        let been = self.is_past(key(contact));
        let changed = |row: &ModelRow| {
            let old = row.contact.spec();
            let bond = (spec.a, spec.b, spec.kind, spec.effector_end, spec.breaks);
            bond != (old.a, old.b, old.kind, old.effector_end, old.breaks)
                || (spec.breaks.is_some() && spec.tolerance != old.tolerance)
        };
        if holds(request) && asks.iter().any(later) || row.map_or(been, |row| row.released.is_some()) {
            Some(LeftOut::Over)
        } else if !self.has(spec.a) || !self.has(spec.b) {
            Some(LeftOut::StaleEnd)
        } else if row.is_some_and(changed) {
            Some(LeftOut::Changed)
        } else if self.part(contact).is_some_and(|(_, part)| part.is_none()) {
            Some(LeftOut::NoEffector)
        } else {
            None
        }
    }

    /// Whether only one of the two can be had.
    fn exclude(&self, a: &Contact, b: &Contact) -> bool {
        let grips = a.spec().kind == ContactKind::Grip && b.spec().kind == ContactKind::Grip;
        self.part(a) == self.part(b) && (ends(a) == ends(b) || (grips && self.held(a) != self.held(b)))
    }

    /// Whether two mandatory contacts are only one: the same hand or foot does the same to the same thing.
    fn is_one_with(&self, a: &Contact, b: &Contact) -> bool {
        a.spec().kind == b.spec().kind && ends(a) == ends(b) && self.part(a) == self.part(b)
    }

    /// What a mandatory contact holds with: every flag that any mandatory contact of `fit` asks of the same, and the
    /// most weight.
    fn as_held<'a>(&self, request: &Request, fit: impl Iterator<Item = &'a Ask> + Clone) -> Request {
        let contact = &request.contact;
        if !holds(request) || !mandatory(contact) {
            return *request;
        }
        let alike = fit.map(|ask| &ask.1.contact);
        let alike = alike.filter(|other| mandatory(other) && self.is_one_with(contact, other));
        let flags = alike.clone().fold(ContactFlags::NONE, |flags, other| flags | other.spec().flags);
        let weight = alike.map(|other| other.spec().weight).max().expect("itself at least");
        let spec = ContactSpec { flags, weight, ..*contact.spec() };
        Request { contact: Contact::new(spec).expect("still a contact"), ..*request }
    }

    /// The same at its dearest: turned as they all ask, and sliding as far as any of them that isn't pinned.
    fn at_most<'a>(&self, request: &Request, fit: impl Iterator<Item = &'a Ask> + Clone) -> Contact {
        let contact = &request.contact;
        let mut spec = *self.as_held(request, fit.clone()).contact.spec();
        let alike = fit
            .map(|ask| &ask.1.contact)
            .filter(|other| mandatory(contact) && mandatory(other) && self.is_one_with(contact, other));
        let pin = ContactFlags::PIN_TANGENT;
        let slides = alike.chain([contact]).filter(|other| !other.spec().flags.contains(pin));
        spec.slide = slides.map(|other| other.spec().slide).fold(0.0, f32::max);
        spec.flags = spec.flags.without(pin);
        Contact::new(spec).expect("still a contact")
    }

    /// What keeps a contact out when the contacts `accepted` of those that `fit` are in, those that go after it aside.
    fn obstacle<'a>(
        &self,
        ask: &Ask,
        accepted: &[&'a Ask],
        fit: &[&'a Ask],
    ) -> Option<(LeftOut, Option<&'a Ask>)> {
        let contact = &ask.1.contact;
        let ahead = accepted.iter().copied().filter(|other| rank(other) < rank(ask));
        let rivals = ahead.clone().filter(|other| self.exclude(&other.1.contact, contact));
        if let Some(rival) = rivals.min_by_key(|other| rank(other)) {
            return Some((LeftOut::Outranked { by: rival.1.contact.spec().id }, Some(rival)));
        }
        let there: Vec<_> = ahead.clone().map(|other| other.1.contact).collect();
        if let Some(cap) = full(usize::MAX, *contact, &there).next() {
            return Some((LeftOut::NoRoom(cap), None));
        }
        // Only what they cost depends on what else is asked of them, which takes long to look up.
        if self.budget == usize::MAX {
            return None;
        }
        let before = fit.iter().copied().filter(|other| rank(other) < rank(ask));
        let there: Vec<_> = ahead.map(|other| self.at_most(&other.1, before.clone())).collect();
        full(self.budget, *contact, &there).next().map(|cap| (LeftOut::NoRoom(cap), None))
    }

    /// Whether the contact that stands for `ask` as well costs too much with what that asks.
    fn costs_too_much(&self, ask: &Ask, accepted: &[&Ask], fit: &[&Ask]) -> bool {
        let to_here = fit.iter().copied().filter(|other| rank(other) <= rank(ask));
        let ahead = accepted.iter().filter(|other| rank(other) < rank(ask));
        let held: Vec<_> = ahead.map(|other| self.at_most(&other.1, to_here.clone())).collect();
        taken(Cap::Budget, &held) > self.budget
    }

    /// The group after the tick and what was left out, or every reason the batch could be refused for.
    pub(super) fn tick(&self, batch: &Batch<'_>) -> Result<(Self, BTreeMap<Key, LeftOut>), Vec<BatchError>> {
        let list =
            |source, requests: &[Request]| requests.iter().map(move |&request| (source, request)).collect();
        let lists: [Vec<Ask>; 3] = [
            list(Source::Runtime, batch.runtime),
            list(Source::Authored, batch.authored),
            list(Source::Automatic, batch.automatic),
        ];
        let mut asks: Vec<Ask> = Vec::new();
        for ask in lists.concat() {
            match asks.iter().find(|other| key(&other.1.contact) == key(&ask.1.contact)) {
                None => asks.push(ask),
                Some(other) if other.1 == ask.1 => {}
                Some(_) => return Err(vec![BatchError::TwoOfOne(ask.1.contact.spec().id)]),
            }
        }

        let mut left_out = BTreeMap::new();
        let mut refusals = Vec::new();
        let mut refuse = |ask: &Ask, why| {
            let (contact, generation) = key(&ask.1.contact);
            let contact = ContactKey { group: GROUP, contact, generation };
            refusals.push(BatchError::Mandatory { contact, why });
        };
        let (mut fit, mut releases) = (Vec::new(), Vec::new());
        for ask in &asks {
            match self.fault(&ask.1, &asks) {
                None if holds(&ask.1) => fit.push(ask),
                None => releases.push(ask),
                Some(why) if holds(&ask.1) => {
                    if mandatory(&ask.1.contact) && why == LeftOut::NoEffector {
                        refuse(ask, why);
                    }
                    left_out.insert(key(&ask.1.contact), why);
                }
                Some(_) => {}
            }
        }

        // The set that agrees with itself: each of its contacts has no obstacle in it, and every other has one.
        // Whether a contact is in depends only on those before it, so there's one, and looking again finds it.
        let mut accepted: Vec<&Ask> = Vec::new();
        loop {
            let again: Vec<&Ask> =
                fit.iter().copied().filter(|ask| self.obstacle(ask, &accepted, &fit).is_none()).collect();
            if again == accepted {
                break;
            }
            accepted = again;
        }
        for ask in &fit {
            let Some((why, rival)) = self.obstacle(ask, &accepted, &fit) else { continue };
            let contact = &ask.1.contact;
            let stands_in = rival.is_some_and(|rival| self.is_one_with(&rival.1.contact, contact));
            if mandatory(contact) && !stands_in {
                refuse(ask, why);
            } else if mandatory(contact) && self.costs_too_much(ask, &accepted, &fit) {
                refuse(ask, LeftOut::NoRoom(Cap::Budget));
            }
            left_out.insert(key(contact), why);
        }
        if !refusals.is_empty() {
            return Err(refusals);
        }

        let as_held = |request: &Request| self.as_held(request, fit.iter().copied());

        // Who steps each row in force: its own request, or a new contact that is the same one.
        let own = |ask: &Ask| self.live().any(|row| key(&row.contact) == key(&ask.1.contact));
        let heir = |row: &ModelRow| {
            let same_again = |ask: &Ask| {
                let elsewhere = |other: &ModelRow| {
                    other.contact.spec().id == ask.1.contact.spec().id
                        && key(&other.contact) != key(&row.contact)
                };
                !own(ask) && ask.1.contact.continues(&row.contact) && !self.live().any(elsewhere)
            };
            accepted.iter().copied().find(|ask| key(&ask.1.contact) == key(&row.contact) || same_again(ask))
        };
        let new: Vec<&Ask> = accepted
            .iter()
            .copied()
            .filter(|ask| !self.live().filter_map(heir).any(|heir| std::ptr::eq(heir, *ask)))
            .collect();

        // A place that a mandatory contact waits for isn't taken back from it: for the first such contact, the
        // limit has no place left by those in force and those that go before it.
        let robbed = |row: &ModelRow| {
            let waits_for_its_place = |ask: &&&Ask| {
                let ahead = new.iter().filter(|other| rank(other) < rank(ask));
                let ahead = ahead.map(|other| as_held(&other.1).contact);
                let there: Vec<Contact> = self.live().map(|row| row.contact).chain(ahead).collect();
                let contact = as_held(&ask.1).contact;
                full(self.budget, contact, &there).any(|cap| counts(cap, &row.contact))
            };
            let first = new.iter().filter(|ask| mandatory(&ask.1.contact)).filter(waits_for_its_place);
            first.min_by_key(|ask| rank(ask)).map(|ask| ask.1.contact.spec().id)
        };

        let mut rows: Vec<ModelRow> = Vec::new();
        // What each has or is to have once there's room.
        let mut places: Vec<Contact> = Vec::new();
        let mut spent = self.live().map(|row| cost(row.contact.spec())).sum::<usize>();
        for former in self.live() {
            let mut row = ModelRow { took_over: None, ..former.clone() };
            let mut place = row.contact;
            let mut heir = heir(former);
            if let Some(ask) = heir.filter(|ask| former.is_leaving() && !mandatory(&ask.1.contact))
                && let Some(by) = robbed(former)
            {
                left_out.insert(key(&ask.1.contact), LeftOut::Outranked { by });
                heir = None;
            } else if heir.is_none() {
                heir = releases.iter().copied().find(|ask| key(&ask.1.contact) == key(&row.contact));
            }
            if let Some((source, request)) = heir {
                if key(&request.contact) != key(&row.contact) {
                    (row.ramp, row.released) = (None, None);
                    row.took_over = (!former.is_leaving()).then_some(key(&row.contact));
                }
                (row.source, row.contact) = (*source, as_held(request).contact);
                place = row.contact;
                // What it costs more has to be there. If not, it's turned and slides as it did.
                let (was, is) = (cost(former.contact.spec()), cost(row.contact.spec()));
                if spent - was + is > self.budget {
                    let (old, mut spec) = (former.contact.spec(), *row.contact.spec());
                    let exact =
                        [ContactFlags::ALIGN_NORMAL, ContactFlags::ALIGN_FRAME, ContactFlags::PIN_TANGENT];
                    for flag in exact {
                        let without = spec.flags.without(flag);
                        spec.flags = if old.flags.contains(flag) { without | flag } else { without };
                    }
                    spec.slide = old.slide;
                    row.contact = Contact::new(spec).expect("still a contact");
                } else {
                    spent = spent - was + is;
                }
            }
            let waits = |ask: &&&Ask| {
                let contact = &ask.1.contact;
                contact.spec().id == former.contact.spec().id || self.exclude(&former.contact, contact)
            };
            let comes_over = |ask: &&Ask| match ask.1.motion {
                Motion::Ramp { ticks } => ticks,
                _ => 0,
            };
            let newcomer = new.iter().filter(waits).map(comes_over).min();
            let newcomer = newcomer.filter(|_| heir.is_none_or(|(_, request)| !holds(request)));
            row.step(heir.map(|(_, request)| as_held(request)).as_ref(), newcomer);
            rows.push(row);
            places.push(place);
        }

        // What's new needs its number, its part, its ends and its places to itself.
        let mut started = Vec::new();
        for ask in &new {
            let contact = &as_held(&ask.1).contact;
            let held = rows
                .iter()
                .filter(|row| row.is_leaving())
                .any(|row| row.contact.spec().id == contact.spec().id || self.exclude(&row.contact, contact));
            let earlier = new.iter().filter(|other| rank(other) < rank(ask));
            let earlier = earlier.map(|other| as_held(&other.1).contact);
            let there: Vec<_> = places.iter().copied().chain(earlier).collect();
            if held || full(self.budget, *contact, &there).next().is_some() {
                left_out.insert(key(contact), LeftOut::Waiting);
            } else {
                let (source, request) = **ask;
                let request = as_held(&request);
                let mut row = ModelRow {
                    contact: request.contact,
                    source,
                    weight: 0,
                    goal: 0,
                    ramp: None,
                    let_go_ticks: request.let_go_ticks,
                    make_way_ticks: request.make_way_ticks,
                    released: None,
                    took_over: None,
                };
                row.step(Some(&request), None);
                started.push(row);
            }
        }
        rows.extend(started);
        rows.sort_by_key(|row| (row.contact.spec().kind, row.contact.spec().priority, row.contact.spec().id));
        let mut next = Self { rows, ..self.clone() };
        for row in self.live().chain(&next.rows) {
            let made_way = matches!(
                left_out.get(&key(&row.contact)),
                Some(LeftOut::Outranked { .. } | LeftOut::NoRoom(_) | LeftOut::Waiting)
            );
            next.past.insert(key(&row.contact), made_way);
        }
        Ok((next, left_out))
    }

    /// Ends the contacts that `ends` picks, for good.
    pub(super) fn end(&mut self, ends: impl Fn(&Contact) -> bool) {
        for row in self.rows.extract_if(.., |row| ends(&row.contact)) {
            self.past.insert(key(&row.contact), false);
        }
    }

    pub(super) fn end_all_on(&mut self, owner: Owner) {
        self.end(|contact| [contact.spec().a.owner(), contact.spec().b.owner()].contains(&owner));
    }
}
