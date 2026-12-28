#![forbid(unsafe_code)]
pub mod agenda;
mod audit;
pub mod booking;
pub mod cohorts;
pub mod history;
pub mod index;
pub mod journal;
pub mod lease;
pub mod needs;
pub mod panel;
pub mod plot;
mod pressure;
mod resume;

#[allow(dead_code)]
#[path = "../watch/motif.rs"]
mod watch;

pub const DAY: u64 = 86_400;
pub const START: u64 = 49_708 * DAY;
pub const PERIOD: u64 = DAY / 3;

use history::{Choice, State};
use std::mem::size_of;

fn layout() {
    println!("bytes Census={} Anchors={} Pins=96 State={} Bus={} Agenda={} Layout={} Departures={} Bars={} Journal={} Plans={} Recipes={} Offer={} AgeReceipt={}",
    size_of::<index::Census>(),size_of::<cohorts::Anchors>(),size_of::<State>(),
    size_of::<lease::Bus>(),size_of::<agenda::Agenda>(),size_of::<[booking::Layout;64]>(),
    size_of::<[history::Departure;64]>(),size_of::<cohorts::Commuters>(),size_of::<journal::Journal>(),
    size_of::<[alarms::Plan;2]>(),size_of::<[alarms::Recipe;2]>(),size_of::<history::Offer>(),size_of::<age_transfer::Exchange>());
}

fn trace<'a>(
    mode: &str,
    index: &index::Census,
    anchors: &'a cohorts::Anchors,
    choice: Choice,
    tape: &[u8],
) -> State<'a> {
    let before = index.meter();
    let mut previous = before;
    let mut peak = 0;
    let mut heavy = 0;
    let state = history::replay(index, anchors, choice, tape, |_, _, _| {
        let after = index.meter();
        peak = peak.max(after.labels - previous.labels);
        heavy = heavy.max(after.probes - previous.probes);
        previous = after;
    });
    let end = index.meter();
    println!(
        "{mode} calls={} labels={} peak_labels={} words={} hits={} probes={} peak_probes={}",
        end.calls - before.calls,
        end.labels - before.labels,
        peak,
        end.words - before.words,
        end.hits - before.hits,
        end.probes - before.probes,
        heavy
    );
    state
}
#[allow(dead_code)]
fn report(state: &State<'_>, choice: Choice) {
    let (direct, separate) = pressure::reserve(&state.layout, choice == Choice::CalendarOnly);
    println!("{choice:?} cursor={} rides={} ops={} peak={} letter={} switches={} alarm={} clearance={} withdrawal={:?} timer={} meter={} moments={} hist={} grants={} changed={} notices={} held={} direct={direct} separate={separate}",
    state.cursor,state.completed,state.operators,state.peak,state.letter,state.roles.installed.is_some(),state.bars.hits,state.clearance,state.withdrawal,
    state.agenda.fired,state.agenda.work,state.bars.queries,state.history,state.seal.len(),state.seal.changes(),state.bus.sent,state.bus.high);
}

#[allow(dead_code)]
fn main() {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    layout();
    if args.len() != 2 && !(args.len() == 1 && args[0] == "--long") {
        eprintln!("usage: commute PROTECT CUT | --after CUT | --long");
        std::process::exit(2);
    }
    let compact = index::Census::compact();
    assert!(compact.check());
    let anchors = cohorts::Anchors::build(&compact);
    println!("fragments {:?}", index::fragmentation(index::SEED));

    if args.len() == 1 && args[0] == "--long" {
        let (replay, carry) = audit::long(&compact, &anchors, None);
        println!("ticket 4294967296 owner={carry}");
        report(&replay, Choice::CalendarOnly);
        return;
    }
    let (sparse, joined) = cohorts::Anchors::fused();
    assert!(sparse.check());
    assert_eq!(joined, anchors);
    let census = index::Census::build();
    assert!(census.check());
    assert_eq!(cohorts::Anchors::build(&census), anchors);
    let source = needs::witness(&census);
    if args.len() == 2 && args[0] == "--after" {
        let tape = std::fs::read(&args[1]).unwrap();
        let (a, owner) = audit::long(
            &census,
            &joined,
            Some((&sparse, &source, Choice::Sell, &tape)),
        );
        let (b, other) = audit::long(
            &census,
            &joined,
            Some((&sparse, &source, Choice::Decline, &tape)),
        );
        assert_eq!(owner, other);
        report(&a, Choice::Sell);
        report(&b, Choice::Decline);
        let (tickets, outcomes) = audit::compare(&sparse, &a, &b);
        println!("persist tickets={tickets} outcomes={outcomes} owner={owner}");
        return;
    }
    let keep = std::fs::read(&args[0]).unwrap();
    let sell = std::fs::read(&args[1]).unwrap();
    plot::controls(&keep, &sell);
    let mut sold = None;
    for choice in [
        Choice::Protect,
        Choice::Sell,
        Choice::Withdraw,
        Choice::Decline,
    ] {
        let tape = if choice.sale() { &sell } else { &keep };
        let replay = audit::matched(&census, &anchors, &source, choice, tape);
        let second = trace("prefix", &compact, &anchors, choice, tape);
        assert!(replay == second);
        assert!(replay == trace("planes", &census, &anchors, choice, tape));
        let start = sparse.meter();
        assert!(replay == trace("fused", &sparse, &joined, choice, tape));
        let end = sparse.meter();
        assert_eq!(end.labels, start.labels);
        assert_eq!(end.hits - start.hits, end.calls - start.calls);
        let recovery = resume::controls(&compact, &anchors, choice, tape, &second);
        println!("resume cases={} prior_dates={}", recovery.0, recovery.1);
        report(&replay, choice);
        if choice == Choice::Sell {
            sold = Some(replay);
        } else if choice == Choice::Withdraw {
            let mut sale = sold.take().unwrap();
            let mut call = replay;
            let next = sale
                .roles
                .who(&census, booking::QUAY, booking::RANK + 1)
                .unwrap();
            assert_eq!(sale.roles, call.roles);
            assert!(!sale.receipt(&census, 12, next).unwrap().took);
            assert!(call.receipt(&census, 12, next).unwrap().took);
            std::mem::swap(&mut sale.seal, &mut call.seal);
            assert!(sale.receipt(&census, 12, next).is_none());
            assert!(call.receipt(&census, 12, next).is_none());
        }
    }
}
