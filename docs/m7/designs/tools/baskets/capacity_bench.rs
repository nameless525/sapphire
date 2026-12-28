//! Prepared unit signs and maximal runs, excluding construction and I/O.
//! Each arm counts accepted events, summed over k=1..64 or just k=64.

use super::{capacity_checks::staircase, Carrier, Span, PEAK, SPANS, UNITS};
use std::{hint::black_box, time::Instant};

const K: usize = u64::BITS as usize;
const ARMS: usize = 8;

struct Work {
    small: [u32; PEAK],
    wide: [u64; PEAK],
    out: [Span; SPANS],
}

// Use bounded vector-friendly arithmetic even under overflow checks.
// Stock is at most K, offered and accepted totals at most UNITS per k.
fn direct<const N: usize>(events: impl Iterator<Item = (bool, u32)>) -> u64 {
    let mut stock = [0u32; N];
    let mut accepted = [0u32; N];
    for (spill, count) in events {
        for i in 0..N {
            let cap = (K - N + i + 1) as u32;
            let next = if spill {
                stock[i].saturating_add(count).min(cap)
            } else {
                stock[i].saturating_sub(count)
            };
            accepted[i] = accepted[i].saturating_add(next.abs_diff(stock[i]));
            stock[i] = next;
        }
    }
    accepted.into_iter().map(u64::from).sum()
}

// Strong bounded control for exactly the first word of seats. A unit
// beyond this horizon can never affect a lower seat. At most K flips/run.
fn bounded(events: impl Iterator<Item = (bool, u32)>) -> u64 {
    let mut occupied = 0u64;
    let mut score = 0u64;
    for (spill, count) in events {
        let mut eligible = if spill { !occupied } else { occupied };
        for _ in 0..count {
            if eligible == 0 {
                break;
            }
            score += u64::from(u64::BITS - eligible.trailing_zeros());
            eligible &= eligible - 1;
        }
        occupied = if spill { !eligible } else { eligible };
    }
    score
}

fn runs(first: bool, lengths: &[u32]) -> impl Iterator<Item = (bool, u32)> + '_ {
    lengths
        .iter()
        .enumerate()
        .map(move |(i, &n)| (first ^ (i % 2 == 1), n))
}

fn replay(arm: usize, signs: &[bool], lengths: &[u32], w: &mut Work) -> u64 {
    let units = signs.iter().map(|&s| (s, 1));
    let batches = runs(signs[0], lengths);
    let mut score = 0;
    match arm {
        0 => direct::<1>(units),
        1 => direct::<K>(units),
        2 => bounded(units),
        3 => {
            let mut q = Carrier::new(&mut w.small);
            for &spill in signs {
                if let Some(j) = q.unit(spill).unwrap() {
                    score += (K as u64 + 1).saturating_sub(j);
                }
            }
            score
        }
        4 => direct::<1>(batches),
        5 => direct::<K>(batches),
        6 => bounded(batches),
        7 => {
            let mut q = Carrier::new(&mut w.wide);
            for (spill, n) in batches {
                let size = q.batch(spill, n.into(), &mut w.out).unwrap();
                for s in &w.out[..size] {
                    // Arithmetic progression of weights K+1-j, clipped at zero.
                    let m = s.accepted(K as u64);
                    if m != 0 {
                        score += m * (2 * (K as u64 + 1 - s.first) + 1 - m) / 2;
                    }
                }
            }
            score
        }
        _ => unreachable!(),
    }
}

fn measure(name: &str, signs: &[bool], lengths: &[u32], w: &mut Work) {
    let mut u = Carrier::new(&mut w.small);
    let (mut unit_peak, mut one) = (0, 0u64);
    for &spill in signs {
        let j = u.unit(spill).unwrap();
        one += u64::from(j.is_some_and(|p| p <= K as u64));
        unit_peak = unit_peak.max(u.n);
    }
    let mut q = Carrier::new(&mut w.wide);
    let (mut peak, mut spans, mut max_out) = (0, 0, 0);
    for (spill, count) in runs(signs[0], lengths) {
        let size = q.batch(spill, count.into(), &mut w.out).unwrap();
        peak = peak.max(q.n);
        spans += size;
        max_out = max_out.max(size);
    }
    assert!(u.ends[..u.n]
        .iter()
        .copied()
        .map(u64::from)
        .eq(q.ends[..q.n].iter().copied()));
    let all = replay(1, signs, lengths, w);
    let expected = [one, all, all, all, one, all, all, all];
    for (arm, score) in expected.into_iter().enumerate() {
        assert_eq!(replay(arm, signs, lengths, w), score);
    }
    let batches = lengths.len();
    let repeats = 100_000usize.div_ceil(batches);
    // Rotate in both directions. Each arm occupies each slot twice.
    for round in 0..2 * ARMS {
        let mut ns = [0u128; ARMS];
        for i in 0..ARMS {
            let arm = (round + if round < ARMS { i } else { ARMS - 1 - i }) % ARMS;
            let reps = if arm < 4 { 1 } else { repeats };
            let mut sum = 0;
            let start = Instant::now();
            for _ in 0..reps {
                sum += black_box(replay(arm, black_box(signs), black_box(lengths), w));
            }
            ns[arm] = start.elapsed().as_nanos();
            assert_eq!(sum, expected[arm] * reps as u64);
        }
        print!("{name} {UNITS} {batches} {unit_peak} {peak} {spans} {max_out} {one} {all} {round} {repeats}");
        for time in ns {
            print!(" {time}");
        }
        println!();
    }
}

pub(super) fn bench() {
    // Benchmark fixtures use an additional 5 MB of stack on the host.
    let mut signs = [false; UNITS];
    let mut lengths = [0u32; UNITS];
    let mut w = Work {
        small: [0; PEAK],
        wide: [0; PEAK],
        out: [Span::default(); SPANS],
    };
    println!(
        "case units batches unit_peak batch_peak spans max_out accepted_one accepted_all round batch_reps \
         unit_one_ns unit_all_ns unit_word_ns unit_stack_ns batch_one_ns batch_all_ns batch_word_ns batch_stack_ns"
    );
    for name in ["empty", "fill", "toggle", "mixed", "staircase"] {
        match name {
            "empty" => signs.fill(false),
            "fill" => signs.fill(true),
            "toggle" => {
                for (i, sign) in signs.iter_mut().enumerate() {
                    *sign = i % 2 == 0;
                }
            }
            "mixed" => {
                let mut seed = 0x1234_5678u32;
                for s in &mut signs {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    *s = seed % 2 == 1;
                }
            }
            "staircase" => {
                let mut i = 0;
                for (s, count) in staircase() {
                    signs[i..i + count].fill(s);
                    i += count;
                }
                assert_eq!(i, UNITS);
            }
            _ => unreachable!(),
        }
        let mut n = 0;
        for run in signs.chunk_by(|s, t| s == t) {
            lengths[n] = run.len() as u32;
            n += 1;
        }
        measure(name, &signs, &lengths[..n], &mut w);
    }
}
