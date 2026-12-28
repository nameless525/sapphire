//! Differential controls. None of the scalar queues use marginal thresholds.

use super::{Carrier, Fault, Span, PEAK, SPANS, UNITS};

fn direct(stock: &mut u64, cap: u64, spill: bool, count: u64) -> u64 {
    if spill {
        let take = count.min(cap - *stock);
        *stock += take;
        take
    } else {
        let take = count.min(*stock);
        *stock -= take;
        take
    }
}

fn compare(units: &Carrier<u32>, runs: &Carrier<u64>, consumed: u64) {
    let edges = &runs.ends[..runs.n];
    assert_eq!(units.n, runs.n);
    assert!(edges
        .iter()
        .copied()
        .eq(units.ends[..units.n].iter().copied().map(u64::from)));
    assert!(edges.last() != Some(&0) && edges.windows(2).all(|e| e[0] > e[1]));
    assert!(edges.iter().sum::<u64>() <= consumed);
}

#[cfg_attr(test, test)]
fn all_words() {
    // Every shorter history appears as a prefix. k=15 includes even the
    // widest reachable finite threshold. Also compare every maximal run.
    const N: usize = 15;
    for word in 0..1u32 << N {
        let mut a = [0u32; 5];
        let mut b = [0u64; 5];
        let mut units = Carrier::new(&mut a);
        let mut runs = Carrier::new(&mut b);
        let mut stocks = [0u64; N + 1];
        let mut i = 0;
        while i < N {
            let spill = (word >> i) & 1 == 1;
            let start = i;
            let mut expected = [None; N];
            while i < N && ((word >> i) & 1 == 1) == spill {
                let j = units.unit(spill).unwrap();
                expected[i - start] = j;
                for (k, stock) in stocks.iter_mut().enumerate() {
                    let k = k as u64;
                    let taken = direct(stock, k, spill, 1);
                    assert_eq!(taken == 1, j.is_some_and(|p| p <= k));
                    assert_eq!(units.stock(k), *stock);
                }
                i += 1;
            }
            let mut out = [Span::default(); 3];
            let size = runs.batch(spill, (i - start) as u64, &mut out).unwrap();
            let mut actual = [None; N];
            let mut offset = 0;
            for (p, span) in out[..size].iter().enumerate() {
                assert_eq!(span.offset, offset as u64);
                assert!(span.first > 0 && span.first <= span.last);
                assert!(p == 0 || out[p - 1].last + 1 < span.first);
                for j in span.first..=span.last {
                    actual[offset] = Some(j);
                    offset += 1;
                }
            }
            assert_eq!(actual, expected);
            compare(&units, &runs, i as u64);
        }
    }
}

#[cfg_attr(test, test)]
fn morning_then_return() {
    const EXTRA: [u64; 12] = [0, 1, 2, 3, 4, 9, 31, 62, 100, 511, 1024, 65535];
    let mut seed = 0x3141_5926u32;
    for (base, opening) in [(0, 0), (3, 2), (61, 61)] {
        let mut stocks = [opening; EXTRA.len()];
        let mut rack = opening;
        let mut u = [0u32; PEAK];
        let mut b = [0u64; PEAK];
        let mut units = Carrier::new(&mut u);
        let mut batches = Carrier::new(&mut b);
        let mut out = [Span::default(); SPANS];
        let mut total = 0;
        for _ in 0..8192 {
            for spill in [false, true] {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let count = u64::from(seed % 61);
                let served = direct(&mut rack, base, spill, count);
                let residual = count - served;
                total += residual;
                for _ in 0..residual {
                    units.unit(spill).unwrap();
                }
                let size = batches.batch(spill, residual, &mut out).unwrap();
                compare(&units, &batches, total);
                for (k, q) in EXTRA.into_iter().zip(&mut stocks) {
                    let got = direct(q, base + k, spill, count);
                    let extra: u64 = out[..size].iter().map(|s| s.accepted(k)).sum();
                    assert_eq!(got, served + extra);
                    assert_eq!(*q, rack + batches.stock(k));
                }
            }
        }
    }
}

pub(super) fn staircase() -> impl Iterator<Item = (bool, usize)> {
    (1..=PEAK)
        .rev()
        .map(|n| (n % 2 == 1, n))
        .chain([(false, UNITS - PEAK * (PEAK + 1) / 2)])
}

#[cfg_attr(test, test)]
fn tight_bound() {
    let mut u = [0u32; PEAK];
    let mut b = [0u64; PEAK];
    let mut units = Carrier::new(&mut u);
    let mut batches = Carrier::new(&mut b);
    let mut out = [Span::default(); SPANS];
    let mut events = 0;
    let mut written = 0;
    let mut stocks = [0; 9];
    for (i, (spill, count)) in staircase().enumerate() {
        if i == PEAK {
            assert_eq!(events, 998991);
            assert_eq!(units.n, PEAK);
            assert_eq!(
                units.ends.iter().copied().map(u64::from).sum::<u64>(),
                events
            );
            // A one-short output must not consume even the first boundary.
            let before = out;
            assert_eq!(
                batches.batch(spill, count as u64, &mut out[1..]),
                Err(Fault::Output)
            );
            assert_eq!(out, before);
            compare(&units, &batches, events);
        }
        let size = batches.batch(spill, count as u64, &mut out).unwrap();
        written += size;
        if i < PEAK {
            assert_eq!(size, 1);
            assert_eq!(
                out[0],
                Span {
                    offset: 0,
                    first: 1,
                    last: count as u64
                }
            );
        } else {
            assert_eq!(size, SPANS);
            for (p, s) in out[..size].iter().enumerate() {
                let j = p as u64 * 2 + 1;
                assert_eq!(
                    *s,
                    Span {
                        offset: p as u64,
                        first: j,
                        last: j
                    }
                );
            }
            assert_eq!(count - size, 302);
        }
        for offset in 0..count {
            let threshold = units.unit(spill).unwrap();
            let j = if i == PEAK {
                2 * offset + 1
            } else {
                offset + 1
            };
            assert_eq!(threshold, (j <= PEAK).then_some(j as u64));
            for (k, q) in [0, 1, 2, 63, 707, 1412, 1413, 1414, 1000000]
                .into_iter()
                .zip(&mut stocks)
            {
                assert_eq!(
                    direct(q, k, spill, 1) == 1,
                    threshold.is_some_and(|t| t <= k)
                );
            }
            events += 1;
        }
        compare(&units, &batches, events);
        assert!(2 * written < 3 * (i + 1));
    }
    assert_eq!(events, UNITS as u64);
    assert_eq!(written, 2120);
    assert_eq!(units.n, 0);
}

#[cfg_attr(test, test)]
fn short_and_wide() {
    let mut small = [0u32; 2];
    let mut s = Carrier::new(&mut small);
    let mut out = [Span::default(); 2];
    s.batch(true, 3, &mut out).unwrap();
    s.batch(false, 2, &mut out).unwrap();
    let before = out;
    assert_eq!(s.unit(true), Err(Fault::Workspace));
    assert_eq!(s.batch(true, 1, &mut out), Err(Fault::Workspace));
    assert_eq!(s.n, 2);
    assert_eq!(s.ends, &[3, 2]);
    assert_eq!(out, before);
    assert_eq!(s.batch(false, 1, &mut out), Ok(1));
    assert_eq!(s.batch(true, u32::MAX as u64, &mut out), Ok(1));
    assert_eq!(s.unit(true), Err(Fault::Position));
    assert_eq!(s.stock(u64::MAX), u32::MAX as u64);

    let mut wide = [0u64; 2];
    let mut s = Carrier::new(&mut wide);
    const M: u64 = u64::MAX;
    assert_eq!(s.batch(false, M, &mut []), Ok(0));
    assert_eq!(s.batch(true, M, &mut out), Ok(1));
    assert_eq!(out[0].accepted(M), M);
    assert_eq!(s.stock(M), M);
    assert_eq!(s.unit(true), Err(Fault::Position));
    assert_eq!(s.batch(false, M - 1, &mut out), Ok(1));
    let before = out;
    // Only the last requested bit is out of domain. Retry exactly to M.
    assert_eq!(s.batch(true, M, &mut out), Err(Fault::Position));
    assert_eq!(s.batch(true, 0, &mut []), Ok(0));
    assert_eq!(s.ends, &[M, M - 1]);
    assert_eq!(s.n, 2);
    assert_eq!(out, before);
    assert_eq!(s.batch(true, M - 1, &mut out), Ok(1));
    assert_eq!(s.batch(false, M, &mut out), Ok(1));
    assert_eq!(s.n, 0);
    s.batch(true, M - 10, &mut out).unwrap();
    s.batch(false, M - 20, &mut out).unwrap();
    assert_eq!(s.batch(true, M - 15, &mut out), Ok(2));
    assert_eq!(
        out[1],
        Span {
            offset: M - 20,
            first: M - 9,
            last: M - 5
        }
    );
    assert_eq!(s.stock(M), M - 5);
}

pub(super) fn check() {
    all_words();
    morning_then_return();
    tight_bound();
    short_and_wide();
    let scratch = std::mem::size_of::<[u32; PEAK]>();
    println!("capacity ok units={UNITS} peak={PEAK} scratch={scratch}");
}
