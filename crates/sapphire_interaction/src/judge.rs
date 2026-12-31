//! What's made of a solve's answer, and when. Plain numbers and ticks: nothing here knows a pose, a member or a contact's
//! ends.
//!
//! | What | Ticks | Then |
//! |---|---|---|
//! | Bad ([`Answer`]) with somebody new in the solve | Five in a row, then 6, 6, 12, 24, and 48 between tries | They wait, and the others go on ([`Tries`]) |
//! | Bad for somebody who's in | 15 | Every hold on them is let go. If it's bad still once the last has ended, they're new again |
//! | A member's pose can't be read | 15 for which it was new | The last that could be stands, then they're torn out |
//! | A member is over 256 m from most others | 15 | As above |
//! | A contact at full weight, over 20 mm open | 15 | It's let go ([`Holds`]). Of those that one member has it's the least important, then the widest, and the others are counted anew |
//! | A contact at full weight, within 5 mm | | It's met |
//!
//! Everything is counted from the group's tick at which it was first seen. A frame is judged as a whole, so at 15 frames a
//! second, or four ticks each, a count can begin three ticks later than at 60 and end three later again.

use std::f32::consts::PI;

use sapphire_contact::{ContactKey, MemberKey};
use sapphire_contact_solver::{Report, Unsolved};

use crate::event::Why;

/// How long something may be bad before it's let go. A quarter of a second: long enough for a clip's stride or a
/// solver's odd frame, too short for a hand that hangs in the air to be looked at.
const PATIENCE: u64 = 15;
/// How far past its limit a joint may be, in radians. The limits reach to wherever the clip has a joint, so a good pose
/// has none past them.
const FAR_PAST: f32 = 10.0 * PI / 180.0;
/// How deep somebody may be in anybody or anything, in metres. A hold that's good is over it for two ticks at most, as a clip
/// goes on.
const DEEP: f32 = 0.010;
/// A contact this far open looks like none, and one this near like one, in metres.
const OPEN: f32 = 0.020;
const MET: f32 = 0.005;
/// How many tries whoever joins has a tick after each other, all of them together. Each goes on from where the last one
/// stopped, and that parts most who stand in each other: with trunks up to 15 cm in each other, 9 in 10 of those whom the
/// first try didn't.
const IN_A_ROW: usize = 5;
/// How long they wait after each try from the last of those on.
const WAITS: [u64; 5] = [6, 6, 12, 24, 48];

/// What a solve came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Good,
    /// A pose, but one that a body can't have: far past a joint's limit, or deep in somebody. It's drawn, for want of a
    /// better.
    Poor,
    /// No pose, or none that's worth drawing: it gave up, a limb would have gone through somebody, or the
    /// [`Work`](crate::Work) was made for a smaller group. A target that can't be read never gets as far.
    NoPose,
}

impl Answer {
    /// What it came to for one of its members. A heap that gives up is no matter of whoever
    /// has nothing to do with it.
    pub(crate) fn of(solved: &Result<Report, Unsolved>, member: usize) -> Self {
        match solved {
            Err(_) => Self::NoPose,
            Ok(report) if (report.gave_up | report.crossing) >> member & 1 != 0 => Self::NoPose,
            Ok(report) if report.past_limit > FAR_PAST => Self::Poor,
            Ok(report) if report.depths[member] > DEEP => Self::Poor,
            Ok(_) => Self::Good,
        }
    }

    pub(crate) fn has_a_pose(self) -> bool {
        matches!(self, Self::Good | Self::Poor)
    }
}

/// How long something has been bad. Each that's judged so has one of its own: a member's pose, a hold, the group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Patience {
    since: Option<u64>,
}

impl Patience {
    pub(crate) fn is_counting(self) -> bool {
        self.since.is_some()
    }

    /// For so many ticks nobody could tell whether it's bad, so they don't count.
    pub(crate) fn pause(&mut self, ticks: u64) {
        if let Some(since) = &mut self.since {
            *since += ticks;
        }
    }

    /// Whether it has been bad for too long. From then on it's counted anew.
    pub(crate) fn is_over(&mut self, tick: u64, is_bad: bool) -> bool {
        if !is_bad {
            self.since = None;
            return false;
        }
        let is_over = tick - *self.since.get_or_insert(tick) >= PATIENCE;
        if is_over {
            self.since = None;
        }
        is_over
    }
}

/// When those who are new are tried, and who. All of them together first, a few times in a row. If that stays bad, one at a
/// time and by turns, so that one who can't be posed keeps nobody else out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tries {
    /// How many of [`IN_A_ROW`] have been.
    in_a_row: usize,
    /// How many were bad since the last of those, itself among them, or since the waits began afresh.
    failed: usize,
    /// When the last try was, if somebody waits since.
    last: Option<u64>,
    /// The first place that may have the next turn. None while all are tried together.
    turn: Option<usize>,
}

impl Tries {
    /// The places to try at `tick` among those that wait, a bit each.
    pub(crate) fn pick(&self, tick: u64, waiting: u8) -> u8 {
        let waits = WAITS[self.failed.saturating_sub(1).min(WAITS.len() - 1)];
        let wait = if self.in_a_row < IN_A_ROW { 1 } else { waits };
        if self.last.is_some_and(|last| tick < last + wait) {
            return 0;
        }
        let Some(turn) = self.turn else { return waiting };
        let mut by_turns = (0..MemberKey::SLOTS).map(|on| 1 << ((turn + on) % MemberKey::SLOTS));
        by_turns.find(|place| waiting & place != 0).unwrap_or(0)
    }

    /// When the last try was, if somebody waits since.
    #[cfg(test)]
    pub(crate) fn last(&self) -> Option<u64> {
        self.last
    }

    pub(crate) fn was_bad(&mut self, tick: u64, tried: u8) {
        self.last = Some(tick);
        self.in_a_row = IN_A_ROW.min(self.in_a_row + 1);
        if self.in_a_row == IN_A_ROW {
            self.failed += 1;
            self.turn = Some(if tried.count_ones() == 1 { tried.trailing_zeros() as usize + 1 } else { 0 });
        }
    }

    /// `still` says whether anybody waits after this one.
    pub(crate) fn was_good(&mut self, tick: u64, still: bool) {
        let waits = Self { in_a_row: IN_A_ROW, failed: 0, last: Some(tick), ..*self };
        *self = if still { waits } else { Self::default() };
    }

    /// Somebody is gone, or who waits and who's in stand otherwise to each other now: it may go better. Six ticks lie
    /// between two tries all the same.
    pub(crate) fn begin_afresh(&mut self) {
        self.failed = 0;
    }

    /// Somebody joined, and is tried with whoever waits.
    pub(crate) fn begin_anew(&mut self) {
        *self = Self { last: self.last, ..Self::default() };
    }
}

/// What a contact's gap says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Finding {
    Nothing,
    Met,
    Open,
}

/// What was noted of one contact, for as long as it's in force.
#[derive(Clone, Copy, Debug)]
struct Note {
    key: ContactKey,
    met: bool,
    open: Patience,
    /// Why the group itself lets it go.
    because: Option<Why>,
}

/// The notes on a group's contacts. What's in force, and how firm, the `ContactSet` alone says.
#[derive(Debug)]
pub(crate) struct Holds(Vec<Note>);

impl Holds {
    pub(crate) fn with_room(contacts: usize) -> Self {
        Self(Vec::with_capacity(contacts))
    }

    fn note(&mut self, key: ContactKey) -> &mut Note {
        let place = self.0.iter().position(|note| note.key == key).unwrap_or_else(|| {
            let open = Patience::default();
            self.0.push(Note { key, met: false, open, because: None });
            self.0.len() - 1
        });
        &mut self.0[place]
    }

    /// Reads how far open a contact is, and none for one that isn't at its full weight. `tolerance` is the contact's own:
    /// how much it says still counts as met.
    pub(crate) fn judge(&mut self, key: ContactKey, tick: u64, gap: Option<f32>, tolerance: f32) -> Finding {
        let Some(gap) = gap else {
            // One that has just ended is still drawn for a moment, and isn't noted anew for it.
            if let Some(note) = self.0.iter_mut().find(|note| note.key == key) {
                note.open = Patience::default();
            }
            return Finding::Nothing;
        };
        let note = self.note(key);
        if note.because.is_some() {
            return Finding::Nothing;
        }
        let is_open = gap > OPEN.max(tolerance);
        if note.open.is_over(tick, is_open) {
            return Finding::Open;
        }
        if gap <= MET.max(tolerance) && !std::mem::replace(&mut note.met, true) {
            return Finding::Met;
        }
        Finding::Nothing
    }

    /// Another that it hangs together with was let go, so what it was open for is over: it's counted anew.
    pub(crate) fn begin_afresh(&mut self, key: ContactKey) {
        if let Some(note) = self.0.iter_mut().find(|note| note.key == key) {
            note.open = Patience::default();
        }
    }

    /// Whether any is open and may have to be let go.
    pub(crate) fn are_counting(&self) -> bool {
        self.0.iter().any(|note| note.open.is_counting())
    }

    /// Notes why the group lets a contact go. The first reason stands.
    pub(crate) fn let_go(&mut self, key: ContactKey, because: Why) {
        self.note(key).because.get_or_insert(because);
    }

    /// Whether the group itself has let a contact go.
    pub(crate) fn are_let_go(&self, key: ContactKey) -> bool {
        self.0.iter().any(|note| note.key == key && note.because.is_some())
    }

    /// Forgets a contact that has ended, and says why the group let it go, if it did.
    pub(crate) fn ended(&mut self, key: ContactKey) -> Option<Why> {
        let place = self.0.iter().position(|note| note.key == key)?;
        self.0.swap_remove(place).because
    }
}

#[cfg(test)]
mod tests {
    use sapphire_contact::{ContactId, GroupKey};

    use super::*;

    fn key(number: u16) -> ContactKey {
        let group = GroupKey { run: 1, slot: 0, generation: 1 };
        ContactKey { group, contact: ContactId::new(number).expect("a number"), generation: 0 }
    }

    /// The frames that begin after `first` ticks, `per` ticks apart.
    fn frames(first: u64, per: u64) -> impl Iterator<Item = u64> {
        (0..).map(move |frame| first + frame * per)
    }

    #[test]
    fn what_is_bad_is_borne_for_fifteen_ticks_and_one_good_frame_forgives_it() {
        for per in [1, 2, 4] {
            let mut patience = Patience::default();
            let over = |tick: &u64| patience.is_over(*tick, true);
            assert_eq!(frames(100, per).find(over), Some(100 + 15_u64.next_multiple_of(per)));
        }
        let mut patience = Patience::default();
        assert!((0..100).all(|tick| !patience.is_over(tick, tick % 15 != 14)));
        let mut patience = Patience::default();
        assert!((101..116).all(|tick| !patience.is_over(tick, true)));
        assert!(patience.is_over(116, true));
        assert!(!patience.is_over(117, true), "it's counted anew");
    }

    fn tries(tries: &mut Tries, from: u64, waiting: u8, count: usize) -> Vec<(u64, u8)> {
        let mut made = Vec::new();
        for tick in from.. {
            let tried = tries.pick(tick, waiting);
            if tried != 0 {
                tries.was_bad(tick, tried);
                made.push((tick, tried));
            }
            if made.len() == count {
                break;
            }
        }
        made
    }

    #[test]
    fn who_is_new_waits_longer_each_time() {
        let ticks = [0, 1, 2, 3, 4, 10, 16, 28, 52, 100, 148, 196];
        assert_eq!(tries(&mut Tries::default(), 0, 0b100, 12), ticks.map(|tick| (tick, 0b100)));
    }

    #[test]
    fn after_five_bad_tries_together_each_has_a_turn() {
        let made = tries(&mut Tries::default(), 0, 0b1010_0100, 9);
        let who: Vec<_> = made.iter().map(|&(_, who)| who).collect();
        assert_eq!(who[..5], [0b1010_0100; 5]);
        assert_eq!(who[5..], [0b100, 0b10_0000, 0b1000_0000, 0b100]);
        // One gets in: those who are left go on by turns, six ticks later.
        let mut afterwards = Tries { in_a_row: 4, ..Tries::default() };
        afterwards.was_bad(0, 0b111);
        assert_eq!(afterwards.pick(6, 0b111), 0b001);
        afterwards.was_good(6, true);
        assert_eq!((afterwards.pick(11, 0b110), afterwards.pick(12, 0b110)), (0, 0b010));
        // Nobody is left, and the next who joins is tried at once.
        afterwards.was_good(12, false);
        assert_eq!(afterwards.pick(12, 0b1), 0b1);
    }

    #[test]
    fn whoever_joins_has_five_tries_in_a_row_with_those_who_wait() {
        let mut waits = Tries::default();
        let last = tries(&mut waits, 0, 0b1, 9)[8].0;
        waits.begin_anew();
        let made = tries(&mut waits, last, 0b11, 7);
        assert_eq!(made.iter().map(|&(tick, _)| tick - last).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 11, 17]);
        assert_eq!(made.iter().map(|&(_, who)| who).collect::<Vec<_>>(), [3, 3, 3, 3, 3, 1, 2]);
    }

    #[test]
    fn waits_that_begin_afresh_are_still_six_ticks_apart() {
        let mut waits = Tries::default();
        let last = tries(&mut waits, 0, 0b1, 10)[9].0;
        waits.begin_afresh();
        assert_eq!((waits.pick(last + 5, 0b1), waits.pick(last + 6, 0b1)), (0, 0b1));
        // Even if they begin afresh every tick, as for somebody who walks by.
        let mut made = Vec::new();
        for tick in last + 6..last + 30 {
            waits.begin_afresh();
            if waits.pick(tick, 0b1) != 0 {
                waits.was_bad(tick, 0b1);
                made.push(tick - last);
            }
        }
        assert_eq!(made, [6, 12, 18, 24]);
    }

    #[test]
    fn a_hold_that_stays_open_is_found_after_fifteen_ticks() {
        for per in [1, 2, 4] {
            let mut holds = Holds::with_room(4);
            let found = frames(3, per).find(|&t| holds.judge(key(1), t, Some(0.021), 0.0) == Finding::Open);
            assert_eq!(found, Some(3 + 15_u64.next_multiple_of(per)));
        }
        // Closed once, or under its full weight once, and it's counted anew.
        for between in [Some(0.019), None] {
            let mut holds = Holds::with_room(4);
            for tick in 0..100 {
                let gap = if tick % 15 == 14 { between } else { Some(0.5) };
                assert_eq!(holds.judge(key(1), tick, gap, 0.0), Finding::Nothing);
            }
        }
    }

    #[test]
    fn what_begins_afresh_has_all_its_ticks_again() {
        let mut holds = Holds::with_room(4);
        let mut found = None;
        for tick in 0..100 {
            if tick == 14 {
                holds.begin_afresh(key(1));
            }
            if holds.judge(key(1), tick, Some(0.2), 0.0) == Finding::Open {
                found = found.or(Some(tick));
            }
        }
        assert_eq!(found, Some(14 + 15));
    }

    #[test]
    fn a_hold_is_met_once_and_by_its_own_tolerance_if_that_is_wider() {
        let mut holds = Holds::with_room(4);
        let mut judge = |number, gap, tolerance| holds.judge(key(number), 0, Some(gap), tolerance);
        assert_eq!(judge(1, 0.0051, 0.0), Finding::Nothing);
        assert_eq!(judge(1, 0.0049, 0.0), Finding::Met);
        assert_eq!(judge(1, 0.0049, 0.0), Finding::Nothing);
        assert_eq!(judge(2, 0.0049, 0.001), Finding::Met);
        assert_eq!(judge(3, 0.029, 0.03), Finding::Met);
        for tick in 0..100 {
            assert_eq!(holds.judge(key(4), tick, Some(0.029), 0.03) == Finding::Met, tick == 0);
        }
    }

    #[test]
    fn what_is_let_go_is_judged_no_more_and_the_first_reason_stands() {
        let mut holds = Holds::with_room(4);
        holds.let_go(key(1), Why::Open);
        holds.let_go(key(1), Why::Torn);
        for tick in 0..100 {
            assert_eq!(holds.judge(key(1), tick, Some(0.5), 0.0), Finding::Nothing);
        }
        assert_eq!((holds.ended(key(1)), holds.ended(key(1))), (Some(Why::Open), None));
        holds.judge(key(2), 0, Some(0.0), 0.0);
        assert_eq!(holds.ended(key(2)), None);
    }

    const REPORT: Report = Report {
        iterations: 4,
        settled: false,
        cost: 1.0,
        deepest: 0.0,
        depths: [0.0; 8],
        past_limit: 0.17,
        root_stopped: 1,
        held_back: 0b10,
        crossing: 0,
        left_out: 3,
        gave_up: 0,
    };

    #[test]
    fn an_answer_is_good_or_says_what_is_wrong() {
        let of = |report| Answer::of(&report, 1);
        assert_eq!(of(Ok(REPORT)), Answer::Good);
        assert_eq!(of(Ok(Report { past_limit: 0.18, ..REPORT })), Answer::Poor);
        let drawn = [Answer::Good, Answer::Poor, Answer::NoPose].map(Answer::has_a_pose);
        assert_eq!(drawn, [true, true, false], "a bad pose is drawn, for want of a better");
        assert_eq!(of(Ok(Report { gave_up: 0b10, past_limit: 0.18, ..REPORT })), Answer::NoPose);
        assert_eq!(of(Ok(Report { crossing: 0b10, ..REPORT })), Answer::NoPose);
        assert_eq!(of(Ok(Report { gave_up: 0b101, crossing: 0b101, ..REPORT })), Answer::Good, "others did");
        assert_eq!(of(Err(Unsolved::NoRoom)), Answer::NoPose);
        for unread in [Unsolved::NotFinite, Unsolved::Malformed, Unsolved::Mismatched] {
            assert_eq!(of(Err(unread)), Answer::NoPose);
        }
    }

    #[test]
    fn somebody_over_ten_millimetres_deep_is_bad_with_room_or_without() {
        let of = |left_out, deepest| {
            let mut depths = [0.0; 8];
            depths[1] = deepest;
            Answer::of(&Ok(Report { left_out, depths, ..REPORT }), 1)
        };
        assert_eq!([of(1, 0.0), of(1, 0.009), of(1, 0.011)], [Answer::Good, Answer::Good, Answer::Poor]);
        assert_eq!([of(0, 0.009), of(0, 0.011)], [Answer::Good, Answer::Poor]);
        let deep = Report { deepest: 0.02, depths: [0.02, 0.0, 0.02, 0.0, 0.0, 0.0, 0.0, 0.0], ..REPORT };
        assert_eq!(Answer::of(&Ok(deep), 1), Answer::Good, "two others are in each other");
    }
}
