//! One serial publication order. These are private host projections. An
//! unsuccessful replay is discarded, including its archive and postings.
use crate::agenda::*;
use crate::booking::*;
use crate::cohorts::{Anchors, Commuters};
use crate::index::{Census, JOBS, N};
use crate::journal::{Journal, Receipt};
use crate::lease::{Bus, Policy};
use crate::needs::*;
use crate::plot::Plot;
use crate::pressure::{self, Quote};
use crate::{watch, DAY, PERIOD, START};
use alarms::{Plan, Recipe};
use world::worldscale_fields_econ::{settle_trade_v2, AccountRow16, Consideration};

pub const DAYS: usize = 28;
pub const VISITS: usize = DAYS * 3;
/// Visit count over forty 365-day years.
pub const YEARS: usize = 40 * 365 * 3;
pub const AGENCY: i64 = 1_000_000_000_000_000;
pub const BUYER: i64 = 10 * 65_536;
pub const FEE: u32 = 2048;
pub const SALE_FEE: u32 = 733;
pub const SALE_PRICE: i32 = 2 * 65_536 + 5;
pub fn fare(job: usize) -> i32 {
    65_537 + job as i32
}
const DAY_FIVE: usize = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    Protect,
    Sell,
    Withdraw,
    Decline,
    CalendarOnly,
}

impl Choice {
    pub fn sale(self) -> bool {
        matches!(self, Self::Sell | Self::Decline)
    }
    pub fn visits(self) -> usize {
        if self == Self::CalendarOnly {
            YEARS
        } else {
            VISITS
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Offer<'a> {
    pub through: usize,
    pub census: &'a Census,
    pub choice: Choice,
    pub tape: &'a [u8],
    pub baseline: &'a Plan<'a>,
    pub threshold: u16,
    pub check: &'a Plan<'a>,
    pub counts: [usize; JOBS],
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Stage {
    #[default]
    Available,
    Issued,
    Selected,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Departure {
    pub stage: Stage,
    pub ticket: u64,
    pub due: u64,
    pub granted: Grant,
}

#[derive(Clone, Eq, PartialEq)]
pub struct State<'a> {
    pub(crate) choice: Choice,
    pub agenda: Agenda,
    pub bus: Bus,
    pub layout: [Layout; JOBS],
    pub roles: Positions,
    pub departures: [Departure; JOBS],
    pub cursor: u64,
    pub visit: usize,
    pub next_slot: usize,
    pub bars: Commuters<'a>,
    pub withdrawal: Option<u64>,
    pub plot: Plot,
    pub ledger: [AccountRow16; 5],
    pub history: u16,
    pub(crate) letter: bool,
    pub peak: u32,
    pub operators: u64,
    pub completed: u64,
    pub caps: [u16; JOBS],
    pub clearance: bool,
    pub seal: Journal,
}

// The payer buys completed journeys under a single institutional order
// for the venue. This is not a batch of individual financial transactions.
fn post(ledger: &mut [AccountRow16; 5], job: usize, count: u32) -> Result<(), &'static str> {
    if count == 0 {
        return Ok(());
    }
    settle_trade_v2(
        ledger,
        0,
        1,
        2,
        count,
        Consideration::Paid {
            unit_q16: fare(job),
            fee_rate_q16: FEE,
        },
    )
    .map_err(|_| "unfunded transport")
}

impl<'a> State<'a> {
    /// The journal alone is identical across two different careers. Bind
    /// the exact posted biography and owner exchange on every public read.
    pub fn receipt(&self, index: &Census, n: usize, cid: u32) -> Option<Receipt> {
        let installed = (self.visit, self.next_slot) > (SWITCH, 0)
            && self.letter
            && self.choice != Choice::Decline;
        if self.seal.len() != self.visit
            || self.next_slot >= DATES
            || self.agenda.fired != ((self.visit * DATES + self.next_slot) * PER_WAVE) as u64
            || !self.roles.matches(installed)
            || !self.seal.matches(index, self.choice)
        {
            return None;
        }
        self.seal.receipt(index, &self.roles, n, cid)
    }

    pub(crate) fn fresh(offer: &Offer<'_>, source: &'a Anchors) -> Self {
        assert!(source.preflight(offer.threshold));
        let mut ledger = [AccountRow16::default(); 5];
        ledger[0].balance_q16 = AGENCY;
        ledger[3].balance_q16 = BUYER;
        let mut plot = Plot::founding();
        if offer.choice != Choice::CalendarOnly {
            plot.advance(offer.tape, offer.choice.sale(), START + 100)
                .unwrap();
            if plot.sold > 0 {
                settle_trade_v2(
                    &mut ledger,
                    3,
                    4,
                    2,
                    plot.sold,
                    Consideration::Paid {
                        unit_q16: SALE_PRICE,
                        fee_rate_q16: SALE_FEE,
                    },
                )
                .unwrap();
            }
        }
        let layout = std::array::from_fn(|j| Layout::build(offer.census, j, 1, START).unwrap());
        pressure::reserve(&layout, offer.choice == Choice::CalendarOnly);
        Self {
            choice: offer.choice,
            agenda: Agenda::new(date(offer.choice.visits(), 0)),
            bus: Bus::new(Policy::SameDate, 56).unwrap(),
            layout,
            roles: Positions::default(),
            departures: [Departure::default(); JOBS],
            cursor: 1,
            visit: 0,
            next_slot: 0,
            bars: Commuters::new(source),
            withdrawal: None,
            plot,
            ledger,
            history: 0,
            letter: false,
            peak: 0,
            operators: 0,
            completed: 0,
            caps: [0; JOBS],
            clearance: false,
            seal: Journal::default(),
        }
    }

    // Quotas are an explicit authoring restriction. Only permanent endpoints
    // can be used. A new interior cutoff has to be independently funded.
    fn capacity(&self, offer: &Offer<'_>, j: usize, at: u64) -> usize {
        let n = self.visit;
        if offer.choice != Choice::CalendarOnly && j == QUAY && n < SWITCH && n % 3 == 0 {
            return match n / 3 {
                2 | 5 => RANK,
                4 => RANK + usize::from(self.plot.permits(at)),
                _ => RANK + 1,
            };
        }
        // A full closure gets a reserve service next time. The rest of
        // the roster follows a public, deterministic 31-visit timetable.
        if n > 0 && self.seal.read(offer.census, n - 1, j).unwrap().seats() == 0 {
            return offer.counts[j];
        }
        match (n + 13 * j) % 31 {
            0 => 0,
            1..=4 => offer.census.count(0, j) + offer.census.count(1, j),
            5..=7 => offer.counts[j] - offer.census.count(3, j),
            _ => offer.counts[j],
        }
    }

    fn issue(&mut self, index: &Census, j: usize) {
        assert_eq!(self.departures[j].stage, Stage::Available);
        let due = date(self.visit, WAVES + j % WAVES);
        let representable = Layout::build(index, j, self.cursor, due).unwrap();
        assert!(self.layout[j].same_places(&representable));
        let tail = self
            .cursor
            .checked_add(u64::from(representable.count))
            .unwrap();
        self.departures[j] = Departure {
            stage: Stage::Issued,
            ticket: self.cursor,
            due,
            granted: Grant::default(),
        };
        self.cursor = tail;
    }

    fn select(&mut self, offer: &Offer<'_>, j: usize, at: u64) {
        let dep = self.departures[j];
        assert_eq!((dep.stage, dep.due), (Stage::Issued, at));
        let special = at == TEST_DATE && j == QUAY && offer.choice != Choice::CalendarOnly;
        let plan = if special { offer.check } else { offer.baseline };
        let alarm = self
            .bars
            .project(j, at, plan, if special { offer.threshold } else { 1 });
        let withdraw = if let Some(r) = alarm {
            assert!(special);
            assert_eq!(self.roles.who(offer.census, j, r), Some(A));
            // A's previously authorized call-out on this exact energy alarm.
            assert!(self
                .withdrawal
                .replace(dep.ticket.checked_add(r as u64).unwrap())
                .is_none());
            true
        } else {
            false
        };
        if special {
            self.clearance = self.plot.permits(at);
        }
        let cap = self.capacity(offer, j, at);
        let selected = Grant::new(&self.layout[j], cap, withdraw).unwrap();
        self.departures[j].granted = selected;
        self.departures[j].stage = Stage::Selected;
        self.caps[j] = cap as u16;
    }

    fn settle(&mut self, offer: &Offer<'_>, j: usize, at: u64) {
        let dep = self.departures[j];
        assert_eq!((dep.stage, dep.due + 480), (Stage::Selected, at));
        // An explicit eight-minute unobstructed trip in this route class.
        // This arrival condition is separate from departure and is rechecked.
        let withdrawal = j == QUAY
            && dep
                .ticket
                .checked_add(RANK as u64)
                .is_some_and(|ticket| self.withdrawal == Some(ticket));
        let selected = Grant::new(&self.layout[j], usize::from(self.caps[j]), withdrawal).unwrap();
        assert_eq!(selected, dep.granted);
        post(&mut self.ledger, j, selected.seats()).unwrap();
        self.layout[j].receive(selected).unwrap();
        self.completed += u64::from(selected.seats());
        if offer.choice != Choice::CalendarOnly
            && j == QUAY
            && self.visit < SWITCH
            && self.visit % 3 == 0
        {
            assert_eq!(self.roles.who(offer.census, j, RANK), Some(A));
            // A later, confirmed encounter on the ride. A refusal to travel
            // or a missing seat is an observed miss, without an invented debt.
            let mark = if selected.admits(RANK) {
                watch::MET
            } else {
                watch::MISS
            };
            self.history = watch::append(self.history, mark);
            if watch::notice(self.history) {
                assert!(!self.letter);
                self.letter = true;
            }
        }
        self.departures[j].stage = Stage::Available;
    }

    fn staff(&mut self, offer: &Offer<'_>) {
        assert_eq!(self.cursor, 1_800_001);
        assert!(self.departures.iter().all(|d| d.stage == Stage::Available));
        if self.letter && offer.choice != Choice::Decline {
            // The two standing acceptances and this revision bind only the
            // day-seven exchange, after all six days' visits have settled.
            self.roles =
                exchange(offer.census, &self.roles, &mut self.layout, self.cursor).unwrap();
            self.bars.switch();
        }
    }

    pub(crate) fn next(&mut self, offer: &Offer<'_>) {
        let n = self.visit;
        let slot = self.next_slot;
        assert_eq!(self.choice, offer.choice);
        assert!(n < offer.through);
        let date = date(n, slot);
        let phase = slot / WAVES;
        if slot == 0 {
            assert_eq!(self.cursor, n as u64 * N as u64 + 1);
            if n == SWITCH {
                if offer.choice != Choice::CalendarOnly {
                    self.plot
                        .advance(offer.tape, offer.choice.sale(), START + n as u64 * PERIOD)
                        .unwrap();
                }
                self.staff(offer);
            }
        }
        let jobs = self.agenda.step(n, slot);
        let guarded = date == TEST_DATE && offer.choice != Choice::CalendarOnly;
        // The alarm is armed on the original morning cut, independent of
        // the public orchard. Its first possible alarm is at the departure.
        if n == DAY_FIVE && slot == 0 && offer.choice != Choice::CalendarOnly {
            assert_eq!(self.bars.project(QUAY, ARMED, offer.baseline, 1), None);
        }
        if offer.choice != Choice::CalendarOnly && n < VISITS {
            self.plot
                .advance(offer.tape, offer.choice.sale(), date)
                .unwrap();
        }
        let quote = Quote::wave(&self.layout, offer.choice == Choice::CalendarOnly, n, slot);
        assert!(quote.admits(false, 0));
        self.peak = self.peak.max(quote.operators);
        self.operators += u64::from(quote.operators);
        let previous = self.bars.queries;
        let sends = self.bus.sent;
        for j in jobs {
            match phase {
                ISSUE => self.issue(offer.census, j),
                SERVICE => self.select(offer, j, date),
                SETTLE => self.settle(offer, j, date),
                _ => unreachable!(),
            }
        }
        self.bus
            .wave(n, slot, &self.departures, &offer.counts, guarded)
            .unwrap();
        assert!(self.bars.queries - previous <= u64::from(quote.cells));
        assert_eq!(self.bus.sent - sends, u64::from(quote.notices));
        self.next_slot += 1;
        if self.next_slot == DATES {
            assert_eq!(self.seal.len(), n);
            self.seal
                .close(offer.census, n, self.departures.map(|d| d.granted))
                .unwrap();
            self.visit += 1;
            self.next_slot = 0;
        }
    }

    pub(crate) fn finish(&mut self, offer: &Offer<'_>) {
        assert_eq!((self.visit, self.next_slot), (offer.through, 0));
        if offer.choice != Choice::CalendarOnly && self.visit == VISITS {
            self.plot
                .advance(offer.tape, offer.choice.sale(), START + DAY * DAYS as u64)
                .unwrap();
        }
        assert_eq!(self.cursor, 1 + N as u64 * self.visit as u64);
        assert!(self.agenda.check());
        assert!(self.bus.closed());
        assert_eq!(self.bus.high, 8);
        assert_eq!(
            self.bus.sent,
            self.agenda.fired + u64::from(offer.choice != Choice::CalendarOnly)
        );
    }
}

pub(crate) fn with_offer<T>(
    census: &Census,
    choice: Choice,
    tape: &[u8],
    run: impl FnOnce(&Offer<'_>) -> T,
) -> T {
    let ordinary = Recipe::new(&PERIODIC, guard(1)).unwrap();
    let threshold = RESTED + u16::from(choice == Choice::Withdraw);
    let armed = Recipe::new(&PERIODIC, guard(threshold)).unwrap();
    let offer = Offer {
        through: choice.visits(),
        census,
        choice,
        tape,
        baseline: &ordinary.prepare(),
        threshold,
        check: &armed.prepare(),
        counts: std::array::from_fn(|j| census.total(j)),
    };
    run(&offer)
}

pub fn replay<'a>(
    census: &Census,
    source: &'a Anchors,
    choice: Choice,
    tape: &[u8],
    mut audit: impl FnMut(&State<'a>, usize, usize),
) -> State<'a> {
    with_offer(census, choice, tape, |offer| {
        let mut state = State::fresh(offer, source);
        while state.visit < choice.visits() {
            let n = state.visit;
            let s = state.next_slot;
            state.next(offer);
            audit(&state, n, s);
        }
        state.finish(offer);
        state
    })
}

// The closed 28-day ecology observation remains a historical receipt.
// No new D44 appointments, thresholds, age changes or outside inputs
// belong to this conditional transport suffix. Every old grant persists.
pub(crate) fn follow<'a>(
    census: &Census,
    mut s: State<'a>,
    mut audit: impl FnMut(&State<'a>, usize, usize),
) -> State<'a> {
    assert_ne!(s.choice, Choice::CalendarOnly);
    assert_eq!(
        (s.visit, s.next_slot, s.plot.ordinal),
        (VISITS, 0, crate::plot::CUTS)
    );
    assert!(s.bus.closed() && s.agenda.admits(date(YEARS, 0)));
    let closed = s.plot;
    with_offer(census, s.choice, &[], |base| {
        let offer = Offer {
            through: YEARS,
            ..*base
        };
        while s.visit < offer.through {
            let n = s.visit;
            let slot = s.next_slot;
            s.next(&offer);
            audit(&s, n, slot);
        }
        s.finish(&offer);
        assert_eq!(s.plot, closed);
        s
    })
}

// A public observer sees one uninterrupted transport trajectory. No
// caller-supplied mutable month-end owner can authorize continuation.
pub fn continued<'a>(
    census: &Census,
    anchors: &'a Anchors,
    choice: Choice,
    tape: &[u8],
    mut audit: impl FnMut(&State<'a>, usize, usize),
) -> State<'a> {
    assert_ne!(choice, Choice::CalendarOnly);
    let prior = replay(census, anchors, choice, tape, &mut audit);
    follow(census, prior, audit)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_unfunded_order_cannot_change_balances_or_carries() {
        let mut ledger = [AccountRow16::default(); 5];
        ledger[0].balance_q16 = 1;
        ledger[0].fee_carry_q16 = 65_535;
        let before = ledger;
        assert!(post(&mut ledger, QUAY, 1).is_err());
        assert!(ledger == before);
        assert!(post(&mut ledger, QUAY, 0).is_ok());
        assert!(ledger == before);
    }
}
