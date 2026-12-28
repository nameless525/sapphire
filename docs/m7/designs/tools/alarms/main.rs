#![forbid(unsafe_code)]
//! No Cargo. Compile as a binary for the city differential or with --test
//! for adversarial checks. The no_std library uses --extern life_time instead.
mod group;
#[allow(unused_attributes)]
#[path = "../life_time/lib.rs"]
pub mod life_time;
pub use group::*;
mod index;
pub use index::*;

mod bench;
#[cfg(test)]
mod tests;

use life_time::{Band, Needs, Pattern, Query, Segment, Stop, FULL};

const NIGHT: [Segment; 3] = [
    Segment {
        seconds: 2700,
        rate: [-1, 2, 0, 0, 1, 0, 0],
    },
    Segment {
        seconds: 1800,
        rate: [0, 1, -1, 0, 0, 0, 1],
    },
    Segment {
        seconds: 900,
        rate: [-1, -1, 0, -1, -1, 0, -1],
    },
];
const START: u64 = (1 << 32) - 9_000;
const END: u64 = START + 43_200;
const ARMED: [Band; 7] = [
    Band { lo: 4097, hi: FULL },
    Band::ALL,
    Band::ALL,
    Band::ALL,
    Band::ALL,
    Band::ALL,
    Band::ALL,
];

fn city() -> Vec<Needs> {
    (0..100_000u32)
        .map(|i| {
            core::array::from_fn(|j| {
                // The first three bytes jointly distinguish each member.
                let level = if j < 3 {
                    (i >> (6 * j)) & 63
                } else {
                    (i.wrapping_mul(3 + j as u32) >> 1) & 63
                };
                (105 + level as u16) * 256 + ((i / 17 + j as u32) & 255) as u16
            })
        })
        .collect()
}

fn groups(rows: &[Needs], size: usize) -> impl Iterator<Item = &[Needs]> {
    let (micro, other) = rows.split_at(25_000);
    micro.chunks(size).chain(other.chunks(size))
}

// The existing per-person life_time path, with one plan shared across the
// city. Shorten later requests as soon as an earlier crossing is known, then
// bring any older results back to that exact instant for the full output.
fn expanded(
    rows: &[Needs],
    p: &Pattern<'_>,
    plan: Option<&life_time::Prepared<'_>>,
    mut q: Query,
    out: &mut [Stop],
) -> usize {
    let project = |input| match plan {
        Some(plan) => p.project(plan, input).unwrap().0,
        None => p.direct(input).unwrap().0,
    };
    let mut calls = 0;
    for (&opening, slot) in rows.iter().zip(out.iter_mut()) {
        q.q = opening;
        *slot = project(q);
        q.through = slot.at;
        calls += 1;
    }
    for (&opening, slot) in rows.iter().zip(out) {
        if slot.at == q.through {
            break;
        } // the remaining dates are no later
        q.q = opening;
        *slot = project(q);
        calls += 1;
    }
    calls
}

const ZERO: Stop = Stop {
    at: 0,
    q: [0; 7],
    hit: 0,
};

fn run_city() {
    let rows = city();
    let recipe = Recipe::new(&NIGHT, ARMED).unwrap();
    let prepared = recipe.prepare();
    let old = Pattern::new(&NIGHT, ARMED).unwrap();
    let plan = old.prepare();
    let mut out = [ZERO; LIMIT];
    let (mut count, mut members, mut alarms, mut probes, mut calls) = (0, 0, 0, 0usize, 0);
    for (i, chunk) in groups(&rows, LIMIT).enumerate() {
        let start = START + (i % 4) as u64;
        let q = Query {
            origin: start,
            now: start,
            through: END + (i % 4) as u64,
            q: [0; 7],
        };
        calls += expanded(chunk, &old, Some(&plan), q, &mut out[..chunk.len()]);
        let g = Group::new(start, chunk).unwrap();
        let (answer, event) = g.project_prepared(&prepared, start, q.through).unwrap();
        let expected = &out[..chunk.len()];
        for (j, stop) in expected.iter().enumerate() {
            assert_eq!(event.at, stop.at);
            assert_eq!(answer.needs(j), Some(stop.q));
            assert_eq!(answer.hit(j), Some(stop.hit));
        }
        let hits = expected
            .iter()
            .enumerate()
            .filter(|(_, s)| s.hit != 0)
            .map(|(j, s)| (j, s.hit));
        assert!(answer.ties().eq(hits));
        assert_eq!(event.hit, expected.iter().fold(0, |m, s| m | s.hit));
        count += 1;
        members += chunk.len();
        alarms += answer.ties().count();
        probes += event.work.projections as usize;
    }
    assert_eq!((count, members), (99, 100_000));
    assert_eq!((calls, probes, alarms), (110_800, 198, 99));
    println!("D24 alarms passed {members} members across {count} heterogeneous groups");
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, None) => run_city(),
        (Some(arg), None) if arg == "--bench" => bench::run(),
        _ => std::process::exit(2),
    }
}
