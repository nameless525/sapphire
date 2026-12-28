//! Compare a fresh solve to preparing, retaining and checking a payment proof.
//! These timings exclude witness verification, Hall compilation and enactment.
#![forbid(unsafe_code)]
mod council;
use council::{prepare, recommend, verify, Outcome, Payments};
use std::hint::black_box;
use std::time::Instant;

const N: usize = 128;
const REPEAT: usize = 32;
const ROUNDS: usize = 20;
type Row = (u8, i8, i8);
struct Case {
    allowed: (u64, u64),
    rows: Vec<Row>,
    certificate: Payments,
    expected: Outcome,
}

fn build(shape: &str) -> Vec<Case> {
    let mut seed = 404u32;
    let mut byte = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    };
    (0..N)
        .map(|i| {
            let mut allowed = (u64::MAX, u64::MAX);
            let mut rows = Vec::new();
            match shape {
                "alley" => {
                    allowed.0 = 0xaaaa_0000_aaaa_0000;
                    allowed.1 = if i & 1 == 0 { 0 } else { allowed.0 };
                    let cost = if i & 2 != 0 { 2 } else { 4 };
                    rows.extend([(17, 5 - cost, 3 - cost), (19, 2, 2), (3, 2, 1)]);
                }
                "scattered" | "clustered" | "positive" => {
                    for _ in 0..12 {
                        let x = byte() & if shape == "clustered" { 3 } else { 63 };
                        let sign = if shape == "positive" { 0 } else { 63 };
                        rows.push((x, (byte() % 127) as i8 - sign, (byte() % 127) as i8 - sign));
                    }
                }
                "balanced" | "disjoint" => {
                    for j in 0..12 {
                        let v = (1 + (i + j) % 127) as i8;
                        // Standing requires this season, never the reverse.
                        rows.push(if shape == "balanced" {
                            (0, -v, v)
                        } else {
                            (0, v, -v)
                        });
                    }
                }
                "antichain" | "one-edge" => {
                    // Equal cardinality, distinct profiles, no common bit.
                    for (j, x) in (0..64u8)
                        .filter(|x| x.count_ones() == 2)
                        .take(12)
                        .enumerate()
                    {
                        let v = (1 + (i + j) % 127) as i8;
                        rows.push(if j < 6 {
                            (x, v, v)
                        } else if j == 6 && shape == "one-edge" {
                            (3, 0, -v)
                        } else {
                            (x, -v, -v)
                        });
                    }
                }
                _ => unreachable!(),
            }
            let mut certificate = [0; 144];
            let expected = prepare(allowed, &rows, &mut certificate).unwrap();
            assert_eq!(recommend(allowed, &rows), Some(expected));
            assert_eq!(verify(allowed, &rows, &certificate), Some(expected));
            Case {
                allowed,
                rows,
                certificate,
                expected,
            }
        })
        .collect()
}

#[inline(never)]
fn sample<const MODE: usize>(
    cases: &[Case],
    out: &mut [Option<Outcome>],
    receipts: &mut [Payments],
) -> u128 {
    let t = Instant::now();
    for (packet, scratch) in out.chunks_exact_mut(N).zip(receipts.chunks_exact_mut(N)) {
        for ((dst, cert), case) in packet.iter_mut().zip(scratch).zip(cases) {
            let allowed = black_box(case.allowed);
            let rows = black_box(&case.rows);
            *dst = match MODE {
                0 => recommend(allowed, rows),
                1 => prepare(allowed, rows, cert),
                2 => verify(allowed, rows, black_box(&case.certificate)),
                _ => council::unseeded(allowed, rows),
            };
        }
    }
    let elapsed = t.elapsed().as_nanos();
    for (i, answer) in out.iter().enumerate() {
        assert_eq!(*answer, Some(cases[i % N].expected));
        if MODE == 1 {
            assert_eq!(receipts[i], cases[i % N].certificate);
        }
    }
    elapsed
}

fn main() {
    println!(
        "ns per slate, median and p95 of {ROUNDS} batches of {} queries",
        N * REPEAT
    );
    println!("shape      direct   prepare   verify   unseeded   verify < direct");
    let mut out = vec![None; N * REPEAT];
    let mut receipts = vec![[0; 144]; N * REPEAT];
    for name in [
        "alley",
        "positive",
        "scattered",
        "clustered",
        "balanced",
        "disjoint",
        "antichain",
        "one-edge",
    ] {
        let cases = build(name);
        let mut times = [[0u128; ROUNDS]; 4];
        for i in 0..=ROUNDS {
            for j in 0..4 {
                let mode = (i + j) % 4;
                let elapsed = match mode {
                    0 => sample::<0>(&cases, &mut out, &mut receipts),
                    1 => sample::<1>(&cases, &mut out, &mut receipts),
                    2 => sample::<2>(&cases, &mut out, &mut receipts),
                    _ => sample::<3>(&cases, &mut out, &mut receipts),
                };
                if i > 0 {
                    times[mode][i - 1] = elapsed;
                }
            }
        }
        let wins = (0..ROUNDS).filter(|&i| times[2][i] < times[0][i]).count();
        print!("{name:10}");
        for mut row in times {
            row.sort_unstable();
            let ns = |i: usize| row[i] as f64 / (N * REPEAT) as f64;
            let median = (ns(ROUNDS / 2 - 1) + ns(ROUNDS / 2)) / 2.0;
            print!(" {median:6.2}/{:6.2}", ns(ROUNDS * 95 / 100 - 1));
        }
        println!("  {wins}/{ROUNDS}");
    }
}
