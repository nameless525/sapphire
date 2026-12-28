use crate::{
    bind::{self, Method},
    cases,
    cover::{self, anchored, bits, interval, Draws, RailDraw, Span},
    moments::Law,
    *,
};

fn next(seed: &mut u32) -> u32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *seed
}

fn exact(a: &Actor) -> Check<bind::Plan<'_>> {
    bind::solve(&bind::prepare(a, Law::Peaks)?, Method::Exact)
}

#[test]
fn disjoint_winner() {
    let front = interval(0, 11);
    let shorter = interval(0, 5);
    let back = interval(20, 27);
    let widest = |mask: u32| {
        let mut largest = 0u32;
        cover::runs(mask, |l, r| {
            if r - l + 1 > largest.count_ones() as usize {
                largest = interval(l, r);
            }
        });
        largest
    };
    assert_eq!(widest(front | back), front);
    assert_eq!(widest(shorter | back), back);
    assert_eq!(anchored(front | back, 1), front);
    assert_eq!(anchored(shorter | back, 1), shorter);
    assert_eq!(anchored(shorter | back, 1 << 21), back);
}

#[test]
fn final_band() {
    for n in 1..=B {
        let mut s = cases::plain(n);
        for i in 0..n {
            if i % 7 == 3 {
                s.buckets[i].extent = None;
            } else {
                s.buckets[i].extent = Some((i.saturating_sub(1) as u8, (i + 1).min(n - 1) as u8));
            }
        }
        let bounds = cover::Bounds::new(&s);
        let direct = cover::Direct::new(&s);
        for l in 0..n {
            for r in l..n {
                let cells = interval(l, r);
                let mut expected = 0;
                for (i, b) in s.buckets.iter().enumerate() {
                    if b.extent
                        .is_some_and(|(a, z)| (a..=z).all(|j| (l..=r).contains(&(j as usize))))
                    {
                        expected |= 1 << i;
                    }
                }
                assert_eq!(bounds.safe(cells), expected);
                assert_eq!(direct.safe(cells), expected);
                assert_eq!(anchored(cells, 1 << r), cells);
            }
        }
    }
    // An anchor covered by cells can fail its own bucket extent.
    // Apply the anchor filter strictly after classifying buckets.
    let mut crossed = cases::plain(4);
    crossed.buckets[2].extent = Some((1, 3));
    let bounds = cover::Bounds::new(&crossed);
    assert_eq!(anchored(bounds.safe(0b1100), 0b0100), 0);
    assert_eq!(bounds.safe(anchored(0b1100, 0b0100)), 0b1000);
    let s = cases::plain(32);
    let draw = RailDraw::new(&s, 3).unwrap();
    let mut out = Draws::default();
    draw.emit(&mut out, bits(31)).unwrap();
    assert_eq!(out.spans[0], Span { first: 96, end: 99 });
    assert_eq!(anchored(u32::MAX, 1 << 31), u32::MAX);
}

#[test]
fn merged_shadow() {
    let mut out = Draws::default();
    let mask = 1 << 63 | 1;
    let holder = Span {
        first: 123,
        end: 135,
    };
    out.coarse(holder, mask, 1).unwrap();
    assert_eq!(out.spans[0], holder);
    out.coarse(holder, mask, mask).unwrap();
    assert_eq!(out.used, 1);
    assert!(out.coarse(holder, 0, !0).is_err());
    assert!(out.coarse(Span { first: 12, end: 8 }, 1, 0).is_err());
    assert!(out.coarse(Span { first: 12, end: 14 }, 1, 0).is_err());
    cases::check();
}

#[test]
fn nested_cuts() {
    for anchors in 0..256 {
        for mask in 0..256 {
            let old = cover::by_run(mask, anchors);
            assert_eq!(anchored(mask, anchors), old);
            assert_eq!(old & !mask, 0);
            let mut sub = mask;
            while sub != 0 {
                sub = (sub - 1) & mask;
                assert_eq!(anchored(sub, anchors) & !old, 0);
                assert_eq!(anchored(mask, anchors | sub) & old, old);
            }
        }
    }
    let mut seed = 87;
    for _ in 0..20_000 {
        let (m, a) = (next(&mut seed), next(&mut seed));
        assert_eq!(anchored(m, a), cover::by_run(m, a));
    }
    let actor = cases::shared(32);
    let sample = &actor.rails[0].samples[0];
    let mut x = [1; 8];
    for a in [0, 1, 4, 7] {
        let mut last = !0;
        for step in 0..=16 {
            x[a] = (step * 16).max(1);
            let cells = cover::coverage(sample, &x);
            assert_eq!(cells & !last, 0);
            last = cells;
        }
    }
    assert_eq!(cover::coverage(sample, &[0; 8]), 0);
    assert_eq!(cover::coverage(sample, &[257; 8]), 0);
}

fn count_runs(mask: u32) -> usize {
    (mask & !(mask << 1)).count_ones() as usize
}

#[test]
fn draw_caps() {
    let anchors = 0b01010;
    let schedule = [0b01110, 0b01010, 0];
    assert_eq!(
        schedule.map(|m| count_runs(bits(5) ^ anchored(m, anchors))),
        [2, 3, 1]
    );
    let mut a = cases::one(cases::plain(5), 2);
    a.rails[0].mandatory = anchors;
    assert_eq!(exact(&a), Err("incumbent draws"));
    a.cap = 3;
    assert_eq!(exact(&a).unwrap().worst, 3);
    a.reserved = 3;
    assert_eq!(exact(&a), Err("baseline draws"));

    let mut a = cases::one(cases::plain(32), 16);
    a.rails[0].mandatory = !0;
    let all = exact(&a).unwrap();
    assert_eq!(all.worst, 16);
    assert_eq!(count_runs(!all.witness[0]), 16);
    a.cap = 14;
    assert_eq!(exact(&a), Err("incumbent draws"));

    let a = cases::outfit(32, 64, 64, 1, 28, 0);
    let p = exact(&a).unwrap();
    assert!(p.worst <= 28);
    assert_eq!(p.anchors.len(), 64);
}

#[test]
fn full_width_predecessor() {
    let mut s = cases::plain(32);
    s.layers.push(Layer::Single(0, [Q; B]));
    let mut t = cases::plain(2);
    t.buckets[0].triangles = 7;
    let mut cuts = [0; B];
    cuts[0] = Q;
    t.layers.push(Layer::Single(1, cuts));
    let mut a = cases::one(cases::plain(2), 2);
    for row in [s, t] {
        a.rails.push(Rail {
            start: false,
            mandatory: 0,
            samples: vec![row],
        });
    }
    let p = exact(&a).unwrap();
    assert_eq!(p.reward, 39 * UNIT);
    assert_eq!(p.anchors, vec![1, 1 << 31, 3]);
}

#[test]
fn greedy_trap() {
    let a = cases::cuff();
    let prepared = bind::prepare(&a, Law::Product).unwrap();
    assert_eq!(prepared.states, 16);
    let greedy = bind::solve(&prepared, Method::Greedy).unwrap();
    let best = bind::solve(&prepared, Method::Exact).unwrap();
    assert_eq!(greedy.reward, 8 * UNIT);
    assert_eq!(best.reward, 9 * UNIT);
    assert_eq!((greedy.worst, best.worst), (3, 3));
    assert_eq!(best.anchors[0], 63);
}

#[test]
fn two_fastening_positions() {
    let mut a = cases::sleeves();
    let old = {
        let p = bind::prepare(&a, Law::Peaks).unwrap();
        let single = bind::solve(&p, Method::Single).unwrap();
        assert_eq!(single.reward, 2 * 168 * UNIT);
        single.anchors
    };
    for (r, &anchor) in a.rails.iter_mut().zip(&old) {
        r.mandatory = anchor;
    }
    let plan = exact(&a).unwrap();
    assert_eq!(plan.reward, plan.available);
    assert_eq!(plan.worst, 3);
    for (i, rail) in a.rails.iter().enumerate() {
        for row in &rail.samples {
            let bounds = cover::Bounds::new(row);
            for d in 0..=Q + 1 {
                let cells = cover::coverage(row, &[d; 8]);
                let safe = bounds.safe(cells);
                assert_eq!(anchored(safe, plan.anchors[i]), safe);
                assert_eq!(safe.count_ones(), u32::from((1..=224).contains(&d)));
                assert_eq!(anchored(safe, old[i]) & !safe, 0);
            }
        }
    }
}

#[test]
fn exposure_distributions() {
    // Exhaust every point of a four-slab law including four independent
    // twin-edge layers. Neither control uses the production transfer.
    for n in [1, 3, 6, 8] {
        let mut a = cases::twins(n, 1);
        let s = &mut a.rails[0].samples[0];
        for layer in &mut s.layers {
            if let Layer::Pair(_, left, _, right) = layer {
                for v in left.iter_mut().chain(right) {
                    *v = (*v + 32) / 64 * 64;
                }
            }
        }
        let mut brute = [[0u128; B]; B];
        for index in 0..65536 {
            let x = std::array::from_fn(|i| (1 + (index >> (2 * i) & 3)) as u16 * 64);
            let cells = cover::coverage(s, &x);
            let mask = cover::Direct::new(s).safe(cells);
            cover::runs(mask, |l, h| {
                let total: u32 = s.buckets[l..=h].iter().map(|b| b.triangles).sum();
                brute[l][h] += u128::from(total) * (UNIT / 65536);
            });
        }
        let p = bind::prepare(&a, Law::Peaks).unwrap();
        assert_eq!(brute, p.weights[0]);
        cases::compare(&a, true);
    }
    let mut a = cases::one(cases::plain(3), 2);
    for i in [0, 2] {
        let mut t = [0; B];
        t[i] = Q / 2;
        a.rails[0].samples[0].layers.push(Layer::Single(2, t));
    }
    let p = bind::prepare(&a, Law::Peaks).unwrap();
    assert_eq!(p.weights[0][0][2], 0);
    assert_eq!(p.weights[0][0][0], UNIT / 2);
    assert_eq!(cases::compare(&a, true).reward, UNIT);
}

/// Return the number of visible runs when ONLY the isolated marked
/// buckets are hidden. Used to score concrete witnesses.
fn witness_count(a: &Actor, masks: &[u32]) -> usize {
    let mut count = a.reserved;
    let mut previous = false;
    for (rail, &mask) in a.rails.iter().zip(masks) {
        if rail.start {
            previous = false;
        }
        for i in 0..rail.samples[0].buckets.len() {
            let visible = mask & (1 << i) == 0;
            count += usize::from(visible && !previous);
            previous = visible;
        }
    }
    count
}

#[test]
fn all_small() {
    // Exhaust every anchor AND eligibility mask. The oracle clusters
    // eligible neighbors explicitly without the independent-set formula.
    let mut seed = 11;
    for n in 1..=8usize {
        for trial in 0..6 {
            let rails = if trial < 3 { 1 } else { 2 };
            let mut a = cases::outfit(n.div_ceil(rails), rails, 1 + trial % 2, 2, 1, 0);
            for rail in &mut a.rails {
                if trial % 2 == 0 {
                    rail.mandatory = next(&mut seed) & bits(n.div_ceil(rails));
                }
            }
            let width = n.div_ceil(rails);
            let all = bits(width * rails);
            let mut optimal = [None; 10];
            {
                let p = bind::prepare(&a, Law::Product).unwrap();
                for set in 0..=all {
                    let slice = |r: usize| (set >> (r * width)) & bits(width);
                    if a.rails
                        .iter()
                        .enumerate()
                        .any(|(r, x)| x.mandatory & !slice(r) != 0)
                    {
                        continue;
                    }
                    let mut reward = 0;
                    for (r, weights) in p.weights.iter().enumerate() {
                        for (l, row) in weights[..width].iter().enumerate() {
                            for (h, w) in row[..width].iter().enumerate().skip(l) {
                                if (l..=h).any(|i| slice(r) & (1 << i) != 0) {
                                    reward += *w;
                                }
                            }
                        }
                    }
                    let mut worst = 0;
                    for mask in 0..=all {
                        let mut hidden = [0; 2];
                        for (r, h) in hidden[..rails].iter_mut().enumerate() {
                            let mut i = 0;
                            while i < width {
                                let l = i;
                                while i < width && mask & (1 << (r * width + i)) != 0 {
                                    i += 1;
                                }
                                if (l..i).any(|b| slice(r) & (1 << b) != 0) {
                                    for b in l..i {
                                        *h |= 1 << b;
                                    }
                                }
                                i += 1;
                            }
                        }
                        worst = worst.max(witness_count(&a, &hidden));
                    }
                    for item in &mut optimal[worst..] {
                        *item = (*item).max(Some(reward));
                    }
                }
            }
            for (cap, &target) in optimal.iter().enumerate().skip(1) {
                a.cap = cap;
                let result = exact(&a);
                assert_eq!(
                    result,
                    bind::solve(&bind::prepare(&a, Law::Peaks).unwrap(), Method::Dense)
                );
                assert_eq!(result.as_ref().ok().map(|p| p.reward), target);
                if let Ok(plan) = result {
                    assert_eq!(witness_count(&a, &plan.witness), plan.worst);
                    for (r, rail) in a.rails.iter().enumerate() {
                        assert_eq!(plan.witness[r] & !plan.anchors[r], 0);
                        assert_eq!(rail.mandatory & !plan.anchors[r], 0);
                    }
                }
            }
        }
    }
}

#[test]
fn refusals() {
    let refuse = |edit: fn(&mut Actor)| {
        let mut a = cases::cuff();
        edit(&mut a);
        assert!(exact(&a).is_err());
    };
    refuse(|a| a.cap = 29);
    refuse(|a| a.rails.clear());
    refuse(|a| a.rails[0].start = false);
    refuse(|a| a.rails[0].mandatory = 64);
    refuse(|a| a.rails[0].samples.clear());
    refuse(|a| a.rails[0].samples[0].weight = 0);
    refuse(|a| a.rails[0].samples[0].buckets.clear());
    refuse(|a| a.rails[0].samples[0].buckets[0].extent = Some((1, 1)));
    refuse(|a| a.rails[0].samples[0].buckets[4].extent = Some((3, 6)));
    refuse(|a| a.rails[0].samples[0].buckets[1].triangles = 0);
    refuse(|a| a.rails[0].samples[0].buckets[0].triangles = u32::MAX);
    refuse(|a| a.rails[0].samples[0].layers.push(Layer::Single(0, [0; B])));
    refuse(|a| a.rails[0].samples[0].layers[0] = Layer::Single(8, [0; B]));
    refuse(|a| a.rails[0].samples[0].layers[0] = Layer::Single(0, [1; B]));
    refuse(|a| {
        let mut t = [0; B];
        t[0] = 257;
        a.rails[0].samples[0].layers[0] = Layer::Single(0, t);
    });
    refuse(|a| {
        let mut t = [0; B];
        t[0] = 1;
        t[2] = 1;
        a.rails[0].samples[0].layers[0] = Layer::Single(0, t);
    });
    refuse(|a| a.rails[0].samples[0].layers[0] = Layer::Pair(0, [0; B], 1, [0; B]));
    refuse(|a| a.rails[0].samples[0].layers[3] = Layer::Pair(0, [0; B], 7, [0; B]));
    refuse(|a| {
        let mut t = [0; B];
        t[0] = 1;
        a.rails[0].samples[0].layers[0] = Layer::Pair(0, t, 7, [0; B]);
    });
    let a = cases::cuff();
    assert!(cases::Kit::new(&exact(&a).unwrap(), 1).is_err());
    let mut huge = cases::plain(1);
    huge.buckets[0].triangles = u32::MAX / 3;
    let mut a = cases::one(huge, 2);
    a.rails.push(a.rails[0].clone());
    assert!(cases::Kit::new(&exact(&a).unwrap(), 0).is_err());
    let mut bad = cases::plain(1);
    assert!(RailDraw::new(&bad, u32::MAX - 1).is_err());
    bad.buckets[0].triangles = u32::MAX;
    assert!(RailDraw::new(&bad, 0).is_err());
}

#[test]
fn integer_limits() {
    let mut row = cases::plain(1);
    row.buckets[0].triangles = u32::MAX / 3;
    row.weight = u16::MAX;
    let mut t = [0; B];
    t[0] = Q;
    row.layers.push(Layer::Single(7, t));
    let mut a = cases::one(row.clone(), 1);
    a.rails[0].samples = vec![row.clone(); 1024];
    let total = 1024 * UNIT * u128::from(u16::MAX) * u128::from(u32::MAX / 3);
    assert_eq!(exact(&a).unwrap().reward, total);
    a.rails[0].samples.push(row);
    assert_eq!(exact(&a), Err("sample limit"));
    let twins = cases::twins(32, 1);
    assert_eq!(
        bind::prepare(&twins, Law::Product).unwrap_err(),
        "product control limit"
    );
}

#[test]
fn bench_parity() {
    bench::run(false);
}

#[test]
fn calibrated_keys() {
    use crate::edge::{bracket, Edge};
    let low = [(0, 0), (8, 1199), (90, 17009), (217, 35671), (256, 37123)];
    let high = [(0, 65535), (128, 55749), (256, 47666)];
    let axis = |a| Edge {
        axis: a,
        keys: &low,
    };
    let upper = |a| Edge {
        axis: a,
        keys: &high,
    };
    // Interpolate the original rational segments directly at sixteenths
    // of a threshold step, after applying the clamped guard.
    let position = |keys: &[(u16, u16)], x: u16| {
        let state = (x + 128).min(4096);
        let w = keys.windows(2).find(|k| k[1].0 * 16 >= state).unwrap();
        let (l, r) = (16 * w[0].0, 16 * w[1].0);
        let num =
            u64::from(r - state) * u64::from(w[0].1) + u64::from(state - l) * u64::from(w[1].1);
        (num, u64::from(r - l))
    };
    for n in [1, 7, 23, 32] {
        let layers = bracket(n, 171, axis(0), upper(1)).unwrap();
        let common = bracket(n, 171, axis(2), upper(2)).unwrap();
        let [Layer::Pair(_, u, _, v), Layer::Pair(_, a, _, b)] = layers else {
            unreachable!()
        };
        let [Layer::Single(_, c), Layer::Single(_, d)] = common else {
            unreachable!()
        };
        for x in 1..=4096 {
            let (l, ld) = position(&low, x);
            let (r, rd) = position(&high, x);
            for i in 0..n {
                let left = (l + 171 * ld) * n as u64 <= 65535 * ld * i as u64;
                let right = r * n as u64 >= 65535 * rd * (i + 1) as u64 + 171 * rd * n as u64;
                for (inner, actual, outer) in [
                    (u[i], left, a[i]),
                    (v[i], right, b[i]),
                    (c[i], left && right, d[i]),
                ] {
                    assert!((inner..=inner + 1).contains(&outer));
                    assert!(x > inner * 16 || actual);
                    assert!(!actual || x <= outer * 16);
                }
            }
        }
    }
    let flat = [(0, 0), (256, 0)];
    let full = [(0, 65535), (256, 65535)];
    let levels = bracket(
        32,
        0,
        Edge {
            axis: 0,
            keys: &flat,
        },
        Edge {
            axis: 0,
            keys: &full,
        },
    )
    .unwrap();
    assert!(matches!(levels[0], Layer::Single(_, t) if t==[Q;B]));
    assert!(bracket(0, 0, axis(0), upper(1)).is_err());
    assert!(bracket(32, 0, axis(8), upper(1)).is_err());
    assert!(bracket(32, 0, upper(0), axis(1)).is_err());
    let repeated = [(0, 0), (0, 1), (256, 2)];
    assert!(bracket(
        1,
        0,
        Edge {
            axis: 0,
            keys: &repeated
        },
        upper(1)
    )
    .is_err());
}

#[test]
fn varied_profiles() {
    // Include extreme steps, plateaus, uncertain buckets, empty cells,
    // both multimodal groups together, and mixtures of singleton and pair laws.
    let mut seed = 0x9923_f41d;
    let values = [0, 1, 63, 128, 190, 255, Q];
    for trial in 0..256 {
        let n = 1 + (next(&mut seed) >> 12) as usize % B;
        let mut sample = cases::plain(n);
        for (i, bucket) in sample.buckets.iter_mut().enumerate() {
            let choice = next(&mut seed) >> 10;
            bucket.triangles = choice % 300 + 1;
            if choice.is_multiple_of(7) {
                bucket.extent = None;
                if choice.is_multiple_of(2) {
                    bucket.triangles = 0;
                }
            } else if choice.is_multiple_of(5) {
                bucket.extent = Some((
                    (choice as usize % (i + 1)) as u8,
                    (i + choice as usize % (n - i)) as u8,
                ));
            }
        }
        sample.weight = (next(&mut seed) >> 16) as u16 | 1;
        let (pairs, groups) = [
            (0, 4),
            (0, 1),
            (0, 2),
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 0),
            (0, 0),
        ][trial % 8];
        for id in 0..4u8 {
            let mut lo = [0; B];
            let mut hi = [0; B];
            for v in lo[..n].iter_mut().chain(&mut hi[..n]) {
                *v = values[(next(&mut seed) >> 12) as usize % values.len()];
            }
            lo[..n].sort_unstable();
            hi[..n].sort_unstable_by(|a, b| b.cmp(a));
            if id < pairs {
                sample.layers.push(Layer::Pair(2 * id, lo, 2 * id + 1, hi));
            } else if groups != 0 {
                let mut t = std::array::from_fn(|i| lo[i].min(hi[i]));
                if id % 2 == 0 {
                    t[..n].rotate_left(n / 4);
                    t[n - n / 4..n].fill(0);
                }
                sample
                    .layers
                    .push(Layer::Single(2 * pairs + id % groups, t));
            }
        }
        let actor = cases::one(sample, 1 + trial % 13);
        let plan = cases::compare(&actor, true);
        let kit = cases::Kit::new(&plan, 0).unwrap();
        for _ in 0..8 {
            let x = std::array::from_fn(|_| (next(&mut seed) >> 10) as u16 % (Q + 2));
            let direct = kit.scalar(&x);
            let draws = kit.render::<true, true>(&x);
            assert_eq!(direct, draws.spans[..draws.used]);
        }
    }
}
