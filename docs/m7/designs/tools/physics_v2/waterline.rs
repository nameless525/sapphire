//! P8 station query for spatially constant damping over one station patch.
//! The direct and local-rotation trials use the same prior displacement,
//! full Jacobian, accepted point, stopping test and fallback. A bad cache
//! can cost work. It cannot waive a residual test.

use super::*;

const STATIONS: usize = 256;
const TICKS: usize = 4;
const FIRST: u64 = 741; // 12.35 s
const ROTATION: f64 = 1.0 / 16.;
type Seed = [f32; 2];
type Point = [f64; 2];
type Phases = [[f64; 2]; 8];

#[derive(Default, Clone, Copy)]
struct Band {
    k: Point,
    b: Point,
    a: f64,
    omega: f64,
}

#[derive(Default)]
struct Sea {
    band: [Band; 8],
    max_k: f64,
    tolerance_sq: f64,
}

#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    height: f32,
    normal: [f32; 3],
    velocity: [f32; 3],
}

#[derive(Default)]
struct Work {
    phases: u64,
    rotations: u64,
}

#[inline]
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// Guard limits apply to the actual directions, including their f32 rounding.
/// For D(q) the horizontal displacement, ||D'|| <= L < 1 implies
/// ||q - q*|| <= ||q+D(q)-x||/(1-L), independent of how q was proposed.
impl Sea {
    fn cook(waves: &[GerstnerWave; 8]) -> Option<Self> {
        let mut sea = Sea::default();
        let (mut l, mut h, mut displacement, mut amplitude) = (0., 0., 0., 0.);
        for (out, w) in sea.band.iter_mut().zip(waves) {
            let [x, z, k, a, omega, q] =
                [w.dx, w.dz, w.k, w.amp, w.omega, w.q_steep].map(f64::from);
            let d = [x, z];
            let b = d.map(|x| x * q * a);
            let k = d.map(|x| x * k);
            let len = dot(k, k).sqrt();
            let offset = dot(b, b).sqrt();
            if !(len <= 8. && omega.abs() <= 32.) {
                return None;
            }
            l += len * offset;
            h += len * a.abs();
            displacement += offset;
            amplitude += a.abs();
            sea.max_k = sea.max_k.max(len);
            *out = Band { k, b, a, omega };
        }
        if !(l <= 0.65 && h <= 4. && displacement <= 4. && amplitude <= 2.) {
            return None;
        }
        // Two micrometres in q, at most eight in height. The 20 nm guard
        // covers phase and local Taylor error on this bounded f64 fixture.
        let tol = (1. - l) * 2e-6 - 2e-8;
        sea.tolerance_sq = tol * tol;
        Some(sea)
    }

    fn phase(&self, tick: u64) -> Option<[f64; 8]> {
        if tick > 1 << 37 {
            return None;
        }
        Some(self.band.map(|b| phase::tick_phase(b.omega, tick)))
    }

    #[inline]
    fn direct(&self, q: Point, t: &[f64; 8], terms: &mut Phases) {
        for i in 0..8 {
            let (s, c) = det_sin_cos_f64(dot(self.band[i].k, q) - t[i]);
            terms[i] = [s, c];
        }
    }

    /// Local rotation, once only. For |a|<=1/16 the complex fifth degree
    /// Taylor remainder is <= |a|^6/720 < 8.3e-11. No recurrence across
    /// ticks, Newton iterations, different bands or different stations.
    #[inline]
    fn rotate(&self, step: Point, terms: &mut Phases) {
        for (b, pair) in self.band.iter().zip(terms) {
            let a = dot(b.k, step);
            let a2 = a * a;
            let sin = a * (1. + a2 * (-1. / 6. + a2 * (1. / 120.)));
            let cos = 1. + a2 * (-0.5 + a2 * (1. / 24.));
            let [s, c] = *pair;
            *pair = [s * cos + c * sin, c * cos - s * sin];
        }
    }

    /// Evaluate only the horizontal mapping at rejected iterates. Reuse the
    /// accepted wave pairs for height, normal and *material* velocity.
    #[inline]
    fn horizontal(&self, terms: &Phases, damp: f64) -> (Point, [f64; 3]) {
        let (mut x, mut z, mut a, mut b, mut d) = (0., 0., 0., 0., 0.);
        for (w, &[s, c]) in self.band.iter().zip(terms) {
            let [kx, kz] = w.k;
            let [bx, bz] = w.b;
            x += bx * c;
            z += bz * c;
            a -= bx * s * kx;
            b -= bx * s * kz;
            d -= bz * s * kz;
        }
        // k and b are parallel. Constant damping preserves symmetry.
        (
            [x * damp, z * damp],
            [1. + a * damp, b * damp, 1. + d * damp],
        )
    }

    #[inline]
    fn sample(&self, terms: &Phases, [a, b, d]: [f64; 3], damp: f64) -> Sample {
        let (mut height, mut x, mut z, mut vx, mut vy, mut vz) = (0., 0., 0., 0., 0., 0.);
        for (w, &[s, c]) in self.band.iter().zip(terms) {
            let hc = w.a * c;
            height += w.a * s;
            x += hc * w.k[0];
            z += hc * w.k[1];
            vx += w.b[0] * w.omega * s;
            vy -= hc * w.omega;
            vz += w.b[1] * w.omega * s;
        }
        let normal = [
            (b * z - d * x) * damp,
            a * d - b * b,
            (b * x - a * z) * damp,
        ];
        let inv =
            1. / (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        Sample {
            height: (height * damp) as f32,
            normal: normal.map(|x| (x * inv) as f32),
            velocity: [vx, vy, vz].map(|x| (x * damp) as f32),
        }
    }

    fn query<const LOCAL: bool>(
        &self,
        p: &PontoonState,
        t: &[f64; 8],
        seed: &mut Seed,
        work: &mut Work,
    ) -> Option<Sample> {
        let x = [p.wx, p.wz].map(f64::from);
        let damp = f64::from(p.coast_damp);
        if !(x[0].abs() <= 21000. && x[1].abs() <= 21000. && (0.0..=1.).contains(&damp)) {
            return None;
        }
        let mut u = seed.map(f64::from);
        if !(dot(u, u) <= 25.) {
            u = [0.; 2];
        }
        let mut terms = [[0.; 2]; 8];
        let mut reuse = false;
        // Up to three Newton proposals, then at most 48 contractive
        // iterations. From error <= 9 m, 9 * 0.65^48 < 1.0e-8 m.
        for i in 0..=3 + 48 {
            if !reuse {
                self.direct([x[0] + u[0], x[1] + u[1]], t, &mut terms);
                work.phases += 8;
            }
            reuse = false;
            let (disp, j) = self.horizontal(&terms, damp);
            let r = [u[0] + disp[0], u[1] + disp[1]];
            if dot(r, r) <= self.tolerance_sq {
                *seed = u.map(|v| v as f32);
                return Some(self.sample(&terms, j, damp));
            }
            if i < 3 {
                let [a, b, d] = j;
                let inv = 1. / (a * d - b * b);
                let step = [(b * r[1] - d * r[0]) * inv, (b * r[0] - a * r[1]) * inv];
                let next = [u[0] + step[0], u[1] + step[1]];
                if dot(next, next) <= 25. {
                    if LOCAL
                        && i == 0
                        && dot(step, step) * self.max_k * self.max_k <= ROTATION * ROTATION
                    {
                        self.rotate(step, &mut terms);
                        work.rotations += 8;
                        reuse = true;
                    }
                    u = next;
                    continue;
                }
            }
            u = disp.map(|v| -v);
        }
        None
    }

    /// Independent fixed-point inversion and Taylor reference, with no
    /// reuse of the Newton displacement, Jacobian or local rotations.
    fn reference(&self, p: &PontoonState, t: &[f64; 8]) -> Sample {
        let [x, z] = [p.wx, p.wz].map(f64::from);
        let (mut u, mut v) = (x, z);
        let mut sample = Sample::default();
        for _ in 0..96 {
            let mut du = [1., 0., 0.];
            let mut dv = [0., 0., 1.];
            let mut velocity = [0.; 3];
            let mut surface = [0.; 3];
            for (w, &phase) in self.band.iter().zip(t) {
                let (s, c) = reference_sin_cos_f64(w.k[0] * u + w.k[1] * v - phase);
                let a = f64::from(p.coast_damp);
                let column = [w.b[0] * c, w.a * s, w.b[1] * c];
                let tangent = [-w.b[0] * s, w.a * c, -w.b[1] * s];
                for j in 0..3 {
                    surface[j] += column[j] * a;
                    velocity[j] -= tangent[j] * a * w.omega;
                    du[j] += tangent[j] * a * w.k[0];
                    dv[j] += tangent[j] * a * w.k[1];
                }
            }
            sample = Sample {
                height: surface[1] as f32,
                normal: v3_norm(v3_cross(dv.map(|a| a as f32), du.map(|a| a as f32))),
                velocity: velocity.map(|a| a as f32),
            };
            let (nu, nv) = (x - surface[0], z - surface[2]);
            if (nu - u).abs() + (nv - v).abs() < 1e-10 {
                break;
            }
            (u, v) = (nu, nv);
        }
        sample
    }
}

fn compare(got: Sample, want: Sample, err: &mut [f64; 3]) {
    let distance = |a: [f32; 3], b: [f32; 3]| f64::from(v3_len(v3_sub(a, b)));
    err[0] = err[0].max(f64::from((got.height - want.height).abs()));
    err[1] = err[1].max(distance(got.normal, want.normal));
    err[2] = err[2].max(distance(got.velocity, want.velocity));
}

fn moved(p: &PontoonState, tick: usize) -> PontoonState {
    let t = tick as f32 * (1. / 60.);
    PontoonState {
        wx: p.wx + p.vx * t,
        wz: p.wz + p.vz * t,
        ..*p
    }
}

fn run<const LOCAL: bool>(
    sea: &Sea,
    ps: &[PontoonState],
    seeds: &[Seed; STATIONS],
    out: &mut [[Sample; STATIONS]; TICKS],
    work: &mut Work,
) -> u64 {
    let mut seed = *seeds;
    *work = Work::default();
    let mut digest = Digest::new();
    for (tick, row) in out.iter_mut().enumerate() {
        let t = sea.phase(FIRST + tick as u64).unwrap();
        for ((p, u), s) in ps.iter().zip(&mut seed).zip(row) {
            let p = moved(p, tick);
            *s = sea.query::<LOCAL>(&p, &t, u, work).unwrap();
            let drag = -0.35 * (s.height - p.wy).max(0.) * (p.vy - s.velocity[1]);
            digest.push_f32(s.height);
            digest.push_f32(drag);
            for v in s.normal.into_iter().chain(s.velocity).chain(*u) {
                digest.push_f32(v);
            }
        }
    }
    digest.finish()
}

pub(super) fn benchmark(
    ps: &[PontoonState],
    waves: &[GerstnerWave; 8],
    old_err: f64,
) -> KernelResult {
    assert_eq!(ps.len(), STATIONS);
    let sea = Sea::cook(waves).unwrap();
    let mut seeds = [[0.; 2]; STATIONS];
    let t = sea.phase(FIRST - 1).unwrap();
    for (p, u) in ps.iter().zip(&mut seeds) {
        sea.query::<false>(p, &t, u, &mut Work::default()).unwrap();
    }
    let mut base = [[Sample::default(); STATIONS]; TICKS];
    let mut opt = base;
    let (mut b, mut o) = (Work::default(), Work::default());
    run::<false>(&sea, ps, &seeds, &mut base, &mut b);
    let digest = run::<true>(&sea, ps, &seeds, &mut opt, &mut o);
    let mut err = [0.; 3];
    for tick in 0..TICKS {
        let t = sea.phase(FIRST + tick as u64).unwrap();
        for (i, p) in ps.iter().enumerate() {
            let want = sea.reference(&moved(p, tick), &t);
            compare(base[tick][i], want, &mut err);
            compare(opt[tick][i], want, &mut err);
        }
    }
    let mut kept = seeds;
    for tick in 0..300 {
        let t = sea.phase(FIRST + tick as u64).unwrap();
        for (p, u) in ps.iter().zip(&mut kept) {
            let p = moved(p, tick);
            let got = sea.query::<true>(&p, &t, u, &mut Work::default()).unwrap();
            if tick >= 290 {
                compare(got, sea.reference(&p, &t), &mut err);
            }
        }
    }
    let pass = err[0] < 2e-5 && err[1] < 1e-3 && err[2] < 5e-4;
    assert!(pass, "P8 query error {err:?}");
    let neg_ok = verify_p8_negative_controls();
    let (base_us, opt_us) = bench_paired_us(
        18,
        || {
            run::<false>(
                black_box(&sea),
                black_box(ps),
                &seeds,
                black_box(&mut base),
                &mut b,
            )
        },
        || {
            run::<true>(
                black_box(&sea),
                black_box(ps),
                &seeds,
                black_box(&mut opt),
                &mut o,
            )
        },
    );
    let bytes = bytes_of!(ps, seeds, seeds, base, t, [[0.0f64; 2]; 8]) + size_of::<Sea>() as u64;
    KernelResult{
        id:"P8",name:"waterline_gerstner_buoyancy_v2",baseline_us:base_us,optimized_us:opt_us,
        cpu_saved_pct:pct_saved_f64(base_us,opt_us),
        work_metric:"full-range wave phases, 4 ticks (local rotations reported separately)",
        baseline_work:b.phases,optimized_work:o.phases,work_saved_pct:pct_saved_u64(b.phases,o.phases),
        mem_baseline_bytes:bytes,mem_optimized_bytes:bytes,mem_saved_pct:0.,
        oracle_max_err:err[0],neg_control_passed:neg_ok,
        parity_note:format!("{} local rotations; both arms vs fixed point incl. warm tail, height {:.3e} m, normal {:.3e}, velocity {:.3e} m/s; legacy slope height {:.3e} m",o.rotations,err[0],err[1],err[2],old_err),
        digest,invariant_ok:pass&&neg_ok,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pontoon() -> PontoonState {
        PontoonState {
            wx: 0.,
            wz: 0.,
            wy: -1.,
            vx: 0.,
            vy: 0.,
            vz: 0.,
            coast_damp: 1.,
        }
    }

    #[test]
    fn p8_rotation_remainder_at_both_ends() {
        let mut waves = [GerstnerWave {
            dx: 1.,
            dz: 0.,
            amp: 0.01,
            k: 8.,
            omega: 8.,
            q_steep: 0.25,
        }; 8];
        for (i, w) in waves.iter_mut().enumerate() {
            w.omega = i as f32 + 1.;
        }
        let sea = Sea::cook(&waves).unwrap();
        for tick in [0, 1, 741, 75_738_240_000, 1 << 37] {
            let t = sea.phase(tick).unwrap();
            for x in [1., 200., -20999.] {
                for delta in [-ROTATION, 0., ROTATION] {
                    let mut terms = [[0.; 2]; 8];
                    sea.direct([x, 0.], &t, &mut terms);
                    sea.rotate([delta / 8., 0.], &mut terms);
                    for (i, &[s, c]) in terms.iter().enumerate() {
                        let (a, b) = reference_sin_cos_f64(8. * x - t[i] + delta);
                        assert!((s - a).abs().max((c - b).abs()) < 2e-10);
                    }
                }
            }
        }
    }

    #[test]
    fn p8_storm_seek_and_stale_footprints_against_direct_fixed_point() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x8150);
        let mut err = [0.; 3];
        let mut w = Work::default();
        for scene in 0..32 {
            let mut waves = [GerstnerWave {
                dx: 1.,
                dz: 0.,
                amp: 0.05,
                k: 2.,
                omega: 8.,
                q_steep: 1.,
            }; 8];
            for wave in &mut waves {
                let (s, c) = det_sin_cos_f32(rng.f32_range(-3., 3.));
                wave.dx = c;
                wave.dz = s;
                wave.omega = rng.f32_range(-32., 32.);
                wave.k = rng.f32_range(0.05, 7.99);
                wave.q_steep = rng.f32_range(-8., 8.);
            }
            clamp_steepness(&mut waves);
            let sea = Sea::cook(&waves).unwrap();
            let t = sea.phase(75_738_240_000 + scene).unwrap();
            for i in 0..64 {
                let mut p = pontoon();
                p.wx = rng.f32_range(-21000., 21000.);
                p.wz = rng.f32_range(-21000., 21000.);
                p.coast_damp = if i % 8 == 0 { 0. } else { rng.f32_01() };
                let want = sea.reference(&p, &t);
                let old = match i % 4 {
                    0 => [f32::NAN, 0.],
                    1 => [4.99, 0.],
                    2 => [-2., 2.],
                    _ => [0.; 2],
                };
                let mut seed = old;
                let got = sea.query::<true>(&p, &t, &mut seed, &mut w).unwrap();
                compare(got, want, &mut err);
                let mut restored = old;
                let again = sea
                    .query::<true>(&p, &t, &mut restored, &mut Work::default())
                    .unwrap();
                assert_eq!(got.height.to_bits(), again.height.to_bits());
                assert_eq!(got.normal.map(f32::to_bits), again.normal.map(f32::to_bits));
                assert_eq!(
                    got.velocity.map(f32::to_bits),
                    again.velocity.map(f32::to_bits)
                );
                assert_eq!(seed.map(f32::to_bits), restored.map(f32::to_bits));
                if i % 8 == 0 {
                    assert_eq!(
                        (got.height, got.normal, got.velocity),
                        (0., [0., 1., 0.], [0.; 3])
                    );
                }
            }
        }
        assert!(err[0] < 2e-5 && err[1] < 1e-3 && err[2] < 5e-4, "{err:?}");
        assert!(w.rotations > 0 && w.phases > 8 * 2048);
    }

    #[test]
    fn p8_signed_chop_and_failed_query_preserve_seed() {
        let mut waves = [GerstnerWave {
            dx: 1.,
            dz: 0.,
            amp: 0.125,
            k: 2.,
            omega: 2.,
            q_steep: 1.,
        }; 8];
        waves[..4].iter_mut().for_each(|w| w.q_steep = -1.);
        assert!(Sea::cook(&waves).is_none());
        clamp_steepness(&mut waves);
        let sea = Sea::cook(&waves).unwrap();
        assert!(sea.phase((1 << 37) + 1).is_none());
        let mut p = pontoon();
        let mut seed = [0.7, -0.8];
        for value in [-0.1, f32::NAN, 1.2] {
            p.coast_damp = value;
            assert!(sea
                .query::<true>(&p, &[0.; 8], &mut seed, &mut Work::default())
                .is_none());
            assert_eq!(seed, [0.7, -0.8]);
        }
    }
}
