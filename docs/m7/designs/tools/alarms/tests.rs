use super::*;

const FREE: [Band; 7] = [Band::ALL; 7];
fn constant(seconds: u64, rate: i16) -> Segment {
    Segment {
        seconds,
        rate: [rate; 7],
    }
}

fn alarms(q: &Needs, bands: &[Band; 7]) -> u8 {
    let mut hit = 0;
    for (j, b) in bands.iter().enumerate() {
        if !(b.lo..=b.hi).contains(&q[j]) {
            hit |= 1 << j;
        }
    }
    hit
}

fn different(rows: &[Needs]) -> u8 {
    let mut m = 0;
    for q in rows {
        for j in 0..7 {
            if q[j] % 256 != rows[0][j] % 256 {
                m |= 1 << j;
            }
        }
    }
    m
}

fn check_rows(g: Group<'_>, at: u64, rows: &[Needs], bands: &[Band; 7]) {
    assert_eq!((g.at(), g.len()), (at, rows.len()));
    for (i, &q) in rows.iter().enumerate() {
        assert_eq!(g.needs(i), Some(q));
        assert_eq!(g.hit(i), Some(alarms(&q, bands)));
    }
    let hits = rows
        .iter()
        .enumerate()
        .map(|(i, q)| (i, alarms(q, bands)))
        .filter(|p| p.1 != 0);
    assert!(g.ties().eq(hits));
    assert_eq!(g.needs(rows.len()), None);
    assert_eq!(g.hit(usize::MAX), None);
    let expected = (different(rows) == 0).then(|| rows[0].map(|v| v as u8));
    assert_eq!(g.common_residuals(), expected);
}

// Independent second-by-second stepping. Recompute the exact phase each
// second. Observe every actor, every lane, and every loss of common low bytes.
fn compare<'a>(
    g: Group<'a>,
    segments: &[Segment],
    bands: [Band; 7],
    origin: u64,
    through: u64,
    shared: bool,
) -> (Group<'a>, Event) {
    let recipe = Recipe::new(segments, bands).unwrap();
    let mut rows: Vec<_> = (0..g.len()).map(|i| g.needs(i).unwrap()).collect();
    let answer = if shared {
        assert_eq!(different(&rows), 0);
        g.project_shared(&recipe, origin, through).unwrap()
    } else {
        let auto = g.project(&recipe, origin, through).unwrap();
        let cached = g
            .project_prepared(&recipe.prepare(), origin, through)
            .unwrap();
        assert_eq!(auto.0, cached.0);
        assert_eq!((auto.1.at, auto.1.hit), (cached.1.at, cached.1.hit));
        auto
    };
    let mut t = g.at();
    let period: u64 = segments.iter().map(|s| s.seconds).sum();
    let (hit, split) = loop {
        let hit = rows.iter().fold(0, |m, q| m | alarms(q, &bands));
        let split = if shared { different(&rows) } else { 0 };
        if t == through || hit != 0 || split != 0 {
            break (hit, split);
        }
        let mut phase = (t - origin) % period;
        let mut k = 0;
        while phase >= segments[k].seconds {
            phase -= segments[k].seconds;
            k += 1;
        }
        for q in &mut rows {
            for j in 0..7 {
                q[j] = (i64::from(q[j]) + i64::from(segments[k].rate[j])).clamp(0, i64::from(FULL))
                    as u16;
            }
        }
        t += 1;
    };
    let (next, e) = answer;
    assert_eq!(
        (e.at, e.hit, e.split),
        (t, hit, split),
        "{g:?} {segments:?}"
    );
    check_rows(next, t, &rows, &bands);
    let passes = if shared { 1 + 255 * 7 } else { 1 };
    assert!(e.work.projections <= 3 * passes);
    assert!(e.work.visits <= usize::from(e.work.projections) * 2 * segments.len());
    assert!(e.work.drift_visits <= usize::from(passes) * segments.len());
    answer
}

#[test]
fn all_workloads_parity_only() {
    bench::run();
}

#[test]
fn city_full_readback() {
    run_city();
}

#[test]
fn all_openings_and_signed_rates() {
    let guards = [Band {
        lo: 1,
        hi: FULL - 1,
    }; 7];
    for i in 0..=u16::MAX {
        let x = i.min(FULL);
        // Each first coordinate and rate, with two additional clipped supports.
        let rows = [
            [x; 7],
            [x.saturating_sub(256); 7],
            [x.saturating_add(256).min(FULL); 7],
        ];
        let s = [constant(1, i as i16)];
        let g = Group::new(0, &rows).unwrap();
        compare(g, &s, FREE, 0, 1, false);
        compare(g, &s, guards, 0, 1, false);
        if different(&rows) == 0 {
            compare(g, &s, FREE, 0, 1, true);
        }
    }
}

#[test]
fn residual_split_and_reversal() {
    let rows = [[65_279; 7], [65_023; 7]];
    let g = Group::new(0, &rows).unwrap();
    let s = [constant(1, 2), constant(1, -256)];
    let mut bands = FREE;
    bands[1].hi -= 1;
    let (next, e) = compare(g, &s, bands, 0, 2, true);
    assert_eq!((e.at, e.hit, e.split), (1, 2, 127));
    assert_eq!(next.needs(0), Some([FULL; 7]));
    assert_eq!(next.needs(1), Some([65_025; 7]));
    let rows = [[100; 7], [356; 7], [65_124; 7]];
    let g = Group::new(0, &rows).unwrap();
    let s = [constant(1, 200), constant(1, -512)];
    let (private, _) = compare(g, &s, FREE, 0, 2, false);
    // Both extrema have matching residuals. The interior proves divergence.
    assert_eq!(private.needs(0), Some([0; 7]));
    assert_eq!(private.needs(1), Some([44; 7]));
    assert_eq!(private.needs(2), Some([64_768; 7]));
    let r = Recipe::new(&s, FREE).unwrap();
    assert_eq!(
        private.project_shared(&r, 0, 3),
        Err(Error::UnsharedOpening)
    );
    let (_, e) = compare(g, &s, FREE, 0, 2, true);
    assert_eq!((e.at, e.split), (1, 127));
    // Diverge, then reconverge before a private forecast's end.
    let s = [
        constant(1, 200),
        constant(1, i16::MAX),
        constant(1, i16::MAX),
    ];
    let (end, _) = compare(g, &s, FREE, 0, 3, false);
    assert_eq!(end.common_residuals(), Some([0; 7]));
    assert_eq!(compare(g, &s, FREE, 0, 3, true).1.at, 1);
}

#[test]
fn maximum_whole_byte_width_losses() {
    let rows = [[0; 7], [32768; 7], [FULL; 7]];
    let g = Group::new(0, &rows).unwrap();
    let mut steps: Vec<_> = (0..7)
        .map(|i| {
            let mut s = constant(1, 0);
            s.rate[i] = 256;
            s
        })
        .collect();
    let (_, e) = compare(g, &steps, FREE, 0, 1786, true);
    assert_eq!((e.work.validations, e.work.projections), (0, 2));
    steps.extend([constant(1, -1), constant(1, 1)]);
    let (_, e) = compare(g, &steps, FREE, 0, 2294, true);
    assert_eq!(
        (e.work.validations, e.work.projections),
        (2 * 1785, 2 * 1785 + 1)
    );
    let (end, e) = g
        .project_shared(&Recipe::new(&steps, FREE).unwrap(), 0, u64::MAX)
        .unwrap();
    assert_eq!((end.at(), e.hit, e.split), (u64::MAX, 0, 0));
    assert_eq!(end.needs(0), Some([FULL; 7]));
}

#[test]
fn weather_cuts_and_ties() {
    let now = 1u64 << 32;
    let rows = [
        [9, 20, 15, 13, 10, 10, 12],
        [12, 17, 18, 13, 10, 10, 13],
        [14, 19, 19, 16, 10, 10, 14],
    ];
    let g = Group::new(now, &rows).unwrap();
    let bands = [Band { lo: 8, hi: 21 }; 7];
    let rain = [Segment {
        seconds: 9,
        rate: [-1, 1, 0, 0, 0, 0, 0],
    }];
    let clear = [constant(7, 0)];
    for delta in 1..=3 {
        let (wet, e) = compare(g, &rain, bands, 0, now + delta, false);
        let (after, _) = compare(wet, &clear, bands, wet.at(), now + 7, false);
        if delta == 1 {
            assert_eq!(e.hit, 0);
            assert_eq!(after.at(), now + 7);
        } else {
            assert_eq!((e.at, e.hit), (now + 2, 3));
            assert_eq!(after.at(), now + 2);
            assert_eq!(wet.ties().collect::<Vec<_>>(), [(0, 3)]);
        }
    }
    let mut tighter = bands;
    tighter[2].hi = 19;
    let s = [Segment {
        seconds: 9,
        rate: [-2, 2, 3, 0, 0, 0, 0],
    }];
    let (wet, e) = compare(g, &s, tighter, now, now + 1, false);
    assert_eq!((e.at, e.hit), (now + 1, 7));
    assert_eq!(wet.ties().collect::<Vec<_>>(), [(0, 3), (1, 4), (2, 4)]);
    assert_eq!(compare(wet, &clear, tighter, 0, wet.at(), false).1.hit, 7);
    let (dry, _) = compare(wet, &clear, FREE, wet.at(), now + 9, false);
    assert_eq!(dry.ties().count(), 0);
}

#[test]
fn owner_invalidation_and_capacity() {
    assert_eq!(Group::new(0, &[]), Err(Error::Empty));
    let mut rows = [[0; 7]; LIMIT + 1];
    assert_eq!(Group::new(0, &rows), Err(Error::OverLimit));
    let g = Group::new(10, &rows[..LIMIT]).unwrap();
    assert_eq!(g.subset(0..0), Err(Error::Empty));
    assert_eq!(g.subset(1..LIMIT + 1), Err(Error::BadRange));
    let steps = [constant(1, 1)];
    let r = Recipe::new(&steps, FREE).unwrap();
    for (origin, through) in [(11, 11), (10, 9)] {
        assert_eq!(
            g.project(&r, origin, through),
            Err(Error::Life(life_time::Error::BadClock))
        );
    }
    assert_eq!(g.project(&r, 0, 20).unwrap().0.needs(93), Some([10; 7]));
    // Replacing a row ends the borrow of the old group and all its projections.
    rows[93][4] = FULL;
    let mut band = FREE;
    band[4].hi = FULL - 1;
    let stale = Group::new(10, &rows[..LIMIT]).unwrap();
    let (next, e) = compare(stale, &steps, band, 0, 20, false);
    assert_eq!((e.at, e.hit), (10, 16));
    assert_eq!(next.ties().collect::<Vec<_>>(), [(93, 16)]);
    rows[LIMIT - 1][6] = FULL + 1;
    assert_eq!(
        Group::new(10, &rows[..LIMIT]),
        Err(Error::Life(life_time::Error::BadNeed))
    );
    assert!(matches!(
        Recipe::new(&[], FREE),
        Err(Error::Life(life_time::Error::EmptyPeriod))
    ));
    assert!(matches!(
        Recipe::new(&[constant(u64::MAX, 5), constant(1, 0)], FREE),
        Err(Error::Life(life_time::Error::BadDuration))
    ));
    band[0].hi = FULL + 1;
    assert!(matches!(
        Recipe::new(&steps, band),
        Err(Error::Life(life_time::Error::BadBand))
    ));
}

struct Rand(u64);
impl Rand {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 17
    }
    fn pick(&mut self, limit: usize) -> usize {
        (self.next() as usize) % limit
    }
    fn bars(&mut self) -> Needs {
        core::array::from_fn(|_| self.pick(usize::from(FULL) + 1) as u16)
    }
    fn recipe(&mut self) -> Vec<Segment> {
        let large = self.pick(3) == 0;
        (0..1 + self.pick(6))
            .map(|_| Segment {
                seconds: 1 + self.next() % 9,
                rate: core::array::from_fn(|_| {
                    if large {
                        self.next() as i16
                    } else {
                        self.pick(513) as i16 - 256
                    }
                }),
            })
            .collect()
    }
    fn guards(&mut self, rows: &[Needs]) -> [Band; 7] {
        let mut bands = FREE;
        if self.pick(2) == 0 {
            for i in 0..7 {
                let low = rows.iter().map(|q| q[i]).min().unwrap();
                let high = rows.iter().map(|q| q[i]).max().unwrap();
                bands[i].lo = low.saturating_sub(self.pick(800) as u16);
                bands[i].hi = high.saturating_add(self.pick(800) as u16).min(FULL);
            }
        }
        bands
    }
}

#[test]
fn changing_recipes_subsets_and_restore() {
    let mut r = Rand(29834);
    for trial in 0..4000 {
        let n = 1 + r.pick(19);
        let low = r.bars().map(|x| x as u8);
        let opening: Vec<Needs> = (0..n)
            .map(|_| {
                if trial % 2 == 0 {
                    core::array::from_fn(|i| ((r.pick(255) as u16) << 8) | u16::from(low[i]))
                } else {
                    r.bars()
                }
            })
            .collect();
        let t = if trial % 3 == 0 {
            u64::MAX - 400
        } else {
            (1 << 32) - 30
        };
        let mut g = Group::new(t, &opening).unwrap();
        for turn in 0..5 {
            let s = r.recipe();
            let rows: Vec<_> = (0..g.len()).map(|i| g.needs(i).unwrap()).collect();
            let b = r.guards(&rows);
            let origin = g.at() - r.next() % 300;
            let end = g.at() + r.next() % 80;
            let shared = different(&rows) == 0 && (turn == 0 || r.pick(2) == 0);
            let (next, _) = compare(g, &s, b, origin, end, shared);
            // A fresh binding must also match the next second at the old phase.
            let restored = Group::new(g.at(), &rows).unwrap();
            let recipe = Recipe::new(&s, b).unwrap();
            let first = g.at() + 1;
            let a = g.project(&recipe, origin, first).unwrap().0;
            let b = restored.project(&recipe, origin, first).unwrap().0;
            for j in 0..g.len() {
                assert_eq!((a.needs(j), a.hit(j)), (b.needs(j), b.hit(j)));
            }
            if r.pick(3) == 0 {
                let start = r.pick(next.len());
                let n = 1 + r.pick(next.len() - start);
                g = next.subset(start..start + n).unwrap();
                for j in 0..n {
                    assert_eq!(
                        (g.needs(j), g.hit(j)),
                        (next.needs(start + j), next.hit(start + j))
                    );
                }
            } else {
                g = next;
            }
        }
    }
}

#[test]
fn clock_extremes_and_wrapped_tails() {
    let mut rng = Rand(39);
    let rows: Vec<_> = (0..61).map(|_| rng.bars()).collect();
    let huge = [
        Segment {
            seconds: u64::MAX - 7,
            rate: [0, 0, 0, 0, i16::MIN, i16::MAX, 0],
        },
        Segment {
            seconds: 6,
            rate: [5, -3, -9, 6, 11, -7, 10],
        },
    ];
    let short = [
        Segment {
            seconds: 1,
            rate: [i16::MIN, -32767, -19, 10, 200, -47, 0],
        },
        Segment {
            seconds: 1,
            rate: [i16::MAX, 32767, 19, -10, -200, 47, 0],
        },
        Segment {
            seconds: 1,
            rate: [1, 0, 0, 0, 0, 0, 0],
        },
    ];
    for s in [&huge[..], &short[..]] {
        let p = Pattern::new(s, FREE).unwrap();
        let plan = p.prepare();
        let r = Recipe::new(s, FREE).unwrap();
        for now in [0, 1, 2, 23, 1 << 46, u64::MAX - 11, u64::MAX - 5, u64::MAX] {
            for through in [now, now.saturating_add(65536), u64::MAX] {
                let g = Group::new(now, &rows).unwrap();
                let (out, e) = g.project(&r, 0, through).unwrap();
                assert_eq!((e.at, e.hit), (through, 0));
                for (i, &q) in rows.iter().enumerate() {
                    let stop = p
                        .project(
                            &plan,
                            Query {
                                origin: 0,
                                now,
                                through,
                                q,
                            },
                        )
                        .unwrap()
                        .0;
                    assert_eq!(out.needs(i), Some(stop.q));
                }
            }
        }
    }
}

#[test]
fn lazy_edits_holes_and_stale_revisions() {
    let mut rng = Rand(3267);
    for len in [1, 31, 32, 33, 173, 1001, 1024] {
        let mut backing: Vec<_> = (0..len).map(|_| rng.bars()).collect();
        let mut truth: Vec<_> = backing.iter().copied().map(Some).collect();
        let mut index = Index::new(START, 101, &mut backing).unwrap();
        for turn in 0..512 {
            let rev = index.revision();
            let slot = rng.pick(len);
            let edit = if rng.pick(3) == 0 {
                None
            } else {
                Some(rng.bars())
            };
            assert_eq!(
                index.replace(rev - 1, slot, edit),
                Err(Error::StaleRevision)
            );
            assert_eq!(index.replace(rev, len, edit), Err(Error::BadRange));
            assert_eq!(
                index.replace(rev, slot, Some([FULL + 1; 7])),
                Err(Error::Life(life_time::Error::BadNeed))
            );
            index.replace(rev, slot, edit).unwrap();
            truth[slot] = edit;
            let live: Vec<_> = (0..len).filter(|&i| truth[i].is_some()).collect();
            let rows: Vec<_> = truth.iter().flatten().copied().collect();
            assert_eq!(index.count(), rows.len());
            assert_eq!(index.rank(len), None);
            assert_eq!(index.select(live.len()), None);
            for (k, &i) in live.iter().enumerate() {
                assert_eq!(index.rank(i), Some(k));
                assert_eq!(index.select(k), Some(i));
            }
            for (i, &q) in truth.iter().enumerate() {
                assert_eq!(index.needs(i), q);
            }
            if rows.is_empty() {
                continue;
            }
            let spans = rng.recipe();
            let guards = rng.guards(&rows);
            let recipe = Recipe::new(&spans, guards).unwrap();
            let now = index.at();
            let origin = now - rng.next() % 100;
            let through = now + rng.next() % 99;
            assert!(matches!(
                index.forecast(rev, &recipe, origin, through, false),
                Err(Error::StaleRevision)
            ));
            let shared = different(&rows) == 0 && turn % 4 == 0;
            let (g, e) = compare(
                Group::new(now, &rows).unwrap(),
                &spans,
                guards,
                origin,
                through,
                shared,
            );
            let quote = index
                .forecast(rev + 1, &recipe, origin, through, shared)
                .unwrap();
            assert_eq!(
                (quote.event().at, quote.event().hit, quote.event().split),
                (e.at, e.hit, e.split)
            );
            let mut got = vec![];
            let stats = quote.ties(|i, m| got.push((i, m)));
            let want: Vec<_> = g.ties().map(|(j, m)| (live[j], m)).collect();
            assert_eq!(got, want);
            assert!(stats.nodes <= 63 && usize::from(stats.rows) <= len.min(want.len() * 32));
            assert_eq!(usize::from(stats.ties), want.len());
            for (j, &i) in live.iter().enumerate() {
                assert_eq!(quote.needs(i), g.needs(j));
            }
            if turn % 9 == 0 {
                drop(quote);
                assert_eq!((index.at(), index.revision()), (now, rev + 1));
            } else if e.split == 0 {
                quote.advance().unwrap();
                assert_eq!((index.at(), index.revision()), (e.at, rev + 2));
                for (j, &i) in live.iter().enumerate() {
                    truth[i] = g.needs(j);
                }
            }
        }
        let (rows, mask) = index.materialize();
        for (i, state) in truth.iter().enumerate() {
            assert_eq!(mask[i / 32] >> (i % 32) & 1, u32::from(state.is_some()));
            if let Some(q) = state {
                assert_eq!(rows[i], *q);
            }
        }
    }
}

#[test]
fn index_sparse_dense_and_fragmented() {
    let mut rows = [[101; 7]; LIMIT + 1];
    assert!(matches!(Index::new(0, 0, &mut rows), Err(Error::OverLimit)));
    let mut index = Index::new(0, 0, &mut rows[..LIMIT]).unwrap();
    let steps = [constant(10, -1)];
    let recipe = Recipe::new(&steps, [Band { lo: 100, hi: FULL }; 7]).unwrap();
    let q = index.forecast(0, &recipe, 0, 10, true).unwrap();
    assert_eq!(
        q.ties(|_, m| assert_eq!(m, 127)),
        Refinement {
            nodes: 63,
            rows: 1024,
            ties: 1024
        }
    );
    drop(q);
    index.replace(0, 1023, Some([100; 7])).unwrap();
    let q = index.forecast(1, &recipe, 0, 10, false).unwrap();
    assert_eq!(
        q.ties(|s, m| assert_eq!((s, m), (1023, 127))),
        Refinement {
            nodes: 11,
            rows: 32,
            ties: 1
        }
    );
    drop(q);
    for slot in (0..LIMIT).step_by(2).chain((1..LIMIT).step_by(2)) {
        index.replace(index.revision(), slot, None).unwrap();
        assert_eq!(index.rank(slot), None);
        if slot == LIMIT - 2 {
            assert_eq!(index.count(), LIMIT / 2);
            assert_eq!(index.select(LIMIT / 2 - 1), Some(LIMIT - 1));
        }
    }
    assert!(matches!(
        index.forecast(index.revision(), &recipe, 0, 10, true),
        Err(Error::Empty)
    ));
    index
        .replace(index.revision(), 513, Some([100; 7]))
        .unwrap();
    assert_eq!(index.rank(513), Some(0));
    let mut locked = Index::new(12, u64::MAX - 1, &mut rows[LIMIT..]).unwrap();
    locked.replace(u64::MAX - 1, 0, Some([101; 7])).unwrap();
    assert_eq!(
        locked.replace(u64::MAX, 0, None),
        Err(Error::RevisionExhausted)
    );
    assert!(matches!(
        locked.forecast(u64::MAX, &recipe, 0, 22, false),
        Err(Error::RevisionExhausted)
    ));
}

#[test]
fn shared_forecast_never_applies_split() {
    let mut rows = [[100; 7], [356; 7], [65_124; 7]];
    let original = rows;
    let mut index = Index::new(0, 0, &mut rows).unwrap();
    let s = [constant(1, 200), constant(1, -512)];
    let recipe = Recipe::new(&s, FREE).unwrap();
    let quote = index.forecast(0, &recipe, 0, 2, true).unwrap();
    assert_eq!(quote.advance(), Err(Error::SplitRequired));
    assert_eq!((index.at(), index.revision()), (0, 0));
    for (i, &q) in original.iter().enumerate() {
        assert_eq!(index.needs(i), Some(q));
    }
    index
        .forecast(0, &recipe, 0, 2, false)
        .unwrap()
        .advance()
        .unwrap();
    assert!(matches!(
        index.forecast(1, &recipe, 0, 3, true),
        Err(Error::UnsharedOpening)
    ));
}
