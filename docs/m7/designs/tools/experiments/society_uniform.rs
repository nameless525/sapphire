// Private D33 staging for a uniform live prefix. Run this via --uniform
// in the society_dates binary. Every occurrence remains separately payable.
use super::{Close, EMPTY, Guard, Phase, Tape, Trace, array, black_box, run};
use std::num::NonZeroU32;
use std::time::Instant;

#[cfg(test)]
#[path = "society_uniform_tests.rs"]
mod tests;

#[derive(Clone, Copy)]
struct Run {
    day: u32,
    live: NonZeroU32,
}

impl Run {
    fn rows(self) -> std::ops::Range<u64> {
        let first = u64::from(self.day) << 32;
        first..first + u64::from(self.live.get())
    }
}

#[derive(Debug, PartialEq)]
enum Refused {
    Ineligible,
    Abort,
}

fn stream<const S: usize>(
    trace: &Trace<S>,
    mut observe: impl FnMut(u32, Option<Run>) -> bool,
) -> Result<[u32; S], Refused> {
    super::super::validate_horizon(trace.days, trace.period, trace.jump);
    if S > super::super::N || trace.remove.is_some() || trace.jump > trace.period {
        return Err(Refused::Ineligible);
    }
    let mut dates = trace.initial;
    let (proof, mut root) = Phase::prove(&dates, trace.period)
        .filter(|(p, _)| p.inverse == 0)
        .ok_or(Refused::Ineligible)?;
    let live = NonZeroU32::new(u32::from(proof.live)).ok_or(Refused::Ineligible)?;
    let mut day = 0;
    while day < trace.days {
        day = trace.cut(day);
        // Live dates stay equal. Since the opening root is at least the
        // previous cut, a cut crosses at most one occurrence per live slot.
        let due = (root < day).then_some(Run { day: root, live });
        if !observe(day, due) {
            return Err(Refused::Abort);
        }
        if due.is_some() {
            root += trace.period;
            dates[..live.get() as usize].fill(root);
        }
    }
    Ok(dates)
}

fn verify<const S: usize, const L: usize>(trace: &Trace<S>) {
    let mut tape = Tape::with_capacity(S);
    let mut expected = Vec::new();
    let mut control = Close::<S, L>::new(trace.period);
    let dates = run(trace, Guard, &mut tape, |end, rows| {
        expected.push((end, rows.to_vec()));
        control.pay(rows);
    });
    let mut actual = Close::<S, L>::new(trace.period);
    let mut cuts = expected.into_iter();
    let result = stream(trace, |end, due| {
        let (cut, rows) = cuts.next().unwrap();
        assert_eq!(cut, end);
        assert!(due.into_iter().flat_map(Run::rows).eq(rows));
        if let Some(span) = due {
            actual.pay_rows(span.rows());
        }
        true
    });
    assert!(cuts.next().is_none());
    assert_eq!(result, Ok(dates));
    assert_eq!(control, actual);
}

fn trial<const S: usize, const L: usize>() {
    let trace = Trace {
        initial: array::from_fn(|i| if i < L { 0 } else { EMPTY }),
        period: 1,
        days: 64,
        jump: 1,
        remove: None,
    };
    let mut tape = Tape::with_capacity(S);
    // Both the original day-major oracle and complete close must agree.
    assert_eq!(super::check::<S, L>(&trace, &mut tape), 64 * L);
    verify::<S, L>(&trace);
    // Alternate the two full closes. Report elapsed ns for 20 traces.
    for n in 0..26 {
        let mut elapsed = [0u128; 2];
        for arm in [n % 2, 1 - n % 2] {
            let start = Instant::now();
            for _ in 0..20 {
                let t = black_box(&trace);
                let mut ledger = Close::<S, L>::new(t.period);
                let dates = if arm == 0 {
                    run(t, Guard, &mut tape, |_, rows| ledger.pay(black_box(rows)))
                } else {
                    stream(t, |_, due| {
                        if let Some(span) = black_box(due) {
                            ledger.pay_rows(span.rows());
                        }
                        true
                    })
                    .unwrap()
                };
                black_box(dates);
                black_box(ledger);
            }
            elapsed[arm] = start.elapsed().as_nanos();
        }
        if n >= 2 {
            println!("{S} {L} {} {}", elapsed[0], elapsed[1]);
        }
    }
}

pub(crate) fn check_and_time() {
    assert_eq!(size_of::<Run>(), 8);
    assert_eq!(size_of::<Option<Run>>(), 8);
    println!("slots live guard_ns_per_20 stream_ns_per_20");
    trial::<160, 64>();
    trial::<1280, 512>();
}
