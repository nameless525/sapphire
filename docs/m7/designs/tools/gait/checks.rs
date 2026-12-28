//! Independent source controls. Temporary cursor lookup, source clips and
//! f64 reference rows exist only in this offline fixture, never in the Bank.
use super::*;
#[cfg(not(test))]
use flat::Flat;

pub(super) const GEN: u64 = 0xab1e_0012;
#[derive(Clone, Copy)]
pub(super) struct Probe {
    pub q: Query,
    pub original: [f64; 24],
}
#[derive(Default)]
struct Oracle {
    nearest: Option<Hit>,
    raw: Option<(f64, Key)>,
    feet_only: Option<Hit>,
    eligible: usize,
}

fn oracle(rows: &[Source], pr: Probe) -> Oracle {
    let q = pr.q;
    let mut out = Oracle::default();
    if q.generation != GEN || q.features.iter().any(|&x| !(-64..=63).contains(&x)) {
        return out;
    }
    for r in rows {
        let p = r.predicate;
        if !p.valid
            || p.sets & q.mask == 0
            || p.lead & q.lead == 0
            || p.stance & q.stance == 0
            || p.support & q.care != q.required & q.care
            || q.tags.style & r.tags.style == 0
            || q.tags.rig != r.tags.rig
            || q.tags.direction & r.tags.direction == 0
            || q.tags.load & r.tags.load == 0
            || q.only.is_some_and(|key| key != r.key)
        {
            continue;
        }
        out.eligible += 1;
        let mut score = i64::from(r.penalty) + if q.active == Some(r.key.0) { 0 } else { 18 };
        let mut raw = score as f64;
        for i in 0..24 {
            let d = i64::from(r.features[i]) - i64::from(q.features[i]);
            score += d * d;
            let e = r.weighted[i] - pr.original[i];
            raw += e * e;
            if i == 15 {
                let feet = (score as i32, r.key);
                if out.feet_only.is_none_or(|v| feet < v) {
                    out.feet_only = Some(feet)
                }
            }
        }
        let hit = (i32::try_from(score).unwrap(), r.key);
        if out.nearest.is_none_or(|v| hit < v) {
            out.nearest = Some(hit)
        }
        if out.raw.is_none_or(|v| (raw, r.key) < v) {
            out.raw = Some((raw, r.key))
        }
    }
    out
}

pub(super) fn broad(r: &Source) -> Query {
    Query {
        generation: GEN,
        features: r.features,
        mask: u64::MAX,
        tags: Tag {
            rig: r.tags.rig,
            style: 255,
            load: 255,
            direction: 255,
        },
        required: 0,
        care: 0,
        lead: 255,
        stance: 255,
        active: None,
        continuation: None,
        cursor: None,
        only: None,
    }
}

pub(super) fn verify_rows(rows: &[Source], bank: &Bank, report: bool) -> Vec<Cursor> {
    let mut sorted: Vec<_> = (0..rows.len()).collect();
    sorted.sort_unstable_by_key(|&i| rows[i].key);
    let mut out = vec![None; rows.len()];
    let mut clipped = 0;
    let mut max_mm = 0f64;
    let mut support_over = 0;
    let mut worst_cost = 0;
    for rank in 0..bank.h.n_clips as usize {
        let c = &bank.clips[rank];
        for li in c.first..c.end {
            let l = &bank.leaves[li as usize];
            for lane in 0..l.n as usize {
                let i = l.first as usize + lane;
                let key = bank.key(c, i);
                let ix = sorted[sorted.binary_search_by_key(&key, |&v| rows[v].key).unwrap()];
                let r = &rows[ix];
                let bytes = bank.bytes(l, lane);
                let recovered = decode::unpack(&l.bb, bytes).unwrap();
                assert_eq!(recovered, r.features);
                let other = &rows[(ix * 119 + 17) % rows.len()].features;
                let exact: i32 = (0..24)
                    .map(|j| (i32::from(other[j]) - i32::from(r.features[j])).pow(2))
                    .sum();
                let actual = decode::Plan::new(&l.bb, other).score(bytes);
                let lower = decode::bound(&l.bb, other);
                assert_eq!(actual, exact);
                assert!(decode::split_bound(c, other) <= exact);
                assert!(lower <= exact && decode::bound(&c.bb, other) <= lower);
                assert_ne!(l.present & (1 << (bank.meta[i][2] >> 2)), 0);
                let mut q = broad(r);
                q.active = Some(key.0);
                assert_eq!(
                    bank.penalty(c, i, &q),
                    r.predicate.valid.then_some(r.penalty as i32)
                );
                assert_eq!(r.tags, c.tags);
                let [set, a, b, lead, stance] =
                    bank.predicates[c.pred0 as usize + (bank.meta[i][2] >> 2) as usize];
                let support = u16::from_le_bytes([a, b & 127]);
                assert_eq!(bank.sets[set as usize], r.predicate.sets);
                assert_eq!(
                    (support, lead, stance, b >= 128),
                    (
                        r.predicate.support,
                        r.predicate.lead,
                        r.predicate.stance,
                        r.predicate.valid
                    )
                );
                assert!(out[ix]
                    .replace(Cursor {
                        generation: GEN,
                        rank: rank as u8,
                        leaf: li,
                        lane: lane as u8,
                        key
                    })
                    .is_none());
                for (j, &v) in recovered.iter().enumerate() {
                    let error = (f64::from(v) - r.weighted[j]).abs();
                    if error > 0.5 {
                        clipped += 1
                    }
                    if j < (bank.h.legs as usize).min(8)
                        && support & (1 << gait::endpoint(bank.h.legs as usize, j)) != 0
                    {
                        // Forward-position quantization at one metre measured leg
                        // length, not final foot slide or a skinning measurement.
                        let err = 1000. * error / 64.;
                        max_mm = max_mm.max(err);
                        support_over += usize::from(err > 5.);
                    }
                }
                worst_cost = worst_cost.max(actual);
            }
        }
    }
    assert_eq!(clipped, 0);
    if report {
        println!("  rows={} clipped={} max_stance_axis_mm={max_mm:.5} stance_axis_over_5mm={support_over} largest_checked_d2={worst_cost}",rows.len(),clipped);
    }
    out.into_iter().map(Option::unwrap).collect()
}

fn held_out(
    rows: &[Source],
    trial: &[Source],
    cur: &[Cursor],
    count: usize,
    wide: bool,
) -> Vec<Probe> {
    (0..count)
        .map(|k| {
            let i = (k * 127 + 13) % rows.len();
            let r = &trial[i];
            let mut q = broad(r);
            if !wide {
                // Match all support bits even on the twelve-leg bank. Keep other clips
                // open. Never replace the live predicates by the source key.
                q.mask = r.predicate.sets & 15;
                q.tags.style = r.tags.style;
                if k % 4 == 0 {
                    q.tags.load = r.tags.load
                }
                if k % 3 == 1 {
                    q.tags.direction = r.tags.direction
                }
                q.stance = r.predicate.stance;
                q.lead = if k % 3 == 2 { 255 } else { r.predicate.lead };
                q.required = r.predicate.support;
                q.care = (1 << r.tags.rig) - 1;
                if k % 5 != 0 {
                    q.active = Some(rows[i].key.0);
                }
                if k % 2 == 0 {
                    q.cursor = Some(cur[i]);
                    q.continuation = Some(rows[i].key);
                }
            }
            Probe {
                q,
                original: r.weighted,
            }
        })
        .collect()
}

#[cfg(not(test))]
struct Trial<'a> {
    source: &'a [Source],
    bank: &'a Bank,
    flat: &'a Flat,
    report: bool,
    bench: bool,
}

#[cfg(not(test))]
impl Trial<'_> {
    fn compare(&self, name: &str, probes: &[Probe]) {
        let mut w = Work::default();
        let mut plain = Work::default();
        let (mut changed, mut dropped, mut empty, mut eligible) = (0, 0, 0, 0);
        let mut peak = 0;
        let n = probes.len() as f64;
        let mut expected = Vec::with_capacity(probes.len());
        for p in probes {
            let prior = w.scored;
            let got = self.bank.search(&p.q, &mut w);
            let want = oracle(self.source, *p);
            assert_eq!(got.map(|v| v.0), want.nearest, "{:?}", p.q);
            assert_eq!(self.flat.search(&p.q), want.nearest);
            assert_eq!(self.bank.visit::<false>(&p.q, &mut plain), got);
            expected.push(want.nearest);
            if let Some((_, key)) = want.nearest {
                changed += usize::from(key != want.raw.unwrap().1);
                dropped += usize::from(key != want.feet_only.unwrap().1);
            } else {
                empty += 1
            }
            peak = peak.max(w.scored - prior);
            eligible += want.eligible;
        }
        if self.report {
            println!("  {name} n={} empty={empty} changed_vs_raw={changed} changed_vs_feet={dropped} eligible={eligible} filtered={} scored={} peak={peak} seeded={} boxes_only_scored={} leaves/q={:.2} opened/q={:.2}",probes.len(),w.filtered,w.scored,w.seed,plain.scored,w.leaves as f64/n,w.opened as f64/n);
        }
        if self.bench {
            bench::paired(self.flat, self.bank, probes, &expected)
        }
    }
}

pub(super) fn one(rows: &[Source], bank: &Bank, q: Query) -> Option<Hit> {
    let got = bank.search(&q, &mut Work::default()).map(|v| v.0);
    let p = Probe {
        q,
        original: q.features.map(f64::from),
    };
    assert_eq!(got, oracle(rows, p).nearest);
    got
}

pub(super) fn cursor_controls(rows: &[Source], bank: &Bank, cur: &[Cursor]) {
    let i = rows.iter().position(|r| r.predicate.valid).unwrap();
    let mut q = broad(&rows[i]);
    q.only = Some(rows[i].key);
    q.continuation = q.only;
    q.active = Some(rows[i].key.0);
    let mut checked = 0;
    for c in [
        cur[i],
        Cursor {
            generation: 0,
            ..cur[i]
        },
        Cursor {
            rank: 255,
            ..cur[i]
        },
        Cursor {
            leaf: u16::MAX,
            ..cur[i]
        },
        Cursor {
            lane: 255,
            ..cur[i]
        },
        Cursor {
            key: rows[i + 1].key,
            ..cur[i]
        },
    ] {
        q.cursor = Some(c);
        let mut w = Work::default();
        let hit = bank.search(&q, &mut w).unwrap();
        assert_eq!(hit.0, (rows[i].penalty as i32, rows[i].key));
        assert_eq!(w.scored, 1);
        assert_eq!(w.seed, u64::from(c == cur[i]));
        checked += 1;
    }
    q.cursor = Some(cur[i]);
    assert!(one(rows, bank, Query { mask: 0, ..q }).is_none());
    assert!(one(rows, bank, Query { generation: 0, ..q }).is_none());
    assert!(one(
        rows,
        bank,
        Query {
            care: 1,
            required: rows[i].predicate.support ^ 1,
            ..q
        }
    )
    .is_none());
    assert!(one(
        rows,
        bank,
        Query {
            lead: !rows[i].predicate.lead,
            ..q
        }
    )
    .is_none());
    assert!(one(
        rows,
        bank,
        Query {
            mask: !rows[i].predicate.sets,
            ..q
        }
    )
    .is_none());
    assert!(one(
        rows,
        bank,
        Query {
            tags: Tag { rig: 99, ..q.tags },
            ..q
        }
    )
    .is_none());
    assert!(one(
        rows,
        bank,
        Query {
            features: [-65; 24],
            ..q
        }
    )
    .is_none());
    assert!(one(
        rows,
        bank,
        Query {
            only: Some(rows[0].key),
            ..q
        }
    )
    .is_none());
    assert_eq!(
        one(rows, bank, Query { active: None, ..q }).unwrap().0,
        i32::from(rows[i].penalty) + 18
    );
    assert_eq!(checked, 6);
}

pub(super) fn next(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *seed
}

#[cfg(not(test))]
fn adverse(mut rows: Vec<Source>, report: bool, bench: bool) {
    let mut seed = 425083129u64;
    for r in &mut rows {
        r.features = std::array::from_fn(|_| if (next(&mut seed) >> 63) != 0 { 1 } else { -1 });
        r.weighted = r.features.map(f64::from);
        r.predicate.valid = true;
        r.penalty = 0;
    }
    let bank = Bank::cook(&rows, GEN, 8).unwrap();
    let q = Query {
        features: [0; 24],
        ..broad(&rows[0])
    };
    let mut w = Work::default();
    let hit = bank.visit::<false>(&q, &mut w).unwrap();
    assert_eq!(hit.0, (42, rows.iter().map(|r| r.key).min().unwrap()));
    assert_eq!(w.scored, 18000);
    let mut w = Work::default();
    assert_eq!(bank.search(&q, &mut w), Some(hit));
    assert!(w.scored <= 300);
    let flat = Flat::new(&rows, GEN);
    let trial = Trial {
        source: &rows,
        bank: &bank,
        flat: &flat,
        report,
        bench,
    };
    trial.compare(
        "shell",
        &[Probe {
            q,
            original: [0.; 24],
        }; 32],
    );
    for r in &mut rows {
        r.features = std::array::from_fn(|_| ((next(&mut seed) >> 57) as i8) - 64)
    }
    assert_eq!(Bank::cook(&rows, GEN, 8).err(), Some("byte capacity"));
}

pub(super) fn boundary_checks() {
    let mut r = gait::generate(8, 600, 0)[3];
    r.key = (u64::MAX, u32::MAX);
    r.predicate.valid = true;
    r.penalty = 0;
    r.features = [-64; 24];
    r.weighted = r.features.map(f64::from);
    let mut rows = [r; 3];
    rows[1].key = (u64::MAX - 2, u32::MAX);
    rows[2].key = (u64::MAX - 2, u32::MAX - 32767);
    for _ in 0..3 {
        let bank = Bank::cook(&rows, GEN, 8).unwrap();
        let q = Query {
            features: [63; 24],
            ..broad(&r)
        };
        assert_eq!(
            one(&rows, &bank, q),
            Some((24 * 127 * 127 + 18, (u64::MAX - 2, u32::MAX - 32767)))
        );
        assert_eq!(
            one(
                &rows,
                &bank,
                Query {
                    active: Some(r.key.0),
                    ..q
                }
            ),
            Some((24 * 127 * 127, r.key))
        );
        rows.rotate_left(1);
    }
    rows[0].features[23] = 63;
    let bank = Bank::cook(&rows, GEN, 8).unwrap();
    assert_eq!(one(&rows, &bank, broad(&rows[0])), Some((18, r.key)));
    let err = |rr: &[Source]| Bank::cook(rr, GEN, 8).err().unwrap();
    assert_eq!(err(&[r, r]), "duplicate key");
    assert_eq!(
        err(&[
            r,
            Source {
                key: (r.key.0, u32::MAX - 32768),
                ..r
            }
        ]),
        "tick span"
    );
    assert_eq!(
        err(&[Source {
            features: [64; 24],
            ..r
        }]),
        "i7 range"
    );
    assert_eq!(err(&[Source { penalty: 36, ..r }]), "penalty");
    assert_eq!(err(&[Source { penalty: 4, ..r }]), "penalty");
    let mut p: Vec<_> = (0..257)
        .map(|i| Source {
            key: (r.key.0, i),
            predicate: Pred {
                sets: u64::from(i) + 1,
                ..r.predicate
            },
            ..r
        })
        .collect();
    assert_eq!(err(&p), "mask count");
    assert_eq!(err(&p[..65]), "clip predicates");
    for x in &mut p {
        x.key.0 = x.key.1 as u64;
    }
    assert_eq!(err(&p[..65]), "clip count");
}

#[cfg(not(test))]
pub(super) fn run(report: bool, bench: bool) {
    use bind::Charge;
    let mut images = Vec::new();
    let mut population = 0;
    let mut probes = 0;
    boundary_checks();
    for legs in [4, 6, 8, 12] {
        for count in [10800, 18000] {
            let rows = gait::generate(legs, count, 0);
            let bank = Bank::cook(&rows, GEN, legs).unwrap();
            let flat = Flat::new(&rows, GEN);
            let bytes = bank.used_bytes();
            assert!(bytes < flat.bytes());
            if count == 18000 {
                images.push(Charge {
                    species: legs as u64,
                    generation: GEN,
                    image: bytes,
                    additional: 0,
                })
            }
            if report {
                println!("legs={legs} count={count} image={bytes} flat={} residual={} leaves={} preds={} masks={}",flat.bytes(),bank.h.bytes,bank.h.n_leaves,bank.h.n_preds,bank.h.n_sets);
            }
            if bench {
                bench::builds(&rows, legs)
            }
            let cur = verify_rows(&rows, &bank, report);
            cursor_controls(&rows, &bank, &cur);
            let trial = gait::generate(legs, count, 9);
            let live = held_out(&rows, &trial, &cur, 512, false);
            let wide = held_out(&rows, &trial, &cur, 128, true);
            let test = Trial {
                source: &rows,
                bank: &bank,
                flat: &flat,
                report,
                bench,
            };
            test.compare("held", &live);
            test.compare("wide", &wide);
            population += rows.len();
            probes += live.len() + wide.len();
            if legs == 8 && count == 18_000 {
                let hostile: Vec<_> = (0..32)
                    .map(|i| {
                        let mut q = broad(&rows[i]);
                        q.features = std::array::from_fn(|d| {
                            if ((d + 3) * 17 + i * 11) % 31 < 16 {
                                -64
                            } else {
                                63
                            }
                        });
                        Probe {
                            q,
                            original: q.features.map(f64::from),
                        }
                    })
                    .collect();
                test.compare("corners", &hostile);
                adverse(rows, report, bench);
            }
        }
    }
    let bytes = bind::admit(&images, 0).unwrap();
    if report {
        println!("four ten-minute images={bytes} owner={} query={} cursor={} work={} decode_plan={} parent_queue={}",
         size_of::<Bank>(),size_of::<Query>(),size_of::<Cursor>(),size_of::<Work>(),size_of::<decode::Plan>(),size_of::<[i32;64]>());
    }
    assert_eq!((population, probes), (115200, 5120));
    println!("PASS M7 D38 gait 4/6/8/12 legs, {population} rows, {probes} exact queries and 64 adversarial queries");
}

#[cfg(test)]
#[path = "interval.rs"]
mod interval;
