//! What's made of a solve's answer, and when. Plain numbers and ticks: nothing here knows a pose, a member or a contact's
//! ends.
//!
//! | What | Ticks | Then |
//! |---|---|---|
//! | Bad ([`Answer`]) with somebody new in the solve | Five in a row, then 6, 6, 12, 24, and 48 between tries | They wait, and the others go on ([`Tries`]) |
//! | Bad for somebody who's in | 15 | Every hold on them is let go. If it's bad still once the last has ended, they're new again |
//! | A member's pose can't be read | 15 for which it was new | The last that could be stands, then they're torn out |
//! | A member is over 256 m from most others | 15 | As above |
//! | A contact at full weight, over 20 mm open | 15, and up to 40 more while its answer is on the way | It's let go ([`Notes`]). Of those that one member has it's the least important, then the widest, and the others are counted anew |
//! | One that was met, and is over 10 cm open, in the answer and as it was drawn last | | It's let go at once, as above |
//! | A contact at full weight, within 5 mm | | It's met |
//! | A contact at full weight, neither that near nor open | 15 | It's met too: it looks held, and gets no nearer |
//!
//! Everything is counted from the group's tick at which it was first seen. A frame is judged as a whole, so at 15 frames a
//! second, or four ticks each, a count can begin three ticks later than at 60 and end three later again.

use std::f32::consts::PI;

use sapphire_body::Offset;
use sapphire_contact::{ContactKey, MemberKey};
use sapphire_contact_solver::{Report, Unsolved};

use crate::approach::REACH;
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
/// What was held and is this far open isn't any more. A hand would reach after somebody who runs off, for as long as
/// [`PATIENCE`] has it.
pub(crate) const GONE: f32 = 0.10;
/// How long a hold that's open may be on its way before that counts. An answer goes no farther a tick than
/// [`Offset::MOST_WAY`], and the longest way takes this long. It's on its way only while it comes nearer than it ever was: a
/// hand on somebody who runs off isn't.
const ON_ITS_WAY: u64 = (REACH / Offset::MOST_WAY) as u64;
/// How many tries whoever joins has a tick after each other, all of them together. Each goes on from where the last one
/// stopped, and that parts most who stand in each other: with trunks up to 15 cm in each other, 9 in 10 of those whom the
/// first try didn't.
const IN_A_ROW: usize = 5;
/// How long they wait after each try from the last of those on, and a hold after each of its tries.
pub(crate) const WAITS: [u64; 5] = [6, 6, 12, 24, 48];

/// How far open a contact at its full weight may be and still look like one, in metres. `tolerance` is its own.
pub(crate) fn may_open(tolerance: f32) -> f32 {
    OPEN.max(tolerance)
}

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
            Ok(report) if report.past_limits[member] > FAR_PAST => Self::Poor,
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
    /// It was held, and the answer has it farther open than [`GONE`]. After a jump that says nothing of what's seen yet.
    Gone,
}

/// What was noted of one contact, for as long as it's in force.
#[derive(Clone, Copy, Debug)]
struct Note {
    key: ContactKey,
    met: bool,
    /// Whether it was met, and has been held since: until it's counted anew.
    is_held: bool,
    open: Patience,
    /// Since when it has been neither met nor open.
    near: Patience,
    /// The tick it was read at last, and for how many it was open and still on its way.
    read: u64,
    on_its_way: u64,
    /// How far open it was at least since it has been open.
    nearest: f32,
    /// Why the group itself lets it go.
    because: Option<Why>,
}

/// The notes on a group's contacts. What's in force, and how firm, the `ContactSet` alone says.
#[derive(Debug)]
pub(crate) struct Notes(Vec<Note>);

impl Notes {
    pub(crate) fn with_room(contacts: usize) -> Self {
        Self(Vec::with_capacity(contacts))
    }

    fn note(&mut self, key: ContactKey) -> &mut Note {
        let place = self.0.iter().position(|note| note.key == key).unwrap_or_else(|| {
            let (open, near) = (Patience::default(), Patience::default());
            self.0.push(Note {
                key,
                met: false,
                is_held: false,
                open,
                near,
                read: 0,
                on_its_way: 0,
                nearest: f32::MAX,
                because: None,
            });
            self.0.len() - 1
        });
        &mut self.0[place]
    }

    /// Reads how far open a contact is, and none for one that isn't at its full weight. `tolerance` is the contact's own:
    /// how much it says still counts as met. Whether it `goes_on` says that the solve stopped it on its way there.
    pub(crate) fn judge(
        &mut self,
        key: ContactKey,
        tick: u64,
        gap: Option<f32>,
        tolerance: f32,
        goes_on: bool,
    ) -> Finding {
        let Some(gap) = gap else {
            // One that has just ended is still drawn for a moment, and isn't noted anew for it.
            if let Some(note) = self.0.iter_mut().find(|note| note.key == key) {
                (note.open, note.near) = (Patience::default(), Patience::default());
            }
            return Finding::Nothing;
        };
        let note = self.note(key);
        if note.because.is_some() {
            return Finding::Nothing;
        }
        let is_open = gap > may_open(tolerance);
        let ticks = tick - std::mem::replace(&mut note.read, tick);
        let comes_nearer = goes_on && gap < note.nearest;
        note.nearest = if is_open { gap.min(note.nearest) } else { f32::MAX };
        if !is_open {
            note.on_its_way = 0;
        } else if comes_nearer && note.open.is_counting() && note.on_its_way + ticks <= ON_ITS_WAY {
            note.on_its_way += ticks;
            note.open.pause(ticks);
        }
        if note.open.is_over(tick, is_open) {
            return Finding::Open;
        }
        if note.is_held && gap > GONE.max(tolerance) {
            return Finding::Gone;
        }
        let stays_near = note.near.is_over(tick, !note.met && !is_open);
        let is_met = note.met || gap <= MET.max(tolerance) || stays_near;
        note.is_held |= is_met && !is_open;
        if is_met && !std::mem::replace(&mut note.met, true) { Finding::Met } else { Finding::Nothing }
    }

    /// What it was open for is over: another that it hangs together with was let go. It's counted anew, and has all its
    /// ticks to come back.
    pub(crate) fn begin_afresh(&mut self, key: ContactKey) {
        if let Some(note) = self.0.iter_mut().find(|note| note.key == key) {
            (note.open, note.on_its_way, note.nearest) = (Patience::default(), 0, f32::MAX);
            note.is_held = false;
        }
    }

    /// Whether time alone will say something of any: that it's open for too long, or near for long enough.
    pub(crate) fn are_counting(&self) -> bool {
        self.0.iter().any(|note| note.open.is_counting() || note.near.is_counting())
    }

    /// Whether a contact has been met since it began.
    pub(crate) fn is_met(&self, key: ContactKey) -> bool {
        self.0.iter().any(|note| note.key == key && note.met)
    }

    /// Whether a contact has closed since it's there, and nobody lets it go.
    pub(crate) fn have_met(&self, key: ContactKey) -> bool {
        self.0.iter().any(|note| note.key == key && note.met && note.because.is_none())
    }

    /// Notes why the group lets a contact go. The first reason stands.
    pub(crate) fn let_go(&mut self, key: ContactKey, because: Why) {
        self.note(key).because.get_or_insert(because);
    }

    /// Whether the group itself has let a contact go.
    pub(crate) fn was_let_go(&self, key: ContactKey) -> bool {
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
            let mut notes = Notes::with_room(4);
            let found =
                frames(3, per).find(|&t| notes.judge(key(1), t, Some(0.021), 0.0, false) == Finding::Open);
            assert_eq!(found, Some(3 + 15_u64.next_multiple_of(per)));
        }
        // Closed once, or under its full weight once, and it's counted anew.
        for between in [Some(0.019), None] {
            let mut notes = Notes::with_room(4);
            for tick in 0..100 {
                let gap = if tick % 15 == 14 { between } else { Some(0.5) };
                assert_eq!(notes.judge(key(1), tick, gap, 0.0, false), Finding::Nothing);
            }
        }
    }

    #[test]
    fn what_is_on_its_way_isnt_open_yet_but_not_for_ever() {
        assert_eq!(ON_ITS_WAY, 40);
        for per in [1, 2, 4] {
            // It goes on for 20 ticks and stops short, or never gets anywhere.
            for (goes_on, ticks) in [(0, 15), (20, 35), (10_000, 55)] {
                let mut notes = Notes::with_room(4);
                let gap = |t: u64| 2.0 - 0.03 * t.min(50) as f32;
                let mut judge = |t| notes.judge(key(1), 3 + t, Some(gap(t)), 0.0, t <= goes_on);
                let found = frames(0, per).find(|&t| judge(t) == Finding::Open).expect("in the end");
                assert!((ticks..ticks + per).contains(&found), "{found} for {ticks}, {per} at once");
            }
        }
        // Closed once, and it has all of that again.
        let mut notes = Notes::with_room(4);
        let mut judge = |tick, gap| notes.judge(key(1), tick, Some(gap), 0.0, true);
        let nearer = |tick: u64| 2.0 - 0.01 * tick as f32;
        assert!((0..50).all(|tick| judge(tick, nearer(tick)) == Finding::Nothing));
        judge(50, 0.01);
        assert_eq!((51..).find(|&tick| judge(tick, nearer(tick)) == Finding::Open), Some(51 + 55));
        // What's held back and comes no nearer isn't on its way.
        let mut notes = Notes::with_room(4);
        let mut judge = |tick: u64| notes.judge(key(1), tick, Some(0.1 + 0.1 * tick as f32), 0.0, true);
        assert_eq!((0..).find(|&tick| judge(tick) == Finding::Open), Some(15));
    }

    #[test]
    fn what_begins_afresh_has_all_its_ticks_again() {
        let mut notes = Notes::with_room(4);
        let mut found = None;
        for tick in 0..100 {
            if tick == 14 {
                notes.begin_afresh(key(1));
            }
            if notes.judge(key(1), tick, Some(0.2), 0.0, false) == Finding::Open {
                found = found.or(Some(tick));
            }
        }
        assert_eq!(found, Some(14 + 15));
    }

    #[test]
    fn a_hold_is_met_once_and_by_its_own_tolerance_if_that_is_wider() {
        let mut notes = Notes::with_room(4);
        let mut judge = |number, gap, tolerance| notes.judge(key(number), 0, Some(gap), tolerance, false);
        assert_eq!(judge(1, 0.0051, 0.0), Finding::Nothing);
        assert_eq!(judge(1, 0.0049, 0.0), Finding::Met);
        assert_eq!(judge(1, 0.0049, 0.0), Finding::Nothing);
        assert_eq!(judge(2, 0.0049, 0.001), Finding::Met);
        assert_eq!(judge(3, 0.029, 0.03), Finding::Met);
        for tick in 0..100 {
            assert_eq!(notes.judge(key(4), tick, Some(0.029), 0.03, false) == Finding::Met, tick == 0);
        }
    }

    #[test]
    fn what_was_held_and_is_ten_centimetres_open_goes_at_once() {
        let mut notes = Notes::with_room(4);
        let mut judge = |tick, gap| notes.judge(key(1), tick, Some(gap), 0.0, true);
        assert_eq!(judge(0, 0.3), Finding::Nothing, "it has never been held");
        assert_eq!(
            (judge(1, 0.004), judge(2, 0.099), judge(3, 0.101)),
            (Finding::Met, Finding::Nothing, Finding::Gone)
        );
        // Unless what kept it open is gone. Once it's near again it's as before.
        notes.begin_afresh(key(1));
        let mut judge = |tick, gap| notes.judge(key(1), tick, Some(gap), 0.0, true);
        assert_eq!(
            (judge(4, 0.101), judge(5, 0.015), judge(6, 0.101)),
            (Finding::Nothing, Finding::Nothing, Finding::Gone)
        );
        // By its own tolerance if that's wider.
        assert_eq!(notes.judge(key(2), 0, Some(0.1), 0.2, true), Finding::Met);
        assert_eq!(notes.judge(key(2), 1, Some(0.19), 0.2, true), Finding::Nothing);
    }

    #[test]
    fn what_stays_near_is_met_after_fifteen_ticks() {
        for per in [1, 2, 4] {
            let mut notes = Notes::with_room(4);
            let mut judge = |tick| notes.judge(key(1), tick, Some(0.008), 0.0, false);
            let found = frames(3, per).find(|&tick| judge(tick) != Finding::Nothing);
            assert_eq!(found, Some(3 + 15_u64.next_multiple_of(per)));
            assert!((100..200).all(|tick| judge(tick) == Finding::Nothing), "once");
            assert!(notes.is_met(key(1)) && !notes.are_counting());
        }
        // Open once, or under its full weight once, and it's counted anew.
        for between in [Some(0.021), None] {
            let mut notes = Notes::with_room(4);
            for tick in 0..100 {
                let gap = if tick % 15 == 14 { between } else { Some(0.019) };
                assert_eq!(notes.judge(key(1), tick, gap, 0.0, false), Finding::Nothing);
                assert_eq!(notes.are_counting(), gap.is_some(), "a group at rest would miss it");
            }
        }
    }

    #[test]
    fn what_is_let_go_is_judged_no_more_and_the_first_reason_stands() {
        let mut notes = Notes::with_room(4);
        notes.let_go(key(1), Why::Open);
        notes.let_go(key(1), Why::Torn);
        for tick in 0..100 {
            assert_eq!(notes.judge(key(1), tick, Some(0.5), 0.0, false), Finding::Nothing);
        }
        assert_eq!((notes.ended(key(1)), notes.ended(key(1))), (Some(Why::Open), None));
        notes.judge(key(2), 0, Some(0.0), 0.0, false);
        assert_eq!(notes.ended(key(2)), None);
    }

    const REPORT: Report = Report {
        iterations: 4,
        settled: false,
        cost: 1.0,
        deepest: 0.0,
        depths: [0.0; 8],
        past_limit: 1.0,
        past_limits: [1.0, 0.17, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        root_stopped: 1,
        held_back: 0b10,
        swings: 0,
        crossing: 0,
        left_out: 3,
        gave_up: 0,
    };

    #[test]
    fn an_answer_is_good_or_says_what_is_wrong() {
        let of = |report| Answer::of(&report, 1);
        let past = Report { past_limits: [0.18; 8], ..REPORT };
        assert_eq!(of(Ok(REPORT)), Answer::Good, "others are past their limits");
        assert_eq!(of(Ok(past)), Answer::Poor);
        let drawn = [Answer::Good, Answer::Poor, Answer::NoPose].map(Answer::has_a_pose);
        assert_eq!(drawn, [true, true, false], "a bad pose is drawn, for want of a better");
        assert_eq!(of(Ok(Report { gave_up: 0b10, ..past })), Answer::NoPose);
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
