//! Offline only. Recover the exhaustive unrounded winner without scoring
//! every eligible reference in f64. Access to retained source rows is charged
//! separately from the i7 search. A clipped source voids this proof.
use super::*;

fn exact(r: &Source, probe: &Probe) -> (f64, Key) {
    let mut s = f64::from(r.penalty)
        + if probe.q.active == Some(r.key.0) {
            0.
        } else {
            18.
        };
    for (v, q) in r.weighted.iter().zip(probe.original) {
        let d = v - q;
        s += d * d;
    }
    (s, r.key)
}

#[test]
fn weighted_rerank() {
    for legs in [4, 6, 8, 12] {
        let rows = gait::generate(legs, 18000, 0);
        let bank = Bank::cook(&rows, GEN, legs).unwrap();
        let cur = verify_rows(&rows, &bank, false); // also verifies no clipping
        let held = gait::generate(legs, 18000, 9);
        let mut reference: Vec<_> = rows.iter().collect();
        reference.sort_unstable_by_key(|r| r.key);
        let lookup = |k| reference[reference.binary_search_by_key(&k, |r| r.key).unwrap()];
        for wide in [false, true] {
            let mut nonempty = 0;
            let mut changed = 0;
            let mut eligible = 0;
            let mut retained = 0;
            let mut peak = 0;
            let mut proved = 0;
            for p in held_out(&rows, &held, &cur, if wide { 128 } else { 512 }, wide) {
                let q = &p.q;
                let want = oracle(&rows, p);
                let seed = bank.search(q, &mut Work::default());
                assert_eq!(seed.map(|h| h.0), want.nearest);
                let Some(((_, key), _)) = seed else {
                    assert_eq!(want.raw, None);
                    continue;
                };
                let mut best = exact(lookup(key), &p);
                let mut limit = (best.0 * 65536.).ceil() as i64 + 2;
                let mut candidates = 1;
                let mut count = 0;
                let intervals = p.original.map(|v| {
                    assert!(v.abs() < 128.);
                    ((v * 256.).floor() as i64, (v * 256.).ceil() as i64)
                });
                for c in &bank.clips {
                    if !bank.compatible(c, q) {
                        continue;
                    }
                    for li in c.first..c.end {
                        let l = &bank.leaves[li as usize];
                        for lane in 0..l.n as usize {
                            let i = l.first as usize + lane;
                            let Some(cost) = bank.penalty(c, i, q) else {
                                continue;
                            };
                            count += 1;
                            let k = bank.key(c, i);
                            if k == key {
                                continue;
                            }
                            let f = decode::unpack(&l.bb, bank.bytes(l, lane)).unwrap();
                            let mut lower = i64::from(cost) << 16;
                            for (v, (lo, hi)) in f.into_iter().zip(intervals) {
                                let x = i64::from(v) * 256;
                                let d = 0.max(x - 128 - hi).max(lo - x - 128);
                                lower += d * d;
                            }
                            if lower > limit {
                                continue;
                            }
                            candidates += 1;
                            let rival = exact(lookup(k), &p);
                            if rival < best {
                                best = rival;
                                limit = (best.0 * 65536.).ceil() as i64 + 2;
                            }
                        }
                    }
                }
                assert_eq!(count, want.eligible);
                assert_eq!(Some(best), want.raw);
                changed += usize::from(best.1 != key);
                nonempty += 1;
                proved += usize::from(candidates == 1);
                eligible += count;
                peak = peak.max(candidates);
                retained += candidates;
            }
            assert!(changed > 0 && proved > 0 && retained < eligible);
            println!("legs={legs} wide={wide} nonempty={nonempty} changed={changed} seed_only={proved} eligible={eligible} scored={retained} peak={peak}");
        }
    }
}
