//! Optional throughput measurement on already projected inputs.

use super::scalar::{iterate, pairs};
use super::tape::{Answer, Outcome, Tape};
use std::hint::black_box;
use std::time::Instant;

pub(super) fn corpus(length: u32, size: usize) -> Vec<Tape> {
    let mut seed = 0xa772_3108_55d2_a423u64;
    let mut draw = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let all = u64::MAX >> (64 - length);
    let mut rows: Vec<Tape> = Vec::with_capacity(size);
    for i in 0..size {
        if i % 4 == 3 {
            // Project the same history again after losing some roots.
            let prior = rows[i - 1];
            let released = prior.released & draw();
            rows.push(Tape {
                length,
                released,
                cross: prior.cross & released,
                heard: prior.heard & released,
            });
            continue;
        }
        let hidden = u128::from(draw()) | (u128::from(draw()) << 64);
        let x = hidden as u64;
        let y = (hidden >> 1) as u64;
        let z = (hidden >> 2) as u64;
        let observed = (x & y) | (y & z) | (x & z);
        let (released, signs) = match i % 4 {
            0 => (all, observed),
            1 => (all & draw(), draw()), // includes contradictions
            _ => (all & draw(), observed),
        };
        rows.push(Tape {
            length,
            released,
            cross: signs & released,
            heard: draw() & released,
        });
    }
    rows
}

// Direct comparator for the tiny four-trial incident alone.
pub(super) fn four(t: Tape) -> Outcome {
    t.validate()?;
    assert_eq!(t.length, 4);
    const PROOF: u64 = 0b1011;
    if t.released & PROOF == PROOF && matches!(t.cross & PROOF, 0b0010 | 0b1001) {
        Ok(Answer {
            forced: 8,
            basis: PROOF,
            needed: PROOF & !t.heard,
        })
    } else {
        Ok(Answer::default())
    }
}

const ROUNDS: usize = 20;
const BATCHES: usize = 64;
const SIZE: usize = 4096;

#[inline(never)]
fn measure(rows: &[Tape], analyze: impl Fn(Tape) -> Outcome) -> f64 {
    let start = Instant::now();
    for _ in 0..BATCHES {
        for &row in black_box(rows) {
            let _ = black_box(analyze(row));
        }
    }
    start.elapsed().as_secs_f64() * 1e9 / (rows.len() * BATCHES) as f64
}

fn report(name: &str, rows: &[Tape]) {
    let extra = rows[0].length == 4;
    let mut forced = 0;
    let mut invalid = 0;
    for &t in rows {
        let value = t.analyze();
        assert_eq!(value, t.solve::<false>());
        assert_eq!(value, pairs(t));
        assert_eq!(value, iterate(t));
        if extra {
            assert_eq!(value, four(t));
        }
        match value {
            Ok(answer) => forced += usize::from(answer.basis != 0),
            Err(_) => invalid += 1,
        }
    }
    let count = if extra { 5 } else { 4 };
    let mut samples = [[0.0; ROUNDS]; 5];
    // Rotate the first kernel and warm every kernel once.
    for round in 0..=ROUNDS {
        for i in 0..count {
            let k = (i + round) % count;
            let ns = match k {
                0 => measure(rows, pairs),
                1 => measure(rows, iterate),
                2 => measure(rows, Tape::solve::<false>),
                3 => measure(rows, Tape::analyze),
                _ => measure(rows, four),
            };
            if round != 0 {
                samples[k][round - 1] = ns;
            }
        }
    }
    print!("{name:>8} {forced:4} {invalid:4}");
    for samples in &mut samples[..count] {
        samples.sort_by(f64::total_cmp);
        let median = (samples[9] + samples[10]) * 0.5;
        print!("  {median:6.2} [{:5.2}, {:5.2}]", samples[4], samples[15]);
    }
    println!();
}

pub(super) fn run() {
    println!("{SIZE} tapes x {BATCHES} repeats x {ROUNDS} rounds, ns per tape, median [5th, 16th]");
    println!("  trials  set  bad      pairs                  iterate                carry                  guarded                four only");
    for n in [1, 4, 8, 16, 32, 64] {
        report(&n.to_string(), &corpus(n, SIZE));
    }
    for n in [8, 16, 32, 64] {
        let mut chains = corpus(n, SIZE);
        for t in &mut chains {
            t.released = 0xaaaa_aaaa_aaaa_aaab & (u64::MAX >> (64 - n));
            t.cross = 0x8888_8888_8888_8889 & t.released;
            if t.heard & 1 != 0 {
                t.cross ^= t.released;
            }
            t.heard &= t.released;
        }
        report(&format!("chain-{n}"), &chains);
    }
}
