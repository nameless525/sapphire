//! Optional adapter. Exercise the unchanged D24 selection and settlement
//! with a physical, private access check between the two dated cuts.
#![forbid(unsafe_code)]
mod envelope;
mod long;
mod motion;
mod plan;
mod query;
mod strips;
mod sweep;

use commute::agenda::{date, WAVES};
use commute::booking::{Grant, Positions};
use commute::booking::{A, B, QUAY, RANK, SWITCH};
use commute::cohorts::Anchors;
use commute::history::{self, Choice, Stage, State, VISITS};
use commute::index::Census;
use motion::{finish, CLEAR, LENGTH, SCALE, STEP};
use plan::{Cell, Launch, Offer, Rider, Tick, CELLS, EMPTY, HORIZON, K, N};
use sweep::{check, replay, run, Event};

use envelope::C;
const REQUESTS: [(Tick, Tick); K] = [(84, C), (5040, C)];
const WIDTH: usize = 2 * N;
const DEPART: usize = WAVES + QUAY % WAVES;
const ARRIVE: usize = DEPART + WAVES;
const DAY_FIVE: usize = 12;

#[derive(Default)]
struct Report {
    gates: usize,
    states: usize,
    seats: usize,
    turns: usize,
    stops: usize,
    spans: usize,
    changed: usize,
    latest: Tick,
    latest_start: Tick,
    full: usize,
    idle: usize,
}

// A block is assigned by original ticket rank, before any withdrawal.
// Waiting queues close the single gap before tick zero at a fresh service.
// Launch eligibility is a steward signal. Every rider already occupies a place.
fn lane(state: &State<'_>, census: &Census, block: usize, side: usize) -> Vec<Rider> {
    let d = state.departures[QUAY];
    posted(census, &state.roles, d.granted, d.ticket, block, side)
}

fn posted(
    census: &Census,
    roles: &Positions,
    grant: Grant,
    base: u64,
    block: usize,
    side: usize,
) -> Vec<Rider> {
    let first = block * WIDTH;
    let mut people = Vec::with_capacity(N);
    for rank in (first + side..(first + WIDTH).min(census.total(QUAY))).step_by(2) {
        if grant.admits(rank) {
            let id = roles.who(census, QUAY, rank).unwrap();
            assert_eq!(roles.locate(census, id), Some((QUAY, rank)));
            people.push(Rider {
                id: u64::from(id),
                ticket: base.checked_add(rank as u64).unwrap(),
                release: 15 * (id % 4) as Tick,
                deadline: 0,
                lag: 8 + (id % 11) as Tick,
            });
        }
    }
    let n = people.len();
    for (j, rider) in people.iter_mut().enumerate() {
        rider.deadline = envelope::promised(j).min(HORIZON - finish(n, j));
    }
    people
}

fn depart(
    state: &State<'_>,
    census: &Census,
    n: usize,
    table: &mut [Cell],
    rows: &mut [Option<Launch>],
    report: &mut Report,
) {
    let d = state.departures[QUAY];
    assert_eq!((d.stage, d.due), (Stage::Selected, date(n, DEPART)));
    let count = d.granted.seats() as usize;
    assert!(rows.iter().all(Option::is_none));
    report.idle += usize::from(count == 0);
    report.full = report.full.max(count);
    for block in 0..rows.len().div_ceil(WIDTH) {
        let queues = [lane(state, census, block, 0), lane(state, census, block, 1)];
        if queues.iter().all(Vec::is_empty) {
            continue;
        }
        let offer = Offer {
            lines: [&queues[0], &queues[1]],
            holds: K,
            duration: C,
        };
        let p = offer.compile(table).unwrap();
        assert!(p.bounds([0; 2], K).unwrap()[0] >= 0);
        let plain = run(&p, &[]).unwrap();
        let mut tiny = strips::Work::new();
        let gate = tiny.open(offer).unwrap().unwrap();
        let actual = sweep::drive(gate, &REQUESTS).unwrap();
        assert_eq!(actual, run(&p, &REQUESTS).unwrap());
        let stats = check(&p, &actual).unwrap();
        assert!(stats.rest <= HORIZON);
        let g = replay(&p, &actual).unwrap();
        let mut final_frame = [(0, 0); WIDTH];
        assert_eq!(g.frame(HORIZON, &mut final_frame), Some(stats.launches));
        let mut baseline = plain.iter();
        for e in actual {
            let Event::Start(l) = e else {
                continue;
            };
            let Event::Start(other) = baseline.next().unwrap() else {
                panic!()
            };
            report.changed += usize::from(l.ticket != other.ticket);
            report.latest_start = report.latest_start.max(l.start);
            let rank = usize::try_from(l.ticket.checked_sub(d.ticket).unwrap()).unwrap();
            assert!(d.granted.admits(rank));
            assert_eq!((rank / WIDTH, rank % 2), (block, l.side));
            assert!(rows[rank].replace(l).is_none());
            let remaining = (queues[l.side].len() - l.rank) as i64;
            let pose = if l.side == 0 {
                ((i64::from(LENGTH) + remaining) * SCALE, 3 * SCALE / 4)
            } else {
                (-remaining * SCALE, -3 * SCALE / 4)
            };
            assert_eq!(g.position(l.side, l.rank, l.finish), Some(pose));
            assert_eq!(final_frame[l.rank + l.side * queues[0].len()], pose);
        }
        assert!(baseline.next().is_none());
        report.gates += 1;
        report.states += p.cell_count();
        report.turns += stats.turns;
        report.stops += stats.holds;
        report.spans += stats.spans;
        report.seats += stats.launches;
        report.latest = report.latest.max(stats.rest);
    }
    assert_eq!(rows.iter().flatten().count(), count);
}

fn settle(
    state: &State<'_>,
    census: &Census,
    n: usize,
    rows: &mut [Option<Launch>],
    choice: Choice,
    crew: Option<&mut String>,
) {
    let d = state.departures[QUAY];
    assert_eq!(d.stage, Stage::Available);
    assert_eq!(state.seal.read(census, n, QUAY), Some(d.granted));
    let close = date(n, ARRIVE);
    assert_eq!(close, d.due + 480);
    if n == DAY_FIVE || n == SWITCH {
        let rank = RANK + usize::from(n == DAY_FIVE && choice == Choice::Withdraw);
        let who = state.roles.who(census, QUAY, RANK).unwrap();
        let switched = n == SWITCH && matches!(choice, Choice::Sell | Choice::Withdraw);
        assert_eq!(who, if switched { B } else { A });
        if n == DAY_FIVE {
            assert_eq!(d.ticket + RANK as u64, 1_287_645);
            assert_eq!(rows[RANK].is_some(), choice == Choice::Protect);
            assert_eq!(rows[RANK + 1].is_some(), choice == Choice::Withdraw);
        }
        if let Some(out) = crew {
            use std::fmt::Write;
            let queues = [lane(state, census, 0, 0), lane(state, census, 0, 1)];
            let mut sample: Vec<_> = rows[..WIDTH].iter().flatten().collect();
            sample.sort_unstable_by_key(|l| l.start);
            for l in sample {
                let r = queues[l.side][l.rank];
                assert_eq!((r.ticket, r.id), (l.ticket, l.id));
                writeln!(
                    out,
                    "{choice:?} {n} 0 {} {} {} {} {} {} {} {} {}",
                    l.side, l.rank, l.id, l.ticket, r.release, r.deadline, r.lag, l.start, l.finish
                )
                .unwrap();
            }
        } else if let Some(l) = rows[rank] {
            println!(
                "{choice:?} visit={n} rank={rank} id={} ticket={} due={} start={} finish={}",
                l.id, l.ticket, d.due, l.start, l.finish
            );
        } else {
            println!("{choice:?} visit={n} rank={rank} id={who} absent");
        }
    }
    // Match every ticket, including refusals, against the closed history.
    // World seconds stay u64 across the low-word carry.
    for (rank, row) in rows.iter_mut().enumerate() {
        let id = state.roles.who(census, QUAY, rank).unwrap();
        let r = state.receipt(census, n, id).unwrap();
        assert_eq!(
            (r.job, r.ticket, r.departure, r.close),
            (QUAY, d.ticket + rank as u64, d.due, close)
        );
        assert_eq!(
            r.withdrew,
            n == DAY_FIVE && rank == RANK && choice == Choice::Withdraw
        );
        assert_eq!(r.took, row.is_some());
        if let Some(l) = row.take() {
            assert_eq!((l.id, l.ticket), (u64::from(id), r.ticket));
            let rested = r
                .departure
                .checked_mul(60)
                .unwrap()
                .checked_add(l.finish as u64)
                .unwrap();
            assert!(rested + 120 * 60 <= r.close * 60);
        }
    }
}

fn main() {
    let files = std::env::args_os().skip(1).collect::<Vec<_>>();
    let mut crew = (files.len() == 3 && files[2] == "--crew").then(String::new);
    let years = files.len() == 3 && files[2] == "--long";
    let dates = files.len() == 3 && files[2] == "--date";
    assert!(files.len() == 2 || crew.is_some() || years || dates);
    let keep = std::fs::read(&files[0]).unwrap();
    let cut = std::fs::read(&files[1]).unwrap();
    // The populated lookup index is a control expense for the receipt pass.
    let census = Census::build();
    assert!(census.check());
    let anchors = Anchors::build(&census);
    if years || dates {
        return long::proof(&census, &anchors, &cut, dates);
    }
    let m = census.total(QUAY);
    let mut table = vec![EMPTY; CELLS];
    let mut rows = vec![None; m];
    // Optimistic single-gate bound. Ignore turns, all interruptions,
    // eligibility and the additional walking to dispersed stopping places.
    let lower = (m - 1) * (STEP as usize + 8) + CLEAR as usize;
    assert!(lower > 480 * 60);
    if crew.is_none() {
        println!(
            "roster={m} ramps={} single_min_ticks={lower}",
            m.div_ceil(WIDTH)
        );
    }

    for choice in [
        Choice::Protect,
        Choice::Sell,
        Choice::Withdraw,
        Choice::Decline,
    ] {
        let tape = if choice.sale() { &cut } else { &keep };
        let mut report = Report::default();
        let result = history::replay(&census, &anchors, choice, tape, |state, n, slot| {
            if slot == DEPART {
                depart(state, &census, n, &mut table, &mut rows, &mut report);
            }
            if slot == ARRIVE {
                settle(state, &census, n, &mut rows, choice, crew.as_mut());
            }
        });
        assert_eq!(result.seal.len(), VISITS);
        assert_eq!(report.full, m);
        assert!(report.changed > 0 && report.idle > 0 && rows.iter().all(Option::is_none));
        if crew.is_none() {
            println!("{choice:?} visits={} empty={} ramps={} seats={} stops={} turns={} reorder={} start={} rest={} states={} spans={}",
            result.seal.len(),report.idle,report.gates,report.seats,report.stops,report.turns,
            report.changed,report.latest_start,report.latest,report.states,report.spans);
        }
    }
    if let Some(sample) = crew {
        print!("{sample}");
    }
}
