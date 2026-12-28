#![forbid(unsafe_code)]
use life_time::{Band, Error, Pattern, Query, Segment, Stop, Work, FULL};

mod scalar;
use scalar::Scalar;

const ALL: [Band; 7] = [Band::ALL; 7];

fn one(seconds: u64, rate: i16) -> Segment {
    Segment {
        seconds,
        rate: [rate; 7],
    }
}

fn query(x: u16, through: u64) -> Query {
    Query {
        origin: 0,
        now: 0,
        q: [x; 7],
        through,
    }
}

// Independent oracle: reset the phase from the original absolute time on
// every second. No closed-form arithmetic, guard preimages, or period skipping.
fn by_second(spans: &[Segment], bands: [Band; 7], req: Query) -> Stop {
    let period: u64 = spans.iter().map(|s| s.seconds).sum();
    let mut q = req.q;
    let mut at = req.now;
    loop {
        let mut hit = 0;
        for i in 0..7 {
            if q[i] < bands[i].lo || q[i] > bands[i].hi {
                hit += 1 << i;
            }
        }
        if hit > 0 || at == req.through {
            return Stop { at, q, hit };
        }
        let phase = (at - req.origin) % period;
        let mut boundary = 0;
        for span in spans {
            boundary += span.seconds;
            if phase < boundary {
                for (x, &r) in q.iter_mut().zip(&span.rate) {
                    *x = (i32::from(*x) + i32::from(r)).max(0).min(255 * 256) as u16;
                }
                break;
            }
        }
        at += 1;
    }
}

fn compare(spans: &[Segment], bands: [Band; 7], req: Query) -> (Stop, Work) {
    let p = Pattern::new(spans, bands).unwrap();
    let (stop, work) = p.project(&p.prepare(), req).unwrap();
    let (reference, _) = Scalar::new(spans, bands).project(req);
    assert_eq!(stop, reference, "{spans:?} {bands:?} {req:?}");
    if req.through - req.now <= 80_000 {
        assert_eq!(
            stop,
            by_second(spans, bands, req),
            "{spans:?} {bands:?} {req:?}"
        );
    }
    assert!(work.visits <= p.visit_bound());
    let period: u64 = spans.iter().map(|s| s.seconds).sum();
    if req.through - req.now <= period {
        let (direct, cost) = p.direct(req).unwrap();
        assert_eq!(direct, stop);
        assert!(
            cost.visits <= p.visit_bound() && !cost.checked_period && cost.skipped_periods == 0
        );
    } else {
        assert_eq!(p.direct(req), Err(Error::NeedsPlan));
    }
    (stop, work)
}

#[test]
fn reject_malformed_input_before_advancing() {
    for (spans, why) in [
        (&[][..], Error::EmptyPeriod),
        (&[one(0, 1)], Error::BadDuration),
        (&[one(1, 3), one(0, 0)], Error::BadDuration),
        (&[one(u64::MAX, 1), one(1, 1)], Error::BadDuration),
    ] {
        assert_eq!(Pattern::new(spans, ALL).err(), Some(why));
    }
    let spans = [one(1, 1)];
    for g in [
        Band { lo: 1, hi: 0 },
        Band {
            lo: 0,
            hi: FULL + 1,
        },
    ] {
        assert_eq!(Pattern::new(&spans, [g; 7]).err(), Some(Error::BadBand));
    }
    let p = Pattern::new(&spans, ALL).unwrap();
    let plan = p.prepare();
    for input in [
        Query {
            origin: 1,
            ..query(1, 1)
        },
        Query {
            now: 2,
            ..query(1, 1)
        },
    ] {
        assert_eq!(p.project(&plan, input), Err(Error::BadClock));
    }
    for i in 0..7 {
        let mut input = query(0, 1);
        input.q[i] = FULL + 1;
        assert_eq!(p.project(&plan, input), Err(Error::BadNeed));
    }
}

#[test]
fn opening_and_endpoint_ties_include_every_lane() {
    let spans = [Segment {
        seconds: 30,
        rate: [4, -4, 1, 0, 12, -5, 0],
    }];
    let bands = [Band { lo: 9, hi: 31 }; 7];
    let mut req = query(20, 3);
    req.q = [20, 20, 29, 20, 9, 23, 31];
    let (stop, _) = compare(&spans, bands, req);
    assert_eq!(
        stop,
        Stop {
            at: 2,
            q: [28, 12, 31, 20, 33, 13, 31],
            hit: 16
        }
    );
    req.q[4] = 31;
    req.q[3] = 0;
    req.q[6] = 32;
    for end in [0, 3] {
        let (stop, work) = compare(
            &spans,
            bands,
            Query {
                through: end,
                ..req
            },
        );
        assert_eq!((stop.at, stop.hit, work.visits), (0, 72, 0));
    }
    let spans = [
        Segment {
            seconds: 3,
            rate: [4, -4, 1, 0, 0, -5, 0],
        },
        one(1, 0),
    ];
    let (stop, _) = compare(
        &spans,
        bands,
        Query {
            q: [20, 20, 29, 20, 9, 23, 31],
            ..req
        },
    );
    assert_eq!((stop.at, stop.hit), (3, 39));
    assert_eq!(stop.normal_cold_due(), Some(4));
}

#[test]
fn reversals_preserve_saturation_and_residuals() {
    for seconds in [1, 65_535, 65_536, 4_294_967_296, u64::MAX - 1] {
        let spans = [one(seconds, i16::MIN), one(1, 123)];
        let (stop, _) = compare(&spans, ALL, query(32_768, seconds + 1));
        assert_eq!(stop.q, [123; 7]);
        let spans = [one(seconds, i16::MAX), one(1, -123)];
        let (stop, _) = compare(&spans, ALL, query(FULL - 100, seconds + 1));
        assert_eq!(stop.q, [FULL - 123; 7]);
    }
    // The two equal low bytes diverge at a partial clamp. Never pool these.
    let residuals = [65_279, 65_023].map(|x| compare(&[one(1, 2)], ALL, query(x, 1)).0.q[0] % 256);
    assert_eq!(residuals, [0, 1]);
    let spans = [one(1, i16::MIN), one(1, i16::MIN), one(1, i16::MAX)];
    assert_eq!(compare(&spans, ALL, query(FULL, 300)).0.q[0], 32_767);
}

#[test]
fn peaks_hidden_inside_a_period_force_an_exact_stop() {
    let spans = [one(1, -19), one(1, 18)];
    let bands = [Band {
        lo: 100,
        hi: 64_900,
    }; 7];
    let req = query(32_000, 2 * 131_072);
    let (stop, work) = compare(&spans, bands, req);
    assert_eq!(
        stop,
        Stop {
            at: 63_765,
            q: [99; 7],
            hit: 127
        }
    );
    assert_eq!((work.skipped_periods, work.visits), (31_882, 1));
    let (stop, work) = compare(&[one(1, -19), one(1, 19)], bands, req);
    assert_eq!(
        (stop.at, stop.hit, work.skipped_periods, work.visits),
        (req.through, 0, 131_072, 0)
    );
    let (stop, _) = compare(&[one(1, 30), one(1, -30)], bands, query(64_880, 100));
    assert_eq!((stop.at, stop.hit), (1, 127));
}

#[test]
fn maximum_clock_repeats_and_cold_nominations_do_not_wrap() {
    for rate in [i16::MIN, -1, 0, 1, i16::MAX] {
        let spans = [one(1, rate)];
        let p = Pattern::new(&spans, ALL).unwrap();
        let (stop, work) = p.project(&p.prepare(), query(100, u64::MAX)).unwrap();
        let q = if rate < 0 {
            0
        } else if rate == 0 {
            100
        } else {
            FULL
        };
        assert_eq!(
            stop,
            Stop {
                at: u64::MAX,
                q: [q; 7],
                hit: 0
            }
        );
        assert_eq!(work.skipped_periods, u64::MAX);
        assert_eq!(stop.normal_cold_due(), None);
    }
    for i in 0..8 {
        let at = u64::MAX - i;
        let req = Query {
            now: at,
            ..query(123, at)
        };
        let (stop, _) = compare(&[one(15, 0)], ALL, req);
        assert_eq!(
            stop.normal_cold_due(),
            match i {
                0..=2 => None,
                3..=6 => Some(u64::MAX - 3),
                _ => Some(u64::MAX - 7),
            }
        );
    }
    let spans = [one(1, 32_767), one(1, 32_512)];
    let p = Pattern::new(&spans, ALL).unwrap();
    assert_eq!(
        p.project(&p.prepare(), query(0, u64::MAX)).unwrap().0.q,
        [FULL; 7]
    );
}

#[test]
fn all_inputs_at_both_rails_with_clips_and_drift() {
    // Every possible Q8.8 opening value, including all 256 residuals.
    for (a, b, g) in [
        (
            -30,
            31,
            Band {
                lo: 0,
                hi: FULL - 2,
            },
        ),
        (31, -34, Band { lo: 2, hi: FULL }),
        (i16::MIN, i16::MAX, Band::ALL),
        (127, -127, Band { lo: 0, hi: 50 }),
    ] {
        let spans = [one(1, a), one(1, b)];
        let p = Pattern::new(&spans, [g; 7]).unwrap();
        let plan = p.prepare();
        for x in 0..=FULL {
            let req = query(x, 12);
            assert_eq!(
                p.project(&plan, req).unwrap().0,
                by_second(&spans, [g; 7], req)
            );
        }
    }
}

#[test]
fn finite_guard_exhaustion_near_each_rail() {
    // Include input guard failure, saturation, whole-period drift and recovery.
    for base in [0, FULL / 2, FULL - 8] {
        for lo in base..=base + 8 {
            for hi in lo..=base + 8 {
                let bands = [Band { lo, hi }; 7];
                for r in -5..=5 {
                    for t in -5..=5 {
                        let spans = [one(1, r), one(1, t)];
                        let p = Pattern::new(&spans, bands).unwrap();
                        let plan = p.prepare();
                        for x in base..=base + 8 {
                            let req = query(x, 20);
                            assert_eq!(
                                p.project(&plan, req).unwrap().0,
                                by_second(&spans, bands, req)
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn external_cut_replacement_rollback_and_first_resumed_second() {
    let req = Query {
        origin: 19,
        now: (1 << 32) - 21,
        ..query(20_001, (1 << 32) + 401)
    };
    let spans = [one(2, -13), one(3, 8), one(1, 1)];
    let opening = Pattern::new(&spans, ALL).unwrap();
    let plan = opening.prepare();
    let expected = compare(&spans, ALL, req).0;
    let (saved, _) = opening
        .project(
            &plan,
            Query {
                through: 1 << 32,
                ..req
            },
        )
        .unwrap();
    let mut bands = ALL;
    bands[0].lo = saved.q[0] - 100;
    let disruption = [one(1, -4), one(3, -3)];
    let altered = Pattern::new(&disruption, bands).unwrap();
    let next = Query {
        q: saved.q,
        now: saved.at,
        ..req
    };
    assert_eq!(altered.project(&plan, next), Err(Error::Stale));
    let (crisis, _) = compare(&disruption, bands, next);
    assert_eq!(crisis.hit, 1);
    assert!(crisis.at < expected.at);
    let restored = Pattern::new(&spans, ALL).unwrap();
    assert_eq!(restored.project(&plan, next), Err(Error::Stale));
    let restored_plan = restored.prepare();
    let first = restored
        .project(
            &restored_plan,
            Query {
                through: next.now + 1,
                ..next
            },
        )
        .unwrap()
        .0;
    assert_eq!(
        first,
        by_second(
            &spans,
            ALL,
            Query {
                through: first.at,
                ..req
            }
        )
    );
    let final_stop = restored
        .project(
            &restored_plan,
            Query {
                q: first.q,
                now: first.at,
                ..req
            },
        )
        .unwrap()
        .0;
    assert_eq!(final_stop, expected);
}

#[test]
fn arbitrary_partitions_and_mixed_rates() {
    let mut seed = 0x15bd_3c91_u32;
    let mut draw = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for test in 0..20_000 {
        let mut spans = [one(1, 0); 17];
        let spans = &mut spans[..(1 + draw() % 17) as usize];
        for s in spans.iter_mut() {
            s.seconds = u64::from(1 + draw() % 31);
            for r in &mut s.rate {
                *r = if test % 5 == 0 {
                    draw() as i16
                } else {
                    (draw() % 23) as i16 - 11
                };
            }
        }
        let q = core::array::from_fn(|_| (draw() % (u32::from(FULL) + 1)) as u16);
        let mut bands = ALL;
        for i in 0..7 {
            let d = (draw() % 2_000) as u16;
            if test % 3 != 0 {
                bands[i] = Band {
                    lo: q[i].saturating_sub(d),
                    hi: q[i].saturating_add(d).min(FULL),
                };
            }
        }
        let now = [u64::MAX - 1_000, (1 << 32) - 250, 25_000][test % 3];
        let req = Query {
            origin: now - u64::from(draw() % 23_000),
            now,
            through: now + u64::from(draw() % 1_001),
            q,
        };
        let (expected, _) = compare(spans, bands, req);
        let cut = now + u64::from(draw()) % (req.through - now + 1);
        let p = Pattern::new(spans, bands).unwrap();
        let plan = p.prepare();
        let part = p
            .project(
                &plan,
                Query {
                    through: cut,
                    ..req
                },
            )
            .unwrap()
            .0;
        let whole = p
            .project(
                &plan,
                Query {
                    q: part.q,
                    now: part.at,
                    ..req
                },
            )
            .unwrap()
            .0;
        assert_eq!(expected, whole);
    }
}

#[test]
fn prepared_schedule_is_shared_by_partitioned_workers() {
    let spans = [one(1, -20), one(2, 9)];
    let bands = [Band {
        lo: 100,
        hi: 60_000,
    }; 7];
    let pattern = Pattern::new(&spans, bands).unwrap();
    let plan = pattern.prepare();
    let scalar = Scalar::new(&spans, bands);
    let inputs: Vec<_> = (0..1_035)
        .map(|i| Query {
            now: i % 127,
            ..query(120 + (i % 130) as u16, 1024)
        })
        .collect();
    let expected: Vec<_> = inputs.iter().map(|&row| scalar.project(row).0).collect();
    for n in 1..=8 {
        let mut out = vec![
            Stop {
                at: 0,
                q: [0; 7],
                hit: 0
            };
            inputs.len()
        ];
        let chunk = (inputs.len() + n - 1) / n;
        let p = &pattern;
        let certificate = &plan;
        std::thread::scope(|scope| {
            for (rows, dst) in inputs.chunks(chunk).zip(out.chunks_mut(chunk)).rev() {
                scope.spawn(move || {
                    for (q, slot) in rows.iter().zip(dst) {
                        *slot = p.project(certificate, *q).unwrap().0;
                    }
                });
            }
        });
        assert_eq!(out, expected);
    }
}

#[test]
fn second_period_can_fail_after_one_sided_clipping() {
    for (x, rates, guard) in [
        (
            FULL,
            [3, -4],
            Band {
                lo: FULL - 4,
                hi: FULL,
            },
        ),
        (0, [-3, 4], Band { lo: 0, hi: 4 }),
    ] {
        let (s, w) = compare(&rates.map(|r| one(1, r)), [guard; 7], query(x, 500));
        assert_eq!((s.at, s.hit, w.skipped_periods), (4, 127, 1));
    }
}

#[test]
fn every_signed_rate_near_an_inclusive_alarm() {
    let bands = [Band {
        lo: 1_031,
        hi: 64_102,
    }; 7];
    for rate in i16::MIN..=i16::MAX {
        let spans = [one(2, rate), one(1, 0)];
        let p = Pattern::new(&spans, bands).unwrap();
        let q = query(32_768, 8);
        assert_eq!(
            p.project(&p.prepare(), q).unwrap().0,
            by_second(&spans, bands, q)
        );
    }
}

#[test]
fn wide_integer_product_oracle() {
    // Compute the whole product independently, even at u64::MAX.
    let starts = [0, 1, 2, 32_000, 65_023, 65_279, FULL];
    let rates = [i16::MIN, -2, -1, 0, 1, 2, i16::MAX];
    for duration in [
        65_279,
        65_280,
        65_281,
        65_535,
        65_536,
        1 << 32,
        1 << 63,
        u64::MAX,
    ] {
        for offset in 0..7 {
            let rate = core::array::from_fn(|i| rates[(i + offset) % 7]);
            let span = [Segment {
                seconds: duration,
                rate,
            }];
            let input = Query {
                q: starts,
                ..query(0, duration)
            };
            let (stop, _) = compare(&span, ALL, input);
            for i in 0..7 {
                let raw = i128::from(starts[i]) + i128::from(rate[i]) * i128::from(duration);
                assert_eq!(i128::from(stop.q[i]), raw.clamp(0, 65_280));
            }
        }
    }
}
