//! D14 × D24. Check one full replay per exact service class. Translate
//! only world dates and tickets. The request program is immutable.
use super::{
    date, finish, lane, Anchors, Census, Choice, Stage, State, ARRIVE, C, DEPART, HORIZON, K, N,
    QUAY, RANK, REQUESTS, SWITCH, WAVES, WIDTH,
};
use crate::plan::{Offer, CELLS, EMPTY};
use crate::sweep::{check, run, Event};
use commute::booking::{Grant, Positions, A, B};
use commute::history::{continued, YEARS};
use commute::index::{JOBS, N as POPULATION};
use commute::journal::Journal;

use crate::envelope::{promised, LAST_READY};

const LIMIT: usize = 10;

#[derive(Default, Clone, Copy)]
struct Relative {
    stops: u64,
    starts: u64,
    holds: u64,
    turns: u64,
    runs: u64,
}

#[derive(Default)]
struct Calendar {
    start_ticks: u128,
    stop_ticks: u128,
    holds: u64,
    turns: u64,
    computed: u64,
}

#[derive(Clone, Copy)]
struct Class {
    roles: Positions,
    grant: Grant,
    totals: Relative,
}

// The caller owns one immutable founding and one exact published history.
// Verify all actual people on the first occurrence of each complete class.
// Later occurrences have the same raw ranks and lane recipe. Only the
// ticket translation and the absolute date change, checked on every visit.
fn bind(index: &Census, s: &State<'_>, n: usize) -> Class {
    let d = s.departures[QUAY];
    let grant = d.granted;
    let count = index.total(QUAY);
    let mut prev = 0;
    for r in 0..count {
        let cid = s.roles.who(index, QUAY, r).unwrap();
        assert!(cid > prev);
        prev = cid;
        let row = s.receipt(index, n, cid).unwrap();
        assert_eq!(
            (row.job, row.ticket, row.departure, row.close),
            (QUAY, d.ticket + r as u64, d.due, d.due + 480)
        );
        assert_eq!(row.took, grant.admits(r));
        assert_eq!(row.withdrew, grant.withdrawn() && r == RANK);
    }
    let mut totals = Relative::default();
    let mut work = vec![EMPTY; CELLS];
    let mut seats = 0;
    for block in 0..count.div_ceil(WIDTH) {
        let before = seats;
        let queues = [lane(s, index, block, 0), lane(s, index, block, 1)];
        for (side, line) in queues.iter().enumerate() {
            assert!(line.len() <= N);
            let mut last = 0;
            for (j, rider) in line.iter().enumerate() {
                let r = usize::try_from(rider.ticket.checked_sub(d.ticket).unwrap()).unwrap();
                assert!(r < count && grant.admits(r) && rider.ticket > last);
                assert_eq!((r / WIDTH, r % 2), (block, side));
                assert_eq!(rider.id, u64::from(s.roles.who(index, QUAY, r).unwrap()));
                assert!((0..=LAST_READY).contains(&rider.release));
                assert!((8..=18).contains(&rider.lag));
                assert!(rider.deadline >= promised(j));
                assert!(rider.deadline + finish(line.len(), j) <= HORIZON);
                last = rider.ticket;
                seats += 1;
            }
        }
        if before == seats {
            continue;
        }
        let offer = Offer {
            lines: [&queues[0], &queues[1]],
            holds: K,
            duration: C,
        };
        let p = offer.compile(&mut work).unwrap();
        let log = run(&p, &REQUESTS).unwrap();
        let audit = check(&p, &log).unwrap();
        assert_eq!(audit.launches, (seats - before) as usize);
        assert!(audit.rest <= HORIZON);
        for event in log {
            if let Event::Start(l) = event {
                totals.starts += l.start as u64;
                totals.stops += l.finish as u64;
            }
        }
        totals.holds += audit.holds as u64;
        totals.turns += audit.turns as u64;
        totals.runs += 1;
    }
    // A distinct admitted rank in each slot and disjoint (block,side)
    // domains prove this is the full grant including any skipped ticket.
    assert_eq!(seats, grant.seats());
    Class {
        roles: s.roles,
        grant,
        totals,
    }
}

fn quay_base(index: &Census) -> u64 {
    let mut start = 1;
    for wave in 0..WAVES {
        for j in (wave..JOBS).step_by(WAVES) {
            if j == QUAY {
                return start;
            }
            start += index.total(j) as u64;
        }
    }
    unreachable!()
}

#[derive(Default, PartialEq, Eq)]
struct Totals {
    visits: usize,
    empty: u64,
    ramps: u64,
    grants: u64,
    above_u32: u64,
    post_switch: u64,
}

fn history(
    index: &Census,
    anchors: &Anchors,
    choice: Choice,
    tape: &[u8],
    show: bool,
) -> ((Journal, Totals), Calendar) {
    let first = quay_base(index);
    let mut totals = Totals::default();
    let mut classes: Vec<Class> = Vec::with_capacity(LIMIT);
    let mut dates = Calendar::default();
    let mut pending = None;
    let count = index.total(QUAY);
    assert!(first.checked_add(count as u64).unwrap() <= 1 + POPULATION as u64);
    let result = continued(index, anchors, choice, tape, |s, n, slot| {
        if slot != DEPART && slot != ARRIVE {
            return;
        }
        assert_eq!(totals.visits, n);
        let d = s.departures[QUAY];
        let ticket = first + (n as u64) * (POPULATION as u64);
        assert_eq!((d.ticket, d.due), (ticket, date(n, DEPART)));
        if slot == DEPART {
            assert_eq!(d.stage, Stage::Selected);
            assert!(pending.replace((d, s.roles)).is_none());
            return;
        }
        let (mut active, roles) = pending.take().unwrap();
        active.stage = Stage::Available;
        assert_eq!((active, roles), (d, s.roles));
        assert_eq!(date(n, ARRIVE), d.due + 480);
        assert_eq!(s.seal.read(index, n, QUAY), Some(d.granted));
        let key = classes
            .iter()
            .position(|c| c.roles == s.roles && c.grant == d.granted)
            .unwrap_or_else(|| {
                assert!(
                    classes.len() < LIMIT,
                    "new service class needs a fresh proof"
                );
                let class = bind(index, s, n);
                dates.computed += class.totals.runs;
                classes.push(class);
                classes.len() - 1
            });
        let who = if n >= SWITCH && choice == Choice::Sell {
            B
        } else {
            A
        };
        assert_eq!(s.roles.who(index, QUAY, RANK), Some(who));
        let r = s.receipt(index, n, who).unwrap();
        assert_eq!(
            (r.job, r.ticket, r.departure, r.close, r.took),
            (
                QUAY,
                ticket + RANK as u64,
                d.due,
                d.due + 480,
                d.granted.admits(RANK)
            )
        );
        let seats = u64::from(d.granted.seats());
        let last = ticket.checked_add(count as u64 - 1).unwrap();
        if ticket > u64::from(u32::MAX) {
            totals.above_u32 += seats;
        } else if last > u64::from(u32::MAX) {
            totals.above_u32 += (0..count)
                .filter(|&j| d.granted.admits(j) && ticket + j as u64 > u64::from(u32::MAX))
                .count() as u64;
        }
        totals.visits += 1;
        totals.empty += u64::from(seats == 0);
        let rows = classes[key].totals;
        totals.ramps += rows.runs;
        totals.grants += seats;
        totals.post_switch += u64::from(n >= SWITCH && r.took);
        if n >= SWITCH && seats > 0 {
            assert!(d.granted.admits(WIDTH - 1) && !d.granted.withdrawn());
        }
        // The dated shift applies to every relative tick independently.
        // These are diagnostic sums only. The proof uses exact class keys.
        let shift = u128::from(d.due) * 60 * u128::from(seats);
        dates.start_ticks += shift + u128::from(rows.starts);
        dates.stop_ticks += shift + u128::from(rows.stops);
        dates.holds += rows.holds;
        dates.turns += rows.turns;
    });
    assert_eq!((totals.visits, result.seal.len()), (YEARS, YEARS));
    assert!(pending.is_none() && totals.above_u32 > 0 && totals.post_switch > 0);
    println!("{choice:?} visits={} descriptors={} owner_rows={} empty={} ramps={} grants={} high={} post_rank58={}",
              totals.visits,classes.len(),classes.len()*count,totals.empty,totals.ramps,
              totals.grants,totals.above_u32,totals.post_switch);
    if show {
        println!(
            "{choice:?} templates={} holds={} turns={} launch_sum={} stop_sum={}",
            dates.computed, dates.holds, dates.turns, dates.start_ticks, dates.stop_ticks
        );
    }
    drop(classes);
    crate::query::controls(index, &result, choice, show);
    ((result.seal, totals), dates)
}

pub fn proof(index: &Census, anchors: &Anchors, tape: &[u8], show: bool) {
    let (latest, last) = crate::envelope::verify();
    println!("envelope starts={latest:?} max_hold=721 fails=722 latest_stop={last}");
    if show {
        println!(
            "class_bytes={} entries={LIMIT}",
            std::mem::size_of::<Class>()
        );
    }
    let (sell, updated) = history(index, anchors, Choice::Sell, tape, show);
    let (decline, original) = history(index, anchors, Choice::Decline, tape, show);
    assert!(sell == decline);
    let (_, t) = sell;
    assert_eq!((updated.computed, original.computed), (62, 32));
    for dates in [&updated, &original] {
        assert_eq!((dates.holds, dates.turns), (991729, 2458120));
    }
    // The same two holds on the departure clock and the same full first
    // ramp after day seven. One changed lag shifts 70 places a tick each.
    let delta = 70 * u128::from(t.post_switch);
    assert_eq!(updated.start_ticks, original.start_ticks + delta);
    assert_eq!(updated.stop_ticks, original.stop_ticks + delta);
    assert_eq!(
        (t.empty, t.ramps, t.grants, t.above_u32, t.post_switch),
        (1413, 512817, 61643609, 1199817, 42370)
    );
}
