//! Independent D9 tet with an orthogonal 50 mm rest frame, one fixed
//! vertex, isotropic inertial weights and no contacts or damping.
//!
//! Divide the energy by V μ. Let k = m L²/(dt² V μ), a = λ_eff/μ,
//! T the predicted gradient and d = -p/(V μ). At a stationary point
//! (1+k)F - k T - d cof(F) = 0, J = 1 + (1-d)/a.
//! In the predicted principal frame this leaves the positive quadratic
//! (1+k)s_i² - k t_i s_i - d J = 0 and one scalar residual Π s_i - J.
//! For d in [0,2], a >= 15, J decreases and d J increases. Every s_i
//! increases. At 0 every s_i < 1, at 2 every s_i > 1 on this domain.
//! Thus the root is unique on this branch. No claim for a shared mesh.

use super::*;

type Stretches = [f32; 3];

#[derive(Clone, Copy, Debug)]
struct Solved {
    s: Stretches,
    dp: f32,
}

impl Solved {
    fn volume(self) -> f32 {
        self.s[0] * self.s[1] * self.s[2]
    }
}

#[inline]
fn solve(t: Stretches, mu: f32, lambda: f32, vol: f32, dp: f32, work: &mut u64) -> Option<Solved> {
    let k = 2250. / mu;
    let a = lambda / mu;
    let scale = vol * mu;
    if !(t.iter().all(|x| (0.5..=1.5).contains(x))
        && (0.72..=1.2).contains(&k)
        && (15.0..=18.).contains(&a)
        && (0.001..=1.).contains(&scale)
        && dp.is_finite())
    {
        return None;
    }
    if t == [1.; 3] {
        return Some(Solved { s: t, dp: 0. });
    }
    let c = 1. + k;
    let inv = 0.5 / c;
    let ia = 1. / a;
    let u = t.map(|v| k * v);
    let (mut lo, mut hi) = (0., 2.);
    let mut d = (1. - dp / scale).clamp(lo, hi);
    // Up to three bracketed Newton proposals, then bisection. Stop
    // only on the coupled volume equation. Never publish on exhaustion.
    for i in 0..=3 + 24 {
        *work += 1;
        let j = 1. + (1. - d) * ia;
        let delta = 4. * c * d * j;
        let r = u.map(|x| (x * x + delta).sqrt());
        let s = std::array::from_fn::<_, 3, _>(|i| (u[i] + r[i]) * inv);
        let product = s[0] * s[1] * s[2];
        let error = product - j;
        if error.abs() <= 2e-6 {
            return Some(Solved {
                s,
                dp: scale * (1. - d),
            });
        }
        if error < 0. {
            lo = d;
        } else {
            hi = d;
        }
        if i < 3 {
            let derivative =
                ia + (j - d * ia) * (s[1] * s[2] / r[0] + s[0] * s[2] / r[1] + s[0] * s[1] / r[2]);
            let next = d - error / derivative;
            if lo < next && next < hi {
                d = next;
                continue;
            }
        }
        d = 0.5 * (lo + hi);
    }
    None
}

/// One independent pressure equation, in exactly the operation order
/// used by the scalar solver. The sign of the residual updates the bracket.
#[derive(Clone, Copy)]
struct Equation {
    u: Stretches,
    c: f32,
    inv: f32,
    ia: f32,
    scale: f32,
}

#[derive(Clone, Copy)]
struct Bracket {
    lo: f32,
    hi: f32,
    d: f32,
}

#[derive(Clone, Copy)]
struct Residual {
    j: f32,
    r: Stretches,
    s: Stretches,
    error: f32,
}

impl Equation {
    #[inline(always)]
    fn evaluate(self, d: f32) -> Residual {
        let j = 1. + (1. - d) * self.ia;
        let delta = 4. * self.c * d * j;
        let r = self.u.map(|x| (x * x + delta).sqrt());
        let s = std::array::from_fn(|i| (self.u[i] + r[i]) * self.inv);
        let error = s[0] * s[1] * s[2] - j;
        Residual { j, r, s, error }
    }

    #[inline(always)]
    fn proposal(self, it: u32, b: Bracket, e: Residual) -> Bracket {
        let Residual { j, r, s, error } = e;
        let (lo, hi) = if error < 0. { (b.d, b.hi) } else { (b.lo, b.d) };
        let mut d = 0.5 * (lo + hi);
        if it < 3 {
            let derivative = self.ia
                + (j - b.d * self.ia)
                    * (s[1] * s[2] / r[0] + s[0] * s[2] / r[1] + s[0] * s[1] / r[2]);
            let next = b.d - error / derivative;
            if (lo < next) & (next < hi) {
                d = next;
            }
        }
        Bracket { lo, hi, d }
    }

    #[inline(always)]
    fn result(self, b: Bracket, e: Residual) -> Solved {
        Solved {
            s: e.s,
            dp: self.scale * (1. - b.d),
        }
    }

    #[inline(never)]
    fn finish(
        self,
        mut it: u32,
        mut b: Bracket,
        mut e: Residual,
        work: &mut u64,
    ) -> Option<Solved> {
        loop {
            if e.error.abs() <= 2e-6 {
                return Some(self.result(b, e));
            }
            if it == 27 {
                return None;
            }
            b = self.proposal(it, b, e);
            it += 1;
            e = self.evaluate(b.d);
            *work += 1;
        }
    }
}

const LANES: usize = 4;
type Group<T> = [T; LANES];

#[inline(always)]
fn group<T>(mut f: impl FnMut(usize) -> T) -> Group<T> {
    [f(0), f(1), f(2), f(3)]
}

/// Cached only for the duration of this solve. Bind each independent
/// material once at reset, with both the decoded coefficients and their
/// reciprocals rounded exactly as in the scalar path.
#[derive(Clone, Copy, Default)]
struct Materials {
    k: Group<f32>,
    inv: Group<f32>,
    ia: Group<f32>,
    scale: Group<f32>,
}

impl Materials {
    #[inline(always)]
    fn bind(input: Group<TetUnpacked24>) -> Self {
        let k = input.map(|r| 2250. / r.mu);
        let a = input.map(|r| r.lambda / r.mu);
        let scale = input.map(|r| r.rest_vol * r.mu);
        let allowed = group(|i| {
            (0.72 <= k[i])
                & (k[i] <= 1.2)
                & (15. <= a[i])
                & (a[i] <= 18.)
                & (0.001 <= scale[i])
                & (scale[i] <= 1.)
        });
        // A zero k is outside the admitted interval. Mark invalid
        // materials for rejection before the first residual.
        Self {
            k: group(|i| if allowed[i] { k[i] } else { 0. }),
            inv: k.map(|x| 0.5 / (1. + x)),
            ia: a.map(|x| 1. / x),
            scale,
        }
    }
}

/// Advance the common Newton prefix together. A converged lane never
/// executes an extra residual. Once lanes differ, finish each one's
/// remaining bracket independently, including all bisection limits.
#[inline(always)]
fn solve_group(
    target: Group<Stretches>,
    mat: Materials,
    dp: Group<f32>,
    work: &mut u64,
) -> Group<Option<Solved>> {
    let valid = group(|i| {
        let t = target[i];
        let inside = |x| (0.5 <= x) & (x <= 1.5);
        inside(t[0]) & inside(t[1]) & inside(t[2]) & (mat.k[i] > 0.) & dp[i].is_finite()
    });
    let rest = target.map(|t| (t[0] == 1.) & (t[1] == 1.) & (t[2] == 1.));
    let equations = group(|i| Equation {
        c: 1. + mat.k[i],
        inv: mat.inv[i],
        ia: mat.ia[i],
        scale: mat.scale[i],
        u: target[i].map(|x| x * mat.k[i]),
    });
    let mut b = group(|i| Bracket {
        lo: 0.,
        hi: 2.,
        d: (1. - dp[i] / mat.scale[i]).clamp(0., 2.),
    });
    if !valid.into_iter().fold(true, |v, ok| v & ok) || rest.into_iter().fold(false, |v, x| v | x) {
        return group(|i| {
            if !valid[i] {
                return None;
            }
            if rest[i] {
                return Some(Solved {
                    s: target[i],
                    dp: 0.,
                });
            }
            *work += 1;
            equations[i].finish(0, b[i], equations[i].evaluate(b[i].d), work)
        });
    }
    for it in 0..=3 {
        let e = group(|i| equations[i].evaluate(b[i].d));
        *work += LANES as u64;
        let done = e.map(|v| v.error.abs() <= 2e-6);
        if done.into_iter().fold(true, |all, yes| all & yes) {
            return group(|i| Some(equations[i].result(b[i], e[i])));
        }
        if it == 3 || done.into_iter().fold(false, |any, yes| any | yes) {
            return group(|i| equations[i].finish(it, b[i], e[i], work));
        }
        b = group(|i| equations[i].proposal(it, b[i], e[i]));
    }
    unreachable!()
}

/// A fresh plane is all zeros. Thereafter d is in [0,2] and scale
/// is in [0.001,1], so pressures are finite and bounded by one.
/// For a normal half, rounding first adds 4095 + the retained low bit.
/// Rebase the exponent by subtracting 112 << 23 before narrowing.
#[inline(always)]
fn pack_pressures(dp: Group<f32>) -> Group<u16> {
    debug_assert!(dp.iter().all(|p| p.abs() <= 1.));
    let bits = dp.map(f32::to_bits);
    if bits
        .into_iter()
        .fold(true, |valid, x| valid & ((x & 0x7fff_ffff) >= 0x3880_0000))
    {
        bits.map(|x| {
            let sign = (x >> 16) & 0x8000;
            let magnitude = x & 0x7fff_ffff;
            let rounded = magnitude.wrapping_add(0x0fff + ((x >> 13) & 1));
            (sign | (rounded.wrapping_sub(112 << 23) >> 13)) as u16
        })
    } else {
        dp.map(f32_to_f16_rn)
    }
}

/// At 1/2, one binary32 ulp to the right equals one binary16
/// subnormal step. The subtraction recovers the exact magnitude.
#[inline(always)]
fn finite_pressure(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let x = u32::from(h & 0x7fff);
    let normal = (x << 13) + 0x3800_0000;
    let subnormal = (f32::from_bits(0x3f00_0000 | x) - 0.5).to_bits();
    f32::from_bits(sign | if x < 0x400 { subnormal } else { normal })
}

type V = [f64; 3];
type M = [V; 3]; // columns

fn dot(u: V, v: V) -> f64 {
    u[0] * v[0] + u[1] * v[1] + u[2] * v[2]
}

fn cof(f: &M, i: usize) -> V {
    let u = f[(i + 1) % 3];
    let v = f[(i + 2) % 3];
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

fn det(f: &M) -> f64 {
    dot(f[0], cof(f, 0))
}

fn diagonal(t: V) -> M {
    [[t[0], 0., 0.], [0., t[1], 0.], [0., 0., t[2]]]
}

/// Reference with no eigensystem, scalar pressure search, staged pressure
/// or approximate Hessian. Eliminate pressure exactly at every *vertex*.
/// With two columns held fixed the full energy in the third is quadratic.
fn reference(t: M, k: f64, a: f64) -> M {
    let mut f = t;
    for _ in 0..512 {
        let mut diff = 0f64;
        for i in 0..3 {
            let q = cof(&f, i);
            let q2 = dot(q, q);
            let j = (k * dot(t[i], q) + (a + 1.) * q2) / (1. + k + a * q2);
            for (l, v) in q.into_iter().enumerate() {
                let next = (k * t[i][l] + ((a + 1.) - a * j) * v) / (1. + k);
                diff = diff.max((f[i][l] - next).abs());
                f[i][l] = next;
            }
        }
        if diff < 2e-13 {
            break;
        }
    }
    assert!(stress(f, t, k, a) < 1e-9);
    f
}

fn stress(f: M, t: M, k: f64, a: f64) -> f64 {
    let p = a * (det(&f) - 1.) - 1.;
    let mut err = 0f64;
    for i in 0..3 {
        for (l, v) in cof(&f, i).into_iter().enumerate() {
            err = err.max(((1. + k) * f[i][l] - k * t[i][l] + p * v).abs());
        }
    }
    err
}

const VOLUME: f32 = 0.05 * 0.05 * 0.05 / 6.;

pub(super) fn compression() -> (f64, f64) {
    let want = reference(diagonal([0.72; 3]), 0.9, 1. / 0.06);
    let got = solve([0.72; 3], 2500., 2500. / 0.06, VOLUME, 0., &mut 0).unwrap();
    (det(&want), f64::from(got.volume()))
}

const ACTIVE: usize = 5 * 240;
const COUNT: usize = 30 * 240;

// Count each named lane array once, even across nonoverlapping
// lifetimes. Direct needs one material group. Cached stores all of them.
const GROUP_BYTES: usize = size_of::<Group<TetUnpacked24>>()
        + 4 * size_of::<Group<f32>>() // k, a, scale, pressure seeds
        + 4 * size_of::<Group<bool>>() // material, input, rest, done
        + size_of::<Group<Stretches>>()
        + size_of::<Group<Equation>>()
        + size_of::<Group<Bracket>>()
        + size_of::<Group<Residual>>()
        + size_of::<Group<Option<Solved>>>()
        + size_of::<Group<Solved>>()
        + size_of::<Group<u32>>();
const PACK_BYTES: usize =
    size_of::<Group<f32>>() + size_of::<Group<u32>>() + size_of::<Group<u16>>();

enum Workspace {
    Scalar,
    Direct,
    Cached(Vec<Materials>),
}

impl Workspace {
    // Additional payload beyond the original scalar arrays. Choose the
    // mode before timing and allocate only when the full cache fits.
    fn new(extra: usize, packing: usize) -> Self {
        let lanes = GROUP_BYTES + packing;
        if extra < lanes + size_of::<Materials>() {
            Self::Scalar
        } else if extra < lanes + size_of::<[Materials; ACTIVE / LANES]>() {
            Self::Direct
        } else {
            Self::Cached(vec![Materials::default(); ACTIVE / LANES])
        }
    }

    fn bytes(&self, packing: usize) -> usize {
        GROUP_BYTES
            + packing
            + match self {
                Self::Scalar => return 0,
                Self::Direct => size_of::<Materials>(),
                Self::Cached(buf) => size_of_val(&buf[..]),
            }
    }
}

struct Trial {
    target: Vec<Stretches>,
    breathing: [f32; 60],
}

impl Trial {
    fn advance(&self, tick: usize, i: usize, record: TetUnpacked24, work: &mut u64) -> Solved {
        let t = self.target[i].map(|x| x * self.breathing[tick]);
        solve(
            t,
            record.mu,
            record.lambda,
            record.rest_vol,
            record.dp,
            work,
        )
        .expect("admitted independent tet")
    }

    fn run_ticks(
        &self,
        out: &mut [Stretches],
        work: &mut u64,
        mut access: impl Storage,
        ticks: usize,
        workspace: &mut Workspace,
    ) -> u64 {
        *work = 0;
        access.reset();
        match workspace {
            Workspace::Scalar => {
                let mut digest = Digest::new();
                for tick in 0..ticks {
                    for (i, value) in out[..ACTIVE].iter_mut().enumerate() {
                        let solved = self.advance(tick, i, access.read(i), work);
                        *value = solved.s;
                        for x in *value {
                            digest.push_f32(x);
                        }
                        digest.push_u32(access.write(i, solved.dp));
                    }
                }
                digest.finish()
            }
            Workspace::Direct => self.run_groups::<false>(out, work, access, ticks, &mut []),
            Workspace::Cached(buf) => self.run_groups::<true>(out, work, access, ticks, buf),
        }
    }

    // Keep the group frame off the scalar path. Rebuild all material
    // coefficients inside each timed call, even when storage is reused.
    #[inline(never)]
    fn run_groups<const CACHED: bool>(
        &self,
        out: &mut [Stretches],
        work: &mut u64,
        mut access: impl Storage,
        ticks: usize,
        material: &mut [Materials],
    ) -> u64 {
        const _: () = assert!(ACTIVE % LANES == 0);
        let mut digest = Digest::new();
        if CACHED {
            assert_eq!(material.len(), ACTIVE / LANES);
            for (batch, block) in material.iter_mut().enumerate() {
                *block = Materials::bind(group(|i| access.read(batch * LANES + i)));
            }
        }
        for tick in 0..ticks {
            for (batch, values) in out[..ACTIVE].chunks_exact_mut(LANES).enumerate() {
                let start = batch * LANES;
                let target = group(|i| self.target[start + i].map(|x| x * self.breathing[tick]));
                let seeds = if tick == 0 {
                    [0.; LANES]
                } else {
                    access.pressures(start)
                };
                let coeff = if CACHED {
                    material[batch]
                } else {
                    Materials::bind(group(|i| access.read(start + i)))
                };
                let solved = solve_group(target, coeff, seeds, work);
                let solved = solved.map(|s| s.expect("admitted independent tet"));
                // The admitted branch has strictly positive stretches.
                // Reject zero, negative or non-finite words in the batch.
                // These positive finite words are already canonical.
                let positive = |x: f32| x.to_bits().wrapping_sub(1) < f32::MAX.to_bits();
                assert!(solved
                    .iter()
                    .flat_map(|s| s.s)
                    .fold(true, |all, x| all & positive(x)));
                let dp = access.commit(start, &solved);
                for (i, (value, solution)) in values.iter_mut().zip(solved).enumerate() {
                    *value = solution.s;
                    for x in *value {
                        digest.push_u32(x.to_bits());
                    }
                    digest.push_u32(dp[i]);
                }
            }
        }
        digest.finish()
    }
}

trait Storage {
    fn pressures(&self, start: usize) -> Group<f32> {
        group(|i| self.read(start + i).dp)
    }
    #[inline(always)]
    fn commit(&mut self, start: usize, solved: &Group<Solved>) -> Group<u32> {
        group(|i| self.write(start + i, solved[i].dp))
    }

    fn reset(&mut self);
    fn read(&self, i: usize) -> TetUnpacked24;
    fn write(&mut self, i: usize, dp: f32) -> u32;
}

impl Storage for &mut [TetUnpacked24] {
    fn reset(&mut self) {
        self[..ACTIVE].iter_mut().for_each(|r| r.dp = 0.);
    }
    fn read(&self, i: usize) -> TetUnpacked24 {
        self[i]
    }
    fn write(&mut self, i: usize, dp: f32) -> u32 {
        self[i].dp = dp;
        canon_f32_bits(dp)
    }
}

struct Packed<'a> {
    rest: &'a [TetRestStatic16],
    dp: &'a mut [u16],
}

impl Storage for Packed<'_> {
    fn pressures(&self, start: usize) -> Group<f32> {
        self.dp[start..]
            .first_chunk::<LANES>()
            .unwrap()
            .map(finite_pressure)
    }

    #[inline(always)]
    fn commit(&mut self, start: usize, solved: &Group<Solved>) -> Group<u32> {
        let dp = pack_pressures(solved.map(|s| s.dp));
        self.dp[start..start + LANES].copy_from_slice(&dp);
        dp.map(u32::from)
    }

    fn reset(&mut self) {
        self.dp[..ACTIVE].fill(0);
    }
    fn read(&self, i: usize) -> TetUnpacked24 {
        let r = self.rest[i];
        TetUnpacked24 {
            v_idx: r.v_idx,
            rest_vol: f16_pos_norm_to_f32(r.rest_vol_f16) * 0.001,
            mu: f16_pos_norm_to_f32(r.mu_f16) * 100.,
            lambda: f16_pos_norm_to_f32(r.lambda_f16) * 1000.,
            dp: f16_to_f32(self.dp[i]),
        }
    }
    fn write(&mut self, i: usize, dp: f32) -> u32 {
        self.dp[i] = f32_to_f16_rn(dp);
        u32::from(self.dp[i])
    }
}

pub(super) fn benchmark(control_error: f64, neg_ok: bool) -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x1203);
    let mut full = Vec::with_capacity(COUNT);
    let mut rest = Vec::with_capacity(COUNT);
    let mut dp = vec![0u16; COUNT];
    let mut trial = Trial {
        target: Vec::with_capacity(COUNT),
        breathing: std::array::from_fn(|tick| 1. + 0.02 * det_sin_cos_f32(tick as f32 * 0.2).0),
    };
    for i in 0..COUNT {
        let mu = rng.f32_range(2000., 3000.);
        let lambda = mu / 0.06;
        let v_idx = [0, 1, 2, 3];
        trial.target.push(if i < ACTIVE {
            std::array::from_fn(|_| rng.f32_range(0.65, 1.33))
        } else {
            [1.; 3]
        });
        full.push(TetUnpacked24 {
            v_idx,
            rest_vol: VOLUME,
            mu,
            lambda,
            dp: 0.,
        });
        rest.push(TetRestStatic16 {
            v_idx,
            rest_vol_f16: f32_to_f16_rn(VOLUME * 1000.),
            mu_f16: f32_to_f16_rn(mu * 0.01),
            lambda_f16: f32_to_f16_rn(lambda * 0.001),
            pad_color_flags: ((i / 240) as u16) << 4,
        });
    }
    for r in &rest {
        for h in [r.rest_vol_f16, r.mu_f16, r.lambda_f16] {
            assert!((0x0400..0x7c00).contains(&h));
        }
    }
    let mut plain = full.as_mut_slice();
    let mut packed = Packed {
        rest: &rest,
        dp: &mut dp,
    };
    let (mut pack_err, mut oracle_err) = (0f64, 0f64);
    for tick in 0..60 {
        for i in 0..ACTIVE {
            let mat = plain.read(i);
            let a = trial.advance(tick, i, mat, &mut 0);
            let b = trial.advance(tick, i, packed.read(i), &mut 0);
            let (ja, jb) = (f64::from(a.volume()), f64::from(b.volume()));
            pack_err = pack_err.max((ja - jb).abs());
            if (tick % 10 == 0 || tick == 59) && i % 16 == 0 {
                let t = diagonal(trial.target[i].map(|x| f64::from(x * trial.breathing[tick])));
                let reference = reference(
                    t,
                    2250. / f64::from(mat.mu),
                    f64::from(mat.lambda) / f64::from(mat.mu),
                );
                let j = det(&reference);
                oracle_err = oracle_err.max((ja - j).abs() / j).max((jb - j).abs() / j);
            }
            plain.write(i, a.dp);
            packed.write(i, b.dp);
        }
    }
    let mut base = vec![[1.; 3]; COUNT];
    let mut opt = vec![[1.; 3]; COUNT];
    let (mut wb, mut wo) = (0, 0);
    let mut plain_scratch = Workspace::new(usize::MAX, 0);
    let mut packed_scratch = Workspace::new(usize::MAX, PACK_BYTES);
    let mut baseline = |work: &mut u64| {
        trial.run_ticks(
            black_box(&mut base),
            work,
            black_box(full.as_mut_slice()),
            4,
            &mut plain_scratch,
        )
    };
    let mut candidate = |work: &mut u64| {
        trial.run_ticks(
            black_box(&mut opt),
            work,
            Packed {
                rest: black_box(&rest),
                dp: black_box(&mut dp),
            },
            4,
            &mut packed_scratch,
        )
    };
    let digest = candidate(&mut wo);
    let (base_us, opt_us) = bench_paired_us(18, || baseline(&mut wb), || candidate(&mut wo));
    let shared = bytes_of!(trial.target, trial.breathing, base);
    let mem_base = shared + bytes_of!(full) + plain_scratch.bytes(0) as u64;
    let mem_opt = shared + bytes_of!(rest, dp) + packed_scratch.bytes(PACK_BYTES) as u64;
    let error = oracle_err.max(control_error);
    let ok = error < 2e-4 && pack_err < 2e-4 && neg_ok;
    assert!(
        ok,
        "P12 stationarity reference {error}, pressure storage {pack_err}"
    );
    KernelResult{
        id:"P12",name:"tet_avbd_soft_tissue_v2",baseline_us:base_us,optimized_us:opt_us,
        cpu_saved_pct:pct_saved_f64(base_us,opt_us),
        work_metric:"independent tet pressure residual evaluations, 4 ticks",
        baseline_work:wb,optimized_work:wo,work_saved_pct:pct_saved_u64(wb,wo),
        mem_baseline_bytes:mem_base,mem_optimized_bytes:mem_opt,mem_saved_pct:pct_saved_u64(mem_base,mem_opt),
        oracle_max_err:error,neg_control_passed:neg_ok,
        parity_note:format!("independent principal stretches, max relative J error {error:.2e} vs 3D reference; max packed difference {pack_err:.2e} over 60 ticks; old 3 sweeps miss by 5.79% at 0.72 compression"),
        digest,invariant_ok:ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The timed solve starts in principal axes. Charge an eigensystem
    /// separately for a world matrix. Refuse an orientation flip.
    fn matrix(t: M, mu: f32, a: f32, seed: f32) -> Option<M> {
        if !(det(&t) > 0.) {
            return None;
        }
        let gram = std::array::from_fn(|i| std::array::from_fn(|j| dot(t[i], t[j])));
        let (d, v) = jacobi_sym3(gram, 0.);
        let stretches = d.map(f64::sqrt);
        let solved = solve(
            stretches.map(|s| s as f32),
            mu,
            mu * a,
            VOLUME,
            seed,
            &mut 0,
        )?;
        let ratio = std::array::from_fn::<_, 3, _>(|i| f64::from(solved.s[i]) / stretches[i]);
        Some(std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                (0..3)
                    .map(|l| t[l][j] * (0..3).map(|k| v[l][k] * v[i][k] * ratio[k]).sum::<f64>())
                    .sum()
            })
        }))
    }

    fn rotate(mut m: M, rng: &mut SplitMix64) -> M {
        for i in 0..3 {
            let j = (i + 1) % 3;
            let (s, c) = det_sin_cos_f64(rng.f64_range(-3., 3.));
            for x in &mut m {
                (x[i], x[j]) = (c * x[i] - s * x[j], s * x[i] + c * x[j]);
            }
        }
        m
    }

    #[test]
    fn p12_rotated_sheared_tets_match_cartesian_energy_minimization() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x123d);
        for case in 0..1024 {
            let s = if case % 8 == 0 {
                [0.72; 3]
            } else {
                std::array::from_fn(|_| rng.f64_range(0.51, 1.49))
            };
            let left = rotate(diagonal(s), &mut rng);
            let t = rotate(
                std::array::from_fn(|i| std::array::from_fn(|j| left[j][i])),
                &mut rng,
            );
            let mu = rng.f32_range(2000., 3000.);
            let a = rng.f32_range(15.1, 17.9);
            let k = 2250. / f64::from(mu);
            let seed = match case % 3 {
                0 => -65504.,
                1 => 65504.,
                _ => 0.,
            };
            let f = matrix(t, mu, a, seed).unwrap();
            let want = reference(t, k, f64::from(a));
            assert!(det(&f) > 0. && (det(&f) - det(&want)).abs() < 4e-6);
            assert!(stress(f, t, k, f64::from(a)) < 7e-5);
            for (u, v) in f.into_iter().flatten().zip(want.into_iter().flatten()) {
                assert!((u - v).abs() < 4e-6);
            }
        }
    }

    #[test]
    fn p12_pressure_bracket_boundary_rest_and_refusals() {
        for t in [[0.5; 3], [1.; 3], [1.5; 3], [0.5, 1., 1.5]] {
            for a in [15., 18.] {
                for seed in [-1e8, 0., 1e8] {
                    let mut work = 0;
                    let got = solve(t, 2500., a * 2500., VOLUME, seed, &mut work).unwrap();
                    let j = got.volume();
                    assert!(work <= 28 && (1. + got.dp / (a * 2500. * VOLUME) - j).abs() < 3e-6);
                    if t == [1.; 3] {
                        assert_eq!((got.dp, j), (0., 1.));
                    }
                }
            }
        }
        assert!(matrix(diagonal([-1., 1., 1.]), 2500., 16., 0.).is_none());
        for s in [0., 0.45, 1.51, f32::NAN] {
            assert!(solve([s; 3], 2500., 40000., VOLUME, 0., &mut 0).is_none());
        }
        assert!(solve([1.; 3], 2500., 40000., VOLUME, f32::NAN, &mut 0).is_none());
    }

    #[test]
    fn p12_half_rounding_is_even_at_every_finite_midpoint() {
        for lo in 0u16..0x7bff {
            let mid = (f16_to_f32(lo) + f16_to_f32(lo + 1)) * 0.5;
            let nearest = lo + (lo & 1);
            assert_eq!(f32_to_f16_rn(mid), nearest);
            assert_eq!(f32_to_f16_rn(-mid), nearest | 0x8000);
            assert_eq!(f32_to_f16_rn(f32::from_bits(mid.to_bits() - 1)), lo);
            assert_eq!(f32_to_f16_rn(f32::from_bits(mid.to_bits() + 1)), lo + 1);
        }
    }

    #[test]
    fn p12_common_newton_prefix_is_bit_exact_with_lane_refusals_and_bisection() {
        let bits = |s: Option<Solved>| s.map(|x| (x.s.map(f32::to_bits), x.dp.to_bits()));
        let mut rng = SplitMix64::new(0x12_443a);
        let mut bisected = false;
        for case in 0..16384 {
            let mut target = group(|_| std::array::from_fn(|_| rng.f32_range(0.5, 1.5)));
            let mut records = group(|i| {
                let mu = rng.f32_range(1900., 3100.);
                TetUnpacked24 {
                    v_idx: [0, 1, 2, 3],
                    mu,
                    lambda: mu * rng.f32_range(15.1, 17.9),
                    rest_vol: VOLUME,
                    dp: match (i + case) % 6 {
                        0 => f32::MAX,
                        1 => -f32::MAX,
                        2 => -0.,
                        3 => f32::from_bits(1),
                        _ => rng.f32_range(-0.06, 0.06),
                    },
                }
            });
            let i = case % LANES;
            match (case / LANES) % 16 {
                0 => target[i] = [1.; 3],
                1 => target[i] = [0.5, 1.5, 1.],
                2 => target[i][0] = f32::from_bits(0.5f32.to_bits() - 1),
                3 => target[i][1] = f32::from_bits(1.5f32.to_bits() + 1),
                4 => target[i][2] = f32::NAN,
                5 => records[i].mu = -0.,
                6 => records[i].lambda = f32::INFINITY,
                7 => records[i].rest_vol = 0.,
                8 => records[i].dp = f32::NAN,
                9 => {
                    target[i] = [1., 1., f32::from_bits(1f32.to_bits() + 1)];
                    records[i].dp = 0.;
                }
                _ => (),
            }
            let (mut ws, mut wg) = (0, 0);
            let scalar = group(|i| {
                let r = records[i];
                let mut count = 0;
                let s = solve(target[i], r.mu, r.lambda, r.rest_vol, r.dp, &mut count);
                assert!(count <= 28);
                ws += count;
                bisected |= count > 4;
                bits(s)
            });
            let got = solve_group(
                target,
                Materials::bind(records),
                records.map(|r| r.dp),
                &mut wg,
            )
            .map(bits);
            assert_eq!((got, wg), (scalar, ws), "case {case}");
        }
        assert!(bisected);
    }

    #[test]
    fn p12_all_bounded_pressure_midpoints_signed_zero_and_decode() {
        for h in 0..=u16::MAX {
            let x = f16_to_f32(h);
            if x.is_finite() {
                assert_eq!(finite_pressure(h).to_bits(), x.to_bits());
            }
            if x.abs() <= 1. {
                assert_eq!(pack_pressures([x; LANES]), [h; LANES]);
            }
        }
        for h in 0..0x3c00u16 {
            let midpoint = 0.5 * (f16_to_f32(h) + f16_to_f32(h + 1));
            for k in midpoint.to_bits() - 1..=midpoint.to_bits() + 1 {
                for x in [f32::from_bits(k), -f32::from_bits(k)] {
                    let mixed = [x, -x, 0.5, -0.5];
                    assert_eq!(pack_pressures(mixed), mixed.map(f32_to_f16_rn));
                    let tiny = [x, -0., 0., -x];
                    assert_eq!(pack_pressures(tiny), tiny.map(f32_to_f16_rn));
                }
            }
        }
    }

    #[test]
    fn p12_sixty_timed_layout_steps_keep_order_and_inactive_sentinels() {
        let mut rng = SplitMix64::new(17766011);
        let trial = Trial {
            target: (0..ACTIVE)
                .map(|i| match i % 31 {
                    0 => [1.; 3],
                    1 => [0.6, 1.4, 0.75],
                    _ => std::array::from_fn(|_| rng.f32_range(0.6, 1.4)),
                })
                .collect(),
            breathing: std::array::from_fn(|i| {
                if i % 5 == 0 {
                    1.
                } else {
                    rng.f32_range(0.99, 1.01)
                }
            }),
        };
        let rest: Vec<_> = (0..ACTIVE)
            .map(|_| {
                let mu = rng.f32_range(2000., 3000.);
                TetRestStatic16 {
                    v_idx: [0, 1, 2, 3],
                    rest_vol_f16: f32_to_f16_rn(VOLUME * 1000.),
                    mu_f16: f32_to_f16_rn(mu * 0.01),
                    lambda_f16: f32_to_f16_rn(mu * rng.f32_range(15.1, 17.9) * 0.001),
                    pad_color_flags: 0,
                }
            })
            .collect();
        let mut expected = vec![[7.; 3]; ACTIVE + 3];
        let mut dp = vec![0x7e00u16; ACTIVE + 3];
        let mut actual = expected.clone();
        let mut packed = dp.clone();
        dp[..ACTIVE].fill(0);
        let mut digest = Digest::new();
        let mut scalar_work = 0;
        for tick in 0..60 {
            for i in 0..ACTIVE {
                let r = rest[i];
                let full = TetUnpacked24 {
                    v_idx: r.v_idx,
                    rest_vol: f16_to_f32(r.rest_vol_f16) * 0.001,
                    mu: f16_to_f32(r.mu_f16) * 100.,
                    lambda: f16_to_f32(r.lambda_f16) * 1000.,
                    dp: f16_to_f32(dp[i]),
                };
                let solved = trial.advance(tick, i, full, &mut scalar_work);
                expected[i] = solved.s;
                dp[i] = f32_to_f16_rn(solved.dp);
                for x in solved.s {
                    digest.push_f32(x);
                }
                digest.push_u32(u32::from(dp[i]));
            }
        }
        let mut work = 0;
        let local = GROUP_BYTES + PACK_BYTES + size_of::<Materials>();
        let cached = GROUP_BYTES + PACK_BYTES + size_of::<[Materials; ACTIVE / LANES]>();
        assert_eq!((local, cached), (776, 19912));
        for (available, charged) in [
            (0, 0),
            (local - 1, 0),
            (local, local),
            (cached - 1, local),
            (cached, cached),
        ] {
            let mut scratch = Workspace::new(available, PACK_BYTES);
            assert_eq!(scratch.bytes(PACK_BYTES), charged);
            let got = trial.run_ticks(
                &mut actual,
                &mut work,
                Packed {
                    rest: &rest,
                    dp: &mut packed,
                },
                60,
                &mut scratch,
            );
            assert_eq!((got, work), (digest.finish(), scalar_work));
            assert_eq!(actual, expected);
            assert_eq!(packed, dp);
        }
    }
}
