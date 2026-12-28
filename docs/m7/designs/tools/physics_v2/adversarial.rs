use super::*;

fn unit_box(center: [f64; 3]) -> ObbWorld {
    ObbWorld {
        center,
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        half_ext: [0.25; 3],
    }
}

fn query(base: [f64; 3]) -> UprightCapsuleQuery {
    UprightCapsuleQuery {
        base,
        half_height: 0.5,
        radius: 0.25,
        window_slot: 0,
        epoch: 1,
        handle_gen: 37,
        query_mask: 1,
        exclusion_hash: 3,
        excluded_leaf: None,
    }
}

#[test]
fn p2_window_includes_the_radius_and_the_raised_cap() {
    let origin = [50_000.0; 3];
    let boxes = [
        unit_box(origin),
        unit_box([50004.8125, 50000.0, 50000.0]),
        unit_box([50000.0, 50004.8125, 50000.0]),
    ];
    let tree = build_bvh(&boxes);
    let window = overlap::fill(origin, &tree, &mut 0).unwrap();
    assert_eq!(window.count_and_flags, 1);
    let tag = QbvhWindowTag24 {
        handle_gen: 37,
        epoch: 1,
        query_mask: 1,
        exclusion_hash: 3,
    };
    let scene = WindowScene {
        obbs: &boxes,
        bvh: &tree,
        windows: &[window],
        tags: &[tag],
    };
    let mut from_cache = 0;
    for q in [
        query([50004.4375, 50000.0, 50000.0]),
        query([50000.0, 50003.4375, 50000.0]),
        UprightCapsuleQuery {
            window_slot: u16::MAX,
            ..query(origin)
        },
    ] {
        let result = scene.probe(&q, &mut 0, &mut from_cache);
        assert_eq!(result, scene.bvh_query(&q, &mut 0));
        assert_eq!(result.0, 1);
    }
    assert_eq!(from_cache, 0);
    // Same hash, different live exclusion. Exclusions must not be baked into the fill.
    let mut q = query(origin);
    assert_eq!(scene.probe(&q, &mut 0, &mut from_cache).0, 1);
    q.excluded_leaf = Some(0);
    assert_eq!(scene.probe(&q, &mut 0, &mut from_cache).0, 0);
    assert_eq!(from_cache, 2);
    assert!(overlap::fill(origin, &build_bvh(&[boxes[0]; 9]), &mut 0).is_none());
    assert!(overlap::fill(origin, &build_bvh(&[]), &mut 0).is_none());
}

#[test]
fn p2_far_origin_tangency_is_closed_and_one_ulp_outside_is_clear() {
    let cube = unit_box([50_000.0; 3]);
    let mut q = query([50000.5, 50000.0, 50000.0]);
    assert_eq!(
        analytic_upright_capsule_obb(&q, &cube),
        (true, 0.0, [1.0, 0.0, 0.0])
    );
    q.base[0] = f64::from_bits(q.base[0].to_bits() + 1);
    assert!(!analytic_upright_capsule_obb(&q, &cube).0);
    q.base[0] = 50000.2500005;
    let (_, depth, _) = analytic_upright_capsule_obb(&q, &cube);
    assert!((f64::from(depth) + 0.2499995).abs() < 1e-8);

    // Translating by one metre must not change a hit. With the old f32
    // support the direct tree missed both. The warm filter missed only
    // the negative edge, where the truncated rank crosses a bin boundary.
    let a = std::f32::consts::FRAC_1_SQRT_2;
    let tag = QbvhWindowTag24 {
        handle_gen: 37,
        epoch: 1,
        query_mask: 1,
        exclusion_hash: 3,
    };
    for origin in [0.0, -50_000.0, 50_000.0] {
        for edge in [origin - 0.5, origin + 0.5] {
            let shape = ObbWorld {
                center: [edge - f64::from(a), 0., 0.],
                axes: [[a, 0., -a], [0., 1., 0.], [a, 0., a]],
                half_ext: [0.5; 3],
            };
            let tree = build_bvh(&[shape]);
            let window = overlap::fill([origin, 0., 0.], &tree, &mut 0).unwrap();
            let scene = WindowScene {
                obbs: &[shape],
                bvh: &tree,
                windows: &[window],
                tags: &[tag],
            };
            for (delta, want) in [(1e-8, true), (4e-8, false)] {
                let q = query([edge + 0.25 + delta, 0., 0.]);
                let (hit, distance, _) = analytic_upright_capsule_obb(&q, &shape);
                assert_eq!(hit, want);
                let mut reused = 0;
                let result = (u32::from(hit), distance);
                assert_eq!(scene.probe(&q, &mut 0, &mut reused), result);
                assert_eq!(reused, 1);
                assert_eq!(scene.bvh_query(&q, &mut 0), result);
            }
            let mut large = query([edge + 64.0 + 8e-7, 0., 0.]);
            large.radius = 64.0;
            let mut reused = 0;
            assert!(analytic_upright_capsule_obb(&large, &shape).0);
            assert_eq!(scene.probe(&large, &mut 0, &mut reused).0, 1);
            assert_eq!(reused, 0);
        }
    }
    // An uncertified transform cannot authorize rejection by a cached box.
    let mut singular = cube;
    singular.axes[0] = [0.; 3];
    assert!(overlap::fill(cube.center, &build_bvh(&[singular]), &mut 0).is_none());
}

#[test]
fn p2_preserve_grazing_hits_on_both_paths() {
    // Select world axes and compute support of the actual narrow-phase set A^-1(box + ball).
    // Query against the exact extremum and small offsets on either side of it.
    fn dot(x: [f64; 3], y: [f64; 3]) -> f64 {
        (x[0] * y[0] + x[1] * y[1]) + x[2] * y[2]
    }
    fn cross(x: [f64; 3], y: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|k| x[(k + 1) % 3] * y[(k + 2) % 3] - x[(k + 2) % 3] * y[(k + 1) % 3])
    }
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x23516205);
    let (mut hits, mut old_missed, mut reuses) = (0u32, 0, 0);
    for step in 0..131072 {
        let (sy, cy) = det_sin_cos_f32(rng.f32_range(-3.14, 3.14));
        let (sp, cp) = det_sin_cos_f32(rng.f32_range(-1.55, 1.55));
        let (sr, cr) = det_sin_cos_f32(rng.f32_range(-3.14, 3.14));
        let (a, b) = ([cy, 0., -sy], [sy * sp, cp, cy * sp]);
        let x = v3_add(v3_scale(a, cr), v3_scale(b, sr));
        let y = v3_sub(v3_scale(b, cr), v3_scale(a, sr));
        let z = v3_cross(x, y);
        let axes = [x, y, z];
        let origin = [0., -50000., 50000., 66000.][step % 4];
        let center = [0, 1, 2].map(|_| origin + rng.f64_range(-0.0625, 0.0625));
        let half_ext = [0, 1, 2].map(|_| rng.f32_range(0., 1.));
        let obb = ObbWorld {
            center,
            axes,
            half_ext,
        };
        let [a, b, c] = axes.map(|v| v.map(f64::from));
        let det = dot(a, cross(b, c));
        let cols = [cross(b, c), cross(c, a), cross(a, b)];
        let inv = [0, 1, 2].map(|k| cols.map(|v| v[k] / det));
        let k = (step / 4) % 3;
        let side = if step % 7 < 4 { -1.0 } else { 1.0 };
        let n = dot(inv[k], inv[k]).sqrt();
        let r = rng.f32_range(0.001, 0.65);
        let hh = rng.f32_range(0., 0.48);
        let local = [0, 1, 2].map(|i| {
            side * (f64::from(half_ext[i]).copysign(inv[k][i]) + f64::from(r) * inv[k][i] / n)
        });
        let world = [0, 1, 2].map(|i| dot(inv[i], local) + center[i]);
        let e = [0, 1, 2].map(|i| {
            f64::from(
                (x[i].abs() * half_ext[0] + y[i].abs() * half_ext[1]) + z[i].abs() * half_ext[2],
            )
        });
        let old_lo = [0, 1, 2].map(|i| center[i] - e[i]);
        let old_hi = [0, 1, 2].map(|i| center[i] + e[i]);
        let tree = build_bvh(&[obb]);
        let window = overlap::fill([origin; 3], &tree, &mut 0).unwrap();
        let scene = WindowScene {
            obbs: &[obb],
            bvh: &tree,
            windows: &[window],
            tags: &[QbvhWindowTag24 {
                handle_gen: 1,
                epoch: 1,
                query_mask: 1,
                exclusion_hash: 0,
            }],
        };
        for offset in [-1e-7, -1e-8, 0., 1e-8, 1e-7] {
            let mut base = world;
            if k == 1 && side < 0. {
                base[1] -= 2.0 * f64::from(hh);
            }
            base[k] += side * offset;
            let q = UprightCapsuleQuery {
                base,
                half_height: hh,
                radius: r,
                window_slot: 0,
                handle_gen: 1,
                excluded_leaf: None,
                epoch: 1,
                query_mask: 1,
                exclusion_hash: 0,
            };
            let (h, d, _) = analytic_upright_capsule_obb(&q, &obb);
            let want = (u32::from(h), d);
            let direct = scene.bvh_query(&q, &mut 0);
            let warm = scene.probe(&q, &mut 0, &mut reuses);
            assert_eq!(direct, want, "direct {step} {k} {side} {offset}");
            assert_eq!(warm, want, "warm {step} {k} {side} {offset}");
            hits += u32::from(h);
            let (lo, hi) = q.bounds();
            if h && !aabb_overlap_f64(lo, hi, old_lo, old_hi) {
                old_missed += 1;
            }
        }
    }
    // These deliberately target the outer support. Do not interpret
    // the observed rate as a frequency for ordinary gameplay.
    assert!(hits > 300_000 && old_missed > 90_000);
    eprintln!("P2 boundary sample: {hits} analytic hits, {old_missed} former box misses");
    assert_eq!(reuses, 131072 * 5);
}

#[test]
fn p3_a_clear_end_does_not_clear_an_uncertified_chord() {
    let mut b = MoverSupportSoa8V2::default();
    b.safe_radius_m[0] = 2.0;
    b.px[0] = -2.25;
    assert!(!b.certified_clear(0, 1.0, 0.0, 0.35, 0.02, 0));
    b.px[0] = -1.0;
    assert!(b.certified_clear(0, 1.0, 0.0, 0.35, 0.02, 0));
    b.vy[0] = 0.001;
    assert!(!b.certified_clear(0, 1.0, 0.0, 0.35, 0.02, 0));
    b.vy[0] = 0.0;
    b.safe_radius_m[0] = f32::INFINITY;
    assert!(!b.certified_clear(0, 1.0, 0.0, 0.35, 0.02, 0));
    assert!(!b.certified_clear(8, 1.0, 0.0, 0.35, 0.02, 0));
}

#[test]
fn p3_capsule_stops_at_the_first_head_strike_and_can_leave() {
    let pos = [48_000.0, 0.0, 0.0];
    let mut statics = [
        StaticSphere {
            pos: [48004.0, 0.0, 0.0],
            rad: 0.1,
        },
        StaticSphere {
            pos: [48002.0, 0.6, 0.0],
            rad: 0.1,
        },
    ];
    let expected = 48002.0 - ((0.1f32 as f64 + 0.35f32 as f64).powi(2) - 0.15 * 0.15).sqrt();
    for _ in 0..2 {
        let tree =
            build_box_bvh(&statics.map(|s| (s.pos.map(|x| x - 0.101), s.pos.map(|x| x + 0.101))));
        let hit = full_capsule_sweep_actor(pos, [6.0, 0.0, 0.0], 1.0, &statics, &tree, &mut 0);
        assert!((hit[0] - expected).abs() < 1e-10);
        let back = full_capsule_sweep_actor(hit, [-1.0, 0.0, 0.0], 1.0, &statics, &tree, &mut 0);
        assert_eq!(back[0], hit[0] - 1.0);
        statics.reverse();
    }
}

#[test]
fn p3_capsule_matches_minimization_and_bisection_for_oblique_paths() {
    // Independent oracle. Minimize point-to-segment distance in time by
    // convex ternary search, then bisect the decreasing branch for entry.
    let mut rng = SplitMix64::new(37238);
    let mut hits = 0;
    for _ in 0..12000 {
        let p = [0; 3].map(|_| rng.f64_range(-1.0, 1.0));
        let v = [0; 3].map(|_| rng.f64_range(-3.0, 3.0));
        let half = rng.f64_range(0.0, 1.0);
        let r = rng.f64_range(0.0, 0.75);
        let gap = |t: f64| {
            let [x, y, z] = [0, 1, 2].map(|k| p[k] + t * v[k]);
            x * x + z * z + (y.abs() - half).max(0.0).powi(2) - r * r
        };
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..100 {
            let (a, b) = ((2.0 * lo + hi) / 3.0, (lo + 2.0 * hi) / 3.0);
            if gap(a) < gap(b) {
                hi = b;
            } else {
                lo = a;
            }
        }
        let got = sweep::upright(p, v, half, r);
        if gap(hi) > 0.0 {
            assert_eq!(got, None);
        } else {
            lo = 0.0;
            for _ in 0..64 {
                let m = (lo + hi) * 0.5;
                if gap(m) > 0.0 {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            assert!((got.unwrap() - hi).abs() < 1e-11);
            hits += 1;
        }
    }
    assert!(hits > 1000);
}

#[test]
fn p15_exact_grazing_miss_below_f64_resolution() {
    let mut pr = SweptProjectile {
        p0: [-1.0, 1.0, 0.0],
        vel: [2.0, 0.0, 0.0],
        tgt_p0: [0.0; 3],
        tgt_vel: [0.0; 3],
        rad_sum: 1.0,
    };
    assert_eq!(swept_relative_toi(&pr, 1.0), Some(0.5));
    pr.tgt_p0[1] = -f32::from_bits(1);
    assert_eq!(swept_relative_toi(&pr, 1.0), None);
    pr.tgt_p0[1] = f32::from_bits(1);
    assert_eq!(swept_relative_toi(&pr, 1.0), Some(0.5));
    pr.vel[1] = f32::NAN;
    assert_eq!(swept_relative_toi(&pr, 1.0), None);
}

#[test]
fn p15_closed_endpoint_distinguishes_a_miss_that_rounds_to_dt() {
    let mut pr = SweptProjectile {
        p0: [2.0, 0.0, 0.0],
        vel: [-1.0, 0.0, 0.0],
        tgt_p0: [0.0; 3],
        tgt_vel: [0.0; 3],
        rad_sum: 1.0,
    };
    assert_eq!(swept_relative_toi(&pr, 1.0), Some(1.0));
    pr.tgt_p0[0] = -f32::from_bits(1);
    assert_eq!(swept_relative_toi(&pr, 1.0), None);
    pr.p0 = [1.0, 0.0, 0.0];
    pr.vel[0] = -f32::from_bits(1);
    assert_eq!(swept_relative_toi(&pr, 1.0), Some(1.0));
    assert_eq!(swept_relative_toi(&pr, 0.0), None);
}

#[test]
fn p7_closed_lower_face_and_integer_plane_zero_radius_contacts() {
    for k in 0..3 {
        let mut brick = BrickBits512 { bits: [0; 64] };
        let (w, b) = BrickBits512::index(7, 7, 7);
        brick.bits[w] |= 1 << b;
        for r in [0.0, 0.25, 1.0, 8.0] {
            let mut p = [7.5; 3];
            p[k] = 8.0 + r;
            assert_eq!(brick.nearest_row(p, r, &mut 0), (true, 0.0));
            assert_eq!(brick.narrowphase_sphere(p, r, &mut 0), (true, 0.0));
        }
    }
}

#[test]
fn p7_nearest_solid_intervals_match_all_4096_voxels() {
    let mut rng = SplitMix64::new(229386);
    for _ in 0..500 {
        let b = BrickBits512 {
            bits: std::array::from_fn(|_| rng.next_u64() & rng.next_u64()),
        };
        let p = [0; 3].map(|_| rng.f32_range(-8.0, 24.0));
        let r = rng.f32_range(0.0, 20.0);
        let mut best = -1.0f32;
        for at in 0..4096 {
            if b.bits[at / 64] & (1 << (at % 64)) != 0 {
                if let Some(depth) = voxel_overlap(p, r, [(at >> 4) & 15, at >> 8, at & 15]) {
                    best = best.max(depth);
                }
            }
        }
        assert_eq!(b.nearest_row(p, r, &mut 0), (best >= 0.0, best));
    }
}

#[test]
fn p14_closed_quad_faces_and_sub_ulp_candidate_spacing() {
    let origin = [0.; 3];
    let tangent = [0., 0., 2. * NEAR_QUAD[2], NEAR_QUAD[2]];
    assert!(near_quad_hits_sphere(origin, &tangent));
    assert_eq!(first_clear_mask(origin, &[tangent], &mut 0), 2);
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xa014);
    for x in [128., -50000., 0., 1e8] {
        let first = [x, 0., 0.];
        for _ in 0..1024 {
            let blockers = std::array::from_fn::<_, 64, _>(|_| {
                [
                    x + rng.f32_range(-0.4, 1.4),
                    rng.f32_range(-0.4, 0.4),
                    rng.f32_range(-0.4, 0.4),
                    rng.f32_range(0., 0.22),
                ]
            });
            assert_eq!(
                first_clear_mask(first, &blockers, &mut 0),
                first_clear_candidate(first, &blockers, &mut 0)
            );
        }
    }
}

#[test]
fn p13_exponential_range_reduction_preserves_every_tie() {
    // Prior integer reduction, including the original polynomial.
    fn reference(x: f64) -> f64 {
        if x < -700. {
            return 0.;
        }
        let n = (x * std::f64::consts::LOG2_E).det_round();
        let f = x - n * std::f64::consts::LN_2;
        let mut p = 1.0 / 3_628_800.0;
        for c in [
            1.0 / 362880.0, 1.0 / 40320.0, 1.0 / 5040.0, 1.0 / 720.0, 1.0 / 120.0,
            1.0 / 24.0, 1.0 / 6.0, 0.5, 1.0, 1.0,
        ] {
            p = c + f * p;
        }
        p * f64::from_bits(((1023 + n as i64) as u64) << 52)
    }

    let check = |x| assert_eq!(det_exp_neg_f64(x).to_bits(), reference(x).to_bits(), "{x}");
    for x in [0., -0., -f64::from_bits(1), -700., -700.0f64.next_up(), -700.0f64.next_down()] {
        check(x);
    }
    for k in 0..=1010 {
        let center = -(f64::from(k) + 0.5) * std::f64::consts::LN_2;
        for x in [center.next_down(), center, center.next_up()] {
            check(x);
        }
    }
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xf013);
    for _ in 0..16384 {
        check(rng.f64_range(-701., 0.));
    }
}

#[test]
fn p13_batch_matches_scalar_bits_across_bands_and_tails() {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xb013);
    for n in [0, 1, 3, 8, 17, 64, 129, 257] {
        for (lo, hi, z, dt) in [
            (0.25, 0.25, 0., 1.),
            (0.25f32.next_up(), 0.75, 0., 1.),
            (0.75, 0.75, 0., 1.),
            (0.75f32.next_up(), 1., 0., 1.),
            (0., 3000., 0.6, 1. / 15.),
            (20., 52., 0.6, 1. / 60.),
            (0., 3000., 1.0f32.next_down(), 1. / 30.),
            (0., 3000., 1., 1.),
            (0., 3000., 1.0f32.next_up(), 1. / 120.),
            (20., 52., 1.4, 1. / 60.),
            (0., 3000., 1.4, 1. / 60.),
            (0.01, 3000., 10000., 1.),
            (0., 0., f32::MAX, 1.),
            (0., 3000., 0.7, 0.),
        ] {
            let mut x: Vec<_> = (0..n).map(|_| rng.f32_range(-2., 2.)).collect();
            let mut v: Vec<_> = (0..n).map(|_| rng.f32_range(-3., 3.)).collect();
            let mut w: Vec<_> = (0..n).map(|_| rng.f32_range(lo, hi)).collect();
            if n >= 3 {
                x[0] = -0.;
                v[0] = 0.;
                w[0] = lo;
                w[n - 1] = hi;
            }
            let mut xs = vec![0.; n];
            let mut vs = vec![0.; n];
            let work = spring_batch(&x, &v, &w, z, dt, &mut xs, &mut vs);
            assert_eq!(work, n as u64 * if z == 1. { 1 } else { 2 });
            for i in 0..n {
                let (px, pv) = closed_form_spring_step(x[i], v[i], w[i], z, dt);
                assert_eq!(
                    (xs[i].to_bits(), vs[i].to_bits()),
                    (px.to_bits(), pv.to_bits()),
                    "lane {i} of {n}, z {z}, w {}, dt {dt}", w[i]
                );
            }
        }
    }
}

#[test]
fn p13_zero_frequency_critical_limit_and_large_damping() {
    for zeta in [0., 0.99999, 1., 1.00001, 1.4, 10_000.] {
        assert_eq!(
            closed_form_spring_step(1., -4., 0., zeta, 0.125),
            (0.5, -4.)
        );
        assert_eq!(closed_form_spring_step(1., -4., 20., zeta, 0.), (1., -4.));
    }
    let (x, v) = closed_form_spring_step(1., 0., 100., 10_000., 1.);
    assert!((x - 0.99501246).abs() < 2e-7 && (v + 0.004975062).abs() < 1e-8);
}

#[test]
fn p13_matrix_exponential_matches_scaled_series_and_dissipates() {
    // Independent scaled Taylor expansion of exp(h A), then squaring.
    type M = [[f64; 2]; 2];
    fn mul(a: M, b: M) -> M {
        std::array::from_fn(|i| std::array::from_fn(|j| a[i][0] * b[0][j] + a[i][1] * b[1][j]))
    }
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xa013);
    for i in 0..8000 {
        let x = rng.f32_range(-1., 1.);
        let v = rng.f32_range(-4., 4.);
        let w = rng.f32_range(0.001, 3000.);
        let z = match i % 6 {
            0 => 1.,
            1 => 0.,
            2 => rng.f32_range(0.9999, 1.0001),
            3 => rng.f32_range(0., 0.999),
            4 => rng.f32_range(1., 8.),
            _ => rng.f32_range(10., 1000.),
        };
        let h = rng.f32_range(0., 0.0334);
        let (got_x, got_v) = closed_form_spring_step(x, v, w, z, h);
        let [x, v, w, z, h] = [x, v, w, z, h].map(f64::from);
        let (gx, gv) = (f64::from(got_x), f64::from(got_v));
        let mut f = w * h;
        let mut squares = 0;
        while f * (1. + 2. * z) > 0.125 {
            f *= 0.5;
            squares += 1;
        }
        let a = [[0., f], [-f, -2. * z * f]];
        let mut sum = [[1., 0.], [0., 1.]];
        let mut term = sum;
        for k in 1..=16 {
            term = mul(term, a);
            for p in 0..2 {
                for q in 0..2 {
                    term[p][q] /= k as f64;
                    sum[p][q] += term[p][q];
                }
            }
        }
        for _ in 0..squares {
            sum = mul(sum, sum);
        }
        let rx = sum[0][0] * x + sum[0][1] * v / w;
        let rv = sum[1][0] * w * x + sum[1][1] * v;
        assert!((gx - rx).abs() <= 1e-7 * (1. + rx.abs()));
        assert!(
            (gv - rv).abs() <= 1e-7 * (1. + rv.abs()),
            "got {gv} want {rv} z {z}"
        );
        assert!(w * w * gx * gx + gv * gv <= (1. + 3e-7) * (w * w * x * x + v * v));
    }
}

#[test]
fn p1_huge_aabb_aliases_and_reclassification_use_fixed_output_capacity() {
    const N: usize = 512;
    let mut bodies = vec![
        BodyAabb64 {
            min: [-0.25; 3],
            max: [0.25; 3],
            vel: [0.; 3],
            pad_flags: [0; 7]
        };
        N
    ];
    let mut hash = PersistentWakeHash3D::new(N);
    let mut rebuilt = WakeCells::new(N);
    let mut out = Vec::with_capacity(N);
    let ptr = out.as_ptr();
    for (i, b) in bodies.iter().enumerate() {
        hash.insert(i, b.min, b.max);
    }
    for pass in 0..4 {
        if pass > 0 {
            for i in (0..N).step_by(7) {
                let r = match pass {
                    1 => 0.251,
                    2 => 1e20,
                    _ => 0.25,
                };
                let b = &mut bodies[i];
                b.min = [-r; 3];
                b.max = [r; 3];
                hash.update_moved(i, b.min, b.max);
            }
        }
        rebuilt.clear();
        for (i, b) in bodies.iter().enumerate() {
            rebuilt.push(i, b.min, b.max);
        }
        for r in [0., 0.125, 2.25, 1e20, f32::MAX] {
            let mut tests = 0;
            hash.query_aabb([-r; 3], [r; 3], &bodies, &mut out, &mut tests);
            assert!(tests <= N as u64);
            assert!(out.iter().copied().eq(0..N as u32));
            assert_eq!(out.as_ptr(), ptr);
            tests = 0;
            rebuilt.query_aabb([-r; 3], [r; 3], &bodies, &mut out, &mut tests);
            assert!(tests <= 2 * N as u64);
            assert!(out.iter().copied().eq(0..N as u32));
            assert_eq!(out.as_ptr(), ptr);
        }
    }
}

#[test]
fn p14_lateral_tracks_keep_tangencies_high_bits_and_overflow() {
    let tangent = [0., 0., 2. * NEAR_QUAD[2], NEAR_QUAD[2]];
    for n in [1usize, 63, 64, 65, 257] {
        let mut blockers = vec![[0., 2., 0., 0.125]; n];
        blockers[n - 1] = tangent;
        let mut work = 0;
        let track = CameraTrack::new([0., 0.], &blockers, &mut work);
        assert_eq!(track.first_clear(0., &mut work), 2);
        assert_eq!(track.first_clear(1., &mut work), 1);
        assert!(work >= n as u64);
    }
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xf014);
    // Multiple independent tracks with both sparse and saturated masks.
    for n in [0, 1, 37, 63, 64, 65, 125] {
        for case in 0..128 {
            let x = [0., 128., -50000., 1e8][case % 4];
            let y = rng.f32_range(-10., 10.);
            let z = rng.f32_range(-10., 10.);
            let radius = if case % 3 == 0 { 2. } else { 0.25 };
            let blockers: Vec<_> = (0..n)
                .map(|_| {
                    [
                        x + rng.f32_range(-2., 2.),
                        y + rng.f32_range(-1., 1.),
                        z + rng.f32_range(-1., 1.),
                        rng.f32_range(0., radius),
                    ]
                })
                .collect();
            let track = CameraTrack::new([y, z], &blockers, &mut 0);
            for _ in 0..16 {
                let eye_x = x + rng.f32_range(-3., 3.);
                assert_eq!(
                    track.first_clear(eye_x, &mut 0),
                    first_clear_candidate([eye_x, y, z], &blockers, &mut 0)
                );
            }
        }
    }
}

#[test]
fn p1_projected_cells_match_brute_force_across_wrap_and_level_changes() {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xa102);
    for n in [0, 1, 63, 64, 65, 191, 2051] {
        let mut index = PersistentWakeHash3D::new(n);
        let mut bodies = vec![
            BodyAabb64 {
                min: [-0.25; 3],
                max: [0.25; 3],
                vel: [0.; 3],
                pad_flags: [0; 7],
            };
            n
        ];
        let mut out = Vec::with_capacity(n);
        let start = out.as_ptr();
        for (i, b) in bodies.iter().enumerate() {
            index.insert(i, b.min, b.max);
        }
        for step in 0..32 {
            for (i, b) in bodies.iter_mut().enumerate() {
                if step != 0 && i % 3 != step % 3 {
                    continue;
                }
                let cell = [0, 1, 2].map(|_| rng.f32_range(-42., 42.));
                let size = [0, 1, 2].map(|_| rng.f32_range(0., 14.));
                (b.min, b.max) = match (step, i % 8) {
                    (27.., 0) => ([-f32::MAX, -1., 1.], [f32::MAX, 1., 2.]),
                    (27.., 1) => ([1e30; 3], [1e30; 3]),
                    (_, 0) => ([-f32::from_bits(1); 3], [0.5; 3]),
                    (_, 1) => (cell, cell),
                    (_, 2) => (cell, cell.map(|x| x + 0.5)),
                    (_, 3) => (cell, cell.map(|x| x + 0.5001)),
                    (_, 4) => (cell, cell.map(|x| x + 0.1)),
                    _ => (cell, v3_add(cell, size)),
                };
                index.update_moved(i, b.min, b.max);
                index.update_moved(i, b.min, b.max);
            }
            for turn in 0..24 {
                let (lo, hi) = if n == 0 || turn == 0 {
                    ([-f32::MAX; 3], [f32::MAX; 3])
                } else {
                    let b = bodies[rng.next_u32() as usize % n];
                    match turn % 4 {
                        0 => (b.min, b.max),
                        1 => (b.min, b.min),
                        2 => (b.max, b.max),
                        _ => {
                            let p = [0, 1, 2].map(|_| rng.f32_range(-80., 80.));
                            (p, p.map(|x| x + 32.))
                        }
                    }
                };
                let mut tests = 0;
                index.query_aabb(lo, hi, &bodies, &mut out, &mut tests);
                let expected = bodies
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| aabb_overlap(lo, hi, b.min, b.max).then_some(i as u32));
                assert!(
                    out.iter().copied().eq(expected),
                    "n={n} step={step} query={turn}"
                );
                assert_eq!(out.as_ptr(), start);
                assert!(tests <= n as u64);
            }
        }
    }
}

#[test]
fn p2_window_filter_retains_closed_contacts_at_every_binary16_endpoint() {
    for h in 0..=u16::MAX {
        let v = f64::from(f16_to_f32(h));
        if !v.is_finite() {
            continue;
        }
        let x = v.clamp(-4.5, 4.5);
        for q in [x.next_down(), x, x.next_up(), -4.5, -0., 0., 4.5] {
            let above = window_key(q, false) <= f16_key(h);
            let below = window_key(q, true) >= f16_key(h);
            assert!(q > v || above, "lost maximum {h:04x} at {q}");
            assert!(q < v || below, "lost minimum {h:04x} at {q}");
            // The worst quantization step in the cube is 1/256 m.
            assert!(q <= v + 1. / 256. || !above);
            assert!(q >= v - 1. / 256. || !below);
        }
    }
}

#[test]
fn p2_partial_windows_match_full_tree_on_edges_and_live_exclusions() {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xa202);
    let tag = QbvhWindowTag24 {
        handle_gen: 37,
        epoch: 1,
        query_mask: 1,
        exclusion_hash: 3,
    };
    for trial in 0..256 {
        let c = [0., 0.125, -50_000.125, 66_000.][trial / 8 % 4];
        let origin = [c, -c, c];
        let n = 1 + trial % 8;
        let boxes: Vec<_> = (0..n)
            .map(|_| unit_box(origin.map(|x| x + rng.f64_range(-3., 3.))))
            .collect();
        let tree = build_bvh(&boxes);
        let w = overlap::fill(origin, &tree, &mut 0).unwrap();
        let scene = WindowScene {
            obbs: &boxes,
            bvh: &tree,
            windows: &[w],
            tags: &[tag],
        };
        for i in 0..64 {
            let mut q = query(boxes[i % n].center);
            q.base[0] += match i / n % 5 {
                0 => 0.5,
                1 => -0.5,
                _ => rng.f64_range(-0.6, 0.6),
            };
            if i % 3 == 0 {
                q.excluded_leaf = Some((i % n) as u32);
            }
            let mut reused = 0;
            assert_eq!(
                scene.probe(&q, &mut 0, &mut reused),
                scene.bvh_query(&q, &mut 0)
            );
            assert_eq!(reused, 1);
            let corrupt = QbvhWindow128 {
                count_and_flags: w.count_and_flags | 16,
                ..w
            };
            let stale = WindowScene {
                windows: &[corrupt],
                ..scene
            };
            assert_eq!(
                stale.probe(&q, &mut 0, &mut reused),
                scene.bvh_query(&q, &mut 0)
            );
            assert_eq!(reused, 1);
        }
    }
}
