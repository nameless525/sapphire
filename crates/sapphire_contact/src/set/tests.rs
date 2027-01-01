use std::collections::BTreeMap;

use sapphire_math::Pcg32;

use super::model::{Key, Model, ModelRow};
use super::*;
use crate::clock::GroupClock;
use crate::contact::{BreakRule, ContactSpec, Endpoint, ProbeDir, SupportMode};
use crate::keys::{PatchId, PropAnchorId};

pub(super) const GROUP: GroupKey = GroupKey { run: 9, slot: 2, generation: 5 };
const FULL: u32 = ContactLoad::FULL.units();
const STEP: u32 = ContactLoad::STEP;

const PELVIS: u8 = 26;
const LEFT_PALM: u8 = 38;
const RIGHT_PALM: u8 = 39;
const LEFT_FINGERTIPS: u8 = 42;
const LEFT_HEEL: u8 = 58;
const RIGHT_HEEL: u8 = 59;
const LEFT_BALL: u8 = 60;

fn member(slot: u8) -> MemberKey {
    MemberKey::new(slot, 1).expect("a slot")
}

fn prop(slot: u8) -> PropKey {
    PropKey::new(slot, 1).expect("a slot")
}

fn anchor(member: MemberKey, number: u8) -> ContactEnd {
    ContactEnd::Anchor { member, anchor: AnchorId::new(number).expect("an anchor") }
}

fn handle(prop: PropKey, number: u8) -> ContactEnd {
    ContactEnd::PropAnchor { prop, anchor: PropAnchorId::new(number).expect("an anchor") }
}

const FLOOR: ContactEnd = ContactEnd::World { dir: ProbeDir::Down, reach: 0.5 };

fn id(number: u16) -> ContactId {
    ContactId::new(number).expect("a number")
}

fn load(units: u32) -> ContactLoad {
    ContactLoad::from_le_bytes(units.to_le_bytes()).expect("a weight")
}

/// A full-weight contact whose `a` acts, unless it's a keep-out.
fn spec(number: u16, kind: ContactKind, a: ContactEnd, b: ContactEnd) -> ContactSpec {
    ContactSpec {
        id: id(number),
        generation: 1,
        a,
        b,
        kind,
        effector_end: (kind != ContactKind::KeepOut).then_some(Endpoint::A),
        support_modes: [SupportMode::Free; 2],
        gap: 0.0,
        tolerance: 0.01,
        slide: 0.0,
        weight: ContactLoad::FULL,
        priority: 0,
        flags: ContactFlags::NONE,
        breaks: None,
    }
}

/// A foot on the floor that carries its member.
fn step_on(number: u16, who: MemberKey, foot: u8) -> ContactSpec {
    ContactSpec {
        flags: ContactFlags::LOAD_BEARING,
        ..spec(number, ContactKind::Support, anchor(who, foot), FLOOR)
    }
}

fn grip(number: u16, who: MemberKey, hand: u8, what: ContactEnd) -> ContactSpec {
    spec(number, ContactKind::Grip, anchor(who, hand), what)
}

fn ask(spec: ContactSpec, motion: Motion) -> Request {
    let ticks = DEFAULT_RAMP_TICKS;
    let contact = Contact::new(spec).expect("a contact");
    Request { contact, motion, let_go_ticks: ticks, make_way_ticks: ticks }
}

/// As a solver might count: more for one that's turned, and for one that slides and isn't pinned.
pub(super) fn cost(spec: &ContactSpec) -> usize {
    let turned = if spec.flags.contains(ContactFlags::ALIGN_FRAME) {
        3
    } else if spec.flags.contains(ContactFlags::ALIGN_NORMAL) {
        2
    } else {
        0
    };
    3 + turned + usize::from(spec.slide > 0.0 && !spec.flags.contains(ContactFlags::PIN_TANGENT))
}

fn follow(spec: ContactSpec) -> Request {
    ask(spec, Motion::Follow)
}

fn key(spec: ContactSpec) -> ContactKey {
    ContactKey { group: GROUP, contact: spec.id, generation: spec.generation }
}

/// A set with three members and two props, and the clock that owes it ticks.
struct Group {
    set: ContactSet,
    draft: Draft,
    clock: GroupClock,
}

impl Group {
    fn new() -> Self {
        Self::within(Budget::ENDLESS)
    }

    fn within(budget: Budget) -> Self {
        let clock = GroupClock::start(GROUP);
        let mut set = ContactSet::within(clock, budget);
        for slot in 0..3 {
            set.bind_member(member(slot), EffectorMap::new(&[]).expect("a body")).expect("a free place");
        }
        for slot in 0..2 {
            set.bind_prop(prop(slot)).expect("a free place");
        }
        Self { set, draft: Draft::new(), clock }
    }

    fn next_tick(&self) -> GroupTick {
        let interval = self.clock.advance(&[u64::from(GroupClock::SUBTICKS)]).expect("one tick");
        interval.ticks().next().expect("one tick")
    }

    /// Runs a tick that asks for `authored`, and says what was left out.
    fn tick(&mut self, authored: &[Request]) -> Vec<(u16, LeftOut)> {
        self.try_tick(&Batch { authored, ..Batch::default() }).expect("a batch that's taken")
    }

    fn try_tick(&mut self, batch: &Batch<'_>) -> Result<Vec<(u16, LeftOut)>, BatchError> {
        let tick = self.next_tick();
        let proposal = self.set.propose(tick, batch, &mut self.draft)?;
        let left_out = proposal.left_out().iter().map(|(key, why)| (key.contact.number(), *why)).collect();
        proposal.commit();
        self.clock = self.clock.advance(&[u64::from(GroupClock::SUBTICKS)]).expect("one tick").end();
        Ok(left_out)
    }

    /// Each contact's number and weight, in the set's order.
    fn weights(&self) -> Vec<(u16, u32)> {
        self.set.rows().iter().map(|row| (row.key().contact.number(), row.weight().units())).collect()
    }

    /// Runs ticks that ask for the same until nobody waits.
    fn settle(&mut self, authored: &[Request]) {
        let settled = (0..30).any(|_| self.tick(authored).iter().all(|(_, why)| *why != LeftOut::Waiting));
        assert!(settled, "somebody waits for ever: {:?}", self.set.rows());
    }

    fn supports(&self, who: MemberKey) -> usize {
        loaded_supports(self.set.rows(), who, |_| true)
    }

    fn weight(&self, spec: ContactSpec) -> Option<u32> {
        self.set.get(key(spec)).map(|row| row.weight().units())
    }
}

/// Every order of a list.
fn orders<T: Copy>(list: &[T]) -> Vec<Vec<T>> {
    let Some((&first, rest)) = list.split_first() else { return vec![Vec::new()] };
    let mut all = Vec::new();
    for order in orders(rest) {
        for place in 0..=order.len() {
            let mut order = order.clone();
            order.insert(place, first);
            all.push(order);
        }
    }
    all
}

#[test]
fn seven_rows_in_any_order_are_the_same_rows() {
    let [a, b, c] = [0, 1, 2].map(member);
    let raised = |priority, spec| ContactSpec { priority, ..spec };
    let rows = [
        follow(step_on(1, a, LEFT_HEEL)),
        follow(raised(3, step_on(2, b, LEFT_HEEL))),
        follow(raised(3, grip(3, a, LEFT_PALM, handle(prop(0), 0)))),
        // The same grip once more, and lower.
        follow(grip(4, a, LEFT_PALM, handle(prop(0), 0))),
        // The same hand on something else.
        follow(raised(2, grip(5, a, LEFT_FINGERTIPS, handle(prop(1), 0)))),
        ask(spec(6, ContactKind::Touch, anchor(b, RIGHT_PALM), anchor(c, PELVIS)), Motion::Ramp { ticks: 9 }),
        follow(spec(7, ContactKind::KeepOut, anchor(b, PELVIS), anchor(c, PELVIS))),
    ];
    let mut first: Option<Vec<Row>> = None;
    let orders = orders(&rows);
    assert_eq!(orders.len(), 5040);
    for order in orders {
        let mut group = Group::new();
        let left_out = group.tick(&order);
        let by = LeftOut::Outranked { by: id(3) };
        assert_eq!(left_out, [(4, by), (5, by)]);
        assert_eq!(group.weights(), [(1, STEP), (2, STEP), (3, STEP), (6, FULL / 9), (7, STEP)]);
        let rows = group.set.rows();
        assert_eq!(first.get_or_insert_with(|| rows.to_vec()), rows);
    }
}

#[test]
fn the_game_goes_before_the_scene_and_the_scene_before_the_engine() {
    let who = member(0);
    let same = |number, priority| {
        follow(ContactSpec { priority, ..grip(number, who, LEFT_PALM, handle(prop(0), 0)) })
    };
    let (low, high, tied) = (same(3, 0), same(2, 9), same(4, 9));
    let wins = |runtime: &[Request], authored: &[Request], automatic: &[Request]| {
        let mut group = Group::new();
        group.try_tick(&Batch { runtime, authored, automatic }).expect("a batch that's taken");
        let rows: Vec<_> =
            group.set.rows().iter().map(|row| (row.key().contact.number(), row.source())).collect();
        assert_eq!(rows.len(), 1);
        rows[0]
    };
    assert_eq!(wins(&[low], &[high], &[tied]), (3, Source::Runtime));
    assert_eq!(wins(&[], &[low], &[high, tied]), (3, Source::Authored));
    assert_eq!(
        wins(&[], &[], &[low, tied, high]),
        (2, Source::Automatic),
        "the higher, then the lower number"
    );
}

#[test]
fn a_hand_is_kept_until_it_has_let_go_and_retries_change_nothing() {
    // test_m7_loads.py's same-effector vector: 41 falls over six ticks, 42 rises over the next six.
    let who = member(0);
    let (cup, plate) =
        (grip(41, who, LEFT_PALM, handle(prop(0), 0)), grip(42, who, LEFT_PALM, handle(prop(1), 0)));
    let mut group = Group::new();
    for _ in 0..6 {
        group.tick(&[follow(cup)]);
    }
    assert_eq!(group.weights(), [(41, FULL)]);
    let gone = ContactSpec { weight: ContactLoad::ZERO, ..cup };
    let batch = [ask(gone, Motion::Release), follow(plate)];
    for tick in 1..=6 {
        // Dropped and asked again, it comes out the same.
        let before = group.set.rows().to_vec();
        let owed = group.next_tick();
        let asked = Batch { authored: &batch, ..Batch::default() };
        let once = group.set.propose(owed, &asked, &mut group.draft).expect("taken").rows().to_vec();
        assert_eq!(group.set.rows(), before);
        assert_eq!(group.tick(&batch), [(42, LeftOut::Waiting)]);
        assert_eq!(group.set.rows(), once);
        assert_eq!(group.weights(), [(41, FULL - tick * STEP)]);
    }
    assert_eq!(group.set.get(key(cup)), None, "it has let go, though the tick still lists it");
    for tick in 1..=6 {
        assert_eq!(group.tick(&batch), []);
        assert_eq!(group.weights(), [(42, tick * STEP)]);
    }
}

#[test]
fn a_smooth_release_over_six_ticks_spills_into_a_seventh_however_the_ticks_are_cut() {
    // test_m7_scene_join.py's handoff, for each way it cuts the first seven ticks into frames.
    let who = member(0);
    let (old, new) =
        (grip(1, who, LEFT_PALM, handle(prop(0), 0)), grip(2, who, LEFT_PALM, handle(prop(1), 0)));
    for frames in [&[1; 13][..], &[0, 4, 0, 3, 3, 3], &[2, 2, 2, 1, 4, 2]] {
        let mut group = Group::new();
        for _ in 0..6 {
            group.tick(&[follow(old)]);
        }
        let mut path = Vec::new();
        for &owed in frames {
            let interval = group.clock.advance(&[owed * u64::from(GroupClock::SUBTICKS)]).expect("a frame");
            assert_eq!(interval.ticks().len() as u64, owed);
            for tick in interval.ticks() {
                let phase = ((path.len() + 1) as f32 / 6.0).min(1.0);
                let share = 1.0 - phase * phase * (3.0 - 2.0 * phase);
                let weight = ContactLoad::from_share(share).expect("a share");
                let batch = [ask(ContactSpec { weight, ..old }, Motion::Release), follow(new)];
                let batch = Batch { authored: &batch, ..Batch::default() };
                group.set.propose(tick, &batch, &mut group.draft).expect("taken").commit();
                path.push((group.weight(old), group.weight(new)));
            }
            group.clock = interval.end();
        }
        assert!(path[5].0.is_some_and(|weight| weight > 0));
        assert_eq!(path[6], (None, None), "retired on tick 7, which the new one still waits out");
        for (tick, row) in (8..).zip(&path[7..]) {
            assert_eq!(*row, (None, Some((tick - 7) * STEP)));
        }
        assert_eq!(path[12].1, Some(FULL));
    }
}

#[test]
fn no_request_takes_a_release_back() {
    let who = member(0);
    let held = step_on(1, who, LEFT_HEEL);
    let mut group = Group::new();
    for _ in 0..6 {
        group.tick(&[follow(held)]);
    }
    group.set.release(key(held), 9).expect("a live key");
    assert!(group.set.rows()[0].is_leaving(), "from here, not from the next tick");
    for tick in 1..=9 {
        assert_eq!(group.tick(&[follow(held)]), [(1, LeftOut::Over)], "no request takes it back");
        assert_eq!(group.weights(), [(1, FULL - tick * FULL / 9)]);
        let again = group.set.release(key(held), 20);
        assert_eq!(again, if tick < 9 { Ok(()) } else { Err(KeyError::Stale) });
    }
    assert_eq!(group.tick(&[follow(held)]), [(1, LeftOut::Over)]);
    assert_eq!(group.weights(), []);
    // The next generation of the same number has the foot.
    group.tick(&[follow(ContactSpec { generation: 2, ..held })]);
    assert_eq!(group.weights(), [(1, STEP)]);
}

#[test]
fn the_release_that_ends_sooner_stands() {
    let held = step_on(1, member(0), LEFT_HEEL);
    // Asked for no longer, or released, and three ticks later released over `ticks`.
    for released in [false, true] {
        for (ticks, left) in [(9, 9), (2, 6), (60, 57)] {
            let mut group = Group::new();
            for _ in 0..6 {
                group.tick(&[Request { let_go_ticks: 60, ..follow(held) }]);
            }
            if released {
                group.set.release(key(held), 60).expect("in force");
            }
            for _ in 0..3 {
                group.tick(&[]);
            }
            let from = FULL - 3 * FULL / 60;
            assert_eq!(group.weight(held), Some(from));
            group.set.release(key(held), ticks).expect("in force");
            for tick in 1..left {
                group.tick(&[]);
                let expected =
                    if left == 57 { FULL - (3 + tick) * FULL / 60 } else { from - tick * from / left };
                assert_eq!(group.weight(held), Some(expected), "{released} {ticks} {tick}");
            }
            group.tick(&[]);
            assert_eq!(group.weights(), [(1, 0)]);
        }
    }
}

/// A hand that holds one thing and takes 40 ticks to let go of it, and what it's to hold instead.
struct Handover {
    group: Group,
    old: Request,
}

impl Handover {
    fn new() -> Self {
        let old = grip(1, member(0), LEFT_PALM, handle(prop(0), 0));
        let old = Request { let_go_ticks: 40, ..follow(old) };
        let mut group = Group::new();
        for _ in 0..6 {
            group.tick(&[old]);
        }
        Self { group, old }
    }

    /// The hand on something else, asked for by the game, which goes first.
    fn newcomer(number: u16, ticks: u16) -> Request {
        ask(grip(number, member(0), LEFT_PALM, handle(prop(1), 0)), Motion::Ramp { ticks })
    }

    fn tick(&mut self, runtime: &[Request], authored: &[Request]) {
        self.group.try_tick(&Batch { runtime, authored, automatic: &[] }).expect("taken");
    }

    fn weight(&self, request: &Request) -> Option<u32> {
        self.group.weight(*request.contact.spec())
    }

    /// How many ticks the old one lasts, and the weights of both the tick after it went.
    fn until_let_go(&mut self, runtime: &[Request], authored: &[Request]) -> usize {
        for tick in 1..=60 {
            self.tick(runtime, authored);
            if self.weight(&self.old).is_none() {
                return tick;
            }
        }
        panic!("it never lets go")
    }
}

#[test]
fn a_hand_is_let_go_as_soon_as_what_takes_it_comes() {
    for (ticks, lasts) in [(0, 9), (3, 9), (9, 9), (20, 20), (40, 40), (90, 40)] {
        let quick = Handover::newcomer(2, ticks);
        let mandatory = ContactSpec { flags: ContactFlags::REQUIRED, ..*quick.contact.spec() };
        for newcomer in [quick, ask(mandatory, quick.motion)] {
            // Still asked for and outranked, or asked for no longer.
            for still in [true, false] {
                let mut hand = Handover::new();
                let old = hand.old;
                let authored = if still { &[old][..] } else { &[] };
                assert_eq!(hand.until_let_go(&[newcomer], authored), lasts, "over {ticks}, {still}");
                assert_eq!(hand.weight(&newcomer), None);
                hand.tick(&[newcomer], authored);
                assert_eq!(hand.weight(&newcomer), Some((FULL / u32::from(ticks.max(6))).min(STEP)));
            }
        }
    }
    // A weight that follows a curve of its own may come at once.
    let newcomer = Request { motion: Motion::Follow, ..Handover::newcomer(2, 0) };
    assert_eq!(Handover::new().until_let_go(&[newcomer], &[]), 9);
}

#[test]
fn a_hand_with_far_to_go_is_hurried_no_further_than_it_can() {
    // How few ticks it needs, how many the newcomer takes, and how many it's asked to let go over: what comes of it.
    let cases = [
        (20, 0, 40, 20),
        (20, 12, 40, 20),
        (20, 30, 40, 30),
        // It makes nothing longer.
        (200, 0, 40, 40),
        (20, 0, 12, 12),
        // Nor is less than nine asked of anybody.
        (0, 0, 40, 9),
        (8, 3, 40, 9),
    ];
    for (needs, comes, lets_go, lasts) in cases {
        for motion in [Motion::Ramp { ticks: comes }, Motion::Follow] {
            if motion == Motion::Follow && comes > 0 {
                continue;
            }
            // Still asked for and outranked, or asked for no longer: then what was asked last counts.
            for still in [true, false] {
                let mut hand = Handover::new();
                hand.old = Request { make_way_ticks: needs, let_go_ticks: lets_go, ..hand.old };
                let old = hand.old;
                hand.tick(&[], &[old]);
                let authored = if still { &[old][..] } else { &[] };
                let newcomer = Request { motion, ..Handover::newcomer(2, 0) };
                for _ in 1..lasts {
                    hand.tick(&[newcomer], authored);
                    assert!(hand.weight(&old).is_some());
                    assert_eq!(hand.weight(&newcomer), None, "never two at once");
                }
                assert_eq!(hand.until_let_go(&[newcomer], authored), 1, "{needs} {comes} {lets_go} {still}");
                hand.tick(&[newcomer], authored);
                let first = STEP.min(FULL / u32::from(comes.max(1)));
                assert_eq!(hand.weight(&newcomer), Some(first), "and then at its own pace");
            }
        }
    }
    // A release that's told ends when it says.
    let mut hand = Handover::new();
    hand.old = Request { make_way_ticks: 40, ..hand.old };
    let old = hand.old;
    hand.tick(&[], &[old]);
    hand.group.set.release(key(*old.contact.spec()), 10).expect("in force");
    assert_eq!(hand.until_let_go(&[Handover::newcomer(2, 0)], &[]), 10);
}

#[test]
fn a_quick_newcomer_hurries_a_hand_that_is_on_its_way_out() {
    let mut hand = Handover::new();
    for _ in 0..10 {
        hand.tick(&[], &[]);
    }
    assert_eq!(hand.weight(&hand.old), Some(FULL - FULL / 4));
    assert_eq!(hand.until_let_go(&[Handover::newcomer(2, 12)], &[]), 12);
}

#[test]
fn a_newcomer_that_is_withdrawn_lets_the_hand_turn_round() {
    let mut hand = Handover::new();
    let old = hand.old;
    for _ in 0..3 {
        hand.tick(&[Handover::newcomer(2, 9)], &[old]);
    }
    let left = FULL - 3 * FULL / 9;
    assert_eq!(hand.weight(&old), Some(left));
    // Asked for all along, it's held again from the next tick, under its own key.
    hand.tick(&[], &[old]);
    assert_eq!(hand.weight(&old), Some(left + STEP));
    assert!(!hand.group.set.rows()[0].is_leaving());
}

#[test]
fn a_hand_whose_newcomer_is_withdrawn_goes_on_as_fast_if_nobody_asks_for_it() {
    let mut hand = Handover::new();
    for _ in 0..3 {
        hand.tick(&[Handover::newcomer(2, 9)], &[]);
    }
    assert_eq!(hand.until_let_go(&[], &[]), 6);
}

#[test]
fn of_two_newcomers_the_one_that_gets_the_hand_says_how_soon() {
    // Two things for one hand: the game's goes first, and the scene's waits for nothing that's to be let go.
    for (first, second) in [(12, 25), (25, 12)] {
        let mut hand = Handover::new();
        let elsewhere = grip(3, member(0), LEFT_PALM, anchor(member(1), PELVIS));
        let elsewhere = ask(elsewhere, Motion::Ramp { ticks: second });
        let newcomer = Handover::newcomer(2, first);
        assert_eq!(hand.until_let_go(&[newcomer], &[elsewhere]), usize::from(first));
    }
    // Two that get along, and both wait for the old one: the grip for the hand, and the touch for what it's on.
    for (grips, touches) in [(12, 25), (25, 12)] {
        let mut hand = Handover::new();
        let touch = spec(3, ContactKind::Touch, anchor(member(0), LEFT_PALM), handle(prop(0), 0));
        let both = [Handover::newcomer(2, grips), ask(touch, Motion::Ramp { ticks: touches })];
        assert_eq!(hand.until_let_go(&both, &[]), 12);
        hand.tick(&both, &[]);
        assert!(both.iter().all(|request| hand.weight(request).is_some()));
    }
}

#[test]
fn a_contact_nobody_asks_for_lets_go_and_may_be_asked_back() {
    let held = grip(1, member(0), LEFT_PALM, handle(prop(0), 0));
    let mut group = Group::new();
    for _ in 0..6 {
        group.tick(&[follow(held)]);
    }
    group.tick(&[]);
    group.tick(&[]);
    let after_two = FULL - 2 * FULL / 9;
    assert_eq!(group.weights(), [(1, after_two)]);
    assert!(group.set.rows()[0].is_leaving());
    group.tick(&[ask(held, Motion::Ramp { ticks: 2 })]);
    assert_eq!(group.weights(), [(1, after_two + (FULL - after_two) / 2)]);
    group.tick(&[ask(held, Motion::Ramp { ticks: 2 })]);
    assert_eq!(group.weights(), [(1, FULL)]);
    assert!(!group.set.rows()[0].is_leaving());
}

#[test]
fn a_contact_lets_go_as_slowly_as_it_was_last_asked_to() {
    let who = member(0);
    let held = grip(1, who, LEFT_PALM, handle(prop(0), 0));
    let slowly = |spec, let_go_ticks| Request { let_go_ticks, ..follow(spec) };
    let elsewhere = grip(1, who, LEFT_PALM, handle(prop(1), 0));
    // Nobody asks for it, and it's asked for as something else.
    for next in [vec![], vec![slowly(elsewhere, 3)]] {
        let mut group = Group::new();
        for _ in 0..5 {
            group.tick(&[slowly(held, 40)]);
        }
        group.tick(&[slowly(held, 30)]);
        for tick in 1..30 {
            group.tick(&next);
            assert_eq!(group.weight(held), Some(FULL - tick * FULL / 30));
        }
    }
}

#[test]
fn a_grip_is_let_go_by_its_own_key_only() {
    let who = member(0);
    let (cup, plate) =
        (grip(1, who, LEFT_PALM, handle(prop(0), 0)), grip(2, who, LEFT_PALM, handle(prop(1), 0)));
    let foot = step_on(3, who, LEFT_HEEL);
    let mut group = Group::new();
    group.tick(&[follow(cup), follow(foot)]);
    assert_eq!(group.set.release_grip(key(foot), 9), Err(KeyError::NotAGrip));
    group.set.end(key(cup)).expect("a live key");
    group.tick(&[follow(plate), follow(foot)]);
    assert_eq!(group.weights(), [(3, 2 * STEP), (2, STEP)], "ended at once, the hand is free the next tick");
    let another_run = ContactKey { group: GroupKey { run: 8, ..GROUP }, ..key(plate) };
    let another_generation = ContactKey { generation: 2, ..key(plate) };
    for stale in [key(cup), another_run, another_generation] {
        assert_eq!(group.set.release_grip(stale, 9), Err(KeyError::Stale));
        assert_eq!(group.set.end(stale), Err(KeyError::Stale));
    }
    assert_eq!(group.weight(plate), Some(STEP));
    group.set.release_grip(key(plate), 0).expect("a live key");
    group.tick(&[follow(foot)]);
    assert_eq!(group.weight(plate), None);
}

#[test]
fn a_member_that_comes_back_is_somebody_else() {
    let (first, second) = (member(0), MemberKey::new(0, 2).expect("a slot"));
    let body = || EffectorMap::new(&[]).expect("a body");
    let held = grip(1, first, LEFT_PALM, handle(prop(0), 0));
    let other = grip(2, member(1), LEFT_PALM, handle(prop(0), 1));
    let mut group = Group::new();
    group.tick(&[follow(held), follow(other)]);
    assert_eq!(group.set.bind_member(second, body()), Err(BindError::Taken));
    group.set.unbind_member(first).expect("a member");
    assert_eq!(group.weights(), [(2, STEP)]);
    assert_eq!(group.set.unbind_member(first), Err(KeyError::Stale));
    assert_eq!(group.set.bind_member(first, body()), Err(BindError::Stale));
    group.set.bind_member(second, body()).expect("a free place");
    assert_eq!(group.set.end(key(held)), Err(KeyError::Stale));
    // The scene may not have heard, and does no harm.
    assert_eq!(group.tick(&[follow(held), follow(other)]), [(1, LeftOut::Over)]);
    let old_member = [follow(ContactSpec { generation: 2, ..held }), follow(other)];
    assert_eq!(group.tick(&old_member), [(1, LeftOut::StaleEnd)]);
    let anew = ContactSpec { generation: 2, a: anchor(second, LEFT_PALM), ..held };
    group.tick(&[follow(anew), follow(other)]);
    assert_eq!(group.weights(), [(1, STEP), (2, 4 * STEP)], "from zero, whatever the first one held");
    group.set.unbind_prop(prop(0)).expect("a prop");
    assert_eq!(group.weights(), []);
}

#[test]
fn a_group_that_is_owed_nothing_stays_as_it_is() {
    let mut group = Group::new();
    let rows = [follow(step_on(1, member(0), LEFT_HEEL))];
    group.tick(&rows);
    let held = group.set.rows().to_vec();
    for _ in 0..100 {
        let interval = group.clock.advance(&[0, 0]).expect("a held group");
        assert_eq!(interval.ticks().len(), 0);
        group.clock = interval.end();
    }
    assert_eq!(group.set.rows(), held);
    group.tick(&rows);
    assert_eq!(group.weights(), [(1, 2 * STEP)]);
}

#[test]
fn ticks_run_in_order_and_once() {
    let mut group = Group::new();
    let first = group.next_tick();
    group.tick(&[]);
    let batch = Batch::default();
    let refused = group.set.propose(first, &batch, &mut group.draft).map(|_| ()).expect_err("already run");
    assert_eq!(refused, BatchError::WrongTick { expected: 1, got: 0 });
    let ahead = group.clock.advance(&[2 * u64::from(GroupClock::SUBTICKS)]).expect("two ticks");
    let ahead = ahead.ticks().nth(1).expect("two ticks");
    assert!(group.set.propose(ahead, &batch, &mut group.draft).is_err());
    let elsewhere = GroupClock::start(GroupKey { generation: 6, ..GROUP });
    let other = elsewhere.advance(&[u64::from(GroupClock::SUBTICKS)]).expect("one tick").ticks().next();
    let refused = group
        .set
        .propose(other.expect("one tick"), &batch, &mut group.draft)
        .map(|_| ())
        .expect_err("another group's");
    assert_eq!(refused, BatchError::OtherGroup);
}

#[test]
fn a_failure_at_any_of_four_ticks_is_picked_up_where_it_was() {
    let rows = [follow(step_on(1, member(0), LEFT_HEEL))];
    let good = Batch { authored: &rows, ..Batch::default() };
    let many = vec![rows[0]; ContactSet::MAX_ROWS + 1];
    let bad = Batch { authored: &many, ..Batch::default() };
    let spans = [2 * u64::from(GroupClock::SUBTICKS); 2];
    for fails_at in 0..4 {
        let mut group = Group::new();
        let interval = group.clock.advance(&spans).expect("four ticks");
        for tick in interval.ticks().take(fails_at) {
            group.set.propose(tick, &good, &mut group.draft).expect("taken").commit();
        }
        let failed = interval.ticks().nth(fails_at).expect("four ticks");
        assert_eq!(
            group.set.propose(failed, &bad, &mut group.draft).err(),
            Some(BatchError::TooMany(Source::Authored))
        );

        // The next frame has more to give, and starts from the old clock.
        let again = group.clock.advance(&[spans[0], spans[1], 7]).expect("four ticks");
        let from = group.set.next_tick();
        let mut run = 0;
        for tick in again.ticks().filter(|tick| tick.number() >= from) {
            group.set.propose(tick, &good, &mut group.draft).expect("taken").commit();
            run += 1;
        }
        assert_eq!((run, group.weights()), (4 - fails_at, vec![(1, 4 * STEP)]));
        assert_eq!(group.set.next_tick(), again.end().tick());
    }
}

fn required(spec: ContactSpec) -> ContactSpec {
    ContactSpec { flags: spec.flags | ContactFlags::REQUIRED, ..spec }
}

/// What a new group says to a batch of the scene's.
fn first_answer(rows: &[ContactSpec]) -> Result<Vec<(u16, LeftOut)>, BatchError> {
    let rows: Vec<Request> = rows.iter().map(|&spec| follow(spec)).collect();
    Group::new().try_tick(&Batch { authored: &rows, ..Batch::default() })
}

#[test]
fn mandatory_contacts_that_contradict_each_other_refuse_the_batch() {
    let who = member(0);
    let cup = required(grip(1, who, LEFT_PALM, handle(prop(0), 0)));
    let plate = grip(2, who, LEFT_FINGERTIPS, handle(prop(1), 0));
    let by = LeftOut::Outranked { by: id(1) };
    let clash = Err(BatchError::Mandatory { contact: key(plate), why: by });
    // One hand, two things.
    assert_eq!(first_answer(&[required(plate), cup]), clash);
    assert_eq!(first_answer(&[plate, cup]), Ok(vec![(2, by)]));
    // Which use of the number it was, and what becomes of it once it need not be had.
    let later = ContactSpec { generation: 3, ..required(plate) };
    let refused = BatchError::Mandatory { contact: key(later), why: by };
    assert_eq!(first_answer(&[required(plate), later, cup]), Err(refused));
    let carries = step_on(3, who, LEFT_HEEL);
    for spec in [later, required(carries)] {
        let flags = ContactFlags::NONE;
        assert_eq!(follow(spec).as_optional(), follow(ContactSpec { flags, ..spec }));
        let faces = ContactFlags::ALIGN_NORMAL;
        let facing = follow(ContactSpec { flags: spec.flags | faces, ..spec });
        assert_eq!(facing.as_optional(), follow(ContactSpec { flags: faces, ..spec }));
    }
    // One pair, two kinds.
    let again = ContactSpec { id: id(2), ..cup };
    assert_eq!(first_answer(&[cup, ContactSpec { kind: ContactKind::Touch, ..again }]), clash);
}

#[test]
fn a_mandatory_contact_is_as_firm_as_the_firmest_it_stands_for() {
    let who = member(0);
    let scene = step_on(1, who, LEFT_HEEL);
    let weight = ContactLoad::from_share(0.3).expect("a share");
    let restated = ContactSpec { id: id(9), flags: ContactFlags::REQUIRED, weight, ..scene };
    let mut group = Group::new();
    for _ in 0..6 {
        group.tick(&[follow(scene)]);
    }
    let (runtime, authored) = ([ask(restated, Motion::Ramp { ticks: 9 })], [follow(scene)]);
    let both = Batch { runtime: &runtime, authored: &authored, automatic: &[] };
    for _ in 0..10 {
        assert_eq!(group.try_tick(&both), Ok(vec![(1, LeftOut::Outranked { by: id(9) })]));
        assert_eq!((group.weights(), group.supports(who)), (vec![(9, FULL)], 1));
    }
    // From nothing, it gets there as the first one asks.
    let mut group = Group::new();
    group.try_tick(&both).expect("taken");
    assert_eq!(group.weights(), [(9, FULL / 9)]);
    // Alone again, the light one is light.
    let mut group = Group::new();
    for _ in 0..9 {
        group.tick(&runtime);
    }
    assert_eq!(group.weights(), [(9, weight.units())]);
}

#[test]
fn a_foot_planted_again_starts_from_the_weight_there_is_and_not_from_the_old_pin() {
    let who = member(0);
    let (last, next) = (step_on(1, who, LEFT_HEEL), step_on(2, who, LEFT_HEEL));
    for (fades, by_key) in [(0, false), (1, false), (3, false), (3, true)] {
        let mut group = Group::new();
        for _ in 0..6 {
            group.tick(&[follow(last)]);
        }
        if by_key {
            group.set.release(key(last), 9).expect("in force");
        }
        for _ in 0..fades {
            group.tick(&[]);
        }
        let there_is = group.set.rows()[0].weight().units();
        group.tick(&[follow(next)]);
        let row = &group.set.rows()[0];
        assert_eq!((group.set.rows().len(), row.key()), (1, key(next)));
        assert_eq!(row.weight().units(), FULL.min(there_is + STEP));
        // Restated while it was held, it's the same step. Once it was fading, it's another.
        assert_eq!(row.took_over(), (fades == 0).then_some(key(last)));
    }
}

#[test]
fn a_weight_goes_on_from_whatever_was_the_same_contact_and_still_had_one() {
    let who = member(0);
    let [last, next, other] =
        [(1, LEFT_HEEL), (2, LEFT_HEEL), (3, RIGHT_HEEL)].map(|(n, on)| step_on(n, who, on));
    let mut group = Group::new();
    group.tick(&[follow(last), follow(other)]);
    group.tick(&[follow(last), follow(other)]);
    let mut met = [0; 2];
    for tick in 0..12 {
        let before = group.set.rows().to_vec();
        // Let go for a tick, wanted again under another number, and then under the first.
        let again = ContactSpec { generation: 2, ..last };
        let wanted = follow(if tick < 10 { next } else { again });
        group.tick(if tick == 0 { &[] } else { std::slice::from_ref(&wanted) });
        for row in group.set.rows() {
            let former: Vec<_> = before.iter().filter(|former| row.goes_on_from(former)).collect();
            let most = former.iter().map(|former| former.weight().units()).max().unwrap_or(0);
            assert!(row.weight().units() <= most + STEP, "tick {tick}");
            met[usize::from(former.first().is_some_and(|former| former.key() != row.key()))] += 1;
        }
    }
    assert!(met[0] > 0 && met[1] == 2, "{met:?}");
    // What has let go altogether is another's beginning.
    let mut group = Group::new();
    group.tick(&[follow(last)]);
    while group.set.rows()[0].weight() > ContactLoad::ZERO {
        group.tick(&[]);
    }
    let before = group.set.rows().to_vec();
    group.tick(&[follow(next)]);
    assert!(!group.set.rows()[0].goes_on_from(&before[0]));
}

#[test]
fn mandatory_contacts_that_do_the_same_are_one_with_all_their_flags() {
    let cup = grip(1, member(0), LEFT_PALM, handle(prop(0), 0));
    let with = |number, flags| ContactSpec { id: id(number), flags: flags | ContactFlags::REQUIRED, ..cup };
    // But for the weight, the first has its own numbers, whatever the others'.
    let pinned = ContactSpec { weight: load(1), gap: 0.02, ..with(2, ContactFlags::PIN_TANGENT) };
    let turned = with(3, ContactFlags::ALIGN_NORMAL);
    let optional = ContactSpec { flags: ContactFlags::ALIGN_FRAME, ..with(4, ContactFlags::NONE) };
    let rows = [with(1, ContactFlags::NONE), pinned, turned, optional].map(follow);
    let mut group = Group::new();
    let by = LeftOut::Outranked { by: id(1) };
    assert_eq!(group.tick(&rows), [(2, by), (3, by), (4, by)]);
    let all = ContactFlags::REQUIRED | ContactFlags::PIN_TANGENT | ContactFlags::ALIGN_NORMAL;
    let held = Contact::new(ContactSpec { flags: all, ..cup }).expect("a contact");
    assert_eq!((group.set.rows().len(), group.set.rows()[0].contact()), (1, &held));
    // It breaks, and the next one stands for the rest.
    group.set.end(key(cup)).expect("in force");
    let by = LeftOut::Outranked { by: id(2) };
    assert_eq!(group.tick(&rows), [(1, LeftOut::Over), (3, by), (4, by)]);
    assert_eq!(group.set.rows()[0].contact().spec().flags, all);
}

#[test]
fn one_hand_holds_one_part_of_a_partner() {
    let (who, partner) = (member(0), anchor(member(1), 33));
    let palm = required(grip(1, who, LEFT_PALM, partner));
    let fingertips = |on| required(grip(2, who, LEFT_FINGERTIPS, anchor(member(1), on)));
    assert_eq!(first_answer(&[palm, fingertips(33)]), Ok(vec![]));
    let far =
        Err(BatchError::Mandatory { contact: key(fingertips(33)), why: LeftOut::Outranked { by: id(1) } });
    assert_eq!(first_answer(&[palm, fingertips(LEFT_HEEL)]), far);
    // The partner's hand is one part, and so is a prop.
    let on_hand = required(grip(1, who, LEFT_PALM, anchor(member(1), RIGHT_PALM)));
    assert_eq!(first_answer(&[on_hand, fingertips(41)]), Ok(vec![]));
    let two_handles =
        [0, 1].map(|at| required(grip(1 + at, who, 38 + 4 * at as u8, handle(prop(0), at as u8))));
    assert_eq!(first_answer(&two_handles), Ok(vec![]));
}

#[test]
fn what_excludes_what_is_said_as_it_is_done() {
    let (who, partner) = (member(0), member(1));
    let all = [
        grip(1, who, LEFT_PALM, anchor(partner, RIGHT_PALM)),
        grip(2, who, LEFT_FINGERTIPS, anchor(partner, 41)),
        grip(3, who, LEFT_PALM, anchor(partner, 33)),
        grip(4, partner, RIGHT_PALM, anchor(who, LEFT_PALM)),
        grip(5, who, RIGHT_PALM, anchor(partner, 33)),
        spec(6, ContactKind::Touch, anchor(who, LEFT_PALM), anchor(partner, 33)),
        spec(7, ContactKind::KeepOut, anchor(who, LEFT_PALM), anchor(partner, 33)),
    ];
    let mut found = 0;
    for one in &all {
        for other in all.iter().filter(|other| other.id != one.id) {
            let mut group = Group::new();
            let [first, second] = [one, other].map(|spec| Contact::new(*spec).expect("a contact"));
            let both = group.tick(&[follow(*one), follow(*other)]).is_empty();
            assert_eq!(
                group.set.exclude(&first, &second),
                !both,
                "{} and {}",
                one.id.number(),
                other.id.number()
            );
            found += usize::from(!both);
        }
    }
    assert!((4..all.len() * (all.len() - 1)).contains(&found), "{found}");
    // Nobody acts by such an anchor, so it's in nobody's way.
    let group = Group::new();
    let [none, palm] =
        [80, LEFT_PALM].map(|by| Contact::new(grip(1, who, by, anchor(partner, 33))).expect("a contact"));
    assert!(!group.set.exclude(&none, &palm) && group.set.exclude(&palm, &palm));
}

#[test]
fn one_generation_is_one_contact_and_the_latest_is_the_one_meant() {
    let cup = grip(1, member(0), LEFT_PALM, handle(prop(0), 0));
    assert_eq!(first_answer(&[cup, cup]), Ok(vec![]));
    let twice = first_answer(&[cup, ContactSpec { gap: 0.02, ..cup }]);
    assert_eq!(twice, Err(BatchError::TwoOfOne(id(1))));
    // The same from two of them is one request, by the one that goes first.
    let mut group = Group::new();
    let one = [follow(cup)];
    let batch = Batch { runtime: &[], authored: &one, automatic: &one };
    assert_eq!(group.try_tick(&batch), Ok(vec![]));
    assert_eq!(group.set.rows()[0].source(), Source::Authored);
    // Whoever still asks for the first generation hasn't heard.
    let mut group = Group::new();
    group.tick(&[follow(cup)]);
    group.set.end(key(cup)).expect("in force");
    let anew = ContactSpec { generation: 2, ..cup };
    for tick in 1..=6 {
        assert_eq!(group.tick(&[follow(cup), follow(anew)]), [(1, LeftOut::Over)]);
        assert_eq!(group.weight(anew), Some(tick * STEP));
    }
}

#[test]
fn a_contact_that_changed_lets_go() {
    let breaks = Some(BreakRule::new(400.0, 2, None).expect("a rule"));
    let held = ContactSpec { breaks, ..grip(1, member(0), LEFT_PALM, handle(prop(0), 0)) };
    let elsewhere = step_on(2, member(1), LEFT_HEEL);
    let softer = Some(BreakRule::new(300.0, 2, None).expect("a rule"));
    for changed in [
        ContactSpec { b: handle(prop(0), 1), ..held },
        ContactSpec { breaks: softer, ..held },
        ContactSpec { breaks: None, ..held },
        ContactSpec { tolerance: 0.02, ..held },
        ContactSpec { kind: ContactKind::Touch, breaks: None, ..held },
    ] {
        for changed in [changed, required(changed)] {
            let mut group = Group::new();
            group.tick(&[follow(held), follow(elsewhere)]);
            let batch = [follow(changed), follow(elsewhere)];
            assert_eq!(group.tick(&batch), [(1, LeftOut::Changed)], "and it's nobody else's trouble");
            assert!(group.weight(held) < Some(STEP));
            assert_eq!(group.weight(elsewhere), Some(2 * STEP));
            for _ in 0..9 {
                group.tick(&batch);
            }
            assert_eq!(group.tick(&batch), [(1, LeftOut::Over)]);
        }
    }
    let mut group = Group::new();
    group.tick(&[follow(held)]);
    let moved = ContactSpec { gap: 0.02, priority: 4, ..held };
    group.tick(&[follow(moved)]);
    let row = group.set.get(key(held)).expect("still held");
    let moved = Contact::new(moved).expect("a contact");
    assert_eq!((row.contact(), row.weight().units()), (&moved, 2 * STEP));

    let custom = grip(2, member(0), 80, handle(prop(0), 0));
    let why = LeftOut::NoEffector;
    assert_eq!(first_answer(&[custom]), Ok(vec![(2, why)]), "an anchor the body gives no part");
    assert_eq!(first_answer(&[required(custom)]), Err(BatchError::Mandatory { contact: key(custom), why }));
}

#[test]
fn a_reach_that_changed_or_a_member_who_left_stops_nobody_else() {
    let (foot, other) = (
        spec(1, ContactKind::Support, anchor(member(0), LEFT_HEEL), FLOOR),
        step_on(2, member(1), LEFT_HEEL),
    );
    let further = ContactEnd::World { dir: ProbeDir::Down, reach: 0.9 };
    let mut group = Group::new();
    group.tick(&[follow(foot), follow(other)]);
    group.settle(&[follow(ContactSpec { b: further, ..foot }), follow(other)]);
    assert_eq!(group.weight(other), Some(2 * STEP));
    group.set.unbind_member(member(0)).expect("a member");
    let gone = ContactSpec { generation: 2, ..foot };
    for spec in [gone, required(gone)] {
        assert_eq!(group.tick(&[follow(spec), follow(other)]), [(1, LeftOut::StaleEnd)]);
    }
    assert_eq!(group.weight(other), Some(4 * STEP));
}

/// Supports of one body on the floor, each by a part of its own.
fn standing_on(parts: std::ops::Range<u8>) -> Vec<ContactSpec> {
    let who = member(0);
    parts.map(|part| spec(part.into(), ContactKind::Support, anchor(who, part), FLOOR)).collect()
}

#[test]
fn what_is_over_a_limit_is_left_out_or_refuses_all() {
    let supports = standing_on(10..23);
    let no_room = LeftOut::NoRoom(Cap::MemberSupports(0));
    assert_eq!(first_answer(&supports), Ok(vec![(22, no_room)]), "a tie goes to the lower number");
    let all: Vec<ContactSpec> = supports.iter().map(|&spec| required(spec)).collect();
    assert_eq!(first_answer(&all), Err(BatchError::Mandatory { contact: key(all[12]), why: no_room }));

    let many = vec![follow(supports[0]); ContactSet::MAX_ROWS + 1];
    let refused = Group::new().try_tick(&Batch { automatic: &many, ..Batch::default() });
    assert_eq!(refused, Err(BatchError::TooMany(Source::Automatic)));
}

#[test]
fn a_required_support_gets_the_place_of_one_that_lets_go() {
    let supports = standing_on(10..23);
    let newcomer = required(supports[12]);
    // One swapped for it, or all still asked for: then the last of the optional ones makes room.
    for (kept, last_out) in [(&supports[1..12], 10), (&supports[..12], 21)] {
        let mut group = Group::new();
        let before: Vec<Request> = supports[..12].iter().map(|&spec| follow(spec)).collect();
        for _ in 0..6 {
            group.tick(&before);
        }
        let mut asked: Vec<Request> = kept.iter().map(|&spec| follow(spec)).collect();
        asked.push(follow(newcomer));
        assert!(group.tick(&asked).contains(&(22, LeftOut::Waiting)));
        assert_eq!(group.set.rows().len(), 12);
        group.settle(&asked);
        assert_eq!(group.weight(newcomer), Some(STEP));
        assert_eq!(group.set.rows().len(), 12);
        assert!(group.set.rows().iter().all(|row| row.key().contact != id(last_out)));
    }
}

#[test]
fn an_optional_contact_cannot_take_the_place_a_mandatory_one_waits_for() {
    let supports = standing_on(10..23);
    let mut group = Group::new();
    let mut asked: Vec<Request> = supports[..12].iter().map(|&spec| follow(spec)).collect();
    group.tick(&asked);
    // Part 10 reaches further, and has to let go of the floor first. Part 11's place is free at once.
    let further = ContactEnd::World { dir: ProbeDir::Down, reach: 0.9 };
    let turned = required(ContactSpec { id: id(50), b: further, ..supports[0] });
    let newcomer = ContactSpec { priority: 9, ..supports[12] };
    group.set.end(key(supports[1])).expect("in force");
    (asked[0], asked[1]) = (follow(turned), follow(newcomer));
    assert_eq!(group.tick(&asked), [(22, LeftOut::Waiting), (50, LeftOut::Waiting)]);
    group.settle(&asked);
    assert_eq!((group.weight(turned), group.weight(newcomer)), (Some(STEP), Some(STEP)));
}

#[test]
fn a_grip_with_no_room_does_not_empty_the_hand() {
    let who = member(0);
    let cup = grip(1, who, LEFT_PALM, handle(prop(0), 0));
    let plate = ContactSpec { priority: 9, ..grip(2, who, LEFT_PALM, handle(prop(1), 0)) };
    // Twenty-four mandatory contacts on another member, which the plate's rival needs too.
    let mut asked: Vec<Request> = (0..24)
        .map(|part| {
            let touch = spec(100 + part, ContactKind::Touch, anchor(member(1), part as u8), FLOOR);
            follow(required(touch))
        })
        .collect();
    let arm = ContactSpec { b: anchor(member(1), 33), ..plate };
    asked.extend([follow(cup), follow(arm)]);
    let mut group = Group::new();
    for tick in 1..=6 {
        assert_eq!(group.tick(&asked), [(2, LeftOut::NoRoom(Cap::MemberRows(1)))]);
        assert_eq!(group.weight(cup), Some(tick * STEP));
    }
}

#[test]
fn the_same_foot_under_another_number_never_lifts() {
    let who = member(0);
    let (scene, game) = (step_on(1, who, LEFT_HEEL), step_on(9, who, LEFT_HEEL));
    for (game, scene) in [(game, scene), (required(game), scene), (game, required(scene))] {
        for ticks in [1, 30] {
            let mut group = Group::new();
            for _ in 0..6 {
                group.tick(&[follow(scene)]);
            }
            let took_over = |group: &Group| group.set.rows()[0].took_over();
            let (runtime, authored) = ([follow(game)], [follow(scene)]);
            for tick in 0..ticks {
                let both = Batch { runtime: &runtime, authored: &authored, automatic: &[] };
                assert_eq!(group.try_tick(&both), Ok(vec![(1, LeftOut::Outranked { by: id(9) })]));
                assert_eq!((group.weights(), group.supports(who)), (vec![(9, FULL)], 1));
                assert_eq!(took_over(&group), (tick == 0).then_some(key(scene)));
            }
            // The game stops, and the scene asks as it always did.
            for tick in 0..12 {
                assert_eq!(group.tick(&authored), []);
                assert_eq!((group.weights(), group.supports(who)), (vec![(1, FULL)], 1));
                assert_eq!(took_over(&group), (tick == 0).then_some(key(game)));
            }
            // Nobody asked for the game's when it went.
            assert_eq!(group.tick(&runtime), [(9, LeftOut::Over)]);
            assert_eq!(group.set.next_generation(id(1)), Some(2), "though the first may come back");
        }
    }
    // An optional one restated at half weight moves there and back a sixth at a time.
    let [scene, game] = [scene, game].map(|foot| ContactSpec { flags: ContactFlags::NONE, ..foot });
    let half = ContactLoad::from_share(0.5).expect("a share");
    let mut group = Group::new();
    for _ in 0..6 {
        group.tick(&[follow(scene)]);
    }
    let runtime = [follow(ContactSpec { weight: half, ..game })];
    for left in [5, 4, 3, 3] {
        let both = Batch { runtime: &runtime, authored: &[follow(scene)], automatic: &[] };
        group.try_tick(&both).expect("taken");
        assert_eq!(group.weights(), [(9, left * STEP)]);
    }
    group.tick(&[follow(scene)]);
    assert_eq!(group.weights(), [(1, 4 * STEP)]);
}

#[test]
fn a_contact_that_made_way_comes_back_and_one_that_was_ended_does_not() {
    let who = member(0);
    let cup = grip(1, who, LEFT_PALM, handle(prop(0), 0));
    let plate = ContactSpec { priority: 9, ..grip(2, who, LEFT_PALM, handle(prop(1), 0)) };
    for ends in [false, true] {
        let mut group = Group::new();
        group.tick(&[follow(cup)]);
        group.tick(&[follow(cup), follow(plate)]);
        if ends {
            // Letting go already, and still somebody's to end.
            group.set.release(key(cup), 1).expect("in force");
        }
        for _ in 0..20 {
            group.tick(&[follow(cup), follow(plate)]);
        }
        assert_eq!((group.weight(cup), group.weight(plate)), (None, Some(FULL)));
        group.set.end(key(plate)).expect("in force");
        let over = if ends { vec![(1, LeftOut::Over)] } else { Vec::new() };
        assert_eq!(group.tick(&[follow(cup)]), over);
        assert_eq!(group.weight(cup), (!ends).then_some(STEP));
    }
    // No room, all the while it lets go.
    let supports = standing_on(10..23);
    let mut group = Group::new();
    group.tick(&[follow(supports[12])]);
    let mut asked: Vec<Request> = supports[..12].iter().map(|&spec| follow(required(spec))).collect();
    asked.push(follow(supports[12]));
    group.settle(&asked);
    assert_eq!(group.tick(&asked), [(22, LeftOut::NoRoom(Cap::MemberSupports(0)))]);
    group.tick(&[follow(supports[12])]);
    assert_eq!(group.tick(&asked[12..]), [(22, LeftOut::Waiting)]);
    group.settle(&asked[12..]);
    assert_eq!(group.weight(supports[12]), Some(STEP));
}

#[test]
fn what_may_hold_together_does_not_wait_for_each_other() {
    let who = member(0);
    let touch = spec(1, ContactKind::Touch, anchor(who, LEFT_PALM), anchor(member(1), PELVIS));
    let cup = grip(2, who, LEFT_PALM, handle(prop(0), 0));
    let (heel, ball) = (step_on(3, who, LEFT_HEEL), step_on(4, who, LEFT_BALL));
    let mut group = Group::new();
    assert_eq!(group.tick(&[follow(touch), follow(heel)]), []);
    assert_eq!(group.tick(&[follow(cup), follow(ball)]), []);
    assert_eq!((group.weight(cup), group.weight(ball)), (Some(STEP), Some(STEP)));
}

/// Asks for `fixed` and, by turns, one or the other of `turns`, and says how many ticks `waits` waited.
fn waits_out(
    fixed: &[ContactSpec],
    waits: ContactSpec,
    turns: [ContactSpec; 2],
    elsewhere: ContactSpec,
) -> u32 {
    let mut group = Group::new();
    let ask = |more: &[ContactSpec]| -> Vec<Request> {
        fixed.iter().chain(more).chain([&elsewhere]).map(|&spec| follow(spec)).collect()
    };
    for turn in 0..12 {
        group.tick(&ask(&turns[turn % 2..=turn % 2]));
    }
    for tick in 0..40 {
        group.tick(&ask(&[waits, turns[tick as usize % 2]]));
        assert_eq!(group.weight(elsewhere), Some(FULL), "it's in nobody's way");
        if group.weight(waits).is_some() {
            return tick;
        }
    }
    panic!("it waits for ever: {:?}", group.set.rows());
}

#[test]
fn contacts_asked_for_by_turns_cannot_keep_a_mandatory_one_waiting() {
    let who = member(0);
    let elsewhere = step_on(500, member(2), LEFT_HEEL);
    let touch = |number, who, part| spec(number, ContactKind::Touch, anchor(who, part), FLOOR);
    let give = |number, part| grip(number, who, LEFT_PALM, anchor(member(1), part));
    // One hand.
    let waits = required(grip(3, who, LEFT_PALM, handle(prop(0), 0)));
    assert!(waits_out(&[], waits, [give(1, PELVIS), give(2, 33)], elsewhere) <= 10);
    let turns = [touch(1, who, LEFT_PALM), touch(2, who, LEFT_FINGERTIPS)];
    assert_eq!(waits_out(&[], waits, turns, elsewhere), 0);
    // Twelve supports of a member.
    let supports = standing_on(10..23);
    let turns = [supports[10], supports[11]];
    assert!(waits_out(&supports[..10], required(supports[12]), turns, elsewhere) <= 10);
    // Twenty-four contacts on it.
    let on: Vec<ContactSpec> = (0..25).map(|part| touch(part.into(), who, part)).collect();
    assert!(waits_out(&on[..22], required(on[24]), [on[22], on[23]], elsewhere) <= 10);

    // Sixteen grips of the group.
    let grips: Vec<ContactSpec> =
        (0..17).map(|n: u8| grip(n.into(), member(n / 8), 10 + n % 8, handle(prop(0), n))).collect();
    assert!(waits_out(&grips[..14], required(grips[16]), [grips[14], grips[15]], elsewhere) <= 10);
}

#[test]
fn ninety_six_contacts_make_way_for_a_mandatory_one() {
    let mut group = Group::new();
    for slot in 3..5 {
        group.set.bind_member(member(slot), EffectorMap::new(&[]).expect("a body")).expect("a free place");
    }
    let touch = |n: u8| spec(n.into(), ContactKind::Touch, anchor(member(n / 20), n % 20), FLOOR);
    let fixed: Vec<Request> = (0..94).map(|n| follow(touch(n))).collect();
    let newcomer = required(touch(96));
    let ask =
        |more: &[ContactSpec]| [&fixed[..], &more.iter().copied().map(follow).collect::<Vec<_>>()].concat();
    group.tick(&ask(&[touch(94)]));
    group.tick(&ask(&[touch(95)]));
    // What isn't letting go keeps its place, and what is gets no other chance until the newcomer is in.
    assert_eq!(
        group.tick(&ask(&[touch(94), newcomer])),
        [(94, LeftOut::Outranked { by: id(96) }), (96, LeftOut::Waiting)]
    );
    let mut ticks = 0;
    while group.weight(newcomer).is_none() {
        group.tick(&ask(&[touch(94 + ticks % 2), newcomer]));
        ticks += 1;
        assert!(ticks <= 10, "it waits for ever");
    }
    group.settle(&ask(&[touch(94), newcomer]));
    assert_eq!(group.weight(touch(94)), Some(STEP), "and then the other comes back");
}

#[test]
fn a_released_contact_can_be_taken_over_but_not_by_a_number_in_use() {
    let who = member(0);
    let foot = step_on(1, who, LEFT_HEEL);
    let palm = grip(2, who, LEFT_PALM, handle(prop(0), 0));
    let mut group = Group::new();
    for _ in 0..6 {
        group.tick(&[follow(foot), follow(palm)]);
    }
    group.set.release(key(foot), 6).expect("in force");
    group.tick(&[follow(palm)]);
    // The palm's number moves to the foot, and has to be free first.
    let moved = ContactSpec { generation: 2, ..step_on(2, who, LEFT_HEEL) };
    assert_eq!(group.tick(&[follow(moved)]), [(2, LeftOut::Waiting)]);
    let anew = [follow(ContactSpec { generation: 2, ..foot })];
    group.tick(&anew);
    assert!(group.weights().contains(&(1, FULL - STEP)), "{:?}", group.weights());
    group.tick(&anew);
    assert_eq!(group.supports(who), 1, "its release is forgotten with its key");
}

#[test]
fn a_group_never_runs_out_of_numbers() {
    let mut group = Group::new();
    let one = |number, generation| ContactSpec {
        generation,
        ..grip(number, member(0), LEFT_PALM, handle(prop(0), 0))
    };
    for generation in 0..3 {
        for number in 0..512 {
            assert_eq!(group.set.next_generation(id(number)), Some(generation));
            assert_eq!(group.tick(&[follow(one(number, generation))]), []);
            group.set.end(key(one(number, generation))).expect("in force");
        }
    }
    assert_eq!(group.tick(&[follow(one(3, 2))]), [(3, LeftOut::Over)]);
    assert_eq!(group.tick(&[follow(one(3, u32::MAX))]), []);
    group.set.end(key(one(3, u32::MAX))).expect("in force");
    assert_eq!(group.set.next_generation(id(3)), None);
    assert_eq!(group.tick(&[follow(one(3, u32::MAX))]), [(3, LeftOut::Over)]);
}

#[test]
fn two_witnesses_of_one_foot_are_one_support() {
    let who = member(0);
    let feet = [step_on(1, who, LEFT_HEEL), step_on(2, who, LEFT_BALL), step_on(3, who, RIGHT_HEEL)];
    let palm = step_on(4, who, LEFT_PALM);
    let mut group = Group::new();
    let standing = feet.map(follow);
    for _ in 0..5 {
        group.tick(&standing);
        assert_eq!(group.supports(who), 0, "a partial weight carries nobody");
    }
    group.tick(&standing);
    assert_eq!((group.supports(who), group.supports(member(1))), (2, 0));
    let but_right = |row: &Row| row.key().contact != id(3);
    assert_eq!(loaded_supports(group.set.rows(), who, but_right), 1);

    // test_m7_loads.py's handoff: a palm takes over from the right foot.
    for (release_on, safe) in [(5, false), (6, true)] {
        let mut group = Group::new();
        for _ in 0..6 {
            group.tick(&standing);
        }
        let mut always = true;
        for tick in 1..12 {
            let weight = if tick >= release_on { ContactLoad::ZERO } else { ContactLoad::FULL };
            let right = ContactSpec { weight, ..feet[2] };
            group.tick(&[follow(feet[0]), follow(feet[1]), follow(palm), follow(right)]);
            always &= group.supports(who) >= 2;
        }
        assert_eq!(always, safe, "released on tick {release_on}");
    }
}

/// Makes contacts up and changes its mind about them.
struct Director {
    random: Pcg32,
    members: Vec<MemberKey>,
    props: Vec<PropKey>,
    /// Who asks for what, by number.
    wanted: BTreeMap<u16, (Source, Request)>,
    /// What a number was last wanted for, which somebody may still ask.
    former: BTreeMap<u16, (Source, Request)>,
    ids: u16,
    anchors: &'static [u8],
}

impl Director {
    fn one_in(&mut self, chances: u32) -> bool {
        self.random.below(chances) == 0
    }

    fn pick<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.random.below(list.len() as u32) as usize]
    }

    fn weight(&mut self) -> ContactLoad {
        let units = match self.random.below(8) {
            0 => 0,
            1 => 1,
            2 | 3 => self.random.below(FULL + 1),
            _ => FULL,
        };
        load(units)
    }

    fn facing(&mut self) -> ContactFlags {
        let pinned = if self.one_in(4) { ContactFlags::PIN_TANGENT } else { ContactFlags::NONE };
        pinned
            | self.pick(&[
                ContactFlags::NONE,
                ContactFlags::NONE,
                ContactFlags::ALIGN_NORMAL,
                ContactFlags::ALIGN_FRAME,
            ])
    }

    fn motion(&mut self) -> Motion {
        match self.random.below(8) {
            0 => Motion::Release,
            1..=3 => Motion::Ramp { ticks: self.random.below(12) as u16 },
            _ => Motion::Follow,
        }
    }

    /// `request`, which lets go and makes way over some ticks or other.
    fn leaving(&mut self, request: Request) -> Request {
        let ticks = [0, 7, DEFAULT_RAMP_TICKS, 20];
        Request { let_go_ticks: self.pick(&ticks), make_way_ticks: self.pick(&[0, 9, 9, 13]), ..request }
    }

    fn end(&mut self) -> ContactEnd {
        let reach = self.pick(&[0.5, 1.0]);
        match self.random.below(6) {
            0 | 1 => anchor(self.pick(&self.members.clone()), self.pick(self.anchors)),
            2 => handle(self.pick(&self.props.clone()), self.random.below(2) as u8),
            3 => {
                let uv = self.pick(&[None, Some([0.25, 0.5])]);
                let patch = PatchId::new(0).expect("a patch");
                ContactEnd::PropPatch { prop: self.pick(&self.props.clone()), patch, uv }
            }
            4 => ContactEnd::World { dir: ProbeDir::AlongNormal, reach },
            _ => ContactEnd::World { dir: ProbeDir::Down, reach },
        }
    }

    fn make_up(&mut self, number: u16, generation: u32) -> (Source, Request) {
        loop {
            use ContactKind::{Grip, KeepOut, Support, Touch};
            let kind = self.pick(&[Support, Support, Grip, Grip, Touch, KeepOut]);
            let acting = anchor(self.pick(&self.members.clone()), self.pick(self.anchors));
            let mut flags = ContactFlags::NONE;
            if self.one_in(2) {
                flags = flags | ContactFlags::REQUIRED;
            }
            if kind == Support && self.one_in(2) {
                flags = flags | ContactFlags::LOAD_BEARING;
            }
            flags = flags | self.facing();
            let mut spec = ContactSpec {
                generation,
                flags,
                weight: self.weight(),
                priority: self.random.below(3) as u8,
                gap: self.pick(&[0.0, 0.0, 0.0, 0.01]),
                slide: self.pick(&[0.0, 0.0, 0.02]),
                ..spec(number, kind, acting, self.end())
            };
            if kind == Grip && self.one_in(2) {
                spec.breaks = Some(BreakRule::new(300.0, 2, None).expect("a rule"));
            }
            if self.one_in(2) {
                std::mem::swap(&mut spec.a, &mut spec.b);
                spec.effector_end = spec.effector_end.map(|_| Endpoint::B);
            }
            if Contact::new(spec).is_ok() {
                let source = self.pick(&[Source::Runtime, Source::Authored, Source::Automatic]);
                let request = ask(spec, self.motion());
                return (source, self.leaving(request));
            }
        }
    }

    /// What another number holds, under this one.
    fn restate(&mut self, number: u16, generation: u32) -> (Source, Request) {
        let others: Vec<Request> = self.wanted.values().map(|(_, request)| *request).collect();
        if others.is_empty() {
            return self.make_up(number, generation);
        }
        let other = *self.pick(&others).contact.spec();
        let weight = if self.one_in(2) { other.weight } else { self.weight() };
        let mut again = ContactSpec { id: id(number), generation, weight, ..other };
        if self.one_in(2) {
            again.flags = again.flags | self.facing();
        }
        let request = ask(again, self.motion());
        let request = self.leaving(request);
        (self.pick(&[Source::Runtime, Source::Authored]), request)
    }

    fn want(&mut self, number: u16, wanted: (Source, Request)) {
        if let Some(former) = self.wanted.insert(number, wanted) {
            self.former.insert(number, former);
        }
    }

    /// Changes some of what's wanted.
    fn change(&mut self) {
        for number in 0..self.ids {
            let Some((source, request)) = self.wanted.get(&number).copied() else {
                if self.one_in(8) {
                    let made = self.make_up(number, 1);
                    self.want(number, made);
                }
                continue;
            };
            let old = *request.contact.spec();
            match self.random.below(60) {
                0..=2 => {
                    let made = self.make_up(number, old.generation + 1);
                    self.want(number, made);
                }
                3 | 4 => {
                    let made = self.restate(number, old.generation + 1);
                    self.want(number, made);
                }
                5..=14 => {
                    let mut spec = ContactSpec { weight: self.weight(), ..old };
                    if self.one_in(4) {
                        let turned = ContactFlags::ALIGN_NORMAL
                            | ContactFlags::ALIGN_FRAME
                            | ContactFlags::PIN_TANGENT;
                        spec.flags = spec.flags.without(turned) | self.facing();
                        spec.slide = self.pick(&[0.0, 0.02]);
                    }
                    let request = ask(spec, self.motion());
                    let source = if self.one_in(4) { Source::Runtime } else { source };
                    self.wanted.insert(number, (source, request));
                }
                // Something else under the same generation.
                15 if self.one_in(4) => {
                    let made = self.make_up(number, old.generation);
                    self.wanted.insert(number, made);
                }
                _ => {}
            }
        }
    }

    /// Most of what's wanted and some of what was, by source, in any order, some of it twice.
    fn batch(&mut self) -> [Vec<Request>; 3] {
        let mut lists = [Vec::new(), Vec::new(), Vec::new()];
        let former: Vec<_> = self
            .former
            .iter()
            .filter(|(number, (_, request))| {
                self.wanted[number].1.contact.spec().generation != request.contact.spec().generation
            })
            .map(|(_, former)| *former)
            .collect();
        for former in former {
            if self.one_in(4) {
                lists[former.0 as usize].push(former.1);
            }
        }
        for (source, request) in self.wanted.clone().into_values() {
            if !self.one_in(20) {
                lists[source as usize].push(request);
                if self.one_in(10) {
                    lists[source as usize].push(request);
                }
            }
        }
        for list in &mut lists {
            self.shuffle(list);
            list.truncate(ContactSet::MAX_ROWS);
        }
        lists
    }

    fn shuffle(&mut self, list: &mut [Request]) {
        for last in (1..list.len()).rev() {
            list.swap(last, self.random.below(last as u32 + 1) as usize);
        }
    }
}

fn batch(lists: &[Vec<Request>; 3]) -> Batch<'_> {
    Batch { runtime: &lists[0], authored: &lists[1], automatic: &lists[2] }
}

/// What must hold after any tick, whatever the rules in between.
fn check_rows(before: &[Row], rows: &[Row]) {
    for row in rows {
        let own = before.iter().find(|former| former.key() == row.key());
        let former = own
            .or(before.iter().find(|former| !former.is_over() && row.contact().continues(former.contact())));
        let held_by_another = former.filter(|former| former.key() != row.key() && !former.is_leaving());
        assert_eq!(row.took_over(), held_by_another.map(Row::key));
        let weight = former.map_or(0, |former| former.weight().units());
        assert!(row.weight().units().abs_diff(weight) <= STEP);
        for other in rows.iter().filter(|other| other.key() != row.key()) {
            assert_ne!(other.key().contact, row.key().contact);
            let grips = [row, other].iter().all(|row| row.contact().spec().kind == ContactKind::Grip);
            let two_things =
                grips && row.effector() == other.effector() && row.grasp.target != other.grasp.target;
            assert!(!two_things, "one hand has hold of two things");
        }
    }
    let order = |row: &Row| (row.contact().spec().kind, row.contact().spec().priority, row.key().contact);
    assert!(rows.windows(2).all(|pair| order(&pair[0]) < order(&pair[1])));
    assert!(rows.len() <= ContactSet::MAX_ROWS);
    let grips = rows.iter().filter(|row| row.contact().spec().kind == ContactKind::Grip);
    assert!(grips.count() <= ContactSet::MAX_GRIPS);
}

/// Every contact by its key, and why it's left out.
type Reasons = BTreeMap<Key, LeftOut>;

fn answer(proposal: &Proposal<'_>) -> (Vec<Row>, Reasons) {
    let left_out = proposal.left_out().iter().map(|(key, why)| ((key.contact, key.generation), *why));
    (proposal.rows().to_vec(), left_out.collect())
}

/// One tick of the set and of the model, which have to say the same.
fn both(
    set: &mut ContactSet,
    model: &mut Model,
    clock: &mut GroupClock,
    lists: &[Vec<Request>; 3],
) -> Reasons {
    let interval = clock.advance(&[u64::from(GroupClock::SUBTICKS)]).expect("one tick");
    let owed = interval.ticks().next().expect("one tick");
    let mut draft = Draft::new();
    let proposal = set.propose(owed, &batch(lists), &mut draft).expect("what was taken once is taken again");
    let (rows, left_out) = answer(&proposal);
    proposal.commit();
    let (next, expected) = model.tick(&batch(lists)).expect("taken");
    assert_eq!(left_out, expected);
    agree(&rows, &next);
    *model = next;
    *clock = interval.end();
    left_out
}

fn agree(rows: &[Row], model: &Model) {
    assert_eq!(rows.len(), model.rows.len());
    for (row, other) in rows.iter().zip(&model.rows) {
        let ModelRow { contact, source, weight, released, took_over, .. } = other;
        assert_eq!((row.contact(), row.source(), row.released), (contact, *source, *released));
        assert_eq!(row.weight().units(), *weight);
        assert_eq!(row.took_over().map(|key| (key.contact, key.generation)), *took_over);
    }
}

/// Goes on asking for what was taken, and disturbs it. First some of the optional contacts come and go by turns,
/// and the game restates one for a tick here and there: no mandatory contact waits for long, and nothing that's
/// asked for throughout is over because of it. Then contacts are ended and released by key: the batch is still
/// taken. Then nothing: all that was accepted comes into force.
fn hold(
    director: &mut Director,
    set: &mut ContactSet,
    model: &mut Model,
    clock: &mut GroupClock,
    lists: &[Vec<Request>; 3],
) {
    /// Longer than any ramp the director asks for, or a contact lets go over.
    const LONG: usize = 22;
    let mut lists = lists.clone();
    for request in lists.iter_mut().flatten().filter(|request| request.motion == Motion::Release) {
        let spec = ContactSpec { weight: ContactLoad::ZERO, ..*request.contact.spec() };
        *request =
            Request { contact: Contact::new(spec).expect("a contact"), motion: Motion::Release, ..*request };
    }
    let named = |request: &Request| (request.contact.spec().id, request.contact.spec().generation);
    let left_out = both(set, model, clock, &lists);
    // What changed under its generation, be it to an end that's gone, is over once the old one has let go.
    let is_over = |why: &LeftOut| matches!(why, LeftOut::Over | LeftOut::Changed | LeftOut::StaleEnd);
    let mut over: Vec<Key> = left_out.iter().filter(|(_, why)| is_over(why)).map(|(key, _)| *key).collect();

    let mut by_turns: BTreeMap<Key, usize> = BTreeMap::new();
    for request in lists.iter().flatten().filter(|request| request.wants_hold() && !request.is_mandatory()) {
        // Not where an earlier generation would be the latest one asked for.
        let (number, generation) = named(request);
        let only = lists.iter().flatten().map(named).all(|other| other.0 != number || other.1 == generation);
        if only && director.one_in(3) {
            by_turns.insert(named(request), director.random.below(2) as usize);
        }
    }
    let mut waits: BTreeMap<Key, usize> = BTreeMap::new();
    for tick in 0..2 * LONG {
        let mut now = lists.clone();
        for list in &mut now {
            list.retain(|request| by_turns.get(&named(request)).is_none_or(|turn| tick % 2 == *turn));
        }
        let held: Vec<Row> = set.rows().iter().copied().filter(|row| !row.is_leaving()).collect();
        if director.one_in(3) && !held.is_empty() && now[0].len() < ContactSet::MAX_ROWS {
            let row = director.pick(&held);
            let number = id(400 + director.random.below(100) as u16);
            let generation = set.next_generation(number).expect("one left");
            let asked = now
                .iter()
                .flatten()
                .any(|request| named(request) == (row.key().contact, row.key().generation));
            if asked && set.rows().iter().all(|row| row.key().contact != number) {
                now[0].push(follow(ContactSpec { id: number, generation, ..*row.contact().spec() }));
            }
        }
        let left_out = both(set, model, clock, &now);
        let required = now.iter().flatten().filter(|request| request.is_mandatory()).map(named);
        waits = required
            .filter(|key| left_out.get(key) == Some(&LeftOut::Waiting))
            .map(|key| (key, waits.get(&key).map_or(1, |ticks| ticks + 1)))
            .collect();
        assert!(waits.values().all(|&ticks| ticks < LONG), "{waits:?}");
        for (key, why) in left_out {
            assert!(why != LeftOut::Over || over.contains(&key) || by_turns.contains_key(&key), "{key:?}");
        }
    }

    for _ in 0..4 {
        if !set.rows().is_empty() {
            let key = director.pick(set.rows()).key();
            let ended = by_key(director, set, model, key);
            over.extend(ended.then_some((key.contact, key.generation)));
        }
        both(set, model, clock, &lists);
    }

    let left_out = (0..LONG).map(|_| both(set, model, clock, &lists)).last().expect("some ticks");
    assert!(left_out.values().all(|why| *why != LeftOut::Waiting), "{left_out:?}");
    assert!(set.rows().iter().all(|row| !row.is_leaving()));
    for request in lists.iter().flatten().filter(|request| request.wants_hold()) {
        let key = named(request);
        let in_force = set.rows().iter().any(|row| (row.key().contact, row.key().generation) == key);
        assert!(in_force != left_out.contains_key(&key));
        if let Some(row) = set.rows().iter().find(|row| (row.key().contact, row.key().generation) == key) {
            let (held, asked) = (row.contact().spec(), request.contact.spec());
            assert!(
                held.flags.contains(asked.flags) && held.slide == asked.slide,
                "{key:?} is as asked by now"
            );
        }
        let is_over = left_out.get(&key) == Some(&LeftOut::Over);
        assert!(!is_over || over.contains(&key) || by_turns.contains_key(&key), "{key:?}");
    }
}

/// Ends or releases a contact by its key, in the set and the model. False if it's gone already.
fn by_key(director: &mut Director, set: &mut ContactSet, model: &mut Model, key: ContactKey) -> bool {
    let ticks = director.random.below(12) as u16;
    let of =
        |contact: &Contact| (contact.spec().id, contact.spec().generation) == (key.contact, key.generation);
    let row = model.rows.iter_mut().find(|row| of(&row.contact)).expect("in both");
    let over = row.is_over();
    let done = if director.one_in(3) {
        if !over {
            model.end(of);
        }
        set.end(key)
    } else {
        if !over {
            row.released = Some(row.released.unwrap_or(ticks).min(ticks));
        }
        set.release(key, ticks)
    };
    assert_eq!(done.is_err(), over);
    !over
}

/// Runs a made-up scene through the set and the model. After each tick a member leaves and comes back with a
/// chance of one in `one_leaves_in`. Says how often each thing happened, so that a test can
/// tell a scene that shows nothing.
fn compare(
    seed: u64,
    ids: u16,
    members: u8,
    anchors: &'static [u8],
    ticks: u32,
    one_leaves_in: u32,
    budget: usize,
) -> BTreeMap<&'static str, u32> {
    let body = EffectorMap::new(&[]).expect("a body");
    let mut clock = GroupClock::start(GROUP);
    let mut set = ContactSet::within(clock, Budget { most: budget, cost });
    let mut draft = Draft::new();
    let mut model = Model::default();
    model.budget = budget;
    let mut director = Director {
        random: Pcg32::new(seed, 1),
        members: (0..members).map(member).collect(),
        props: (0..2).map(prop).collect(),
        wanted: BTreeMap::new(),
        former: BTreeMap::new(),
        ids,
        anchors,
    };
    for &member in &director.members {
        set.bind_member(member, body.clone()).expect("a free place");
        model.members.insert(member.slot(), (1, body.clone()));
    }
    for &prop in &director.props {
        set.bind_prop(prop).expect("a free place");
        model.props.insert(prop.slot(), 1);
    }
    let mut seen = BTreeMap::new();
    let mut count = |what| *seen.entry(what).or_insert(0) += 1;
    for _ in 0..ticks {
        director.change();
        let mut lists = director.batch();
        let interval = clock.advance(&[u64::from(GroupClock::SUBTICKS)]).expect("one tick");
        let tick = interval.ticks().next().expect("one tick");
        let before = set.rows().to_vec();
        let expected = model.tick(&batch(&lists));
        let got = set.propose(tick, &batch(&lists), &mut draft).map(|proposal| answer(&proposal));
        assert_eq!(set.rows(), before, "only a commit changes the group");
        for list in &mut lists {
            director.shuffle(list);
        }
        let shuffled = set.propose(tick, &batch(&lists), &mut draft).map(|proposal| {
            let answer = answer(&proposal);
            proposal.commit();
            answer
        });
        assert_eq!(got, shuffled, "the order of the requests shows");
        match (expected, got) {
            (Ok((next, left_out)), Ok((rows, got_left_out))) => {
                assert_eq!(got_left_out, left_out);
                agree(&rows, &next);
                check_rows(&before, &rows);
                let spent = |rows: &[Row]| rows.iter().map(|row| cost(row.contact().spec())).sum::<usize>();
                assert!(spent(&rows) <= budget, "{} of {budget}", spent(&rows));
                for why in left_out.values() {
                    count(match why {
                        LeftOut::Outranked { .. } => "outranked",
                        LeftOut::Waiting => "waiting",
                        LeftOut::Over => "over",
                        LeftOut::NoRoom(Cap::Budget) => "left out for its cost",
                        LeftOut::NoRoom(_) => "left out for room",
                        LeftOut::StaleEnd => "stale end",
                        LeftOut::Changed => "changed",
                        LeftOut::NoEffector => "no effector",
                    });
                }
                for row in &rows {
                    if row.took_over().is_some() {
                        count("taken over");
                    }
                    let id = row.key().contact;
                    assert_eq!(set.next_generation(id), Some(next.next_generation(id)));
                }
                model = next;
                clock = interval.end();
                count("taken");
                if director.one_in(40) {
                    hold(&mut director, &mut set, &mut model, &mut clock, &lists);
                }
            }
            (Err(all), Err(one)) => {
                assert!(all.contains(&one), "{one:?} is none of {all:?}");
                let BatchError::Mandatory { contact, why } = one else { panic!("{one:?}") };
                count(match why {
                    LeftOut::Outranked { .. } => "conflict",
                    LeftOut::NoRoom(Cap::Budget) => "refused for its cost",
                    LeftOut::NoRoom(_) => "refused for room",
                    LeftOut::NoEffector => "refused for no effector",
                    why => panic!("no reason to refuse: {why:?}"),
                });
                // A batch that contradicts itself is refused until whoever wrote it changes it.
                let number = contact.contact.number();
                let generation = director.wanted[&number].1.contact.spec().generation + 1;
                let made = director.make_up(number, generation);
                director.wanted.insert(number, made);
                director.former.remove(&number);
            }
            (expected, got) => panic!("the model says {expected:?} and the set {got:?}"),
        }
        // Between ticks, somebody lets go of something or leaves.
        if director.one_in(6) && !set.rows().is_empty() {
            let key = director.pick(set.rows()).key();
            by_key(&mut director, &mut set, &mut model, key);
            count("let go by key");
        }
        if director.one_in(one_leaves_in) {
            let place = director.random.below(director.members.len() as u32) as usize;
            let old = director.members[place];
            let new = MemberKey::new(old.slot() as u8, old.generation() + 1).expect("a slot");
            set.unbind_member(old).expect("a member");
            set.bind_member(new, body.clone()).expect("a free place");
            model.end_all_on(Owner::Member(old));
            model.members.insert(new.slot(), (new.generation(), body.clone()));
            director.members[place] = new;
            count("came back");
        }
        if director.one_in(60) {
            let old = director.props[0];
            let new = PropKey::new(old.slot() as u8, old.generation() + 1).expect("a slot");
            set.unbind_prop(old).expect("a prop");
            set.bind_prop(new).expect("a free place");
            model.end_all_on(Owner::Prop(old));
            model.props.insert(new.slot(), new.generation());
            director.props[0] = new;
        }
    }
    seen
}

/// Two hands, two feet, the hips, and an anchor of the body's own that has no part.
const FEW: &[u8] = &[80, PELVIS, LEFT_PALM, LEFT_FINGERTIPS, RIGHT_PALM, LEFT_HEEL, LEFT_BALL, RIGHT_HEEL];

const EVERY: &[u8] = &[
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28,
    29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54,
    55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66,
];

fn assert_seen(all: &BTreeMap<&'static str, u32>, wanted: &[&str]) {
    for what in wanted {
        assert!(all.get(what).is_some_and(|&times| times >= 20), "{what} hardly happened: {all:?}");
    }
}

fn add_up(runs: impl Iterator<Item = BTreeMap<&'static str, u32>>) -> BTreeMap<&'static str, u32> {
    let mut all = BTreeMap::new();
    for (what, times) in runs.flatten() {
        *all.entry(what).or_insert(0) += times;
    }
    all
}

#[test]
fn a_small_group_does_as_the_model_says() {
    let all = add_up((0..100).map(|seed| compare(seed, 10, 2, FEW, 200, 40, usize::MAX)));
    let wanted = [
        "taken",
        "taken over",
        "outranked",
        "waiting",
        "over",
        "conflict",
        "changed",
        "no effector",
        "refused for no effector",
        "stale end",
        "let go by key",
        "came back",
    ];
    assert_seen(&all, &wanted);
}

#[test]
fn a_crowded_group_does_as_the_model_says() {
    let all = add_up((0..10).map(|seed| compare(100 + seed, 220, 6, EVERY, 100, 400, usize::MAX)));
    let wanted = ["taken", "taken over", "waiting", "outranked", "left out for room", "refused for room"];
    assert_seen(&all, &wanted);
}

#[test]
fn a_group_on_a_budget_does_as_the_model_says() {
    let all = add_up((0..100).map(|seed| compare(200 + seed, 10, 2, FEW, 200, 40, 18)));
    let wanted = ["taken", "taken over", "waiting", "left out for its cost", "refused for its cost"];
    assert_seen(&all, &wanted);
}

#[test]
fn what_costs_too_much_is_left_out() {
    let mut group = Group::within(Budget { most: 11, cost });
    let on = |number: u16, flags| {
        let part = [LEFT_PALM, RIGHT_PALM, PELVIS][usize::from(number) - 1];
        ContactSpec { flags, ..spec(number, ContactKind::Touch, anchor(member(0), part), FLOOR) }
    };
    let (plain, turned) = (ContactFlags::NONE, ContactFlags::ALIGN_FRAME);
    let no_room = LeftOut::NoRoom(Cap::Budget);
    // Three and six are nine. The third would make it twelve.
    let asked = [on(1, plain), on(2, turned), on(3, plain)];
    assert_eq!(group.tick(&asked.map(follow)), [(3, no_room)]);
    let needed = required(asked[2]);
    let refused = group.try_tick(&Batch {
        runtime: &[required(asked[0]), required(asked[1]), needed].map(follow),
        ..Batch::default()
    });
    assert_eq!(refused, Err(BatchError::Mandatory { contact: key(needed), why: no_room }));
    // Two change places. The first turns once the second doesn't any more.
    let swapped = [on(1, turned), on(2, plain)].map(follow);
    let mut turned_ones = || {
        assert_eq!(group.tick(&swapped), []);
        let is_turned = |row: &Row| row.contact().spec().flags.contains(turned);
        group.set.rows().iter().map(is_turned).collect::<Vec<_>>()
    };
    assert_eq!(turned_ones(), [false, false]);
    assert_eq!(turned_ones(), [true, false]);
}

/// It isn't kept as it was, though there would be room for that.
#[test]
fn a_contact_that_is_to_turn_and_no_longer_fits_lets_go() {
    let mut group = Group::within(Budget { most: 7, cost });
    let touch = |number, part| spec(number, ContactKind::Touch, anchor(member(0), part), FLOOR);
    let (first, second) = (touch(1, LEFT_PALM), touch(2, RIGHT_PALM));
    for _ in 0..20 {
        assert_eq!(group.tick(&[first, second].map(follow)), []);
    }
    let turned = ContactSpec { flags: ContactFlags::ALIGN_NORMAL, ..second };
    for _ in 0..20 {
        assert_eq!(group.tick(&[first, turned].map(follow)), [(2, LeftOut::NoRoom(Cap::Budget))]);
    }
    assert_eq!(group.weights(), [(1, FULL)]);
}

/// What was pinned slides once there's room for that. Until then it's as it was.
#[test]
fn a_pinned_contact_slides_once_there_is_room() {
    let mut group = Group::within(Budget { most: 6, cost });
    let touch = |number, part| spec(number, ContactKind::Touch, anchor(member(0), part), FLOOR);
    let pinned = ContactSpec { slide: 0.02, flags: ContactFlags::PIN_TANGENT, ..touch(1, LEFT_PALM) };
    let other = touch(2, RIGHT_PALM);
    assert_eq!(group.tick(&[pinned, other].map(follow)), []);
    let free = ContactSpec { flags: ContactFlags::NONE, ..pinned };
    let mut alone = 0;
    for _ in 0..20 {
        // The two don't fit any more, and the other takes its time to let go.
        assert_eq!(group.tick(&[free, other].map(follow)), [(2, LeftOut::NoRoom(Cap::Budget))]);
        let specs: Vec<_> = group.set.rows().iter().map(|row| *row.contact().spec()).collect();
        assert!(specs.iter().map(cost).sum::<usize>() <= 6);
        assert_eq!(specs[0].flags.contains(ContactFlags::PIN_TANGENT), specs.len() == 2);
        alone += usize::from(specs.len() == 1);
    }
    assert!((1..20).contains(&alone), "alone for {alone} ticks");
}

/// Others come and go without a pause, so something is always letting go, and never enough of it at once.
#[test]
fn a_contact_turns_though_others_come_and_go() {
    let dear = |spec: &ContactSpec| if spec.flags.contains(ContactFlags::ALIGN_FRAME) { 5 } else { 1 };
    let mut group = Group::within(Budget { most: 8, cost: dear });
    let touch = |number, who, part| spec(number, ContactKind::Touch, anchor(member(who), part), FLOOR);
    // One is asked for over nine ticks, and its part again eighteen later.
    let other = |turn: usize| {
        let part = [RIGHT_PALM, LEFT_HEEL, PELVIS][turn / 3 % 3];
        let generation = turn as u32 / 20;
        ContactSpec { generation, ..touch(2 + (turn % 20) as u16, (turn % 3) as u8, part) }
    };
    let first = touch(1, 0, LEFT_PALM);
    let three = |turn: usize| [other(turn), other(turn + 1), other(turn + 2)];
    let with = |first: ContactSpec, turn: usize| {
        let [a, b, c] = three(turn);
        [first, a, b, c].map(|spec| Request { let_go_ticks: 12, ..follow(spec) })
    };
    let mut turn = 0;
    for tick in 0..30 {
        turn = tick / 3;
        group.tick(&with(first, turn));
    }
    let turned = ContactSpec { flags: ContactFlags::ALIGN_FRAME, ..first };
    let took = (0..200).find(|tick| {
        group.tick(&with(turned, turn + tick / 3));
        let first = group.set.rows().iter().find(|row| row.key().contact == id(1));
        first.is_some_and(|row| row.contact().spec().flags.contains(ContactFlags::ALIGN_FRAME))
    });
    assert!(took.is_some_and(|ticks| (1..=24).contains(&ticks)), "it took {took:?}");
}

#[test]
fn what_mandatory_contacts_ask_of_one_costs_as_much_as_all_of_it() {
    let palm = required(spec(1, ContactKind::Touch, anchor(member(0), LEFT_PALM), FLOOR));
    let again = ContactSpec { id: id(2), flags: palm.flags | ContactFlags::ALIGN_FRAME, ..palm };
    let asked = [palm, again].map(follow);
    let batch = Batch { runtime: &asked, ..Batch::default() };
    assert!(Group::within(Budget { most: 6, cost }).try_tick(&batch).is_ok());
    let why = LeftOut::NoRoom(Cap::Budget);
    let refused = Group::within(Budget { most: 5, cost }).try_tick(&batch);
    assert_eq!(refused, Err(BatchError::Mandatory { contact: key(again), why }));
}

/// Two mandatory contacts that are one hold as the first does. Once that's over, the second goes on by itself and may slide,
/// so there has to be room for it from the start.
#[test]
fn a_mandatory_contact_has_room_for_what_the_other_leaves_it() {
    let still = required(spec(1, ContactKind::Touch, anchor(member(0), LEFT_PALM), FLOOR));
    let slides = ContactSpec { id: id(2), slide: 0.02, ..still };
    let pinned = ContactSpec { flags: still.flags | ContactFlags::PIN_TANGENT, ..slides };
    for first in [still, ContactSpec { id: id(1), ..pinned }] {
        let asked = [first, slides].map(follow);
        let batch = Batch { runtime: &asked, ..Batch::default() };
        let why = LeftOut::NoRoom(Cap::Budget);
        let refused = Group::within(Budget { most: 3, cost }).try_tick(&batch);
        assert_eq!(refused, Err(BatchError::Mandatory { contact: key(slides), why }));
        let mut group = Group::within(Budget { most: 4, cost });
        assert!(group.try_tick(&batch).is_ok());
        group.set.end(key(first)).expect("it's in force");
        for _ in 0..20 {
            assert!(group.try_tick(&batch).is_ok());
        }
        assert_eq!(group.set.rows()[0].contact().spec(), &slides);
    }
}
