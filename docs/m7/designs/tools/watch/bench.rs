//! Optional arithmetic timing. Build separately from the untimed differential.
#![forbid(unsafe_code)]
mod controls;
mod motif;

use controls::{linear, partition, physical, runs};
use motif::{Orbit, Rule};
use std::{hint::black_box, time::Instant};

fn main() {
    println!("fixture,requested,mean_used,cues,linear_ns,runs_ns,partition_ns,interval_ns");
    for (name, q, h, b, n) in [
        ("tide", 89401, 3842, 13200, 14600),
        ("daily", 86400, 1200, 0, 14600),
        ("drift", 86401, 1200, 0, 14600),
        ("alternating", 172801, 1200, 0, 14600),
        ("six", 86401, 1200, 0, 6),
        ("seven_weeks", 172801, 1200, 0, 49),
    ] {
        let rule = Rule {
            p: 86400,
            w: 2400,
            q,
            h,
            b,
            r: 120,
        };
        let mut used = 0;
        let mut cues = 0;
        let inputs: Vec<_> = (0..1024_u64)
            .map(|i| {
                // Private phase offsets in the first five minutes of a cycle.
                let start = (1000 + i) * u64::from(q) + i * 1763 % 300;
                let expected = physical(rule, start, 0, n);
                used += expected.used;
                cues += u32::from(expected.wake);
                (start, expected)
            })
            .collect();
        let methods = [linear, runs, partition, Orbit::skip];
        let mut times = [[0; 7]; 4];
        // One warm pass then seven batches. Rotate the lane order.
        for pass in 0..=7 {
            for i in 0..4 {
                let lane = (i + pass) % 4;
                let method = methods[lane];
                let timer = Instant::now();
                for &(start, expected) in &inputs {
                    let o = black_box(rule).span(black_box(start), 0, n).unwrap();
                    assert_eq!(black_box(method(o, 0, n)), expected);
                }
                let ns = timer.elapsed().as_nanos();
                if pass > 0 {
                    times[lane][pass - 1] = ns;
                }
            }
        }
        let [a, b, c, d] = times.map(|mut batch| {
            batch.sort_unstable();
            batch[3] as f64 / inputs.len() as f64
        });
        let mean = used as f64 / inputs.len() as f64;
        println!("{name},{n},{mean:.1},{cues},{a:.1},{b:.1},{c:.1},{d:.1}");
    }
}
