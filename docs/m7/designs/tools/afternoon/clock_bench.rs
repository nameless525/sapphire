//! Optional single-threaded comparisons. Every solve starts with empty tables.
use super::*;
use std::hint::black_box;
use std::time::Instant;

const METHODS: [(&str, Method); 4] = [
    ("sorted", Method::Sorted),
    ("flat", Method::Flat),
    ("indexed", Method::Indexed),
    ("boxes", Method::Boxes),
];

// Independent pair control. Sort each surviving pair's events by earlier
// launch and cover new lags until no event remains. A point update only at
// the start of each interval suffices because a final prefix max follows.
pub(super) fn sorted(sweep: &mut Sweep, a: &[Row], b: &[Row]) -> Result<()> {
    let mut steps = [(0u32, 0usize); WIDTH];
    let mut stop = sweep.rises.len();
    for x in a {
        'pair: for y in b {
            sweep.work.pairs += 1;
            sweep.work.charged += sweep.k;
            if sweep.work.charged > sweep.budget {
                return Err(LIMIT);
            }
            let known = sweep.rises[0];
            let mut lag = 0;
            let mut n = 0;
            for i in 0..sweep.k {
                let gap = x.tick[i].abs_diff(y.tick[i]) as usize;
                if gap <= lag {
                    continue;
                }
                let base = x.tick[i].min(y.tick[i]);
                if known != EMPTY && base <= known.0 {
                    if gap >= stop {
                        continue 'pair;
                    }
                    lag = gap;
                } else {
                    steps[n] = (base, gap);
                    n += 1;
                }
            }
            let ids = Reverse([x.id, y.id]);
            steps[..n].sort_unstable_by_key(|&(base, _)| base);
            for &(base, gap) in &steps[..n] {
                if gap > lag {
                    sweep.rises[lag] = sweep.rises[lag].max((base, ids));
                    if gap >= stop {
                        continue 'pair;
                    }
                    lag = gap;
                }
            }
            sweep.rises[lag] = (INF, ids);
            stop = lag;
            if stop == 0 {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn consume(rows: &[Score]) -> u64 {
    rows.iter().fold(0u64, |sum, &(base, Reverse([x, y]))| {
        sum.wrapping_mul(31)
            .wrapping_add(u64::from(base) + 3 * u64::from(x) + 5 * u64::from(y))
    })
}

pub(super) fn time(name: &str, case: &Case) -> Result<()> {
    let (reference, _) = solve(case, Method::Boxes, WORK)?;
    let [a, b] = &case.sides;
    let product = a.len() as u64 * b.len() as u64;
    let repeats = if product < 8192 && case.lags <= 4096 {
        32
    } else {
        1
    };
    println!(
        "{name} k={} n0={} n1={} lags={} input_bytes={} repeats={repeats}",
        case.k,
        a.len(),
        b.len(),
        case.lags,
        bytes(a) + bytes(b)
    );
    let mut enabled = [true; METHODS.len()];
    let mut samples = [[0u128; 9]; METHODS.len()];
    for pass in 0..=9 {
        'method: for shift in 0..METHODS.len() {
            let lane = (shift + pass) % METHODS.len();
            if !enabled[lane] {
                continue;
            }
            let (label, method) = METHODS[lane];
            // Unless an identical opposite history exists, each control
            // must spend at least one full scan per opposite pair.
            if !matches!(method, Method::Boxes)
                && reference[0].0 != INF
                && product * case.k as u64 > WORK as u64
            {
                println!("  {label} skipped ({LIMIT})");
                enabled[lane] = false;
                continue;
            }
            let mut ns = 0;
            for repeat in 0..repeats {
                let start = Instant::now();
                let (rows, work) = match black_box(solve(black_box(case), method, WORK)) {
                    Err(LIMIT) if pass == 0 && repeat == 0 && !matches!(method, Method::Boxes) => {
                        println!("  {label} skipped ({LIMIT})");
                        enabled[lane] = false;
                        continue 'method;
                    }
                    other => other?,
                };
                black_box(consume(&rows));
                ns += start.elapsed().as_nanos();
                assert_eq!(reference, rows);
                if pass == 0 && repeat == 0 {
                    println!(
                        "  {label} bytes={} box_pairs={} pairs={} charged={}",
                        work.bytes, work.boxes, work.pairs, work.charged
                    );
                }
            }
            if pass > 0 {
                samples[lane][pass - 1] = ns / repeats;
            }
        }
    }
    for (i, (label, _)) in METHODS.iter().enumerate() {
        if enabled[i] {
            samples[i].sort_unstable();
            let times = &samples[i];
            println!(
                "  {label} min/median/max ns {}/{}/{}",
                times[0], times[4], times[8]
            );
        }
    }
    Ok(())
}

pub(super) fn diagonal(n: usize) -> Result<Case> {
    // Successive rows differ by three on every coordinate. The last two
    // give base 3(n-2) for L=0..2. The first two tie forever from L=3.
    let mut sides = [reserve(n / 2)?, reserve(n / 2)?];
    for i in 0..n {
        let mut tick = [0; WIDTH];
        for (j, t) in tick[..4].iter_mut().enumerate() {
            *t = 3 * i as u32 + 1024 * j as u32;
        }
        sides[i % 2].push(Row {
            id: i as u32 + 1,
            tick,
        });
    }
    Ok(Case {
        k: 4,
        lags: 512,
        sides,
    })
}

fn cloud(n: usize, k: usize, single: bool) -> Result<Case> {
    let n0 = if single { 1 } else { n / 2 };
    let mut sides = [reserve(n0)?, reserve(n - n0)?];
    let mut seed = 0x13579bdfu32;
    for i in 0..n {
        let mut tick = [0; WIDTH];
        for t in &mut tick[..k] {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *t = seed >> 22;
        }
        let side = if single { usize::from(i != 0) } else { i % 2 };
        sides[side].push(Row {
            id: i as u32 + 1,
            tick,
        });
    }
    Ok(Case {
        k,
        lags: 512,
        sides,
    })
}

pub(super) fn sweep() -> Result<()> {
    time("diagonal", &diagonal(4096)?)?;
    time("cloud", &cloud(4096, 4, false)?)?;
    time("wide", &cloud(1024, 16, false)?)?;
    time("one", &cloud(4096, 4, true)?)?;
    time("long", &diagonal(65536)?)
}
