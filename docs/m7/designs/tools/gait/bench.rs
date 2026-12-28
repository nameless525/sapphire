//! Alternating whole-batch host timings. All output keys are observed.
//! Keep preparation, correctness gates and printing outside timed regions.
use super::{checks::Probe, flat::Flat, *};
use std::{hint::black_box, time::Instant};

fn timed(
    probes: &[Probe],
    out: &mut [Option<Hit>],
    mut run: impl FnMut(&Query) -> Option<Hit>,
) -> u64 {
    let begin = Instant::now();
    for (p, o) in black_box(probes).iter().zip(black_box(out)) {
        *o = run(black_box(&p.q))
    }
    begin.elapsed().as_nanos() as u64
}

pub(super) fn paired(flat: &Flat, bank: &Bank, p: &[Probe], expected: &[Option<Hit>]) {
    const N: usize = 13;
    let mut ns = [[0u64; N]; 3];
    let mut out = vec![None; p.len()];
    for sample in 0..=N {
        // Rotate and reverse order for all six permutations.
        for step in 0..3 {
            let which = (sample + if sample % 2 == 0 { step } else { 2 - step }) % 3;
            let mut work = Work::default();
            let elapsed = match which {
                0 => timed(p, &mut out, |q| flat.search(q)),
                1 => timed(p, &mut out, |q| {
                    bank.visit::<false>(q, &mut work).map(|v| v.0)
                }),
                _ => timed(p, &mut out, |q| bank.search(q, &mut work).map(|v| v.0)),
            };
            black_box(work);
            assert_eq!(out, expected);
            if sample != 0 {
                ns[which][sample - 1] = elapsed
            }
        }
    }
    for (label, values) in ["flat", "boxes", "split"].into_iter().zip(ns) {
        let mut sorted = values;
        sorted.sort_unstable();
        let [min, med, max] = [0, N / 2, N - 1].map(|i| sorted[i] as f64 / p.len() as f64);
        println!("    {label} ns/q {min:.1} {med:.1} {max:.1} batch_ns={values:?}");
    }
}

/// Include the vector allocations, ordering, validation, trimming and
/// destruction. Start from the same already-generated input rows.
pub(super) fn builds(rows: &[Source], legs: usize) {
    let mut ns = [[0u64; 7]; 2];
    for sample in 0..8 {
        for index in [sample % 2, 1 - sample % 2] {
            let begin = Instant::now();
            if index == 0 {
                drop(black_box(Flat::new(black_box(rows), checks::GEN)))
            } else {
                drop(black_box(
                    Bank::cook(black_box(rows), checks::GEN, legs).unwrap(),
                ))
            }
            let elapsed = begin.elapsed().as_nanos() as u64;
            if sample != 0 {
                ns[index][sample - 1] = elapsed;
            }
        }
    }
    for (label, values) in ["flat", "packed"].into_iter().zip(ns) {
        let mut sorted = values;
        sorted.sort_unstable();
        println!(
            "    build {label} median_ns={} samples_ns={values:?}",
            sorted[3]
        );
    }
}
