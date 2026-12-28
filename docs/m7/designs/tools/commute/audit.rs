//! Deliberately expanded host oracle. Identity order is rebuilt from W15
//! biographies, never from the candidate's occupation planes or register.
use crate::booking::{A, B, QUAY, RANK, RIDGE};
use crate::cohorts::Anchors;
use crate::history::{self, Choice, Stage, State};
use crate::index::{Census, JOBS, MESO, N, REMOTE, SEED};
use crate::journal::Receipt;
use crate::lease::{Bus, Policy};
use crate::needs::{self, TEST_DATE};
use crate::{PERIOD, START};
use alarms::Recipe;
use world::polities_society_camp::{eval_cold_bio_chain, splitmix64_hash, LifeBucket};

#[derive(Clone)]
struct Actor {
    id: u32,
    ticket: u64,
    rides: u16,
    on_board: bool,
    origin: [u16; 7],
}

struct Scalar {
    people: [Vec<Actor>; JOBS],
    cursor: u64,
    booked: u64,
    paid: u64,
    value: i128,
    last: [u32; JOBS],
    watched: Vec<bool>,
    weather: bool,
    tired: bool,
    consent: bool,
    archive: Vec<[u16; JOBS]>,
}

impl Scalar {
    fn new(choice: Choice) -> Self {
        let mut people: [Vec<_>; JOBS] = std::array::from_fn(|_| Vec::new());
        let remote = MESO..MESO + 75_000;
        let live = MESO + 0x18000..MESO + 0x18000 + 25_000;
        for id in remote.chain(live) {
            let mut bits = splitmix64_hash([7, u64::from(id), u64::from_be_bytes(*b"\0\0\0NEEDS")]);
            let mut origin = [17, 36, 55, 74, 93, 112, 131];
            for bar in &mut origin {
                *bar += 256 * (96 + (bits % 64) as u16);
                bits /= 64;
            }
            if id == 0x80000cc5 {
                origin[1] = 21_540;
            }
            let page = LifeBucket::confirmed_absent(id >> 15).unwrap();
            let person = eval_cold_bio_chain(SEED, id, 0, Some(page)).unwrap();
            let j = usize::from(person.job);
            people[j].push(Actor {
                id,
                ticket: 0,
                rides: 0,
                on_board: false,
                origin,
            });
        }
        assert_eq!(people.iter().map(Vec::len).sum::<usize>(), N);
        Self {
            people,
            cursor: 1,
            booked: 0,
            paid: 0,
            value: 0,
            last: [0; JOBS],
            watched: Vec::new(),
            weather: matches!(
                choice,
                Choice::Protect | Choice::Withdraw | Choice::CalendarOnly
            ),
            tired: choice == Choice::Withdraw,
            consent: choice != Choice::Decline,
            archive: Vec::with_capacity(choice.visits()),
        }
    }

    fn notice(&self) -> bool {
        self.watched.len() == 6
            && self.watched[..3].iter().filter(|x| **x).count() >= 2
            && self.watched[3..] == [true, false, false]
    }

    fn check_positions(&self, state: &State<'_>, index: &Census) {
        let observed = state
            .visit
            .saturating_sub(usize::from(state.next_slot == 0));
        let day = u16::try_from(observed / 3 + 1).unwrap();
        let mut remote = 0;
        let changed = state.roles.jobs.is_some();
        let special = state
            .roles
            .jobs
            .as_ref()
            .map(|rows| LifeBucket::checked(A >> 15, rows).unwrap());
        for (job, list) in self.people.iter().enumerate() {
            for (i, p) in list.iter().enumerate() {
                let cid = p.id;
                let key = cid >> 15;
                let empty = LifeBucket::confirmed_absent(key).unwrap();
                let page = if key == A >> 15 {
                    special.unwrap_or(empty)
                } else {
                    empty
                };
                let bio = eval_cold_bio_chain(SEED, cid, day, Some(page)).unwrap();
                let original = eval_cold_bio_chain(SEED, cid, 0, Some(empty)).unwrap();
                assert!(bio.alive);
                assert_eq!((bio.home, bio.kin), (original.home, original.kin));
                assert_eq!(usize::from(bio.job), job);
                assert_eq!(state.roles.who(index, job, i), Some(cid));
                assert_eq!(state.roles.locate(index, cid), Some((job, i)));
                assert_eq!(state.layout[job].rides(i), Some(p.rides));
                let mut is_remote = cid < MESO + REMOTE as u32;
                if let Some(e) = state.roles.installed {
                    if e.before.contains(&cid) {
                        is_remote = true;
                    }
                    if e.after.contains(&cid) {
                        is_remote = false;
                    }
                }
                remote += usize::from(is_remote);
            }
        }
        assert_eq!(remote, REMOTE);
        assert_eq!(changed, state.roles.installed.is_some());
    }

    fn exchange(&mut self, state: &State<'_>, index: &Census) {
        let accepted = self.notice() && self.consent;
        assert_eq!(state.roles.installed.is_some(), accepted);
        if accepted {
            let a = self.people[QUAY].iter().position(|p| p.id == A).unwrap();
            let b = self.people[RIDGE].iter().position(|p| p.id == B).unwrap();
            let first = self.people[QUAY].remove(a);
            let second = self.people[RIDGE].remove(b);
            self.people[QUAY].push(second);
            self.people[RIDGE].push(first);
            for j in [QUAY, RIDGE] {
                self.people[j].sort_unstable_by_key(|p| p.id);
            }
        }
        self.check_positions(state, index);
    }

    // Count actual sorted individuals through the chosen cohort. This
    // does not call the rank/select implementation or any prefix table.
    fn seats(&self, n: usize, j: usize) -> usize {
        if j == 7 && n < 18 && n % 3 == 0 {
            return [59, 59, 58, 59, 58 + usize::from(self.weather), 58][n / 3];
        }
        let list = &self.people[j];
        if n != 0 && self.last[j] == 0 {
            return list.len();
        }
        let end = match (n + j * 13) % 31 {
            0 => 0,
            1..=4 => 2,
            5..=7 => 3,
            _ => 4,
        };
        list.iter()
            .take_while(|p| p.id < (MESO + (end << 15)))
            .count()
    }

    fn indexed_amount(&self, s: &State<'_>, dense: Option<&needs::Bars<'_>>, j: usize, t: u64) {
        let local = (t - START) % 3600;
        let step = local.min(3000u64.saturating_sub(local)) as i32;
        let mut row = 0;
        for (i, p) in self.people[j].iter().enumerate() {
            let mut q = p.origin;
            for (v, rate) in q.iter_mut().zip([-1, -2, -1, 1, 1, -1, 1]) {
                *v = (i32::from(*v) + step * rate).try_into().unwrap();
            }
            let hit = t == TEST_DATE && j == QUAY && q[1] < (18_540 + u16::from(self.tired));
            assert_eq!(hit, t == TEST_DATE && p.id == A && self.tired);
            let mask = if hit { 2 } else { 0 };
            assert_eq!(s.bars.read(j, i, p.id), Some((t, q, mask)));
            if let Some(d) = dense {
                let ranges = &d.rows[j];
                if i >= ranges[row].start + ranges[row].group.len() {
                    row += 1;
                    assert_eq!(ranges[row].start, i);
                }
                let r = &ranges[row];
                let offset = i - r.start;
                assert_eq!(r.group.at(), t);
                assert_eq!(r.group.needs(offset), Some(q));
                assert_eq!(r.group.hit(offset), Some(mask));
            }
        }
        assert!(s.bars.read(j, self.people[j].len(), 0).is_none());
    }

    fn observe(
        &mut self,
        s: &State<'_>,
        n: usize,
        slot: usize,
        index: &Census,
        dense: &needs::Bars<'_>,
    ) {
        if n == 0 && slot == 0 {
            self.check_positions(s, index);
        }
        if n == 18 && slot == 0 {
            self.exchange(s, index);
        }
        let t = START + PERIOD * n as u64 + 60 * (10 + slot as u64);
        for j in (slot % 8..64).step_by(8) {
            let p = s.departures[j];
            match slot / 8 {
                0 => {
                    assert_eq!(p.stage, Stage::Issued);
                    assert_eq!(p.due, t + 480);
                    for (r, person) in self.people[j].iter_mut().enumerate() {
                        person.ticket = self.cursor;
                        assert_eq!(p.ticket + r as u64, person.ticket);
                        self.cursor += 1;
                    }
                }
                1 => {
                    assert_eq!((p.stage, p.due), (Stage::Selected, t));
                    self.indexed_amount(s, Some(dense), j, t);
                    let cap = self.seats(n, j);
                    assert_eq!(usize::from(s.caps[j]), cap);
                    let mut remaining = cap;
                    let mut taken = 0;
                    let mut called = false;
                    for (r, person) in self.people[j].iter_mut().enumerate() {
                        assert_eq!(person.ticket, p.ticket + r as u64);
                        let withdraw = person.id == A && t == TEST_DATE && self.tired;
                        if withdraw {
                            assert_eq!(s.withdrawal, Some(person.ticket));
                        }
                        called |= withdraw;
                        person.on_board = !withdraw && remaining > 0;
                        if person.on_board {
                            remaining -= 1;
                            taken += 1;
                        }
                        assert_eq!(p.granted.admits(r), person.on_board);
                    }
                    assert_eq!((p.granted.seats(), p.granted.withdrawn()), (taken, called));
                    self.booked += u64::from(taken);
                }
                2 => {
                    assert_eq!((p.stage, p.due + 480), (Stage::Available, t));
                    self.last[j] = 0;
                    for (r, person) in self.people[j].iter_mut().enumerate() {
                        assert_eq!(person.ticket, p.ticket + r as u64);
                        if person.id == A && n < 18 && n % 3 == 0 {
                            self.watched.push(person.on_board);
                        }
                        if person.on_board {
                            person.rides += 1;
                            self.paid += 1;
                            self.last[j] += 1;
                            self.value += 65_537 + j as i128;
                        }
                        assert_eq!(s.layout[j].rides(r), Some(person.rides));
                    }
                }
                _ => unreachable!(),
            }
        }
        assert_eq!(s.cursor, self.cursor);
        assert_eq!(s.completed, self.paid);
        assert_eq!(s.letter, self.notice());
        if slot == 23 {
            assert_eq!(self.paid, self.booked);
            let mut archived = [0; JOBS];
            for j in 0..JOBS {
                let took = self.last[j];
                let aborted = self.tired && j == 7 && n == 12;
                archived[j] = took as u16 + if aborted { 0x8001 } else { 0 };
                assert_eq!(s.seal.read(index, n, j).unwrap().packed(), archived[j]);
                for p in &self.people[j] {
                    if n == 0 || n == 18 || n == 83 || crate::booking::CREW.contains(&p.id) {
                        let departure = START + PERIOD * n as u64 + 60 * (18 + j % 8) as u64;
                        let claim = Receipt {
                            job: j,
                            ticket: p.ticket,
                            departure,
                            close: departure + 480,
                            took: p.on_board,
                            withdrew: aborted && p.id == A,
                            gross_q16: if p.on_board { 65537 + j as i64 } else { 0 },
                        };
                        assert_eq!(s.receipt(index, n, p.id), Some(claim));
                    }
                }
            }
            self.archive.push(archived);
            self.money(s);
        }
    }

    fn reopen(&self, state: &State<'_>, index: &Census) {
        assert_eq!(self.archive.len(), state.seal.len());
        for (n, row) in self.archive.iter().enumerate() {
            for (j, &grant) in row.iter().enumerate() {
                assert_eq!(state.seal.read(index, n, j).unwrap().packed(), grant);
            }
        }
        assert!(state.seal.read(index, self.archive.len(), 0).is_none());
    }

    fn money(&self, state: &State<'_>) {
        // Independently evaluate the exact fee on the cumulative gross.
        // The fractional difference must remain with the individual buyer.
        let bulk = self.value * 2048;
        let harvest = i128::from(!self.weather) * 3 * (2 * 65_536 + 5);
        let fee = harvest * 733;
        let due = [
            1_000_000_000_000_000 - self.value - bulk / 65536,
            self.value,
            bulk / 65536 + fee / 65536,
            10 * 65_536 - harvest - fee / 65536,
            harvest,
        ];
        assert_eq!(state.ledger.map(|a| i128::from(a.balance_q16)), due);
        assert_eq!(
            state.ledger.map(|a| a.fee_carry_q16),
            [(bulk % 65_536) as u16, 0, 0, (fee % 65_536) as u16, 0]
        );
    }
}

pub fn matched<'a>(
    index: &Census,
    anchors: &'a Anchors,
    source: &[[u16; 7]],
    choice: Choice,
    tape: &[u8],
) -> State<'a> {
    first_month(index, index, anchors, source, choice, tape).0
}

fn first_month<'a>(
    index: &Census,
    operational: &Census,
    anchors: &'a Anchors,
    source: &[[u16; 7]],
    choice: Choice,
    tape: &[u8],
) -> (State<'a>, Scalar) {
    assert_ne!(choice, Choice::CalendarOnly);
    let mut s = Scalar::new(choice);
    let mut retained = Bus::new(Policy::Retained, 0).unwrap();
    let counts = std::array::from_fn(|j| s.people[j].len());
    let mut dense = needs::Bars::new(index, source);
    let ordinary = Recipe::new(&needs::PERIODIC, needs::guard(1)).unwrap();
    let normal = ordinary.prepare();
    let tired = Recipe::new(&needs::PERIODIC, needs::guard(18_540 + u16::from(s.tired))).unwrap();
    let armed = tired.prepare();
    let state = history::replay(operational, anchors, choice, tape, |state, n, slot| {
        if n == 12 && slot == 0 {
            assert_eq!(dense.project(QUAY, needs::ARMED, &normal), None);
            s.indexed_amount(state, Some(&dense), QUAY, needs::ARMED);
        }
        if n == 18 && slot == 0 && s.notice() && s.consent {
            dense.switch();
        }
        if (8..16).contains(&slot) {
            let t = START + PERIOD * n as u64 + 60 * (10 + slot as u64);
            for j in (slot % 8..64).step_by(8) {
                let test = t == TEST_DATE && j == QUAY;
                let result = dense.project(j, t, if test { &armed } else { &normal });
                assert_eq!(result, (test && s.tired).then_some(RANK));
            }
        }
        assert_eq!(state.bars.queries, dense.queries);
        assert_eq!(state.bars.hits, dense.hits);
        retained
            .wave(n, slot, &state.departures, &counts, n == 12 && slot == 15)
            .unwrap();
        assert_eq!(retained.sent, state.bus.sent);
        let due = if slot < 8 {
            8 * (slot + 1)
        } else if slot < 16 {
            64
        } else {
            8 * (23 - slot)
        };
        assert_eq!(retained.sent - retained.received, due as u64);
        s.observe(state, n, slot, index, &dense)
    });
    assert!(retained.closed());
    assert_eq!(retained.high, 64);
    assert_eq!(dense.tied_checks, if s.tired { 501 } else { 0 });
    s.check_positions(&state, index);
    s.reopen(&state, index);
    assert_eq!(state.seal.changes(), 8);
    assert_eq!(s.cursor, 8_400_001);
    assert_eq!(s.watched.len(), 6);
    assert_eq!(state.bars.hits, u64::from(s.tired));
    assert_eq!(state.clearance, s.weather);
    assert_eq!(state.peak, 60);
    assert_eq!(state.plot.ordinal, crate::plot::CUTS);
    assert_eq!(state.plot.sold, 3 * u32::from(!s.weather));
    assert_eq!(state.plot.blooms, if s.weather { 12_096 } else { 0 });
    assert_eq!(state.agenda.fired, 16_128);
    assert_eq!(
        state.seal.read(index, 12, QUAY).unwrap().admits(RANK),
        s.weather && !s.tired
    );
    assert_eq!(
        state.seal.read(index, 12, QUAY).unwrap().admits(RANK + 1),
        s.tired
    );
    (state, s)
}

// Hold one scalar lane per identity in the exact order after any prior
// switch. A dense counter records every answer through the low-word lap.
pub fn long<'a>(
    index: &Census,
    source: &'a Anchors,
    prefix: Option<(&Census, &[[u16; 7]], Choice, &[u8])>,
) -> (State<'a>, u32) {
    let (opening, operational, mut s) = if let Some((active, rows, choice, tape)) = prefix {
        let (state, s) = first_month(index, active, source, rows, choice, tape);
        (Some(state), active, s)
    } else {
        (None, index, Scalar::new(Choice::CalendarOnly))
    };
    let mut wins: [Vec<u16>; JOBS] =
        std::array::from_fn(|j| s.people[j].iter().map(|p| p.rides).collect());
    let count: [usize; JOBS] = std::array::from_fn(|j| wins[j].len());
    let ends: [[usize; 2]; JOBS] = std::array::from_fn(|j| {
        [2, 3].map(|k| s.people[j].partition_point(|p| p.id < MESO + (k << 15)))
    });
    let mut checked = s.cursor - 1;
    let mut carry = 0;
    let watch = |state: &State<'_>, n: usize, slot: usize| {
        if slot < 8 {
            for j in (slot..JOBS).step_by(8) {
                let offer = state.departures[j];
                let end = s.cursor + count[j] as u64;
                assert_eq!(offer.ticket, s.cursor);
                if (s.cursor..end).contains(&(1 << 32)) {
                    assert_eq!(carry, 0);
                    let r = ((1u64 << 32) - offer.ticket) as usize;
                    carry = s.people[j][r].id;
                    assert_eq!(state.roles.locate(index, carry), Some((j, r)));
                    assert_eq!(n, 42_949);
                }
                s.cursor = end;
            }
            assert_eq!(s.cursor, state.cursor);
        }
        if slot != 23 {
            return;
        }
        let mut row = [0; JOBS];
        for j in 0..JOBS {
            let k = if n != 0 && s.last[j] == 0 {
                count[j]
            } else {
                match (n + 13 * j) % 31 {
                    0 => 0,
                    1..=4 => ends[j][0],
                    5..=7 => ends[j][1],
                    _ => count[j],
                }
            };
            s.last[j] = k as u32;
            row[j] = k as u16;
            let grant = state.seal.read(index, n, j).unwrap();
            assert!(!grant.withdrawn());
            assert_eq!(grant.packed() as usize, k);
            // All special cases, if any, were checked in first_month.
            // Compare every place with the real decision reader.
            for (r, rides) in wins[j].iter_mut().enumerate() {
                let actual = grant.admits(r);
                assert_eq!(actual, r < k);
                *rides += u16::from(actual);
            }
            s.value += k as i128 * (65_537 + j as i128);
            checked += count[j] as u64;
            s.paid += k as u64;
        }
        s.archive.push(row);
        assert_eq!(state.completed, s.paid);
        s.money(state);
    };
    let history = if let Some(old) = opening {
        history::follow(operational, old, watch)
    } else {
        history::replay(index, source, Choice::CalendarOnly, &[], watch)
    };
    assert_eq!(checked, 4_380_000_000);
    assert_ne!(carry, 0);
    assert_eq!(s.cursor, checked + 1);
    assert_eq!(history.agenda.fired, 8_409_600);
    for (j, list) in wins.into_iter().enumerate() {
        for (r, rides) in list.into_iter().enumerate() {
            s.people[j][r].rides = rides;
        }
        s.indexed_amount(
            &history,
            None,
            j,
            START + (history.visit - 1) as u64 * PERIOD + 60 * (18 + j % 8) as u64,
        );
    }
    s.check_positions(&history, index);
    s.reopen(&history, index);
    assert_eq!(history.seal.changes(), if prefix.is_some() { 8 } else { 2 });
    assert_eq!(
        history.receipt(index, 42_949, carry).unwrap().ticket,
        1 << 32
    );
    (history, carry)
}

// Two trajectories with identical fares, seat totals, departure grants and
// ecology. Distinguish their actual histories by looking up either worker.
pub fn compare(index: &Census, taken: &State<'_>, declined: &State<'_>) -> (usize, usize) {
    assert_eq!(
        (taken.choice, declined.choice),
        (Choice::Sell, Choice::Decline)
    );
    assert_eq!(taken.completed, declined.completed);
    assert_eq!(taken.seal, declined.seal);
    assert!(taken.ledger == declined.ledger);
    assert_eq!(taken.plot, declined.plot);
    assert_eq!(taken.history, declined.history);
    assert!(taken.roles.installed.is_some() && declined.roles.installed.is_none());
    let mut crossed = taken.clone();
    crossed.roles = declined.roles;
    assert!(crossed.receipt(index, 18, A).is_none());
    crossed = declined.clone();
    crossed.roles = taken.roles;
    assert!(crossed.receipt(index, 18, A).is_none());
    let mut changes = 0;
    let mut outcomes = 0;
    for cid in [A, B] {
        for n in 0..history::YEARS {
            let a = taken.receipt(index, n, cid).unwrap();
            let b = declined.receipt(index, n, cid).unwrap();
            if n < 18 {
                assert_eq!(a, b);
            } else {
                assert_ne!(a.job, b.job);
                assert_ne!(a.ticket, b.ticket);
                assert_ne!(a.departure, b.departure);
                changes += 1;
                outcomes += usize::from(a.took != b.took);
            }
        }
    }
    assert_eq!(changes, 87_564);
    assert_eq!(outcomes, 5_648);
    (changes, outcomes)
}
