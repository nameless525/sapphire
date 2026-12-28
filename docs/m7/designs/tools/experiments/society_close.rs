// Extra --close trial in society_dates.rs. Slots are stable order only in this
// frozen fixture. The governor, currencies, claims and approvals are outside it.
use super::{Batch, EMPTY, Proof, Tape, array, black_box, classify, sweep};
use std::time::Instant;

#[path = "society_uniform.rs"]
pub(super) mod uniform;

#[derive(Clone, Copy)]
struct Phase {
    origin: u16,
    inverse: u16, // zero means every slot pays together
    live: u16,
}

fn inverse(s: u32, p: u32) -> Option<u16> {
    // All operands are at most 1280. Extended Euclid also tests coprimality.
    let (mut a, mut b, mut x, mut y) = (p as i32, s as i32, 0, 1);
    while b != 0 {
        let q = a / b;
        (a, b) = (b, a - q * b);
        (x, y) = (y, x - q * y);
    }
    (a == 1).then(|| x.rem_euclid(p as i32) as u16)
}

impl Phase {
    fn prove(dates: &[u32], p: u32) -> Option<(Self, u32)> {
        let n = dates.iter().rposition(|&d| d != EMPTY)? + 1;
        let dates = &dates[..n];
        let live = n as u16;
        let first = dates[0];
        let last = dates[dates.len() - 1];
        if first == EMPTY || last == EMPTY || first.abs_diff(last) >= p {
            return None;
        }
        if n == 1 || first == dates[1] {
            return dates.iter().all(|&v| v == first).then_some((
                Self {
                    origin: 0,
                    inverse: 0,
                    live,
                },
                first,
            ));
        }
        if p > dates.len() as u32 {
            return None;
        }
        let origin = first % p;
        let step = (dates[1] % p + p - origin) % p;
        let inverse = inverse(step, p)?;
        let (mut lo, mut hi) = (first, first);
        // A whole period of slots covers every residue. One-period spread
        // rules out false positives due to wrapping near the integer limit.
        let mut valid = true;
        for pair in dates.windows(2) {
            let delta = pair[1].wrapping_sub(pair[0]);
            valid &= delta == step || delta == step.wrapping_sub(p);
            lo = lo.min(pair[1]);
            hi = hi.max(pair[1]);
        }
        (valid && hi != EMPTY && hi - lo < p).then_some((
            Self {
                origin: origin as u16,
                inverse,
                live,
            },
            lo,
        ))
    }

    fn stage(self, mut day: u32, work: &mut Batch) -> u32 {
        // Oracle preflight proves capacity for every cut before timing.
        if self.inverse == 0 {
            while day <= work.today {
                let base = u64::from(day) << 32;
                work.out
                    .extend((0..u64::from(self.live)).map(|slot| base | slot));
                day += work.period;
            }
            return day;
        }
        let p = work.period;
        let step = u32::from(self.inverse);
        let mut slot = ((day % p + p - u32::from(self.origin)) * step) % p;
        while day <= work.today {
            let mut i = slot;
            while i < u32::from(self.live) {
                work.out.push((u64::from(day) << 32) | u64::from(i));
                i += p;
            }
            slot += step;
            if slot >= p {
                slot -= p;
            }
            day += 1;
        }
        day
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Method {
    Directory,
    Shape,
    Guard,
}
use Method::*;

struct Trace<const S: usize> {
    initial: [u32; S],
    period: u32,
    days: u32,
    jump: u32,
    remove: Option<usize>,
}

impl<const S: usize> Trace<S> {
    fn cut(&self, day: u32) -> u32 {
        let limit = super::cut(day, self.days, self.jump);
        if self.remove.is_some() {
            for edit in [13, 27, 41] {
                if day < edit {
                    return limit.min(edit);
                }
            }
        }
        limit
    }

    fn has_edit(&self, day: u32) -> bool {
        self.remove.is_some() && matches!(day, 13 | 27 | 41)
    }

    fn edit(&self, day: u32, dates: &mut [u32; S]) -> bool {
        if let Some(i) = self.remove {
            match day {
                13 => dates[i] = EMPTY, // withdrawal before that day's due
                27 => (),               // reload
                41 => dates[i] = day,   // separately admitted on return
                _ => return false,
            }
            return true;
        }
        false
    }
}

// One intentionally simple closing cost. Separate balance per payee, one
// pre-funded account, no callback, no failure and no netting of occurrences.
#[derive(Debug, PartialEq)]
struct Close<const S: usize, const L: usize> {
    cash: u64,
    balances: [u64; S],
    period: u32,
    terms: [[u8; 32]; L],
}

impl<const S: usize, const L: usize> Close<S, L> {
    fn new(period: u32) -> Self {
        Self {
            cash: 1_000_000,
            balances: [0; S],
            period,
            // Fixture tags. Two one-based linked extensions, 12 payload
            // bytes each. Amount, currency, occurrence counter and period.
            terms: array::from_fn(|i| {
                let mut bytes = [0; 32];
                bytes[..2].copy_from_slice(&(2 * i as u16 + 2).to_le_bytes());
                bytes[2..4].copy_from_slice(&[1, 12]);
                bytes[4..12].copy_from_slice(&(1 + (i as u64 & 3)).to_le_bytes());
                bytes[12..16].copy_from_slice(&1u32.to_le_bytes());
                bytes[16..20].copy_from_slice(&[0, 0, 2, 12]);
                bytes[28..].copy_from_slice(&period.to_le_bytes());
                bytes
            }),
        }
    }

    fn pay(&mut self, tape: &[u64]) {
        self.pay_rows(tape.iter().copied());
    }

    fn pay_rows(&mut self, rows: impl IntoIterator<Item = u64>) {
        for item in rows {
            let i = item as u32 as usize;
            let wage = if L == 0 {
                1 + (item & 3) // all-lane stress has no backing for full terms
            } else {
                let bytes = &mut self.terms[i];
                assert_eq!(bytes[..2], (2 * i as u16 + 2).to_le_bytes());
                assert_eq!(bytes[2..4], [1, 12]);
                assert_eq!(bytes[12..16], 1u32.to_le_bytes());
                assert_eq!(bytes[16..20], [0, 0, 2, 12]);
                assert_eq!(bytes[28..], self.period.to_le_bytes());
                let count = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
                bytes[20..28].copy_from_slice(&count.checked_add(1).unwrap().to_le_bytes());
                u64::from_le_bytes(bytes[4..12].try_into().unwrap())
            };
            self.cash = self.cash.checked_sub(wage).unwrap();
            self.balances[i] = self.balances[i].checked_add(wage).unwrap();
        }
    }
}

fn run<const S: usize>(
    trace: &Trace<S>,
    method: Method,
    out: &mut Tape,
    mut observe: impl FnMut(u32, &[u64]),
) -> [u32; S] {
    super::validate_horizon(trace.days, trace.period, trace.jump);
    let mut dates = trace.initial;
    if method == Guard {
        let mut wheel_slot = std::mem::MaybeUninit::<super::TimeWheel<S>>::uninit();
        let wheel = super::TimeWheel::init_in_place(&mut wheel_slot);
        let mut day = 0u32;
        while day < trace.days {
            if day == 0 || trace.has_edit(day) {
                if day != 0 {
                    wheel.sync_dates(day, &mut dates);
                    let _ = trace.edit(day, &mut dates);
                }
                wheel.rebuild(&dates, day, trace.period);
            }
            let end = trace.cut(day);
            wheel.advance(end, &mut dates, out, &mut observe);
            day = end;
        }
        wheel.sync_dates(day, &mut dates);
        return dates;
    }
    let mut dir = super::Directory {
        minima: [0; 20],
        bounds: [0; 80],
        modes: 0,
    };
    let mut bits = [0; 40];
    let (mut day, mut root, mut shape) = (0, EMPTY, Proof::Scan);
    while day < trace.days {
        if day == 0 || trace.edit(day, &mut dates) {
            if method == Shape {
                (shape, root) = classify(&dates, trace.period, &mut bits);
            } else {
                dir.modes = 0;
                dir.minima.fill(0);
                root = dir.sweep(&dates, None);
            }
        }
        day = trace.cut(day);
        if day <= root {
            observe(day, &[]);
            continue;
        }
        out.clear();
        let mut work = Batch {
            today: day - 1,
            period: trace.period,
            out,
        };
        root = if method == Shape {
            sweep(&mut shape, &dates, &bits, root, &mut work)
        } else {
            dir.sweep(&dates, Some(&mut work))
        };
        out.sort_unstable();
        observe(day, out);
        for &pair in out.iter() {
            let following = (pair >> 32) as u32 + trace.period;
            if following >= day {
                dates[pair as u32 as usize] = following;
            }
        }
    }
    dates
}

const METHODS: [Method; 3] = [Directory, Shape, Guard];

fn check<const S: usize, const L: usize>(trace: &Trace<S>, out: &mut Tape) -> usize {
    super::validate_horizon(trace.days, trace.period, trace.jump);
    let mut dates = trace.initial;
    let mut expected = Vec::new();
    let mut day = 0;
    while day < trace.days {
        trace.edit(day, &mut dates);
        let end = trace.cut(day);
        let mut due = vec![];
        for d in day..end {
            for (i, date) in dates.iter_mut().enumerate() {
                if *date == d {
                    due.push((u64::from(d) << 32) | i as u64);
                    *date += trace.period;
                }
            }
        }
        assert!(due.len() <= S);
        expected.push((end, due));
        day = end;
    }
    let mut reference = Close::<S, 0>::new(trace.period);
    for (_, due) in &expected {
        reference.pay(due);
    }
    if let Some(i) = trace.remove {
        let dates: Vec<_> = expected
            .iter()
            .flat_map(|(_, due)| due)
            .filter(|&&pair| pair as u32 as usize == i)
            .map(|&pair| pair >> 32)
            .collect();
        assert_eq!(dates, [41]); // day 13 closed before its tie with payday
    }
    for method in METHODS {
        let mut next = expected.iter();
        let mut accounts = Close::<S, L>::new(trace.period);
        let final_dates = run(trace, method, out, |end, rows| {
            let (cut, due) = next.next().unwrap();
            assert_eq!(end, *cut);
            assert_eq!(rows, due);
            accounts.pay(rows);
        });
        assert!(next.next().is_none());
        assert_eq!(accounts.cash, reference.cash);
        assert_eq!(accounts.balances, reference.balances);
        for (i, bytes) in accounts.terms.iter().enumerate() {
            let count = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
            assert_eq!(count * (1 + (i as u64 & 3)), reference.balances[i]);
        }
        assert_eq!(final_dates, dates);
        assert_eq!(out.capacity(), S);
    }
    expected.iter().map(|(_, due)| due.len()).sum()
}

fn time<const S: usize, const L: usize>(trace: &Trace<S>, out: &mut Tape) {
    let mut times = [[0u128; 21]; 6];
    for r in 0..22 {
        for k in 0..6 {
            let j = (r + k) % 6;
            let start = Instant::now();
            for _ in 0..20 {
                let t = black_box(trace);
                let plan = black_box(METHODS[j % 3]);
                if j < 3 {
                    black_box(run(t, plan, out, |_, due| {
                        black_box(due);
                    }));
                } else {
                    let mut ledger = Close::<S, L>::new(trace.period);
                    black_box(run(t, plan, out, |_, due| ledger.pay(black_box(due))));
                    black_box(ledger);
                }
            }
            if r != 0 {
                times[j][r - 1] = start.elapsed().as_nanos() / 20;
            }
        }
    }
    for mut col in times {
        col.sort_unstable();
        print!(" {:.3}", col[10] as f64 / 1000.0);
    }
    println!();
}

fn trial<const S: usize, const L: usize>() {
    assert!(S == 160 || S == 1280);
    assert_eq!(L * 2, S * 4 / 5);
    let mut out = Tape::with_capacity(S);
    let n = S as u32;
    for (name, period, jump) in [
        ("ordered", n, 1),
        ("permuted", n, 1),
        ("shuffled", n, 1),
        ("late-change", n, 1),
        ("uniform", 1, 1),
        ("weekly", 7, 1),
        ("weekly-jump", 7, 7),
        ("closure", n, 8),
    ] {
        let mut initial: [u32; S] = array::from_fn(|i| match name {
            "ordered" | "shuffled" => i as u32,
            _ => i as u32 * 37 % period,
        });
        if name == "shuffled" {
            let mut seed = 33u32;
            for i in (1..S).rev() {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                initial.swap(i, seed as usize % (i + 1));
            }
        } else if name == "late-change" {
            initial[S - 1] += period;
        }
        let remove = (name == "closure").then(|| initial.iter().position(|&d| d == 13).unwrap());
        let trace = Trace {
            initial,
            period,
            days: 64,
            jump,
            remove,
        };
        let events = check::<S, 0>(&trace, &mut out);
        print!("{S} {name} {events}");
        time::<S, 0>(&trace, &mut out);
    }
    for (name, period) in [("funded-daily", 1), ("funded-weekly", 7)] {
        let trace = Trace {
            initial: array::from_fn(|i| if i < L { i as u32 * 37 % period } else { EMPTY }),
            period,
            days: 64,
            jump: 1,
            remove: None,
        };
        let events = check::<S, L>(&trace, &mut out);
        print!("{S} {name} {events}");
        time::<S, L>(&trace, &mut out);
    }
}

pub(super) fn check_and_time() {
    // Every phase stride on short calendars, including uneven last blocks.
    // Equal dates and a coprime increment are the only admitted shapes.
    for period in 1..=32 {
        for stride in 0..period {
            let dates: [u32; 160] = array::from_fn(|i| 23 + (7 + i as u32 * stride) % period);
            let mut residues = dates[..period as usize].to_vec();
            residues.sort_unstable();
            residues.dedup();
            let proof = Phase::prove(&dates, period);
            assert_eq!(
                proof.is_some(),
                stride == 0 || residues.len() == period as usize
            );
            if let Some((proof, root)) = proof {
                let mut out = Tape::with_capacity(160);
                proof.stage(
                    root,
                    &mut Batch {
                        today: root + period - 1,
                        period,
                        out: &mut out,
                    },
                );
                let mut expected: Vec<_> = dates
                    .iter()
                    .enumerate()
                    .map(|(i, &d)| (u64::from(d) << 32) | i as u64)
                    .collect();
                expected.sort_unstable();
                assert_eq!(out, expected);
            }
        }
    }
    println!("slots case events / us per 64 days: directory shape guard, then same with payments");
    trial::<160, 64>();
    trial::<1280, 512>();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Trace<160> {
        let mut initial = [EMPTY; 160];
        initial[0] = 1;
        Trace {
            initial,
            period: EMPTY - 1,
            days: 3,
            jump: 1,
            remove: None,
        }
    }

    #[test]
    #[should_panic(expected = "unsupported date horizon")]
    fn reject_terminal_successor_before_close() {
        check::<160, 0>(&example(), &mut Tape::with_capacity(160));
    }

    #[test]
    #[should_panic(expected = "unsupported date horizon")]
    fn reject_terminal_successor_before_dispatch() {
        run(&example(), Guard, &mut Tape::with_capacity(160), |_, _| {
            panic!("published")
        });
    }

    #[test]
    fn truncated_jump_keeps_last_live_payday() {
        let mut trace = example();
        trace.period = EMPTY - 4;
        trace.jump = u32::MAX;
        trace.initial[0] = 2;
        let mut tape = Tape::with_capacity(160);
        assert_eq!(check::<160, 0>(&trace, &mut tape), 1);
        trace.days = EMPTY - 2;
        trace.period = 1;
        trace.jump = 6;
        assert_eq!(trace.cut(EMPTY - 3), trace.days);
        trace.jump = EMPTY - 3;
        trace.initial[0] = trace.days - 1;
        for method in METHODS {
            let mut ends = vec![];
            let dates = run(&trace, method, &mut tape, |end, rows| {
                ends.push((end, rows.len()))
            });
            assert_eq!(ends, [(trace.days - 1, 0), (trace.days, 1)]);
            assert_eq!(dates[0], trace.days);
        }

        // Exercise the staggered proof as well as the preceding uniform case.
        // Each slot is due exactly once in the last complete week.
        trace.period = 7;
        trace.days = EMPTY - 8;
        trace.jump = trace.days - 1;
        trace.initial = array::from_fn(|i| trace.days - 7 + (3 * i as u32) % 7);
        assert_ne!(Phase::prove(&trace.initial, 7).unwrap().0.inverse, 0);
        for method in METHODS {
            let mut begin = 0;
            let dates = run(&trace, method, &mut tape, |end, rows| {
                let mut due = vec![];
                for day in begin.max(trace.days - 7)..end {
                    for (i, &date) in trace.initial.iter().enumerate() {
                        if date == day {
                            due.push((u64::from(day) << 32) | i as u64);
                        }
                    }
                }
                assert_eq!(rows, due);
                begin = end;
            });
            assert_eq!(dates, trace.initial.map(|d| d + 7));
        }
        // A modularly correct step over the u32 boundary is not a single week.
        assert!(Phase::prove(&[0, 3, 6, 2, 5, 1, EMPTY - 2, 0], 7).is_none());
    }

    #[test]
    fn guard_closure_parity_short_periods() {
        fn verify_trace<const S: usize>(trace: &Trace<S>) {
            let mut tape = Tape::with_capacity(S);
            let mut expected_events = Vec::new();
            let expected_dates = run(trace, Directory, &mut tape, |end, rows| {
                expected_events.push((end, rows.to_vec()));
            });
            for method in [Shape, Guard] {
                let mut idx = 0usize;
                let dates = run(trace, method, &mut tape, |end, rows| {
                    assert_eq!((end, rows), (expected_events[idx].0, expected_events[idx].1.as_slice()));
                    idx += 1;
                });
                assert_eq!(idx, expected_events.len());
                assert_eq!(dates, expected_dates);
            }
            // Confirm day-13 withdrawal actually suppressed slot `i` during [13, 41)
            // and day-41 re-admission resumed it.
            let i = trace.remove.unwrap();
            let paid_days: Vec<u32> = expected_events
                .iter()
                .flat_map(|(_, rows)| rows.iter())
                .filter(|&&pair| pair as u32 as usize == i)
                .map(|&pair| (pair >> 32) as u32)
                .collect();
            assert!(!paid_days.iter().any(|&d| (13..41).contains(&d)));
            assert!(paid_days.contains(&41));
        }

        // Exercise period=1 (Uniform) and period=7 (PeriodicCsr) with day-13 withdrawal,
        // day-27 reload, and day-41 re-admission so sync_dates precedes edit().
        verify_trace(&Trace::<160> {
            initial: [0; 160],
            period: 1,
            days: 64,
            jump: 1,
            remove: Some(0),
        });
        verify_trace(&Trace::<160> {
            initial: array::from_fn(|i| (3 * i as u32) % 7),
            period: 7,
            days: 64,
            jump: 1,
            remove: Some(6),
        });
        verify_trace(&Trace::<1280> {
            initial: array::from_fn(|i| (3 * i as u32) % 7),
            period: 7,
            days: 64,
            jump: 1,
            remove: Some(6),
        });
    }
}
