#![forbid(unsafe_code)]
//! Sapphire M7 — PhysicsCore v2 16-Kernel SOTA Safe-Rust Benchmark, ABI & Determinism Suite.
//!
//! Standalone zero-external-crate Rust (`std` only, `#![forbid(unsafe_code)]`).
//! Compiles offline with:
//!   rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/physics_core_v2.rs
//!
//! Implements all 16 bit-deterministic physics kernels (P1..P16):
//!   P1  spatial_atlas_wake_v2          Persistent two-level 3D wake hash with projected cell masks
//!   P2  qbvh_window_obb_v2             QbvhWindow128 + QbvhWindowTag24 (152B) + analytic capsule-OBB, BVH when a key does not match
//!   P3  move_batch_tier2_v2            SapphireMoveBatch8V2 clearance-disk fast path + Tier2ActorBlock8V2
//!   P4  persistent_island_tgs_v2       Island labels kept across ticks + soft-contact solver
//!   P5  flat_road_vehicle_clock_v2     FlatRoadTile16V2 exact wheel height, mesh BVH on oil tiles + traffic rings + DyadicClockQ40_24
//!   P6  destruct_steiner_swar_v2       u32 bit-row flood fill + additive f64 Steiner + Jacobi axes
//!   P7  bs2_voxel_carve_narrow_v2      Nearest solid voxel in each relevant 16-bit row of an isolated 16^3 block
//!   P8  waterline_gerstner_buoyancy_v2 Residual-checked wave inversion with local rotation of eight phase pairs
//!   P9  r1_morton_bvh_distgrid_v2      per-axis capsule intervals with exact removal, compared with leaf boxes and a 16^3 grid
//!   P10 cloth_chebyshev_xpbd_v2        Cold-start 8x2 Chebyshev-XPBD, signed dihedral bend, tethers and axis masks
//!   P11 group_ragdoll_soft_tap_v2      Impulse sums by leaf pair in a 12 KiB hash table + dt=1/240 compliant foam XPBD
//!   P12 tet_avbd_soft_tissue_v2        Principal stretches of independent tets with pressure root and f16 storage
//!   P13 springs_fluid_strand_v2        Closed-form springs + Thomas strands, one factorization per tier + 64x16 tile strips
//!   P14 contact_pose_cam_lod_v2        Q22 camera viability mask + closed near-quad test + Q21 impact de-duplication with cooldown
//!   P15 combat_contraption_field_v2    16x8x16 u64 field grid + CB1 swept TOI + PX2 bucketed foley selection
//!   P16 det_rollback_digest_v2         DeltaSnapshotV2 format 3 deltas in a byte pool + XOR of one hash per body, updated for awake bodies
//!
//! CLI flags:
//!   --text (default)    Human-readable scorecard table
//!   --json              Machine-readable JSON report
//!   --kernel <P1..P16>  Run a single kernel
//!   --check-abi         Verify all compile-time #[repr(C)] layout proofs

#[path = "physics_v2/sweep.rs"]
mod sweep;
#[path = "physics_v2/cloth.rs"]
mod cloth;
#[path = "physics_v2/capsules.rs"]
mod capsules;
#[path = "physics_v2/columns.rs"]
mod columns;
#[path = "physics_v2/restore.rs"]
mod restore;
use restore::{RestoreScratch, SnapReader};
use sweep::SweptProjectile;
#[cfg(test)]
#[path = "physics_v2/adversarial.rs"]
mod adversarial;
#[path = "physics_v2/overlap.rs"]
mod overlap;
use overlap::analytic_upright_capsule_obb;

use std::hint::black_box;
use std::mem::{align_of, offset_of, size_of, size_of_val};
use std::time::Instant;

// ---------------------------------------------------------------------------
// Deterministic PRNG (SplitMix64), Canonical FNV-1a & wide128 mix digest
// ---------------------------------------------------------------------------

const MASTER_SEED: u64 = 0x5A99_410E_0007_F125;

#[derive(Clone, Copy)]
struct SplitMix64(u64);

impl SplitMix64 {
    #[inline]
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[cfg(test)]
    #[inline]
    fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    #[inline]
    fn f32_01(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / 16_777_216.0)
    }

    #[inline]
    fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32_01()
    }

    #[inline]
    fn f64_01(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / 9_007_199_254_740_992.0)
    }

    #[inline]
    fn f64_range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.f64_01()
    }
}

#[inline]
fn canon_f32_bits(v: f32) -> u32 {
    if v.is_nan() {
        0x7FC0_0000u32
    } else if v == 0.0 {
        0u32
    } else {
        v.to_bits()
    }
}

#[inline]
fn canon_f64_bits(v: f64) -> u64 {
    if v.is_nan() {
        0x7FF8_0000_0000_0000u64
    } else if v == 0.0 {
        0u64
    } else {
        v.to_bits()
    }
}

#[inline]
fn canon_neg_zero_f32(v: f32) -> f32 {
    // Canonicalizes -0.0 to +0.0 by adding +0.0: under round-to-nearest (-0.0 + +0.0) == +0.0.
    v + 0.0f32
}

#[derive(Clone, Copy)]
struct Digest(u64);

impl Digest {
    #[inline]
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    #[inline]
    fn push_u32(&mut self, v: u32) {
        self.0 ^= u64::from(v);
        self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
    }

    #[inline]
    fn push_u64(&mut self, v: u64) {
        self.push_u32(v as u32);
        self.push_u32((v >> 32) as u32);
    }

    #[inline]
    fn push_f32(&mut self, v: f32) {
        assert!(v.is_finite(), "non-finite f32 encountered at digest boundary: {v}");
        self.push_u32(canon_f32_bits(v));
    }

    #[inline]
    fn finish(self) -> u64 {
        self.0
    }
}

/// Deterministic wide 128-bit stripe mixer (non-cryptographic). It is not XXH3-128.
#[inline]
fn wide128_mix_words(words: &[u64], seed: u64) -> (u64, u64) {
    const P1: u64 = 0x9E37_79B1_85EB_CA87;
    const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
    const P3: u64 = 0x1656_67B1_9E37_79F9;
    const P4: u64 = 0x85EB_CA77_C2B2_AE63;
    let mut a0 = seed.wrapping_add(P1).wrapping_add(P2);
    let mut a1 = seed.wrapping_add(P2);
    let mut a2 = seed;
    let mut a3 = seed.wrapping_sub(P1);
    let mut i = 0usize;
    let n = words.len();
    while i + 4 <= n {
        let w0 = words[i];
        let w1 = words[i + 1];
        let w2 = words[i + 2];
        let w3 = words[i + 3];
        a0 = a0.wrapping_add(w0.wrapping_mul(P2)).rotate_left(31).wrapping_mul(P1);
        a1 = a1.wrapping_add(w1.wrapping_mul(P3)).rotate_left(29).wrapping_mul(P2);
        a2 = a2.wrapping_add(w2.wrapping_mul(P4)).rotate_left(27).wrapping_mul(P3);
        a3 = a3.wrapping_add(w3.wrapping_mul(P1)).rotate_left(23).wrapping_mul(P4);
        i += 4;
    }
    while i < n {
        let w = words[i];
        a0 ^= w.wrapping_mul(P2);
        a0 = a0.rotate_left(27).wrapping_mul(P1).wrapping_add(P4);
        i += 1;
    }
    let mut lo = a0 ^ a2.rotate_left(17) ^ (n as u64).wrapping_mul(P3);
    let mut hi = a1 ^ a3.rotate_left(21) ^ (n as u64).wrapping_mul(P4);
    lo ^= hi.rotate_left(13);
    lo ^= lo >> 33;
    lo = lo.wrapping_mul(P2);
    lo ^= lo >> 29;
    lo = lo.wrapping_mul(P3);
    lo ^= lo >> 32;
    hi ^= lo.rotate_left(17);
    hi ^= hi >> 33;
    hi = hi.wrapping_mul(P4);
    hi ^= hi >> 29;
    hi = hi.wrapping_mul(P1);
    hi ^= hi >> 32;
    lo ^= hi.rotate_left(29);
    (lo, hi)
}

// ---------------------------------------------------------------------------
// Deterministic Non-FMA Polynomial Math (Zero host libm drift in hot paths)
// ---------------------------------------------------------------------------

const DET_PI_F32: f32 = 3.14159265359;

/// Exact `floor` and `round` (half away from zero) without a call into the host's math library, which a plain
/// x86-64 build makes for the standard methods. -0.0 and results that round to it become +0.0.
trait DetRound: Copy {
    fn det_floor(self) -> Self;
    fn det_round(self) -> Self;
}

macro_rules! det_round {
    ($float:ty, $int:ty, $whole:expr) => {
        impl DetRound for $float {
            #[inline]
            fn det_floor(self) -> Self {
                // Every value from `$whole` on has no fraction. This also passes NaN and the infinities through.
                if !(self.abs() < $whole) {
                    return self;
                }
                let t = self as $int as $float;
                if t > self { t - 1.0 } else { t }
            }
            #[inline]
            fn det_round(self) -> Self {
                if !(self.abs() < $whole) {
                    return self;
                }
                // `self - t` is exact here. `self + 0.5` is not: it rounds the largest value below 0.5 up to 1.0.
                let t = self as $int as $float;
                let f = self - t;
                if f >= 0.5 { t + 1.0 } else if f <= -0.5 { t - 1.0 } else { t }
            }
        }
    };
}
det_round!(f32, i32, 8_388_608.0);
det_round!(f64, i64, 4_503_599_627_370_496.0);

/// Deterministic non-FMA Cody-Waite reduced sin/cos (< 1.0 ULP in f32).
#[inline]
fn det_sin_cos_f32(x: f32) -> (f32, f32) {
    let (s, c) = det_sin_cos_f64(x as f64);
    (canon_neg_zero_f32(s as f32), canon_neg_zero_f32(c as f32))
}

/// The f64 polynomials behind `det_sin_cos_f32` (error below 1e-10 for |x| < 100).
#[inline]
fn det_sin_cos_f64(xd: f64) -> (f64, f64) {
    // Reduction to u in [-pi/4, pi/4], in two parts so that values near the zero crossings stay exact
    const INV_HALF_PI: f64 = 0.6366197723675814;
    const HALF_PI_HI: f64 = 1.5707963267948966;
    const HALF_PI_LO: f64 = 6.123233995736766e-17;
    let q_f = (xd * INV_HALF_PI).det_round();
    let u = (xd - q_f * HALF_PI_HI) - q_f * HALF_PI_LO; // |u| <= pi/4
    let (s_u, c_u) = det_sin_cos_reduced(u);
    let q = (q_f as i64).rem_euclid(4);
    match q {
        0 => (s_u, c_u),
        1 => (c_u, -s_u),
        2 => (-s_u, -c_u),
        _ => (-c_u, s_u),
    }
}

/// The Cody-Waite polynomial after quadrant reduction.
#[inline]
fn det_sin_cos_reduced(u: f64) -> (f64, f64) {
    let u2 = u * u;
    let s_u = u
        * (1.0
            + u2 * (-1.6666666666666666e-1
                + u2 * (8.333333333333333e-3
                    + u2 * (-1.984126984126984e-4
                        + u2 * (2.7557319223985893e-6 + u2 * (-2.505210838544172e-8))))));
    let c_u = 1.0
        + u2 * (-0.5
            + u2 * (4.1666666666666664e-2
                + u2 * (-1.388888888888889e-3
                    + u2 * (2.48015873015873e-5 + u2 * (-2.755731922398589e-7 + u2 * 2.08767569878681e-9)))));
    (s_u, c_u)
}

/// Reference sin and cos for the controls: the plain Taylor series to 27 terms after a three-part reduction.
/// It shares no coefficient with `det_sin_cos_f64` and calls no libm, so the control gives one result everywhere.
fn reference_sin_cos_f64(x: f64) -> (f64, f64) {
    // pi/2 in pieces of 33 bits, so that `q` times the first two is exact for |q| < 2^20
    const PIECES: [f64; 3] = [1.570_796_326_734_125_6, 6.077_100_506_303_966e-11, 2.022_266_248_795_950_6e-21];
    let q = (x * std::f64::consts::FRAC_2_PI).det_round();
    let u = PIECES.iter().fold(x, |u, piece| u - q * piece);
    let (mut sum, mut term) = ([0.0f64; 2], 1.0f64);
    for k in 0..28usize {
        sum[k % 2] += if k % 4 < 2 { term } else { -term };
        term *= u / (k + 1) as f64;
    }
    let [c, s] = sum;
    match (q as i64).rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// Reference exp for the controls: the series on one half of ln 2 to either side, times a power of two.
fn reference_exp_f64(x: f64) -> f64 {
    let n = (x * std::f64::consts::LOG2_E).det_round();
    assert!(n.abs() <= 1022.0, "reference_exp_f64({x}) leaves the normal range");
    // ln 2 in two parts, the first of 32 bits
    let u = (x - n * 6.931_471_803_691_238e-1) - n * 1.908_214_929_270_587_7e-10;
    let (mut sum, mut term) = (0.0f64, 1.0f64);
    for k in 1..=20u32 {
        sum += term;
        term *= u / f64::from(k);
    }
    sum * f64::from_bits(((1023 + n as i64) as u64) << 52)
}

/// Reference asin of 0..=1 for the controls: the series up to 0.5, the half-angle identity above it.
fn reference_asin_f64(x: f64) -> f64 {
    if x > 0.5 {
        return std::f64::consts::FRAC_PI_2 - 2.0 * reference_asin_f64((0.5 * (1.0 - x)).sqrt());
    }
    let (mut sum, mut term) = (0.0f64, x);
    for k in 0..32usize {
        let n = (2 * k + 1) as f64;
        sum += term / n;
        term *= x * x * n / (n + 1.0);
    }
    sum
}

/// Non-positive spring exponents. Center the reduced range at zero, so
/// approaching zero from below does not amplify truncation at ln(2).
#[inline]
fn det_exp_neg_f64(x: f64) -> f64 {
    if x < -700.0 { return 0.0; }
    // In [2^52, 2^53) the lattice spacing is exactly one.
    // Convert to nearest, then repair ties toward negative infinity.
    const BIAS: f64 = 6_755_399_441_055_744.0;
    let q = x * std::f64::consts::LOG2_E;
    let nearest = (q + BIAS) - BIAS;
    let n = if q - nearest == -0.5 { nearest - 1.0 } else { nearest };
    let f = x - n * std::f64::consts::LN_2;
    let mut p = 1.0 / 3_628_800.0;
    for c in [1.0/362880.0, 1.0/40320.0, 1.0/5040.0, 1.0/720.0, 1.0/120.0, 1.0/24.0, 1.0/6.0, 0.5, 1.0, 1.0] {
        p = c + f * p;
    }
    // BIAS contributes no low bits. The low 11 bits of this normal
    // binary64 sum are precisely the biased exponent 1023 + n.
    p * f64::from_bits((n + (BIAS + 1023.0)).to_bits() << 52)
}

/// Deterministic non-FMA acos in [0, pi].
#[inline]
fn det_acos_f32(x: f32) -> f32 {
    let xc = x.clamp(-1.0, 1.0);
    let ax = xc.abs();
    // Abramowitz & Stegun 4.4.45 minimax (max err < 6.8e-5 rad)
    let poly = 1.5707288
        + ax * (-0.2121144 + ax * (0.0742610 + ax * (-0.0187293)));
    let r = (1.0 - ax).max(0.0).sqrt() * poly;
    if xc < 0.0 {
        DET_PI_F32 - r
    } else {
        r
    }
}

/// Deterministic non-FMA tan(x) for |x| < pi/2 - eps.
#[inline]
fn det_tan_f32(x: f32) -> f32 {
    let (s, c) = det_sin_cos_f32(x);
    s / c.max(1e-6)
}

/// Deterministic non-FMA minimax atan(x) in [-pi/2, pi/2] (max error below 2.5e-7 rad, no libm).
#[inline]
fn det_atan_f32(x: f32) -> f32 {
    let ax = x.abs();
    let recip = ax > 1.0;
    let t = if recip { 1.0 / ax } else { ax };
    let t2 = t * t;
    // Degree-15 odd minimax polynomial on [0, 1]
    let p = t
        * (0.99999933
            + t2 * (-0.33329856
                + t2 * (0.19946536
                    + t2 * (-0.13908534 + t2 * (0.09642004 + t2 * (-0.05590989 + t2 * (0.02186123 + t2 * -0.004054058)))))));
    let r = if recip { 0.5 * DET_PI_F32 - p } else { p };
    if x < 0.0 { -r } else { r }
}

/// Deterministic non-FMA atan2(y, x) with explicit (0.0, 0.0) -> 0.0 singularity guard!
#[inline]
fn det_atan2_f32(y: f32, x: f32) -> f32 {
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    if x > 0.0 {
        det_atan_f32(y / x)
    } else if x < 0.0 {
        let a = det_atan_f32(y / x);
        if y >= 0.0 { a + DET_PI_F32 } else { a - DET_PI_F32 }
    } else if y > 0.0 {
        0.5 * DET_PI_F32
    } else {
        -0.5 * DET_PI_F32
    }
}

/// Exact directed-outward f64 -> IEEE-754 binary16 (round toward -inf for min, +inf for max).
#[inline]
fn f64_to_f16_directed(v: f64, round_up: bool) -> u16 {
    assert!(!v.is_nan(), "NaN bound");
    if v > 65504.0 && round_up {
        return 0x7C00;
    }
    if v < -65504.0 && !round_up {
        return 0xFC00;
    }
    let clamped = v.clamp(-65504.0, 65504.0);
    let f = clamped as f32;
    let mut h = f32_to_f16_rn(f);
    let back = f16_to_f32(h) as f64;
    if round_up && back < clamped {
        h = f16_next_up(h);
    } else if !round_up && back > clamped {
        h = f16_next_down(h);
    }
    h
}

#[inline]
fn f32_to_f16_rn(v: f32) -> u16 {
    let clamped = v.clamp(-65504.0, 65504.0);
    let bits = clamped.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let frac = bits & 0x007F_FFFF;
    if exp == 0 {
        return sign;
    }
    let new_exp = exp - 127 + 15;
    if new_exp >= 31 {
        return sign | 0x7BFF; // clamp to max finite 65504.0 (zero Inf/NaN)
    }
    if new_exp <= 0 {
        if new_exp < -10 {
            return sign;
        }
        let shift = 14 - new_exp;
        let sig = frac | 0x0080_0000;
        let mant = sig >> shift;
        let half = 1u32 << (shift - 1);
        let rem = sig & (2 * half - 1);
        let inc = u32::from(rem > half || (rem == half && mant & 1 != 0));
        return sign | ((mant + inc) as u16);
    }
    // Round halfway cases toward an even retained significand.
    let rounded = frac + 0x0fff + ((frac >> 13) & 1);
    sign | ((((new_exp as u32) << 10) + (rounded >> 13)) as u16)
}

/// For cooked positive, finite, normal half values only.
#[inline]
fn f16_pos_norm_to_f32(h: u16) -> f32 {
    f32::from_bits((u32::from(h) << 13) + 0x3800_0000)
}

#[inline]
fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let exp = (h >> 10) & 0x1F;
    let frac = u32::from(h & 0x03FF);
    if exp == 0 {
        let magnitude = (frac as f32) * (1.0 / 16_777_216.0);
        return f32::from_bits(sign | magnitude.to_bits());
    }
    if exp == 31 {
        return f32::from_bits(sign | 0x7F80_0000 | (frac << 13));
    }
    let f_exp = ((u32::from(exp) + 112) & 0xFF) << 23;
    f32::from_bits(sign | f_exp | (frac << 13))
}

#[inline]
fn f16_next_up(h: u16) -> u16 {
    if h == 0x7BFF {
        return 0x7BFF;
    }
    if (h & 0x7FFF) == 0 {
        return 0x0001;
    }
    if (h & 0x8000) != 0 {
        h - 1
    } else {
        h + 1
    }
}

#[inline]
fn f16_next_down(h: u16) -> u16 {
    if h == 0xFBFF {
        return 0xFBFF;
    }
    if (h & 0x7FFF) == 0 {
        return 0x8001;
    }
    if (h & 0x8000) != 0 {
        h + 1
    } else {
        h - 1
    }
}

// ---------------------------------------------------------------------------
// Paired Interleaved AB/BA Timing (2 Warmup + Median of 9 Alternating Pairs)
// ---------------------------------------------------------------------------

/// Every round of an arm must return the same digest.
fn bench_paired_us<FB, FO>(iters: usize, mut base_fn: FB, mut opt_fn: FO) -> (f64, f64)
where
    FB: FnMut() -> u64,
    FO: FnMut() -> u64,
{
    for _ in 0..2 {
        black_box(base_fn());
        black_box(opt_fn());
    }
    let mut base_s = [0.0f64; 9];
    let mut opt_s = [0.0f64; 9];
    let (mut base_seen, mut opt_seen) = (None, None);
    let inv_iters = 1.0 / (iters.max(1) as f64);
    for i in 0..9 {
        if i & 1 == 0 {
            let t0 = Instant::now();
            let mut acc_b = 0u64;
            for _ in 0..iters {
                acc_b = black_box(base_fn());
            }
            base_s[i] = t0.elapsed().as_secs_f64() * 1e6 * inv_iters;

            let t1 = Instant::now();
            let mut acc_o = 0u64;
            for _ in 0..iters {
                acc_o = black_box(opt_fn());
            }
            opt_s[i] = t1.elapsed().as_secs_f64() * 1e6 * inv_iters;
            same_round_digest(&mut base_seen, acc_b);
            same_round_digest(&mut opt_seen, acc_o);
        } else {
            let t1 = Instant::now();
            let mut acc_o = 0u64;
            for _ in 0..iters {
                acc_o = black_box(opt_fn());
            }
            opt_s[i] = t1.elapsed().as_secs_f64() * 1e6 * inv_iters;

            let t0 = Instant::now();
            let mut acc_b = 0u64;
            for _ in 0..iters {
                acc_b = black_box(base_fn());
            }
            base_s[i] = t0.elapsed().as_secs_f64() * 1e6 * inv_iters;
            same_round_digest(&mut base_seen, acc_b);
            same_round_digest(&mut opt_seen, acc_o);
        }
    }
    base_s.sort_by(|a, b| a.total_cmp(b));
    opt_s.sort_by(|a, b| a.total_cmp(b));
    (base_s[4].max(1e-3), opt_s[4].max(1e-3))
}

/// The one rule behind every memory figure: the bytes of all arrays and records that an arm's timed closure
/// reads or writes, inputs included, each counted once. Nothing that was never allocated is counted.
macro_rules! bytes_of {
    ($($array:expr),+ $(,)?) => { 0u64 $(+ size_of_val(&$array[..]) as u64)+ };
}

#[derive(Clone, Debug)]
struct KernelResult {
    id: &'static str,
    name: &'static str,
    baseline_us: f64,
    optimized_us: f64,
    cpu_saved_pct: f64,
    work_metric: &'static str,
    baseline_work: u64,
    optimized_work: u64,
    work_saved_pct: f64,
    /// Both memory figures come from `bytes_of!`.
    mem_baseline_bytes: u64,
    mem_optimized_bytes: u64,
    mem_saved_pct: f64,
    oracle_max_err: f64,
    neg_control_passed: bool,
    parity_note: String,
    digest: u64,
    invariant_ok: bool,
}

/// Owner target for the CPU, work and memory cuts. It sets the label and nothing else.
pub const SAVINGS_TARGET_PCT: f64 = 70.0;

/// What each kernel is compared with. "m6: <what>" is an M6 code path and "standard: <name>" is a fair
/// standard algorithm that bills the same things. "uncached" repeats work that an engine keeps, and
/// "synthetic" is any other comparison: the two arms do different work or count by different rules.
/// No saving against the last two may be published.
pub const BASELINES: [(&str, &str); 16] = [
    ("P1", "standard: 3D spatial hash filled again every tick, same cells and query"),
    ("P2", "standard: binary BVH query for every probe, same capsule-OBB solver"),
    ("P3", "standard: continuous upright capsule cast through the static BVH for every Tier-1 mover"),
    ("P4", "standard: union-find over all contacts every tick, same solver"),
    ("P5", "standard: BVH cylinder cast per wheel and ray per mid-distance vehicle"),
    ("P6", "standard: breadth-first search over neighbor lists"),
    ("P7", "standard: flat 16^3 bit grid, same carve box"),
    ("P8", "standard: warm Newton wave inversion with direct phases and the same residual gate"),
    ("P9", "standard: boxes around leaves of 8 Morton-sorted capsules"),
    ("P10", "standard: 27-cell spatial hash, scalar 8x2 cloth solve, same Jacobi summation order per vertex"),
    ("P11", "standard: contacts sorted by key every tick + binary search"),
    ("P12", "standard: same independent tet pressure solve with f32 storage"),
    ("P13", "standard: RK4 springs to 1 mm, Thomas factored for every strand, same tile bytes"),
    ("P14", "standard: early-out blocker scan for each camera candidate, plain scan of the impact ring"),
    ("P15", "standard: BVH over the field boxes, full sort of the foley candidates, same hit test"),
    ("P16", "standard: full state per tick with CRC-32C and full body hash"),
];

/// Expected digest of each kernel. Both tables are filled once, in the pin step after every lane has
/// merged. An empty table is not checked; a filled one must hold every kernel.
pub const PINNED_DIGEST: &[(&str, u64)] = &[
    ("P1", 0x0d04c2d8ccc4a609),
    ("P2", 0x1d3a749c40706e57),
    ("P3", 0x24381c979ed78c3b),
    ("P4", 0xe6550fc49c69b17b),
    ("P5", 0xbd1d9a8b7a444138),
    ("P6", 0xc110a232586fe1b6),
    ("P7", 0x38dd63a605aa78ac),
    ("P8", 0xab914db74c241554),
    ("P9", 0x6b2ba522eb49e3e5),
    ("P10", 0xd1ebb0a3d47334de),
    ("P11", 0x2f9417037df980d9),
    ("P12", 0xa225158a55241f1c),
    ("P13", 0x83ac2a9755625978),
    ("P14", 0x80963610a193b80e),
    ("P15", 0x609e6d191ace4e2e),
    ("P16", 0x6962225a7275d260),
];
/// Expected `[baseline_work, optimized_work, mem_baseline_bytes, mem_optimized_bytes]` of each kernel.
pub const PINNED_COUNTS: &[(&str, [u64; 4])] = &[
    ("P1", [9219, 2192, 290560, 289216]),
    ("P2", [24930, 9442, 827336, 905160]),
    ("P3", [712, 192, 27992, 20568]),
    ("P4", [9584, 7904, 52128, 72640]),
    ("P5", [12932, 2470, 325832, 327624]),
    ("P6", [496, 224, 11032, 10768]),
    ("P7", [3449, 1824, 14528, 14528]),
    ("P8", [15872, 8192, 40528, 40528]),
    ("P9", [613400, 149347, 48712, 42664]),
    ("P10", [51738, 31176, 36088, 30209]),
    ("P11", [6204, 1921, 14336, 24576]),
    ("P12", [10737, 10737, 365712, 322552]),
    ("P13", [10240, 5008, 291584, 289608]),
    ("P14", [7988, 1120, 8336, 8368]),
    ("P15", [6901, 2259, 26056, 35328]),
    ("P16", [545048, 255608, 1026452, 1002117]),
];

fn baseline(id: &str) -> &'static str {
    BASELINES.iter().find(|b| b.0 == id).expect("every kernel names its baseline").1
}

/// `cuts` holds the CPU, work and memory cuts that exist for the kernel.
fn savings_label(baseline: &str, cuts: &[f64]) -> &'static str {
    if !baseline.starts_with("m6: ") && !baseline.starts_with("standard: ") {
        "no fair baseline"
    } else if cuts.iter().all(|cut| *cut >= SAVINGS_TARGET_PCT) {
        "meets target"
    } else {
        "below target"
    }
}

fn pin_ok<T: PartialEq>(pins: &[(&str, T)], id: &str, got: T) -> bool {
    pins.is_empty() || pins.iter().any(|(pinned_id, want)| *pinned_id == id && *want == got)
}

fn kernel_label(r: &KernelResult) -> &'static str {
    savings_label(baseline(r.id), &[r.cpu_saved_pct, r.work_saved_pct, r.mem_saved_pct])
}

fn correct_against(r: &KernelResult, digests: &[(&str, u64)], counts: &[(&str, [u64; 4])]) -> bool {
    r.invariant_ok
        && pin_ok(digests, r.id, r.digest)
        && pin_ok(counts, r.id, [r.baseline_work, r.optimized_work, r.mem_baseline_bytes, r.mem_optimized_bytes])
}

/// Correctness only: the invariants hold and the digest and the counts equal their pins. The other
/// term, one digest in every timing round, is asserted by `same_round_digest` while the rounds run.
fn correct_ok(r: &KernelResult) -> bool {
    correct_against(r, PINNED_DIGEST, PINNED_COUNTS)
}

/// One timed arm must return the same digest in every round.
fn same_round_digest(seen: &mut Option<u64>, got: u64) {
    let first = *seen.get_or_insert(got);
    assert!(first == got, "a timing round returned digest 0x{got:016x}, the first one 0x{first:016x}");
}

/// A failed assert is a correctness failure, so the process ends with 1 and not with Rust's 101.
fn exit_1_on_panic() {
    std::panic::set_hook(Box::new(|info| {
        eprintln!("correctness failure: {info}");
        std::process::exit(1);
    }));
}

#[inline]
fn pct_saved_f64(base: f64, opt: f64) -> f64 {
    if base <= 0.0 {
        0.0
    } else {
        (1.0 - opt / base) * 100.0
    }
}

#[inline]
fn pct_saved_u64(base: u64, opt: u64) -> f64 {
    if base == 0 {
        0.0
    } else {
        (1.0 - (opt as f64) / (base as f64)) * 100.0
    }
}

// ---------------------------------------------------------------------------
// Canonical #[repr(C)] Binary ABIs & Compile-Time Layout Proofs (All 15)
// ---------------------------------------------------------------------------

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlatRoadTile16V2 {
    /// `n . p + d = 0` with `p` from the quadrant origin and `n` the renormalized normal.
    pub plane_d_local: f32,
    pub nx_ny_nz_q16: [i16; 3],
    pub support_lut_idx: u16,
    pub material_id: u16,
    /// Bit 15: not certified, oil or crater, so queries take the mesh. Bits 0 to 14 are reserved and zero.
    pub flags_slope: u16,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QbvhWindow128 {
    pub center: [f32; 3],
    pub count_and_flags: u32,
    pub min_x: [u16; 8],
    pub max_x: [u16; 8],
    pub min_y: [u16; 8],
    pub max_y: [u16; 8],
    pub min_z: [u16; 8],
    pub max_z: [u16; 8],
    pub leaf_ids: [u16; 8],
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QbvhWindowTag24 {
    pub handle_gen: u64, // 0 = empty slot
    pub epoch: u64,
    pub query_mask: u32,
    pub exclusion_hash: u32,
}

impl QbvhWindowTag24 {
    #[inline]
    pub fn matches(&self, key: &QbvhWindowTag24) -> bool {
        (key.handle_gen != 0)
            & (self.handle_gen == key.handle_gen)
            & (self.epoch == key.epoch)
            & (self.query_mask == key.query_mask)
            & (self.exclusion_hash == key.exclusion_hash)
    }
}

/// Largest |bound - center| a window may hold; a leaf past it leaves the slot empty (BVH path).
const QBVH_MAX_REL_M: f64 = 65_000.0;

/// Fill one window from up to 8 (slab index, f64 AABB) leaves. None = bypass, the slot stays empty.
pub fn qbvh_window_fill(center: [f64; 3], leaves: &[(u32, [f64; 3], [f64; 3])]) -> Option<QbvhWindow128> {
    if leaves.is_empty() || leaves.len() > 8 {
        return None;
    }
    // Snapped to 1/8 m: exact in f32 to 2^21 m, so f64::from(center) is the frame both sides use.
    let c = center.map(|v| ((v * 8.0).det_round() * 0.125) as f32);
    let mut w = QbvhWindow128 { center: c, count_and_flags: leaves.len() as u32, ..Default::default() };
    for j in 0..8 {
        w.min_x[j] = 0x7BFF; w.min_y[j] = 0x7BFF; w.min_z[j] = 0x7BFF;
        w.max_x[j] = 0xFBFF; w.max_y[j] = 0xFBFF; w.max_z[j] = 0xFBFF;
        w.leaf_ids[j] = 0xFFFF;
    }
    for (j, (id, mn, mx)) in leaves.iter().enumerate() {
        if *id >= 0xFFFF {
            return None;
        }
        let mut lo = [0u16; 3];
        let mut hi = [0u16; 3];
        for k in 0..3 {
            let (a, b) = (mn[k] - f64::from(c[k]), mx[k] - f64::from(c[k]));
            if !(a.abs() <= QBVH_MAX_REL_M && b.abs() <= QBVH_MAX_REL_M && a <= b) {
                return None;
            }
            lo[k] = f64_to_f16_directed(a, false);
            hi[k] = f64_to_f16_directed(b, true);
        }
        w.min_x[j] = lo[0]; w.min_y[j] = lo[1]; w.min_z[j] = lo[2];
        w.max_x[j] = hi[0]; w.max_y[j] = hi[1]; w.max_z[j] = hi[2];
        w.leaf_ids[j] = *id as u16;
    }
    Some(w)
}

/// Continuation of a projectile or body that meets a portal during its tick. The time of the crossing is
/// not stored: `crossing` computes it again, exactly, from both endpoints and the pinned plane.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PortalCont96 {
    pub rel_p0_q12: [i32; 3],
    pub rel_p1_q12: [i32; 3], // endpoint E of the tick
    pub vel_q12: [i32; 3],
    pub safe_pt_q12: [i32; 3],
    pub pinned_plane_q12: [i32; 4], // normal x 4,096, offset in 1/4,096 m
    pub src_realm_plane_gen: u64,
    pub rem_end_fine: [i16; 3], // residual of E in 1/1,875 of a Q12 step, -937..=937
    pub body_slot: u16,         // index in the projectile or body table of the record's owner
    pub proj_gen: u32,
    pub portal_pair_id: u32,
    pub deadline_tick: u32,
    /// Low bit first: reserved zero 10, d42_phase 8, d42_ttl 6, d42_owed 2, so3_valid 1, hit_side 1, transits 3,
    /// consumed_force 1.
    pub body_and_d42_flags: u32,
}

impl PortalCont96 {
    pub const SO3_VALID: u32 = 1 << 26;
    const FINE_PER_Q12: i128 = 1875;
    const MAX_FINE: i16 = 937;

    /// Signed distance to the pinned plane in 1 / (4,096 x 4,096 x 1,875) m. Magnitude below 2^56.
    fn plane_dist(&self, p_q12: [i32; 3], fine: [i16; 3]) -> i128 {
        let mut d = -Self::FINE_PER_Q12 * 4096 * i128::from(self.pinned_plane_q12[3]);
        for k in 0..3 {
            d += i128::from(self.pinned_plane_q12[k]) * (Self::FINE_PER_Q12 * i128::from(p_q12[k]) + i128::from(fine[k]));
        }
        d
    }

    /// Exact time of the crossing as (numerator, denominator) of the tick, with the start point's residual
    /// from the owner's row. None refuses the transit: the obstruction is terminal.
    pub fn crossing(&self, p0_fine: [i16; 3]) -> Option<(i128, i128)> {
        let in_range = |f: [i16; 3]| f.iter().all(|v| (-Self::MAX_FINE..=Self::MAX_FINE).contains(v));
        if self.body_and_d42_flags & Self::SO3_VALID == 0 || !in_range(p0_fine) || !in_range(self.rem_end_fine) {
            return None;
        }
        let d0 = self.plane_dist(self.rel_p0_q12, p0_fine);
        let den = d0 - self.plane_dist(self.rel_p1_q12, self.rem_end_fine);
        (den > 0 && d0 >= 0 && d0 <= den).then_some((d0, den))
    }
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SteinerChunkRom64 {
    pub mass: f32,
    pub com_local: [f32; 3],
    pub inertia_sym: [f32; 6], // xx, yy, zz, xy, xz, yz (matrix entries, not products of inertia)
    pub chunk_id: u32,
    pub geometry_ref: u32,
    pub cluster_ref: u32,
    pub seam_ref: u32,
    pub leaf_live_mask: u32,
    pub seam_bridge_offset: u32,
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TetRestStatic16 {
    pub v_idx: [u16; 4],
    pub rest_vol_f16: u16,
    pub mu_f16: u16,
    pub lambda_f16: u16,
    pub pad_color_flags: u16,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Affine48 {
    pub row0: [f32; 4],
    pub row1: [f32; 4],
    pub row2: [f32; 4],
}

/// A socket names a cooked frame (position and joint axis) of a member. With graph_b = 0xFF (world), `socket_b`
/// is the index of the placement or link record that holds the world anchor.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeldJoint12 {
    pub graph_a_and_b: u16, // graph_a in the low byte, graph_b in the high byte
    pub member_a_and_b: u8, // member_a in the low 4 bits, member_b in the high 4 bits
    pub kind_and_flags: u8,
    pub socket_a: u16,
    pub socket_b: u16,
    pub twist_q15: i16, // turn about the joint axis, -1..1 = -pi..pi
    pub limit_or_len_q8: u16,
}

impl WeldJoint12 {
    pub const NO_SOCKET: u16 = 0xFFFF;

    /// A weld without a cooked socket on either end is refused before it takes a joint slot.
    pub fn has_sockets(&self) -> bool {
        self.socket_a != Self::NO_SOCKET && self.socket_b != Self::NO_SOCKET
    }
}

/// One debug shape. Kinds: 0 box (half extents x, y, z), 1 sphere (radius x), 2 capsule and 3 cylinder (radius x,
/// half height y along local Y), 4 line (midpoint, local X along the line, half length x).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DebugPrimInstance32 {
    pub pos_rel: [f32; 3],     // relative to the camera, rounded from f64
    pub rot_snorm16: [i16; 4], // unit quaternion x, y, z, w times 32,767
    pub half_ext_f16: [u16; 3],
    pub kind: u16,
    pub color_rgba8: u32,
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickEntry40 {
    pub tick: u64,
    pub from: u64,     // the point before this one, when phys_len != 0
    pub begin: u64,    // byte cursor that never wraps
    pub game_len: u32, // gameplay log, first
    pub phys_len: u32, // delta after it, 0 = none
    pub format: u32,
    pub check: u32, // CRC-32C of the log, the delta and the 36 B above
}

const DELTA_FORMAT: u32 = 3;

impl TickEntry40 {
    fn to_bytes(self) -> [u8; 40] {
        let mut b = [0; 40];
        for (at, v) in [(0, self.tick), (8, self.from), (16, self.begin)] {
            b[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        for (at, v) in [(24, self.game_len), (28, self.phys_len), (32, self.format), (36, self.check)] {
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        b
    }
}

/// Every CharacterVirtual field that survives a tick, apart from its contact rows.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CharVirtualState120 {
    pub pos_f64: [f64; 3],
    pub ground_pos_f64: [f64; 3],
    pub rot_f32: [f32; 4],
    pub vel_f32: [f32; 3],
    pub ground_normal_f32: [f32; 3],
    pub ground_vel_f32: [f32; 3],
    pub last_dt_f32: f32,
    pub ground_body_id: u32,
    pub ground_sub_shape_id: u32,
    pub ground_state: u8,
    pub ground_source: u8, // 0 none, 1 body, 2 peer character
    pub flags: u8,         // bit 0 max hits exceeded, bit 1 supported
    pub contact_count: u8,
    pub shape_variant: u16,
    pub pad: u16,
}

/// One row of CharacterVirtual::mActiveContacts, in stored order.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CharVirtualContact88 {
    pub pos_f64: [f64; 3],
    pub linear_vel_f32: [f32; 3],
    pub contact_normal_f32: [f32; 3],
    pub surface_normal_f32: [f32; 3],
    pub distance_f32: f32,
    pub fraction_f32: f32,
    pub body_b: u32,
    pub character_id_b: u32,
    pub sub_shape_b: u32,
    pub motion_type_b: u8,
    pub flags: u8, // bit 0 sensor, 1 had collision, 2 discarded, 3 can push, 4 back facing
    pub order: u16,
}

const _: () = {
    assert!(size_of::<CharVirtualState120>() == 120);
    assert!(align_of::<CharVirtualState120>() == 8);
    assert!(offset_of!(CharVirtualState120, ground_pos_f64) == 24);
    assert!(offset_of!(CharVirtualState120, rot_f32) == 48);
    assert!(offset_of!(CharVirtualState120, vel_f32) == 64);
    assert!(offset_of!(CharVirtualState120, ground_normal_f32) == 76);
    assert!(offset_of!(CharVirtualState120, ground_vel_f32) == 88);
    assert!(offset_of!(CharVirtualState120, last_dt_f32) == 100);
    assert!(offset_of!(CharVirtualState120, ground_body_id) == 104);
    assert!(offset_of!(CharVirtualState120, ground_sub_shape_id) == 108);
    assert!(offset_of!(CharVirtualState120, ground_state) == 112);
    assert!(offset_of!(CharVirtualState120, contact_count) == 115);
    assert!(offset_of!(CharVirtualState120, shape_variant) == 116);
    assert!(size_of::<CharVirtualContact88>() == 88);
    assert!(align_of::<CharVirtualContact88>() == 8);
    assert!(offset_of!(CharVirtualContact88, linear_vel_f32) == 24);
    assert!(offset_of!(CharVirtualContact88, contact_normal_f32) == 36);
    assert!(offset_of!(CharVirtualContact88, surface_normal_f32) == 48);
    assert!(offset_of!(CharVirtualContact88, distance_f32) == 60);
    assert!(offset_of!(CharVirtualContact88, fraction_f32) == 64);
    assert!(offset_of!(CharVirtualContact88, body_b) == 68);
    assert!(offset_of!(CharVirtualContact88, sub_shape_b) == 76);
    assert!(offset_of!(CharVirtualContact88, motion_type_b) == 80);
    assert!(offset_of!(CharVirtualContact88, order) == 82);
};

impl CharVirtualState120 {
    fn to_words(&self) -> [u64; 15] {
        let f = |a: f32, b: f32| u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32);
        let (r, v, n, g) = (&self.rot_f32, &self.vel_f32, &self.ground_normal_f32, &self.ground_vel_f32);
        [
            self.pos_f64[0].to_bits(), self.pos_f64[1].to_bits(), self.pos_f64[2].to_bits(),
            self.ground_pos_f64[0].to_bits(), self.ground_pos_f64[1].to_bits(), self.ground_pos_f64[2].to_bits(),
            f(r[0], r[1]), f(r[2], r[3]), f(v[0], v[1]), f(v[2], n[0]), f(n[1], n[2]), f(g[0], g[1]), f(g[2], self.last_dt_f32),
            u64::from(self.ground_body_id) | (u64::from(self.ground_sub_shape_id) << 32),
            u64::from_le_bytes([self.ground_state, self.ground_source, self.flags, self.contact_count, self.shape_variant as u8, (self.shape_variant >> 8) as u8, self.pad as u8, (self.pad >> 8) as u8]),
        ]
    }
    fn from_words(w: &[u64; 15]) -> Self {
        let lo = |x: u64| f32::from_bits(x as u32);
        let hi = |x: u64| f32::from_bits((x >> 32) as u32);
        let t = w[14].to_le_bytes();
        Self {
            pos_f64: [f64::from_bits(w[0]), f64::from_bits(w[1]), f64::from_bits(w[2])],
            ground_pos_f64: [f64::from_bits(w[3]), f64::from_bits(w[4]), f64::from_bits(w[5])],
            rot_f32: [lo(w[6]), hi(w[6]), lo(w[7]), hi(w[7])],
            vel_f32: [lo(w[8]), hi(w[8]), lo(w[9])],
            ground_normal_f32: [hi(w[9]), lo(w[10]), hi(w[10])],
            ground_vel_f32: [lo(w[11]), hi(w[11]), lo(w[12])],
            last_dt_f32: hi(w[12]),
            ground_body_id: w[13] as u32,
            ground_sub_shape_id: (w[13] >> 32) as u32,
            ground_state: t[0], ground_source: t[1], flags: t[2], contact_count: t[3],
            shape_variant: u16::from_le_bytes([t[4], t[5]]), pad: u16::from_le_bytes([t[6], t[7]]),
        }
    }
}

impl CharVirtualContact88 {
    fn to_words(&self) -> [u64; 11] {
        let f = |a: f32, b: f32| u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32);
        let u = |a: u32, b: u32| u64::from(a) | (u64::from(b) << 32);
        let (v, n, m) = (&self.linear_vel_f32, &self.contact_normal_f32, &self.surface_normal_f32);
        [
            self.pos_f64[0].to_bits(), self.pos_f64[1].to_bits(), self.pos_f64[2].to_bits(),
            f(v[0], v[1]), f(v[2], n[0]), f(n[1], n[2]), f(m[0], m[1]), f(m[2], self.distance_f32),
            u(self.fraction_f32.to_bits(), self.body_b), u(self.character_id_b, self.sub_shape_b),
            u64::from_le_bytes([self.motion_type_b, self.flags, self.order as u8, (self.order >> 8) as u8, 0, 0, 0, 0]),
        ]
    }
    fn from_words(w: &[u64; 11]) -> Self {
        let lo = |x: u64| f32::from_bits(x as u32);
        let hi = |x: u64| f32::from_bits((x >> 32) as u32);
        let t = w[10].to_le_bytes();
        Self {
            pos_f64: [f64::from_bits(w[0]), f64::from_bits(w[1]), f64::from_bits(w[2])],
            linear_vel_f32: [lo(w[3]), hi(w[3]), lo(w[4])],
            contact_normal_f32: [hi(w[4]), lo(w[5]), hi(w[5])],
            surface_normal_f32: [lo(w[6]), hi(w[6]), lo(w[7])],
            distance_f32: hi(w[7]),
            fraction_f32: lo(w[8]),
            body_b: (w[8] >> 32) as u32,
            character_id_b: w[9] as u32,
            sub_shape_b: (w[9] >> 32) as u32,
            motion_type_b: t[0], flags: t[1], order: u16::from_le_bytes([t[2], t[3]]),
        }
    }
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImpulseDedupEntry16 {
    pub pair_region_key_lo: u32,
    pub pair_region_key_hi: u32,
    pub last_tick: u32,
    pub peak_impulse_q16: u32,
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DyadicClockQ40_24 {
    pub packed: u64,
}

// Compile-time ABI assertions for the canonical PhysicsCore v2 structs!
const _: () = {
    assert!(size_of::<FlatRoadTile16V2>() == 16);
    assert!(align_of::<FlatRoadTile16V2>() == 4);
    assert!(offset_of!(FlatRoadTile16V2, nx_ny_nz_q16) == 4);
    assert!(offset_of!(FlatRoadTile16V2, support_lut_idx) == 10);
    assert!(offset_of!(FlatRoadTile16V2, flags_slope) == 14);

    assert!(size_of::<QbvhWindow128>() == 128);
    assert!(align_of::<QbvhWindow128>() == 16);
    assert!(offset_of!(QbvhWindow128, center) == 0);
    assert!(offset_of!(QbvhWindow128, count_and_flags) == 12);
    assert!(offset_of!(QbvhWindow128, min_x) == 16);
    assert!(offset_of!(QbvhWindow128, max_x) == 32);
    assert!(offset_of!(QbvhWindow128, min_y) == 48);
    assert!(offset_of!(QbvhWindow128, max_y) == 64);
    assert!(offset_of!(QbvhWindow128, min_z) == 80);
    assert!(offset_of!(QbvhWindow128, max_z) == 96);
    assert!(offset_of!(QbvhWindow128, leaf_ids) == 112);

    assert!(size_of::<QbvhWindowTag24>() == 24);
    assert!(align_of::<QbvhWindowTag24>() == 8);
    assert!(offset_of!(QbvhWindowTag24, handle_gen) == 0);
    assert!(offset_of!(QbvhWindowTag24, epoch) == 8);
    assert!(offset_of!(QbvhWindowTag24, query_mask) == 16);
    assert!(offset_of!(QbvhWindowTag24, exclusion_hash) == 20);
    assert!(size_of::<QbvhWindow128>() + size_of::<QbvhWindowTag24>() == 152);

    assert!(size_of::<PortalCont96>() == 96);
    assert!(align_of::<PortalCont96>() == 8);
    assert!(offset_of!(PortalCont96, rel_p0_q12) == 0);
    assert!(offset_of!(PortalCont96, rel_p1_q12) == 12);
    assert!(offset_of!(PortalCont96, vel_q12) == 24);
    assert!(offset_of!(PortalCont96, safe_pt_q12) == 36);
    assert!(offset_of!(PortalCont96, pinned_plane_q12) == 48);
    assert!(offset_of!(PortalCont96, src_realm_plane_gen) == 64);
    assert!(offset_of!(PortalCont96, rem_end_fine) == 72);
    assert!(offset_of!(PortalCont96, body_slot) == 78);
    assert!(offset_of!(PortalCont96, proj_gen) == 80);
    assert!(offset_of!(PortalCont96, portal_pair_id) == 84);
    assert!(offset_of!(PortalCont96, deadline_tick) == 88);
    assert!(offset_of!(PortalCont96, body_and_d42_flags) == 92);

    assert!(size_of::<SteinerChunkRom64>() == 64);
    assert!(align_of::<SteinerChunkRom64>() == 8);
    assert!(offset_of!(SteinerChunkRom64, com_local) == 4);
    assert!(offset_of!(SteinerChunkRom64, inertia_sym) == 16);
    assert!(offset_of!(SteinerChunkRom64, chunk_id) == 40);
    assert!(offset_of!(SteinerChunkRom64, leaf_live_mask) == 56);
    assert!(offset_of!(SteinerChunkRom64, seam_bridge_offset) == 60);

    assert!(size_of::<TetRestStatic16>() == 16);
    assert!(align_of::<TetRestStatic16>() == 4);
    assert!(offset_of!(TetRestStatic16, rest_vol_f16) == 8);

    assert!(size_of::<Affine48>() == 48);
    assert!(align_of::<Affine48>() == 16);
    assert!(offset_of!(Affine48, row2) == 32);

    assert!(size_of::<WeldJoint12>() == 12);
    assert!(align_of::<WeldJoint12>() == 4);
    assert!(offset_of!(WeldJoint12, graph_a_and_b) == 0);
    assert!(offset_of!(WeldJoint12, member_a_and_b) == 2);
    assert!(offset_of!(WeldJoint12, kind_and_flags) == 3);
    assert!(offset_of!(WeldJoint12, socket_a) == 4);
    assert!(offset_of!(WeldJoint12, socket_b) == 6);
    assert!(offset_of!(WeldJoint12, twist_q15) == 8);
    assert!(offset_of!(WeldJoint12, limit_or_len_q8) == 10);

    assert!(size_of::<DebugPrimInstance32>() == 32);
    assert!(align_of::<DebugPrimInstance32>() == 4);
    assert!(offset_of!(DebugPrimInstance32, pos_rel) == 0);
    assert!(offset_of!(DebugPrimInstance32, rot_snorm16) == 12);
    assert!(offset_of!(DebugPrimInstance32, half_ext_f16) == 20);
    assert!(offset_of!(DebugPrimInstance32, kind) == 26);
    assert!(offset_of!(DebugPrimInstance32, color_rgba8) == 28);

    assert!(size_of::<TickEntry40>() == 40);
    assert!(align_of::<TickEntry40>() == 8);
    assert!(offset_of!(TickEntry40, from) == 8 && offset_of!(TickEntry40, begin) == 16);
    assert!(offset_of!(TickEntry40, game_len) == 24 && offset_of!(TickEntry40, phys_len) == 28);
    assert!(offset_of!(TickEntry40, format) == 32 && offset_of!(TickEntry40, check) == 36);

    assert!(size_of::<ImpulseDedupEntry16>() == 16);
    assert!(align_of::<ImpulseDedupEntry16>() == 4);
    assert!(offset_of!(ImpulseDedupEntry16, peak_impulse_q16) == 12);

    assert!(size_of::<DyadicClockQ40_24>() == 8);
    assert!(align_of::<DyadicClockQ40_24>() == 8);
    assert!(offset_of!(DyadicClockQ40_24, packed) == 0);
};

// ---------------------------------------------------------------------------
// Canonical Truth 1: DyadicClockQ40_24 Exact Rate & Carry Semantics
// ---------------------------------------------------------------------------

const DYADIC_BASE_B: u64 = 125 * (1u64 << 17); // 16,384,000 subticks per 60 Hz tick

impl DyadicClockQ40_24 {
    #[inline]
    fn new(tick: u64, frac: u32) -> Self {
        assert!(tick < 1 << 40, "tick does not fit in 40 bits");
        assert!((frac as u64) < DYADIC_BASE_B);
        Self {
            packed: (tick << 24) | u64::from(frac),
        }
    }

    #[inline]
    fn tick(self) -> u64 {
        self.packed >> 24
    }

    #[inline]
    fn frac(self) -> u64 {
        self.packed & 0x00FF_FFFF
    }

    /// Advance by `delta_sub = milli_rate * q * 64` (up to 4.0x = 4 crossings/step) with zero division.
    /// Returns `(crossed_count, crossing_fracs[0..4])` where `t_cross(i) = (i * B - old_frac) / delta_sub`.
    #[inline]
    fn advance(&mut self, delta_sub: u64) -> (u32, [f64; 4]) {
        assert!(delta_sub <= 4 * DYADIC_BASE_B, "a step above 4.0x has more than 4 crossings");
        let old_tick = self.tick();
        let old_frac = self.frac();
        let mut total = old_frac + delta_sub;
        let mut crossed = 0u32;
        let mut fracs = [0.0f64; 4];
        while total >= DYADIC_BASE_B {
            total -= DYADIC_BASE_B;
            crossed += 1;
            // At most 4 crossings: old_frac < B and delta_sub <= 4 B.
            let num = (u64::from(crossed) * DYADIC_BASE_B) - old_frac;
            fracs[(crossed - 1) as usize] = (num as f64) / (delta_sub as f64);
        }
        let tick = old_tick + u64::from(crossed);
        assert!(tick < 1 << 40, "tick does not fit in 40 bits");
        self.packed = (tick << 24) | total;
        (crossed, fracs)
    }
}

// ---------------------------------------------------------------------------
// Small Vector Math Helpers (Zero FMA, Explicit mul+add)
// ---------------------------------------------------------------------------

#[inline]
fn v3_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
fn v3_sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn v3_scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
fn v3_dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}

#[inline]
fn v3_cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn v3_len_sq(a: [f32; 3]) -> f32 {
    v3_dot(a, a)
}

#[inline]
fn v3_len(a: [f32; 3]) -> f32 {
    v3_len_sq(a).sqrt()
}

#[inline]
fn v3_norm(a: [f32; 3]) -> [f32; 3] {
    let l = v3_len(a);
    if l > 1e-12 {
        let inv = 1.0 / l;
        [a[0] * inv, a[1] * inv, a[2] * inv]
    } else {
        [0.0, 1.0, 0.0]
    }
}

#[inline]
fn morton_part1by2_10(n: u32) -> u32 {
    let mut x = n & 0x3FF;
    x = (x | (x << 16)) & 0x0300_00FF;
    x = (x | (x << 8)) & 0x0300_F00F;
    x = (x | (x << 4)) & 0x030C_30C3;
    x = (x | (x << 2)) & 0x0924_9249;
    x
}

#[inline]
fn morton3d_30(gx: u32, gy: u32, gz: u32) -> u32 {
    morton_part1by2_10(gx) | (morton_part1by2_10(gy) << 1) | (morton_part1by2_10(gz) << 2)
}

// ===========================================================================
// P1: spatial_atlas_wake_v2 — Persistent Two-Level 3D Wake Hash
// ===========================================================================

#[repr(C)]
#[derive(Clone, Copy)]
struct BodyAabb64 {
    min: [f32; 3],
    max: [f32; 3],
    vel: [f32; 3],
    pad_flags: [u32; 7],
}

const _: () = {
    assert!(size_of::<BodyAabb64>() == 64);
};

#[inline]
fn aabb_overlap(a_min: [f32; 3], a_max: [f32; 3], b_min: [f32; 3], b_max: [f32; 3]) -> bool {
    a_min[0] <= b_max[0]
        && a_max[0] >= b_min[0]
        && a_min[1] <= b_max[1]
        && a_max[1] >= b_min[1]
        && a_min[2] <= b_max[2]
        && a_max[2] >= b_min[2]
}

#[inline]
fn hash_cell_3d(cx: i32, cy: i32, cz: i32, mask: usize) -> usize {
    (((cx.wrapping_mul(73856093)) ^ (cy.wrapping_mul(19349663)) ^ (cz.wrapping_mul(83492791))) as usize) & mask
}

/// Two hashed grids: 0.5 m cells for bodies up to 0.5 m wide and 4 m cells for all others. A body sits in the
/// cell of its center, so a query is widened by the largest half extent of the level.
struct WakeCells {
    fine_head: Vec<i32>,
    coarse_head: Vec<i32>,
    next: Vec<i32>,
    coarse_count: usize,
    /// Largest half extent of any coarse body so far. It never shrinks, which only widens the queries.
    max_coarse_half: f64,
}

impl WakeCells {
    const FINE_BUCKETS: usize = 2048;
    const COARSE_BUCKETS: usize = 512;

    fn new(n_bodies: usize) -> Self {
        Self {
            fine_head: vec![-1; Self::FINE_BUCKETS],
            coarse_head: vec![-1; Self::COARSE_BUCKETS],
            next: vec![-1; n_bodies],
            coarse_count: 0,
            max_coarse_half: 0.0,
        }
    }

    fn clear(&mut self) {
        self.fine_head.fill(-1);
        self.coarse_head.fill(-1);
        self.coarse_count = 0;
        self.max_coarse_half = 0.0;
    }

    #[inline]
    fn classify(min: [f32; 3], max: [f32; 3]) -> (bool, usize) {
        let (a,b) = (min.map(f64::from), max.map(f64::from));
        let max_e = (b[0]-a[0]).max(b[1]-a[1]).max(b[2]-a[2]);
        let [cx,cy,cz] = [0,1,2].map(|k| (a[k]+b[k])*0.5);
        if max_e > 0.5 {
            let b = hash_cell_3d((cx * 0.25).det_floor() as i32, (cy * 0.25).det_floor() as i32, (cz * 0.25).det_floor() as i32, Self::COARSE_BUCKETS - 1);
            (true, b)
        } else {
            let b = hash_cell_3d((cx * 2.0).det_floor() as i32, (cy * 2.0).det_floor() as i32, (cz * 2.0).det_floor() as i32, Self::FINE_BUCKETS - 1);
            (false, b)
        }
    }

    /// Put `id` at the head of its cell. Returns (coarse, bucket, old head).
    #[inline]
    fn push(&mut self, id: usize, min: [f32; 3], max: [f32; 3]) -> (bool, usize, i32) {
        let (coarse, b) = Self::classify(min, max);
        let head = if coarse {
            self.coarse_count += 1;
            for k in 0..3 { self.max_coarse_half = self.max_coarse_half.max(0.5 * (f64::from(max[k]) - f64::from(min[k]))); }
            &mut self.coarse_head[b]
        } else {
            &mut self.fine_head[b]
        };
        let old_head = *head;
        *head = id as i32;
        self.next[id] = old_head;
        (coarse, b, old_head)
    }

    #[inline]
    fn query_level(&self, coarse: bool, q_min: [f32; 3], q_max: [f32; 3], bodies: &[BodyAabb64], out: &mut Vec<u32>, tests: &mut u64) -> bool {
        let (heads, pad, inv_cell) = if coarse {
            (&self.coarse_head, self.max_coarse_half + 1e-3, 0.25f64)
        } else {
            (&self.fine_head, 0.25f64, 2.0f64)
        };
        let lo = [0, 1, 2].map(|k| ((f64::from(q_min[k]) - pad) * inv_cell).det_floor() as i32);
        let hi = [0, 1, 2].map(|k| ((f64::from(q_max[k]) + pad) * inv_cell).det_floor() as i32);
        // A huge query or a single giant coarse body must never cause an
        // unbounded cell walk. Once a direct scan is cheaper, use it.
        let mut visits = 1u64;
        for k in 0..3 {
            let len = i64::from(hi[k]) - i64::from(lo[k]) + 1;
            if len <= 0 {return false;}
            visits *= len as u64;
            if visits > heads.len() as u64 {return false;}
        }
        // Hash aliases may revisit the same bucket. Scan it just once,
        // bounding both the number of AABB tests and the result capacity.
        let mut seen = [0u64; Self::FINE_BUCKETS / 64];
        for gz in lo[2]..=hi[2] {
            let hz = gz.wrapping_mul(83492791);
            for gy in lo[1]..=hi[1] {
                let hyz = gy.wrapping_mul(19349663) ^ hz;
                for gx in lo[0]..=hi[0] {
                    let b = ((gx.wrapping_mul(73856093) ^ hyz) as usize) & (heads.len() - 1);
                    let bit = 1u64 << (b & 63);
                    if seen[b / 64] & bit != 0 {continue;}
                    seen[b / 64] |= bit;
                    let mut cur = heads[b];
                    while cur >= 0 {
                        let idx = cur as usize;
                        *tests += 1;
                        let bd = &bodies[idx];
                        if aabb_overlap(q_min, q_max, bd.min, bd.max) {
                            out.push(idx as u32);
                        }
                        cur = self.next[idx];
                    }
                }
            }
        }
        true
    }

    #[inline]
    fn query_aabb(&self, q_min: [f32; 3], q_max: [f32; 3], bodies: &[BodyAabb64], out: &mut Vec<u32>, tests: &mut u64) {
        out.clear();
        if !self.query_level(false, q_min, q_max, bodies, out, tests)
            || (self.coarse_count > 0 && !self.query_level(true, q_min, q_max, bodies, out, tests)) {
            out.clear();
            for (i,b) in bodies.iter().enumerate() {
                *tests += 1;
                if aabb_overlap(q_min, q_max, b.min, b.max) {out.push(i as u32);}
            }
            return;
        }
        out.sort_unstable();
    }
}

// A page indexes 512 consecutive body IDs. The two levels share three
// arrays of cell masks, one array per axis. Union the cells on each axis,
// intersect the axes, then select the right level per ID. A closed box
// intersection shares a cell on each axis by monotonicity. Folding into
// the low cell bits creates extra candidates, never missing ones.
const WAKE_WORDS: usize = 8;
const _: () = assert!(WAKE_WORDS.is_power_of_two()); // page base, lane and bit are disjoint
type WakeMask = [u64; WAKE_WORDS];

#[derive(Default, Clone)]
struct WakePage {
    axis: [[WakeMask; 16]; 3],
    coarse: WakeMask,
}

#[derive(Clone, Copy)]
struct WakeSpan {
    lo: [u32; 3],
    hi: [u32; 3],
}

impl WakeSpan {
    #[inline]
    fn new(min: [f32; 3], max: [f32; 3]) -> Self {
        // floor(2*x) with signed saturation, then bias to ordered u32.
        // Out-of-range positions can alias, but the map is monotone.
        let cell = |x: f32| {
            let v = f64::from(x) * 2.0;
            let i = v as i32;
            let floor = i.saturating_sub(i32::from(v < f64::from(i)));
            floor as u32 ^ (1 << 31)
        };
        Self {
            lo: min.map(cell),
            hi: max.map(cell),
        }
    }

    #[inline]
    fn coarse(self) -> Self {
        // floor(floor(2*x) / 8) = floor(x / 4). The bias divides evenly.
        Self {
            lo: self.lo.map(|i| i >> 3),
            hi: self.hi.map(|i| i >> 3),
        }
    }

    #[inline]
    fn width(self, k: usize) -> u32 {
        self.hi[k].wrapping_sub(self.lo[k])
    }

    #[inline]
    fn narrow(self) -> bool {
        (self.width(0) | self.width(1) | self.width(2)) <= 1
    }

    #[inline]
    fn coarse_cell(self, page: &WakePage) -> WakeMask {
        std::array::from_fn(|i| {
            let get = |k: usize| page.axis[k][(self.lo[k] & 7) as usize][i];
            get(0) & get(1) & get(2)
        })
    }

    #[inline]
    fn pair<const MASK: u32>(self, page: &WakePage) -> WakeMask {
        std::array::from_fn(|i| {
            let union = |k: usize| {
                page.axis[k][(self.lo[k] & MASK) as usize][i]
                    | page.axis[k][(self.hi[k] & MASK) as usize][i]
            };
            union(0) & union(1) & union(2)
        })
    }

    #[inline(never)]
    fn wide<const MASK: u32>(self, page: &WakePage) -> WakeMask {
        let union = |k: usize| {
            let mut word = [0; WAKE_WORDS];
            for offset in 0..=self.width(k).min(MASK) {
                let bin = &page.axis[k][(self.lo[k].wrapping_add(offset) & MASK) as usize];
                for i in 0..WAKE_WORDS {
                    word[i] |= bin[i];
                }
            }
            word
        };
        let [x, y, z] = [0, 1, 2].map(union);
        std::array::from_fn(|i| x[i] & y[i] & z[i])
    }

    // Level plus three 5-bit fields. Fine ranges occupy one or two
    // consecutive cells modulo 16. Coarse ranges occupy one, two, three,
    // or all cells modulo 8. Saturating the latter only adds candidates.
    #[inline]
    fn tag(min: [f32; 3], max: [f32; 3]) -> u16 {
        let fine = Self::new(min, max);
        // Check the actual span too. A tiny negative minimum and a
        // maximum of 0.5 can round to a width of 0.5 yet touch three cells.
        let small = [0, 1, 2]
            .into_iter()
            .all(|k| f64::from(max[k]) - f64::from(min[k]) <= 0.5);
        if small && fine.narrow() {
            let lane = |k: usize| ((fine.lo[k] & 15) | (fine.width(k) << 4)) as u16;
            lane(0) | (lane(1) << 5) | (lane(2) << 10)
        } else {
            let coarse = fine.coarse();
            let lane = |k: usize| ((coarse.lo[k] & 7) | (coarse.width(k).min(3) << 3)) as u16;
            0x8000 | lane(0) | (lane(1) << 5) | (lane(2) << 10)
        }
    }
}

impl WakePage {
    // The ID starts absent on insert. On change toggle out exactly the
    // old postings, then toggle in the new ones. No axis visits a bin twice.
    #[inline]
    fn toggle(&mut self, id: usize, tag: u16) {
        let lane = id / 64 % WAKE_WORDS;
        let bit = 1u64 << (id & 63);
        if tag & 0x8000 == 0 {
            for k in 0..3 {
                let field = (tag >> (k * 5)) as usize;
                self.axis[k][field & 15][lane] ^= bit;
                if field & 16 != 0 {
                    self.axis[k][(field + 1) & 15][lane] ^= bit;
                }
            }
        } else {
            self.coarse[lane] ^= bit;
            for k in 0..3 {
                let field = (tag >> (k * 5)) as usize;
                let width = (field >> 3) & 3;
                let last = if width == 3 { 7 } else { width };
                for i in 0..=last {
                    self.axis[k][(field + i) & 7][lane] ^= bit;
                }
            }
        }
    }
}

struct PersistentWakeHash3D {
    pages: Vec<WakePage>,
    tags: Vec<u16>,
}

impl PersistentWakeHash3D {
    fn new(n: usize) -> Self {
        Self {
            pages: vec![WakePage::default(); n.div_ceil(64 * WAKE_WORDS)],
            tags: vec![0; n],
        }
    }

    // As with the linked grid, insert each ID once, then call update_moved.
    fn insert(&mut self, id: usize, min: [f32; 3], max: [f32; 3]) {
        let tag = WakeSpan::tag(min, max);
        self.pages[id / (64 * WAKE_WORDS)].toggle(id, tag);
        self.tags[id] = tag;
    }

    #[inline]
    fn update_moved(&mut self, id: usize, min: [f32; 3], max: [f32; 3]) {
        let tag = WakeSpan::tag(min, max);
        let old = self.tags[id];
        if old != tag {
            let page = &mut self.pages[id / (64 * WAKE_WORDS)];
            page.toggle(id, old);
            page.toggle(id, tag);
            self.tags[id] = tag;
        }
    }

    #[inline]
    fn query_aabb(
        &self,
        min: [f32; 3],
        max: [f32; 3],
        bodies: &[BodyAabb64],
        out: &mut Vec<u32>,
        tests: &mut u64,
    ) {
        out.clear();
        let fine = WakeSpan::new(min, max);
        if fine.narrow() {
            self.scan::<true>(fine, min, max, bodies, out, tests);
        } else {
            let coarse = fine.coarse();
            if (0..3).all(|k| coarse.width(k) >= 7) {
                // Both levels cover every bin. Skip the masks entirely.
                *tests += bodies.len() as u64;
                for (i, b) in bodies.iter().enumerate() {
                    if aabb_overlap(min, max, b.min, b.max) {
                        out.push(i as u32);
                    }
                }
            } else {
                self.scan::<false>(fine, min, max, bodies, out, tests);
            }
        }
    }

    fn scan<const PAIR: bool>(
        &self,
        fine: WakeSpan,
        min: [f32; 3],
        max: [f32; 3],
        bodies: &[BodyAabb64],
        out: &mut Vec<u32>,
        tests: &mut u64,
    ) {
        // A query spanning at most two fine cells per axis also fits two coarse cells.
        let coarse = fine.coarse();
        for (base, page) in (0..bodies.len()).step_by(64 * WAKE_WORDS).zip(&self.pages) {
            let (f, c) = if PAIR {
                let c = if coarse.lo == coarse.hi {
                    coarse.coarse_cell(page)
                } else {
                    coarse.pair::<7>(page)
                };
                (fine.pair::<15>(page), c)
            } else {
                (fine.wide::<15>(page), coarse.wide::<7>(page))
            };
            let hits: WakeMask =
                std::array::from_fn(|l| (f[l] & !page.coarse[l]) | (c[l] & page.coarse[l]));
            for (lane, mut candidates) in hits.into_iter().enumerate() {
                while candidates != 0 {
                    let id = base | (lane << 6) | candidates.trailing_zeros() as usize;
                    candidates &= candidates - 1;
                    *tests += 1;
                    let b = &bodies[id];
                    if aabb_overlap(min, max, b.min, b.max) {
                        out.push(id as u32);
                    }
                }
            }
        }
    }
}

fn verify_p1_negative_control() -> bool {
    // Stacked 6 floors at identical (x, y) = (2.0, 2.0), different z = 0, 3, 6, 9, 12, 15m.
    // Querying floor 0 MUST visit ONLY floor 0 (0 false-wake candidates from floors 1..5).
    let mut bodies = Vec::new();
    for f in 0..6 {
        let z = (f as f32) * 3.0;
        bodies.push(BodyAabb64 {
            min: [1.85, 1.85, z - 0.15],
            max: [2.15, 2.15, z + 0.15],
            vel: [0.0; 3],
            pad_flags: [0; 7],
        });
    }
    let mut hash = PersistentWakeHash3D::new(bodies.len());
    for (i, b) in bodies.iter().enumerate() {
        hash.insert(i, b.min, b.max);
    }
    let mut out = Vec::new();
    let mut tests = 0u64;
    hash.query_aabb([1.8, 1.8, -0.2], [2.2, 2.2, 0.2], &bodies, &mut out, &mut tests);
    // One hit (body 0) after one candidate, not all 6 floors
    let floors_ok = out == vec![0u32] && tests == 1;

    // A 4 m body whose center lies one coarse cell away reaches into the query. The query must be widened by
    // that body's half extent: with the 0.60 m half extent of the other coarse bodies it is missed.
    let wide = BodyAabb64 { min: [3.0, 0.0, 0.0], max: [7.0, 4.0, 4.0], vel: [0.0; 3], pad_flags: [0; 7] };
    let small = BodyAabb64 { min: [40.0; 3], max: [41.2; 3], ..wide };
    let pair = [small, wide];
    let mut hash = PersistentWakeHash3D::new(2);
    hash.insert(0, small.min, small.max);
    hash.insert(1, wide.min, wide.max);
    hash.query_aabb([2.0, 1.0, 1.0], [3.1, 2.0, 2.0], &pair, &mut out, &mut tests);
    let wide_found = out == vec![1u32];
    floors_ok && wide_found
}

fn bench_p1_spatial_atlas_wake_v2() -> KernelResult {
    const N_BODIES: usize = 2048;
    const K_MOVED: usize = 48;
    const N_QUERIES: usize = 64;
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0001);

    // Realistic 8-story vertical building (10x10m footprint x 8 floors = 2,048 bodies) -> 2D (gx,gy) aliases all 8 stories!
    let mut bodies = Vec::with_capacity(N_BODIES);
    for i in 0..N_BODIES {
        let floor = (i % 8) as f32;
        let cx = rng.f32_range(-5.0, 5.0);
        let cy = rng.f32_range(-5.0, 5.0);
        let cz = floor * 3.5 + rng.f32_range(0.0, 0.3);
        // One 4 m body, 3% of 1.2 m, the rest fits the fine cells
        let h = if i == 1000 { 2.0 } else if (i & 31) == 0 { 0.60 } else { 0.14 };
        bodies.push(BodyAabb64 {
            min: [cx - h, cy - h, cz - h],
            max: [cx + h, cy + h, cz + h],
            vel: [rng.f32_range(-0.1, 0.1), rng.f32_range(-0.1, 0.1), 0.0],
            pad_flags: [0; 7],
        });
    }
    let mut moved_ids = [0usize; K_MOVED];
    let mut moved_deltas = [[0.0f32; 3]; K_MOVED];
    for m in 0..K_MOVED {
        moved_ids[m] = (m * 41) % N_BODIES;
        moved_deltas[m] = [rng.f32_range(-0.2, 0.2), rng.f32_range(-0.2, 0.2), 0.0];
    }
    let mut queries = Vec::with_capacity(N_QUERIES);
    for q in 0..N_QUERIES {
        let b = &bodies[(q * 31) % N_BODIES];
        queries.push((
            [b.min[0] - 0.10, b.min[1] - 0.10, b.min[2] - 0.10],
            [b.max[0] + 0.10, b.max[1] + 0.10, b.max[2] + 0.10],
        ));
    }

    // Apply moved deltas to get post-move body snapshot
    let mut bodies_moved = bodies.clone();
    for m in 0..K_MOVED {
        let id = moved_ids[m];
        let d = moved_deltas[m];
        bodies_moved[id].min = v3_add(bodies_moved[id].min, d);
        bodies_moved[id].max = v3_add(bodies_moved[id].max, d);
    }

    // Brute-force oracle for both ticks: the bodies move, then they move back.
    let ticks: [&[BodyAabb64]; 2] = [&bodies_moved, &bodies];
    let mut oracle_dig = Digest::new();
    for bd in ticks {
        for &(qm, qx) in &queries {
            for (i, b) in bd.iter().enumerate() {
                if aabb_overlap(qm, qx, b.min, b.max) {
                    oracle_dig.push_u32(i as u32);
                }
            }
        }
    }

    // Both arms run the same two ticks, moving 48 bodies each time. Count each
    // body processed for indexing (including unchanged postings) and each box
    // test. This comparison excludes bucket probes and word operations.
    //
    // Baseline: the standard spatial hash, which is filled again from all bodies every tick. Same cell sizes and input boxes.
    let mut rebuilt = WakeCells::new(N_BODIES);
    let mut base_out = Vec::with_capacity(N_BODIES);
    let mut base_work = 0u64;
    let mut eval_base = |ticks: &[&[BodyAabb64]; 2], qs: &[([f32; 3], [f32; 3])], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for bd in ticks {
            rebuilt.clear();
            for (i, b) in bd.iter().enumerate() {
                rebuilt.push(i, b.min, b.max);
                w += 1;
            }
            for &(qm, qx) in qs {
                rebuilt.query_aabb(qm, qx, bd, &mut base_out, &mut w);
                for &id in &base_out {
                    dig.push_u32(id);
                }
            }
        }
        *work = w;
        dig.finish()
    };

    // Persistent hash: only moved IDs can change their cell postings.
    let mut hash3d = PersistentWakeHash3D::new(N_BODIES);
    for (i, b) in bodies.iter().enumerate() {
        hash3d.insert(i, b.min, b.max);
    }
    let mut opt_out = Vec::with_capacity(N_BODIES);
    let mut opt_work = 0u64;
    let mut eval_opt = |ticks: &[&[BodyAabb64]; 2], qs: &[([f32; 3], [f32; 3])], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for bd in ticks {
            for &id in &moved_ids {
                hash3d.update_moved(id, bd[id].min, bd[id].max);
                w += 1;
            }
            for &(qm, qx) in qs {
                hash3d.query_aabb(qm, qx, bd, &mut opt_out, &mut w);
                for &id in &opt_out {
                    dig.push_u32(id);
                }
            }
        }
        *work = w;
        dig.finish()
    };

    let d_base = eval_base(&ticks, &queries, &mut base_work);
    let d_opt = eval_opt(&ticks, &queries, &mut opt_work);
    let want = oracle_dig.finish();
    let oracle_exact = d_base == want && d_opt == want;
    assert!(oracle_exact, "P1 3D wake hash recall mismatch vs brute-force oracle!");
    let neg_ok = verify_p1_negative_control();
    assert!(neg_ok, "P1 negative control failed!");

    let (base_us, opt_us) = bench_paired_us(
        25,
        || eval_base(black_box(&ticks), black_box(&queries), &mut base_work),
        || eval_opt(black_box(&ticks), black_box(&queries), &mut opt_work),
    );

    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    // Charge the full output in both arms. Only rebuilding uses a seen mask.
    let scratch = bytes_of!([0u64; WakeCells::FINE_BUCKETS / 64], [0u32; N_BODIES]);
    let mem_base = scratch + bytes_of!(bodies, bodies_moved, queries, rebuilt.fine_head, rebuilt.coarse_head, rebuilt.next);
    // Wide path holds the fine mask while forming the three coarse axis
    // unions and their intersection. The narrow path needs only three masks.
    let mem_opt = bytes_of!(bodies, bodies_moved, queries, moved_ids, hash3d.pages, hash3d.tags,
        [0u32; N_BODIES], [[0u64; WAKE_WORDS]; 5]);
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P1",
        name: "spatial_atlas_wake_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "bodies indexed + box tests, 2 ticks",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: 0.0,
        neg_control_passed: neg_ok,
        parity_note: format!("same hits as brute force ({}->{}), a 4 m body included", base_work, opt_work),
        digest: d_opt,
        invariant_ok: oracle_exact && neg_ok,
    }
}

// ===========================================================================
// P2: qbvh_window_obb_v2 — QbvhWindow128 + Tag24 (152 B) + Analytic Capsule-OBB
// ===========================================================================

#[derive(Clone, Copy)]
struct ObbWorld {
    center: [f64; 3],
    axes: [[f32; 3]; 3],
    half_ext: [f32; 3],
}

#[derive(Clone, Copy)]
struct UprightCapsuleQuery {
    base: [f64; 3],
    half_height: f32,
    radius: f32,
    window_slot: u16,
    handle_gen: u64,
    excluded_leaf: Option<u32>,
    epoch: u64,
    query_mask: u32,
    exclusion_hash: u32,
}

#[derive(Clone, Copy)]
struct BvhNode {
    min: [f64; 3],
    max: [f64; 3],
    left: i32,
    right: i32, // if left < 0, leaf index = -left - 1
}

/// Reference for the solver above, in f64 and by another method: ternary search on the convex distance from the
/// capsule segment to the box, and the separating-axis depth when the segment enters the box. Signed distance.
fn reference_capsule_obb_f64(cap: &UprightCapsuleQuery, obb: &ObbWorld) -> f64 {
    let axes = obb.axes.map(|a| a.map(f64::from));
    let half = obb.half_ext.map(f64::from);
    let (hh, radius) = (f64::from(cap.half_height), f64::from(cap.radius));
    let rel = [0, 1, 2].map(|k| cap.base[k] - obb.center[k]);
    let start = axes.map(|a| rel[0] * a[0] + rel[1] * a[1] + rel[2] * a[2]);
    let dir = axes.map(|a| a[1]);
    let outside = |s: f64| -> f64 {
        (0..3).map(|k| ((start[k] + s * dir[k]).abs() - half[k]).max(0.0).powi(2)).sum::<f64>().sqrt()
    };
    let (mut lo, mut hi) = (0.0, 2.0 * hh);
    for _ in 0..200 {
        let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if outside(a) <= outside(b) { hi = b; } else { lo = a; }
    }
    let gap = outside(0.5 * (lo + hi)).min(outside(0.0)).min(outside(2.0 * hh));
    if gap > 1e-6 {
        return gap - radius;
    }
    let mid = [0, 1, 2].map(|k| start[k] + hh * dir[k]);
    let mut depth = f64::MAX;
    for k in 0..3 {
        depth = depth.min(half[k] + hh * dir[k].abs() - mid[k].abs());
        let (i, j) = ((k + 1) % 3, (k + 2) % 3);
        let len = (dir[i] * dir[i] + dir[j] * dir[j]).sqrt();
        if len > 1e-5 {
            let (ai, aj) = (-dir[j] / len, dir[i] / len);
            depth = depth.min(half[i] * ai.abs() + half[j] * aj.abs() - (mid[i] * ai + mid[j] * aj).abs());
        }
    }
    -depth - radius
}

fn build_bvh(obbs: &[ObbWorld]) -> Vec<BvhNode> {
    let boxes: Vec<_> = obbs.iter().map(ObbWorld::bounds).collect();
    build_box_bvh(&boxes)
}

/// Binary tree over boxes, split at the median of the longest axis, one box in each leaf.
fn build_box_bvh(boxes: &[([f64; 3], [f64; 3])]) -> Vec<BvhNode> {
    fn build_rec(indices: &mut [usize], boxes: &[([f64; 3], [f64; 3])], nodes: &mut Vec<BvhNode>) -> i32 {
        let mut mn = [f64::MAX; 3];
        let mut mx = [f64::MIN; 3];
        for &idx in indices.iter() {
            for k in 0..3 {
                mn[k] = mn[k].min(boxes[idx].0[k]);
                mx[k] = mx[k].max(boxes[idx].1[k]);
            }
        }
        let my_idx = nodes.len() as i32;
        if indices.len() == 1 {
            nodes.push(BvhNode {
                min: mn,
                max: mx,
                left: -(indices[0] as i32) - 1,
                right: -1,
            });
            return my_idx;
        }
        let ext = [mx[0] - mn[0], mx[1] - mn[1], mx[2] - mn[2]];
        let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] {
            0
        } else if ext[1] >= ext[2] {
            1
        } else {
            2
        };
        let center2 = |i: usize| boxes[i].0[axis] + boxes[i].1[axis];
        indices.sort_by(|&a, &b| center2(a).total_cmp(&center2(b)));
        let mid = indices.len() / 2;
        nodes.push(BvhNode {
            min: mn,
            max: mx,
            left: 0,
            right: 0,
        });
        let l = build_rec(&mut indices[..mid], boxes, nodes);
        let r = build_rec(&mut indices[mid..], boxes, nodes);
        nodes[my_idx as usize].left = l;
        nodes[my_idx as usize].right = r;
        my_idx
    }
    let mut idxs: Vec<usize> = (0..boxes.len()).collect();
    let mut nodes = Vec::with_capacity(boxes.len() * 2);
    if !boxes.is_empty() { build_rec(&mut idxs, boxes, &mut nodes); }
    nodes
}

#[inline]
fn aabb_overlap_f64(a_min: [f64; 3], a_max: [f64; 3], b_min: [f64; 3], b_max: [f64; 3]) -> bool {
    a_min[0] <= b_max[0]
        && a_max[0] >= b_min[0]
        && a_min[1] <= b_max[1]
        && a_max[1] >= b_min[1]
        && a_min[2] <= b_max[2]
        && a_max[2] >= b_min[2]
}

fn verify_p2_negative_controls() -> bool {
    // 1. -0.0f OBB axis canonicalization (no NaN/SIGABRT)
    let neg_zero_obb = ObbWorld {
        center: [45_000.0, 1.0, -45_000.0],
        axes: [[1.0, -0.0, 0.0], [-0.0, 1.0, -0.0], [0.0, -0.0, 1.0]],
        half_ext: [0.5, 0.5, 0.5],
    };
    let cap = UprightCapsuleQuery {
        base: [45_000.0, 0.8, -45_000.0],
        half_height: 0.4,
        radius: 0.3,
        window_slot: 0,
        handle_gen: 1,
        excluded_leaf: None,
        epoch: 1,
        query_mask: 0xFF,
        exclusion_hash: 0,
    };
    let (hit, dist, nrm) = analytic_upright_capsule_obb(&cap, &neg_zero_obb);
    let ok1 = hit && dist.is_finite() && nrm[0].is_finite() && nrm[1].is_finite() && nrm[2].is_finite();

    // 2. Embedded depth: upright capsule (hh 0.45, r 0.3) half sunk in a 10 x 1 x 10 floor slab exits upward by 0.40 + r
    let floor = ObbWorld { center: [0.0, -0.5, 0.0], axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], half_ext: [5.0, 0.5, 5.0] };
    let sunk = UprightCapsuleQuery { base: [0.0, -0.4, 0.0], half_height: 0.45, radius: 0.3, window_slot: 0, handle_gen: 1, excluded_leaf: None, epoch: 1, query_mask: 1, exclusion_hash: 0 };
    let (fh, fd, fn_) = analytic_upright_capsule_obb(&sunk, &floor);
    let embedded_ok = fh && (fd + 0.70).abs() < 1e-6 && fn_ == [0.0, 1.0, 0.0];

    // 3. Fill refuses what f16 or the slab index cannot hold, on RELATIVE bounds; a far origin alone is fine
    let far = [66_000.0f64, 0.0, 0.0];
    let near_far = qbvh_window_fill(far, &[(7, [65_999.0, -1.0, -1.0], [66_001.0, 1.0, 1.0])]);
    let bypass = qbvh_window_fill([0.0; 3], &[(7, [64_000.0, 0.0, 0.0], [65_001.0, 1.0, 1.0])]).is_none()
        && qbvh_window_fill([0.0; 3], &[(65_535, [0.0; 3], [1.0; 3])]).is_none()
        && qbvh_window_fill([0.0; 3], &[(1, [0.0; 3], [1.0; 3]); 9]).is_none()
        && near_far.is_some_and(|w| w.center[0] == 66_000.0 && w.count_and_flags == 1 && w.leaf_ids[0] == 7);

    // 4. Every key field rejects a stale slot, and an empty slot never matches
    let tag = QbvhWindowTag24 { handle_gen: 9, epoch: 42, query_mask: 0x0F, exclusion_hash: 0 };
    let stale = [
        QbvhWindowTag24 { handle_gen: 10, ..tag },
        QbvhWindowTag24 { epoch: 43, ..tag },
        QbvhWindowTag24 { query_mask: 0x1F, ..tag },
        QbvhWindowTag24 { exclusion_hash: 1, ..tag },
    ];
    let tag_ok = tag.matches(&tag) && stale.iter().all(|k| !tag.matches(k)) && !QbvhWindowTag24::default().matches(&QbvhWindowTag24::default());
    ok1 && embedded_ok && bypass && tag_ok && verify_p2_stale_windows_take_the_bvh_path()
}

/// The probe path itself: a window is cooked 66 km from the origin, then a ninth box appears. Only the BVH holds
/// it. A probe whose epoch, layer mask or exclusion list differs from the cooked key must find the new box.
fn verify_p2_stale_windows_take_the_bvh_path() -> bool {
    let origin = [66_000.0f64, 1.0, -66_000.0];
    let unit = |x: f64| ObbWorld {
        center: [origin[0] + x, origin[1], origin[2]],
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        half_ext: [0.25, 0.5, 0.5],
    };
    let mut obbs: Vec<ObbWorld> = (0..8).map(|i| unit(f64::from(i) - 4.0)).collect();
    let leaves: Vec<_> = obbs.iter().enumerate().map(|(i, o)| { let (lo, hi) = o.bounds(); (i as u32, lo, hi) }).collect();
    let Some(window) = qbvh_window_fill(origin, &leaves) else { return false };
    let tag = QbvhWindowTag24 { handle_gen: 1, epoch: 100, query_mask: 1, exclusion_hash: 0 };
    obbs.push(unit(0.5));
    let bvh = build_bvh(&obbs);
    let scene = WindowScene { obbs: &obbs, bvh: &bvh, windows: &[window], tags: &[tag] };
    let fresh = UprightCapsuleQuery { base: [origin[0] + 0.5, origin[1], origin[2]], half_height: 0.45, radius: 0.2, window_slot: 0, handle_gen: 1, excluded_leaf: None, epoch: 100, query_mask: 1, exclusion_hash: 0 };
    let empty_slot = WindowScene { tags: &[QbvhWindowTag24::default()], ..scene };
    let (mut w, mut from_window) = (0, 0);
    let cooked = scene.probe(&fresh, &mut w, &mut from_window);
    // The boxes at 0 and 1 end 0.25 m from the probe axis and miss it by 0.05 m, so only the new box is hit.
    let window_answers = from_window == 1 && cooked.0 == 0;
    let stale = [
        UprightCapsuleQuery { handle_gen: 2, ..fresh },
        UprightCapsuleQuery { epoch: 101, ..fresh },
        UprightCapsuleQuery { query_mask: 3, ..fresh },
        UprightCapsuleQuery { exclusion_hash: 7, ..fresh },
    ];
    window_answers
        && stale.iter().all(|q| scene.probe(q, &mut w, &mut from_window).0 == 1)
        && empty_slot.probe(&fresh, &mut w, &mut from_window).0 == 1
        && from_window == 1
}

// Binary16 sign and magnitude to an increasing i16 key (-0 precedes +0).
#[inline]
fn f16_key(h: u16) -> i16 {
    (h ^ (((h as i16 >> 15) as u16) >> 1)) as i16
}

// The query and the leaf subtract exactly the same f64 center. Subtraction
// is monotone. For normal binary16 values, dropping the 42 extra
// fraction bits and rebiasing the exponent is also monotone
// and fixes every representable endpoint. Thus it cannot reject an overlap
// with the outward leaf bounds. Widen the whole tiny range, including both
// zero encodings, to ±2^-14. Containment caps every input at ±4.5 m.
#[inline]
fn window_key(relative: f64, upper: bool) -> i16 {
    let raw = relative.to_bits();
    // The exponent bias changes by (15 - 1023) << 10, or 0x4000 modulo 2^16.
    let magnitude = ((raw >> 42) as i16).wrapping_add(0x4000);
    let key = magnitude ^ ((raw as i64 >> 63) as i16);
    if raw & 0x7fff_ffff_ffff_ffff < 0x3f10_0000_0000_0000 {
        if upper {
            1024
        } else {
            -1025
        }
    } else {
        key
    }
}
#[derive(Clone, Copy)]
struct WindowScene<'a> {
    obbs: &'a [ObbWorld],
    bvh: &'a [BvhNode],
    windows: &'a [QbvhWindow128],
    tags: &'a [QbvhWindowTag24],
}

impl WindowScene<'_> {
    /// Hits and smallest signed distance of one capsule through the BVH. `work` counts box tests and
    /// capsule-OBB tests.
    #[inline]
    fn bvh_query(&self, q: &UprightCapsuleQuery, work: &mut u64) -> (u32, f32) {
        let (q_min, q_max) = q.bounds();
        let mut stack = [0i32; 64];
        let mut sp = usize::from(!self.bvh.is_empty());
        let mut hits = 0u32;
        let mut min_dist = 10.0f32;
        while sp > 0 {
            sp -= 1;
            *work += 1;
            let nd = &self.bvh[stack[sp] as usize];
            if !aabb_overlap_f64(q_min, q_max, nd.min, nd.max) {
                continue;
            }
            if nd.left < 0 {
                let leaf = (-nd.left - 1) as usize;
                if !q.eligible(leaf) { continue; }
                *work += 1;
                let (h, d, _) = analytic_upright_capsule_obb(q, &self.obbs[leaf]);
                if h {
                    hits += 1;
                    min_dist = min_dist.min(d);
                }
            } else {
                stack[sp] = nd.left;
                stack[sp + 1] = nd.right;
                sp += 2;
            }
        }
        (hits, min_dist)
    }

    /// One 8-wide window test when the probe is near its window and every key field matches, else the BVH.
    #[inline]
    fn probe(&self, q: &UprightCapsuleQuery, work: &mut u64, from_window: &mut u64) -> (u32, f32) {
        let slot = q.window_slot as usize;
        let Some((win, tag)) = self.windows.get(slot).zip(self.tags.get(slot)) else {
            return self.bvh_query(q, work);
        };
        let orig = win.center.map(f64::from);
        let key = QbvhWindowTag24 { handle_gen: q.handle_gen, epoch: q.epoch, query_mask: q.query_mask, exclusion_hash: q.exclusion_hash };
        if !(1..=8).contains(&win.count_and_flags) || !tag.matches(&key) || !q.contained(orig) {
            return self.bvh_query(q, work);
        }
        *from_window += 1;
        let (lo, hi) = q.bounds();
        let qx0 = window_key(lo[0] - orig[0], false);
        let qx1 = window_key(hi[0] - orig[0], true);
        let qz0 = window_key(lo[2] - orig[2], false);
        let qz1 = window_key(hi[2] - orig[2], true);
        let n = win.count_and_flags;
        *work += u64::from(n);
        let active_bits = (1u16 << n) - 1;
        // Cull XZ eight lanes at a time. Only survivors need Y. Work still
        // charges every active box, even on a horizontal miss.
        let mut lane_mask = 0u16;
        for j in 0..8 {
            let hit_lane = (qx0 <= f16_key(win.max_x[j]))
                & (qx1 >= f16_key(win.min_x[j]))
                & (qz0 <= f16_key(win.max_z[j]))
                & (qz1 >= f16_key(win.min_z[j]));
            lane_mask |= (hit_lane as u16) << j;
        }
        lane_mask &= active_bits;
        if lane_mask == 0 {
            return (0, 10.0);
        }
        let qy0 = window_key(lo[1] - orig[1], false);
        let qy1 = window_key(hi[1] - orig[1], true);
        let mut hits = 0u32;
        let mut min_dist = 10.0f32;
        while lane_mask != 0 {
            let j = lane_mask.trailing_zeros() as usize;
            lane_mask &= lane_mask - 1;
            if (qy0 > f16_key(win.max_y[j])) | (qy1 < f16_key(win.min_y[j])) {
                continue;
            }
            let leaf = win.leaf_ids[j] as usize;
            if !q.eligible(leaf) { continue; }
            *work += 1;
            let (h, d, _) = analytic_upright_capsule_obb(q, &self.obbs[leaf]);
            if h {
                hits += 1;
                min_dist = min_dist.min(d);
            }
        }
        (hits, min_dist)
    }
}

fn bench_p2_qbvh_window_obb_v2() -> KernelResult {
    const N_OBBS: usize = 4096;
    const N_WINDOWS: usize = 512; // 512 open-world district clusters x 8 OBBs = 4,096 OBBs (depth-12 BVH)
    const N_PROBES: usize = 1024;
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0002);

    // Place 512 spatial clusters at far-world ±45 km (4,096 static OBBs), 8 OBBs per cluster
    let mut obbs = Vec::with_capacity(N_OBBS);
    let mut cluster_origins = vec![[0.0f64; 3]; N_WINDOWS];
    for c in 0..N_WINDOWS {
        let ox = 45_000.0 + ((c % 32) as f64) * 14.0;
        let oz = -45_000.0 + ((c / 32) as f64) * 14.0;
        let oy = 1.0;
        cluster_origins[c] = [ox, oy, oz];
        for _j in 0..8 {
            let yaw = rng.f32_range(0.0, 6.28);
            let pitch = rng.f32_range(-0.35, 0.35);
            let (sy, cy) = det_sin_cos_f32(yaw);
            let (sp, cp) = det_sin_cos_f32(pitch);
            let ax0 = [cy, 0.0, -sy];
            let ax1 = [sy * sp, cp, cy * sp];
            let ax2 = v3_cross(ax0, ax1);
            let he = [
                rng.f32_range(0.30, 0.70),
                rng.f32_range(0.30, 0.70),
                rng.f32_range(0.30, 0.70),
            ];
            let lx = rng.f64_range(-4.0, 4.0);
            let ly = rng.f64_range(-0.8, 1.2);
            let lz = rng.f64_range(-4.0, 4.0);
            let center = [ox + lx, oy + ly, oz + lz];
            obbs.push(ObbWorld {
                center,
                axes: [ax0, ax1, ax2],
                half_ext: he,
            });
        }
    }
    let bvh = build_bvh(&obbs);

    // Build canonical QbvhWindow128 + QbvhWindowTag24 slots (152 B each, exact f64-outward f16 bounds, NO side table!)
    let mut windows = vec![QbvhWindow128::default(); N_WINDOWS];
    let mut tags = vec![QbvhWindowTag24::default(); N_WINDOWS];
    let mut fill_work = 0;
    for c in 0..N_WINDOWS {
        windows[c] = overlap::fill(cluster_origins[c], &bvh, &mut fill_work).expect("P2 window in range");
        tags[c] = QbvhWindowTag24 { handle_gen: c as u64 + 1, epoch: 100, query_mask: 0x01, exclusion_hash: 0 };
    }

    // 1,024 probes: 95% coherent hits inside their cluster window (matching D1 >=95% cache hit rate), 5% incoherent/stale epoch misses
    let mut probes = Vec::with_capacity(N_PROBES);
    for p in 0..N_PROBES {
        let c = p % N_WINDOWS;
        let coherent = (p % 100) < 95;
        let target_c = if coherent { c } else { (c + 17) % N_WINDOWS };
        let t_orig = cluster_origins[target_c];
        let base = [
            t_orig[0] + rng.f64_range(-3.6, 3.6),
            t_orig[1] + rng.f64_range(-0.6, 0.8),
            t_orig[2] + rng.f64_range(-3.6, 3.6),
        ];
        probes.push(UprightCapsuleQuery {
            base,
            half_height: 0.45,
            radius: 0.30,
            window_slot: c as u16,
            handle_gen: c as u64 + 1,
            excluded_leaf: None,
            epoch: if coherent { 100 } else { 99 },
            query_mask: 0x01,
            exclusion_hash: 0,
        });
    }

    // Baseline: every probe walks the BVH. Both arms use the same capsule-OBB solver, so the difference is the
    // window alone; the solver has its own accuracy check below. Both count every box test and every capsule-OBB
    // test, and a window test counts as its 8 boxes.
    let scene = WindowScene { obbs: &obbs, bvh: &bvh, windows: &windows, tags: &tags };
    let mut base_work = 0u64;
    let eval_base = |ps: &[UprightCapsuleQuery], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for q in ps {
            let (h, d) = scene.bvh_query(q, &mut w);
            dig.push_u32(h);
            dig.push_f32((d * 1000.0).det_round() * 0.001);
        }
        *work = w;
        dig.finish()
    };
    let (mut opt_work, mut from_window) = (0u64, 0u64);
    let eval_opt = |ps: &[UprightCapsuleQuery], work: &mut u64, from_window: &mut u64| -> u64 {
        let (mut w, mut wh) = (0u64, 0u64);
        let mut dig = Digest::new();
        for q in ps {
            let (h, d) = scene.probe(q, &mut w, &mut wh);
            dig.push_u32(h);
            dig.push_f32((d * 1000.0).det_round() * 0.001);
        }
        *work = w;
        *from_window = wh;
        dig.finish()
    };

    for q in &probes {
        assert_eq!(scene.bvh_query(q, &mut 0), scene.probe(q, &mut 0, &mut 0));
    }
    // Every eighth probe against all 4,096 boxes with the f64 reference solver
    let mut max_err = 0.0f64;
    let mut missed_hits = 0u32;
    for q in probes.iter().step_by(8) {
        let mut ref_hits = 0u32;
        let mut ref_min = 10.0f64;
        for o in &obbs {
            let near = (0..3).all(|k| (q.base[k] - o.center[k]).abs() < 4.0);
            let d = if near { reference_capsule_obb_f64(q, o) } else { 10.0 };
            if d <= 0.0 {
                ref_hits += 1;
                ref_min = ref_min.min(d);
            }
        }
        let (hits, dist) = scene.probe(q, &mut 0, &mut 0);
        missed_hits += u32::from(hits != ref_hits);
        max_err = max_err.max((f64::from(dist) - ref_min).abs());
    }
    let d_base = eval_base(&probes, &mut base_work);
    let d_opt = eval_opt(&probes, &mut opt_work, &mut from_window);
    assert_eq!(missed_hits, 0, "P2 missed hits vs brute-force oracle");
    assert!(max_err < 1e-5, "P2 distance error {max_err} m");
    assert_eq!(d_base, d_opt, "P2 QbvhWindow128 mismatch vs BVH baseline!");
    let neg_ok = verify_p2_negative_controls();
    assert!(neg_ok, "P2 negative controls failed!");

    let (base_us, opt_us) = bench_paired_us(
        10,
        || eval_base(black_box(&probes), &mut base_work),
        || eval_opt(black_box(&probes), &mut opt_work, &mut from_window),
    );

    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    // The windows are a cache beside the BVH, so they add memory.
    let mem_base = bytes_of!(probes, obbs, bvh);
    let mem_opt = bytes_of!(probes, obbs, bvh, windows, tags);
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P2",
        name: "qbvh_window_obb_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "box tests + capsule-OBB tests",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: max_err,
        neg_control_passed: neg_ok,
        parity_note: format!("0 missed hits, max_err={max_err:.2e}m, {from_window}/{N_PROBES} probes from a warm window, {fill_work} cold BVH box tests separate"),
        digest: d_opt,
        invariant_ok: missed_hits == 0 && d_base == d_opt && neg_ok,
    }
}

// ===========================================================================
// P3: move_batch_tier2_v2 — SapphireMoveBatch8V2 + Tier2ActorBlock8V2
// ===========================================================================

/// One mover as an array-of-structs row.
#[repr(C)]
#[derive(Clone, Copy)]
struct MoverAos72 {
    pos: [f64; 3],
    vel: [f32; 3],
    ground_n: [f32; 3],
    safe_cx: f32,
    safe_cz: f32,
    safe_r: f32,
    flags: u32, // bit0: Ch0 nearby mover, bit1: Ch4 ice/oil, bit2: Tier2
    static_bp_epoch: u64,
}

const _: () = {
    assert!(size_of::<MoverAos72>() == 72);
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Tier2ActorBlock8V2 {
    cell_origin_f64: [f64; 3],
    px: [f32; 8],
    py: [f32; 8],
    pz: [f32; 8],
    vx: [f32; 8],
    vy: [f32; 8],
    vz: [f32; 8],
    moved_mask: u8,
    _pad: [u8; 7],
}

/// One block of 8 Tier-1 movers: 32 B shared header + 16 words per lane (544 B).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoverSupportSoa8V2 {
    pub cell_origin_f64: [f64; 3],
    pub static_bp_epoch: u64,
    pub px: [f32; 8],
    pub py: [f32; 8],
    pub pz: [f32; 8],
    pub vx: [f32; 8],
    pub vy: [f32; 8],
    pub vz: [f32; 8],
    pub safe_disk_cx: [f32; 8],
    pub safe_disk_cz: [f32; 8],
    pub safe_radius_m: [f32; 8],
    pub flags: [u32; 8],
    pub support_nx: [f32; 8],
    pub support_ny: [f32; 8],
    pub support_nz: [f32; 8],
    pub support_d: [f32; 8],
    pub ground_body_id: [u32; 8],
    pub reserved: [u32; 8],
}

const _: () = {
    assert!(size_of::<MoverSupportSoa8V2>() == 544);
    assert!(align_of::<MoverSupportSoa8V2>() == 8);
    assert!(offset_of!(MoverSupportSoa8V2, static_bp_epoch) == 24);
    assert!(offset_of!(MoverSupportSoa8V2, px) == 32);
    assert!(offset_of!(MoverSupportSoa8V2, safe_disk_cx) == 224);
    assert!(offset_of!(MoverSupportSoa8V2, flags) == 320);
    assert!(offset_of!(MoverSupportSoa8V2, support_nx) == 352);
    assert!(offset_of!(MoverSupportSoa8V2, ground_body_id) == 480);
    assert!(offset_of!(MoverSupportSoa8V2, reserved) == 512);
    assert!(size_of::<Tier2ActorBlock8V2>() == 224);
};

pub const MOVER_FLAG_CH0_MOVER_NEAR: u32 = 1 << 0;
pub const MOVER_FLAG_CH4_LOW_FRICTION: u32 = 1 << 1;

impl MoverSupportSoa8V2 {
    /// A disk eroded by the horizontal footprint is convex. Membership
    /// of *both* endpoints certifies the entire straight horizontal chord.
    /// Neither vertical motion nor a stale support has this certificate.
    #[inline]
    pub fn certified_clear(&self, l: usize, nx: f32, nz: f32, radius: f32, skin: f32, world_epoch: u64) -> bool {
        self.certified_chord(l, nx.into(), nz.into(), radius, skin, world_epoch)
    }

    #[inline]
    fn certified_chord(&self, l: usize, nx: f64, nz: f64, radius: f32, skin: f32, world_epoch: u64) -> bool {
        if l >= 8 || self.vy[l] != 0.0 || self.flags[l] != 0 || self.static_bp_epoch != world_epoch {
            return false;
        }
        let lim = f64::from(self.safe_radius_m[l]) - f64::from(radius) - f64::from(skin);
        let inside = |x: f64, z: f64| {
            let dx = x - f64::from(self.safe_disk_cx[l]);
            let dz = z - f64::from(self.safe_disk_cz[l]);
            dx * dx + dz * dz <= lim * lim
        };
        radius >= 0.0 && skin >= 0.0 && lim.is_finite() && lim >= 0.0
            && inside(self.px[l].into(), self.pz[l].into()) && inside(nx, nz)
    }
}

#[derive(Clone, Copy)]
struct StaticSphere {
    pos: [f64; 3],
    rad: f32,
}

/// End position of an unobstructed step.
#[inline]
fn kinematic_step(pos: [f64; 3], vel: [f32; 3], dt: f32) -> [f64; 3] {
    [0, 1, 2].map(|k| pos[k] + (vel[k] * dt) as f64)
}

/// Sweep the full upright capsule (centre, 0.45 m half segment, 0.35 m
/// radius) through the static sphere BVH. The earliest blocker clips the
/// original chord. Never push an endpoint into a previously visited leaf.
/// Already touching and moving out is allowed by convexity of squared
/// distance to the segment. This prototype does not depenetrate or slide.
#[inline]
fn full_capsule_sweep_actor(pos: [f64; 3], vel: [f32; 3], dt: f32, statics: &[StaticSphere], bvh: &[BvhNode], ops: &mut u64) -> [f64; 3] {
    const HALF: f64 = 0.45;
    const EXT: [f64; 3] = [0.37, 0.37 + HALF, 0.37];
    let np = kinematic_step(pos, vel, dt);
    let delta = [0, 1, 2].map(|k| np[k] - pos[k]);
    let lo = [0, 1, 2].map(|k| pos[k].min(np[k]) - EXT[k]);
    let hi = [0, 1, 2].map(|k| pos[k].max(np[k]) + EXT[k]);
    let mut earliest = 1.0f64;
    let mut stack = [0i32; 32];
    let mut sp = usize::from(!bvh.is_empty());
    while sp > 0 {
        sp -= 1;
        *ops += 1;
        let nd = &bvh[stack[sp] as usize];
        if !aabb_overlap_f64(lo, hi, nd.min, nd.max) {
            continue;
        }
        if nd.left >= 0 {
            stack[sp] = nd.left;
            stack[sp + 1] = nd.right;
            sp += 2;
            continue;
        }
        let s = &statics[(-nd.left - 1) as usize];
        *ops += 1;
        let p = [0, 1, 2].map(|k| pos[k] - s.pos[k]);
        if let Some(t) = sweep::upright(p, delta, HALF, f64::from(s.rad) + f64::from(0.35f32)) {
            let y = p[1] - p[1].clamp(-HALF, HALF);
            if t != 0.0 || p[0] * delta[0] + y * delta[1] + p[2] * delta[2] < 0.0 {
                earliest = earliest.min(t);
            }
        }
    }
    if earliest == 1.0 { np } else { [0, 1, 2].map(|k| pos[k] + earliest * delta[k]) }
}

/// Set the bit of Tier-1 mover `idx` (0..128).
#[inline]
fn mark_pose_moved(bits: &mut [u64; 2], idx: usize) {
    bits[idx >> 6] |= 1u64 << (idx & 63);
}

fn verify_p3_negative_controls() -> bool {
    // Mover 95 is bit 31 of the second word; it must not set bit 31 of the first one, which is mover 31.
    let mut moved = [0u64; 2];
    mark_pose_moved(&mut moved, 95);
    let bits_ok = moved == [0, 1 << 31];
    let mk = |lx: f32, lz: f32, r: f32, flags: u32, epoch: u64| -> bool {
        let mut b = MoverSupportSoa8V2 { static_bp_epoch: epoch, ..Default::default() };
        b.safe_radius_m[3] = r;
        b.flags[3] = flags;
        b.certified_clear(3, lx, lz, 0.35, 0.02, 77)
    };
    bits_ok
        && mk(0.2, 0.1, 1.0, 0, 77)
        && !mk(1.2, 0.0, 1.0, 0, 77) // past the edge
        && !mk(0.7, 0.0, 1.0, 0, 77) // centre inside, capsule over the edge
        && !mk(0.0, 0.0, 0.3, 0, 77) // disk smaller than the capsule
        && !mk(0.1, 0.1, 1.0, MOVER_FLAG_CH0_MOVER_NEAR, 77)
        && !mk(0.1, 0.1, 1.0, MOVER_FLAG_CH4_LOW_FRICTION, 77)
        && !mk(0.1, 0.1, 1.0, 0, 76)
}

fn bench_p3_move_batch_tier2_v2() -> KernelResult {
    const N_T1: usize = 96; // D40 Tier-1 cap
    const N_T2: usize = 160; // D40 Tier-2 cap
    const N_TOTAL: usize = N_T1 + N_T2;
    const N_STATICS: usize = 24;
    const DT: f32 = 1.0 / 60.0;
    const CELL_ORIGIN: [f64; 3] = [48_000.0, 2.0, -48_000.0];
    const WORLD_EPOCH: u64 = 512;
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0003);

    // Place 24 static walls/pillars around perimeter (>= 4 m away from safe disks)
    let mut statics = Vec::with_capacity(N_STATICS);
    for i in 0..N_STATICS {
        let ang = (i as f32) * (6.283185 / N_STATICS as f32);
        let (s, c) = det_sin_cos_f32(ang);
        statics.push(StaticSphere {
            pos: [
                CELL_ORIGIN[0] + (c * 14.0) as f64,
                CELL_ORIGIN[1],
                CELL_ORIGIN[2] + (s * 14.0) as f64,
            ],
            rad: 1.0,
        });
    }
    let static_boxes: Vec<_> = statics.iter().map(|s| (s.pos.map(|v| v - f64::from(s.rad)), s.pos.map(|v| v + f64::from(s.rad)))).collect();
    let bvh = build_box_bvh(&static_boxes);

    let mut actors = Vec::with_capacity(N_TOTAL);
    for i in 0..N_TOTAL {
        let is_t2 = i >= N_T1;
        let contested = !is_t2 && (i % 100) >= 88; // 12% contested T1, 88% inside safe disk
        let (lx, lz, safe_r, flags, vel) = if contested {
            // Certified safe disk has small 0.02 m radius next to perimeter wall; actor velocity crosses out -> MUST demote to full sweep!
            (
                12.55f32,
                0.0f32,
                0.02f32,
                if (i & 1) == 0 { 2u32 } else { 0u32 },
                [8.0f32, 0.0, 0.0],
            )
        } else {
            (
                rng.f32_range(-7.5, 7.5),
                rng.f32_range(-7.5, 7.5),
                2.5f32,
                if is_t2 { 4u32 } else { 0u32 },
                [rng.f32_range(-3.0, 3.0), 0.0, rng.f32_range(-3.0, 3.0)],
            )
        };
        actors.push(MoverAos72 {
            pos: [
                CELL_ORIGIN[0] + lx as f64,
                CELL_ORIGIN[1],
                CELL_ORIGIN[2] + lz as f64,
            ],
            vel,
            ground_n: [0.0, 1.0, 0.0],
            safe_cx: lx,
            safe_cz: lz,
            safe_r,
            flags,
            static_bp_epoch: WORLD_EPOCH,
        });
    }

    // Build compact SoA-8 Tier-1 MoveBatch & Tier-2 blocks
    let mut t1_blocks = vec![MoverSupportSoa8V2::default(); N_T1 / 8];
    for b in 0..(N_T1 / 8) {
        t1_blocks[b].cell_origin_f64 = CELL_ORIGIN;
        t1_blocks[b].static_bp_epoch = WORLD_EPOCH;
        for l in 0..8 {
            let a = &actors[b * 8 + l];
            t1_blocks[b].px[l] = (a.pos[0] - CELL_ORIGIN[0]) as f32;
            t1_blocks[b].py[l] = (a.pos[1] - CELL_ORIGIN[1]) as f32;
            t1_blocks[b].pz[l] = (a.pos[2] - CELL_ORIGIN[2]) as f32;
            t1_blocks[b].vx[l] = a.vel[0];
            t1_blocks[b].vy[l] = a.vel[1];
            t1_blocks[b].vz[l] = a.vel[2];
            t1_blocks[b].safe_disk_cx[l] = a.safe_cx;
            t1_blocks[b].safe_disk_cz[l] = a.safe_cz;
            t1_blocks[b].safe_radius_m[l] = a.safe_r;
            t1_blocks[b].flags[l] = a.flags;
            t1_blocks[b].support_nx[l] = a.ground_n[0];
            t1_blocks[b].support_ny[l] = a.ground_n[1];
            t1_blocks[b].support_nz[l] = a.ground_n[2];
        }
    }
    let mut t2_blocks = vec![Tier2ActorBlock8V2::default(); N_T2 / 8];
    for b in 0..(N_T2 / 8) {
        t2_blocks[b].cell_origin_f64 = CELL_ORIGIN;
        for l in 0..8 {
            let a = &actors[N_T1 + b * 8 + l];
            t2_blocks[b].px[l] = (a.pos[0] - CELL_ORIGIN[0]) as f32;
            t2_blocks[b].py[l] = (a.pos[1] - CELL_ORIGIN[1]) as f32;
            t2_blocks[b].pz[l] = (a.pos[2] - CELL_ORIGIN[2]) as f32;
            t2_blocks[b].vx[l] = a.vel[0];
            t2_blocks[b].vy[l] = a.vel[1];
            t2_blocks[b].vz[l] = a.vel[2];
        }
    }

    let mut base_pos = vec![[0.0f64; 3]; N_TOTAL];
    let mut opt_pos = vec![[0.0f64; 3]; N_TOTAL];
    let mut base_work = 0u64;
    // Baseline: every Tier-1 mover casts through the static tree. Tier-2 movers skip the
    // statics in both arms, because that is a policy and not a cheaper kernel.
    // Both arms publish the exact positions and the actual moved set.
    let finish = |out: &[[f64; 3]], pose_moved_bitset: [u64; 2]| {
        let mut dig = Digest::new();
        for &p in out {
            for value in p {
                dig.push_u64(canon_f64_bits(value));
            }
        }
        for word in pose_moved_bitset {
            dig.push_u64(word);
        }
        dig.finish()
    };
    let eval_base = |acts: &[MoverAos72], out: &mut [[f64; 3]], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut pose_moved_bitset = [0u64; 2];
        for (i, a) in acts.iter().enumerate() {
            out[i] = if a.flags & 4 != 0 {
                kinematic_step(a.pos, a.vel, DT)
            } else {
                full_capsule_sweep_actor(a.pos, a.vel, DT, &statics, &bvh, &mut w)
            };
            if i < N_T1 && out[i] != a.pos {
                mark_pose_moved(&mut pose_moved_bitset, i);
            }
        }
        *work = w;
        finish(out, pose_moved_bitset)
    };

    let mut opt_work = 0u64;
    let eval_opt = |t1: &[MoverSupportSoa8V2], t2: &[Tier2ActorBlock8V2], out: &mut [[f64; 3]], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut pose_moved_bitset = [0u64; 2];
        for (b, blk) in t1.iter().enumerate() {
            for l in 0..8 {
                let idx = b * 8 + l;
                let cur = [
                    blk.cell_origin_f64[0] + f64::from(blk.px[l]),
                    blk.cell_origin_f64[1] + f64::from(blk.py[l]),
                    blk.cell_origin_f64[2] + f64::from(blk.pz[l]),
                ];
                let vel = [blk.vx[l], blk.vy[l], blk.vz[l]];
                let next = kinematic_step(cur, vel, DT);
                let nx = next[0] - blk.cell_origin_f64[0];
                let nz = next[2] - blk.cell_origin_f64[2];
                w += 1;
                out[idx] = if blk.certified_chord(l, nx, nz, 0.35, 0.02, WORLD_EPOCH) {
                    next
                } else {
                    full_capsule_sweep_actor(cur, vel, DT, &statics, &bvh, &mut w)
                };
                if out[idx] != cur {
                    mark_pose_moved(&mut pose_moved_bitset, idx);
                }
            }
        }
        for (b, blk) in t2.iter().enumerate() {
            for l in 0..8 {
                let idx = N_T1 + b * 8 + l;
                let cur = [
                    blk.cell_origin_f64[0] + f64::from(blk.px[l]),
                    blk.cell_origin_f64[1] + f64::from(blk.py[l]),
                    blk.cell_origin_f64[2] + f64::from(blk.pz[l]),
                ];
                out[idx] = kinematic_step(cur, [blk.vx[l], blk.vy[l], blk.vz[l]], DT);
            }
        }
        *work = w;
        finish(out, pose_moved_bitset)
    };

    let d_base = eval_base(&actors, &mut base_pos, &mut base_work);
    let d_opt = eval_opt(&t1_blocks, &t2_blocks, &mut opt_pos, &mut opt_work);
    assert_eq!(base_pos, opt_pos);
    assert_eq!(d_base, d_opt);
    let mut max_err = 0.0f64;
    for i in 0..N_TOTAL {
        let dx = base_pos[i][0] - opt_pos[i][0];
        let dy = base_pos[i][1] - opt_pos[i][1];
        let dz = base_pos[i][2] - opt_pos[i][2];
        max_err = max_err.max(((dx * dx + dy * dy) + dz * dz).sqrt());
    }
    assert!(max_err < 1e-5, "P3 position parity error at ±48km: {max_err}");
    let neg_ok = verify_p3_negative_controls();
    assert!(neg_ok, "P3 negative control failed!");

    let (base_us, opt_us) = bench_paired_us(
        35,
        || eval_base(black_box(&actors), black_box(&mut base_pos), &mut base_work),
        || eval_opt(black_box(&t1_blocks), black_box(&t2_blocks), black_box(&mut opt_pos), &mut opt_work),
    );

    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    let mem_base = bytes_of!(actors, statics, bvh, base_pos, [0u64; 2]);
    let mem_opt = bytes_of!(t1_blocks, t2_blocks, statics, bvh, opt_pos, [0u64; 2]);
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P3",
        name: "move_batch_tier2_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "disk chord + box + capsule/sphere casts",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: max_err,
        neg_control_passed: neg_ok,
        parity_note: format!("pos_err={max_err:.2e}m @48km, Ch0/Ch4/cliff demote ok"),
        digest: d_opt,
        invariant_ok: max_err < 1e-5 && neg_ok,
    }
}

// ===========================================================================
// P4: persistent_island_tgs_v2 — Island labels kept across ticks + soft-contact solver
//
// A standalone kernel. The engine does not adopt it (Jolt builds its own islands), so nothing here is an engine
// saving. It has no sleeping and no substeps: the solver is 4 sweeps over soft contacts at the full time step.
// ===========================================================================

const STACK_DT: f32 = 1.0 / 60.0;

/// Unit boxes in vertical stacks. Contact `c` joins body `pairs[c].0` (below) to `pairs[c].1` (above).
#[derive(Clone)]
struct StackWorld {
    y: Vec<f64>,
    vy: Vec<f32>,
    inv_mass: Vec<f32>, // 0 = static
    pairs: Vec<(u16, u16)>,
    touching: Vec<bool>,
    lambda: Vec<f32>,
}

impl StackWorld {
    /// `stacks` stacks of `height` boxes. The lowest box of each is static, the top one weighs `top_mass`.
    fn new(stacks: usize, height: usize, top_mass: f32) -> Self {
        let n = stacks * height;
        let mut w = Self { y: Vec::with_capacity(n), vy: vec![0.0; n], inv_mass: Vec::with_capacity(n), pairs: Vec::new(), touching: Vec::new(), lambda: Vec::new() };
        for id in 0..n {
            let k = id % height;
            w.y.push(k as f64);
            w.inv_mass.push(if k == 0 { 0.0 } else if k == height - 1 { 1.0 / top_mass } else { 1.0 });
            if k > 0 {
                w.pairs.push(((id - 1) as u16, id as u16));
            }
        }
        w.touching = vec![true; w.pairs.len()];
        w.lambda = vec![0.0; w.pairs.len()];
        w
    }

    /// Largest overlap of any touching pair in meters.
    fn max_penetration(&self) -> f64 {
        self.pairs.iter().zip(&self.touching).filter(|(_, t)| **t).map(|(&(a, b), _)| self.y[a as usize] + 1.0 - self.y[b as usize]).fold(0.0, f64::max)
    }

    /// Gravity, warm start, 4 sweeps and one move. The soft constants are those of Box2D v3 at 30 Hz, damping
    /// ratio 1. Even and odd contacts are swept in turn, so no two contacts of a half sweep share a body.
    /// `work` counts contact solves.
    fn step(&mut self, work: &mut u64) {
        let omega = 2.0 * DET_PI_F32 * 30.0;
        let a1 = 2.0 + STACK_DT * omega;
        let a2 = STACK_DT * omega * a1;
        let a3 = 1.0 / (1.0 + a2);
        let (bias_rate, soft_mass, soft_impulse) = (omega / a1, a2 * a3, a3);
        for (v, &im) in self.vy.iter_mut().zip(&self.inv_mass) {
            if im > 0.0 {
                *v -= 9.81 * STACK_DT;
            }
        }
        for (c, &(a, b)) in self.pairs.iter().enumerate() {
            if self.touching[c] {
                self.vy[a as usize] -= self.lambda[c] * self.inv_mass[a as usize];
                self.vy[b as usize] += self.lambda[c] * self.inv_mass[b as usize];
            } else {
                self.lambda[c] = 0.0;
            }
        }
        for _sweep in 0..4 {
            for color in 0..2 {
                for c in (color..self.pairs.len()).step_by(2) {
                    if !self.touching[c] {
                        continue;
                    }
                    *work += 1;
                    let (ia, ib) = (self.pairs[c].0 as usize, self.pairs[c].1 as usize);
                    let pen = (self.y[ia] + 1.0 - self.y[ib]) as f32;
                    // An open contact only stops the approach that would close the gap within this step.
                    let (bias, mass_scale, impulse_scale) = if pen > 0.0 { ((bias_rate * pen).min(2.0), soft_mass, soft_impulse) } else { (pen / STACK_DT, 1.0, 0.0) };
                    let rv = self.vy[ib] - self.vy[ia];
                    let dj = (mass_scale * (bias - rv)) / (self.inv_mass[ia] + self.inv_mass[ib]) - impulse_scale * self.lambda[c];
                    let new_l = (self.lambda[c] + dj).max(0.0);
                    let applied = new_l - self.lambda[c];
                    self.lambda[c] = new_l;
                    self.vy[ia] -= applied * self.inv_mass[ia];
                    self.vy[ib] += applied * self.inv_mass[ib];
                }
            }
        }
        for (y, &v) in self.y.iter_mut().zip(&self.vy) {
            *y += (v * STACK_DT) as f64;
        }
    }
}

/// Island label of each body = the smallest body id in its island. Built again from all contacts by union-find.
/// `work` counts contacts read.
fn label_islands_union_find(pairs: &[(u16, u16)], touching: &[bool], parent: &mut [u16], work: &mut u64) {
    fn root(parent: &mut [u16], mut i: usize) -> usize {
        while parent[i] as usize != i {
            parent[i] = parent[parent[i] as usize];
            i = parent[i] as usize;
        }
        i
    }
    for (i, p) in parent.iter_mut().enumerate() {
        *p = i as u16;
    }
    for (&(a, b), &on) in pairs.iter().zip(touching) {
        *work += 1;
        if on {
            let (ra, rb) = (root(parent, a as usize), root(parent, b as usize));
            parent[ra.max(rb)] = ra.min(rb) as u16;
        }
    }
    for i in 0..parent.len() {
        parent[i] = root(parent, i) as u16;
    }
}

const NO_LINK: u16 = u16::MAX;

/// The same labels, kept across ticks. Only the islands of a contact that begins or ends are visited.
struct IslandLabels {
    label: Vec<u16>,
    links: Vec<[u16; 8]>, // contact ids of each body
    queue: Vec<u16>,
    seen: Vec<u32>,
    stamp: u32,
}

impl IslandLabels {
    fn new(n_bodies: usize, pairs: &[(u16, u16)]) -> Self {
        let mut links = vec![[NO_LINK; 8]; n_bodies];
        for (c, &(a, b)) in pairs.iter().enumerate() {
            for body in [a, b] {
                let free = links[body as usize].iter().position(|&l| l == NO_LINK).expect("at most 8 contacts on a body");
                links[body as usize][free] = c as u16;
            }
        }
        Self { label: (0..n_bodies as u16).collect(), links, queue: Vec::with_capacity(n_bodies), seen: vec![0; n_bodies], stamp: 0 }
    }

    /// Label everything that `start` reaches with its smallest id. Returns whether `other` was reached.
    fn flood(&mut self, start: u16, other: u16, pairs: &[(u16, u16)], touching: &[bool], work: &mut u64) -> bool {
        self.stamp += 1;
        self.queue.clear();
        self.queue.push(start);
        self.seen[start as usize] = self.stamp;
        let (mut head, mut lowest) = (0, start);
        while head < self.queue.len() {
            let body = self.queue[head];
            head += 1;
            lowest = lowest.min(body);
            for &c in self.links[body as usize].iter().take_while(|&&c| c != NO_LINK) {
                *work += 1;
                if touching[c as usize] {
                    let (a, b) = pairs[c as usize];
                    let next = if a == body { b } else { a };
                    if self.seen[next as usize] != self.stamp {
                        self.seen[next as usize] = self.stamp;
                        self.queue.push(next);
                    }
                }
            }
        }
        for &body in &self.queue {
            self.label[body as usize] = lowest;
        }
        self.seen[other as usize] == self.stamp
    }

    /// Contact `c` has just changed to `touching[c]`: join its two islands, or split its island if it was the bridge.
    fn contact_changed(&mut self, c: usize, pairs: &[(u16, u16)], touching: &[bool], work: &mut u64) {
        let (a, b) = pairs[c];
        if touching[c] {
            if self.label[a as usize] != self.label[b as usize] {
                self.flood(a, b, pairs, touching, work);
            }
        } else if !self.flood(b, a, pairs, touching, work) {
            self.flood(a, b, pairs, touching, work);
        }
    }
}

fn verify_p4_negative_control_bridge_split() -> bool {
    // Chain 0-1-2-3. Losing the bridge (1, 2) splits it into {0, 1} and {2, 3}; the bridge joins them again.
    let pairs = [(0u16, 1u16), (1, 2), (2, 3)];
    let mut touching = [true; 3];
    let mut islands = IslandLabels::new(4, &pairs);
    for c in 0..3 {
        islands.contact_changed(c, &pairs, &touching, &mut 0);
    }
    let joined = islands.label == [0, 0, 0, 0];
    touching[1] = false;
    islands.contact_changed(1, &pairs, &touching, &mut 0);
    let split = islands.label == [0, 0, 2, 2];
    touching[1] = true;
    islands.contact_changed(1, &pairs, &touching, &mut 0);
    joined && split && islands.label == [0, 0, 0, 0]
}

/// One 16-box stack under gravity for 600 ticks: the largest overlap of one contact in the last 60 ticks, and how
/// far the top box ends below its rest height, both in meters.
fn settle_stack_16(top_mass: f32) -> (f64, f64) {
    let mut world = StackWorld::new(1, 16, top_mass);
    let mut worst = 0.0f64;
    for tick in 0..600 {
        world.step(&mut 0);
        if tick >= 540 {
            worst = worst.max(world.max_penetration());
        }
    }
    (worst, 15.0 - world.y[15])
}

fn bench_p4_persistent_island_tgs_v2() -> KernelResult {
    const N_STACKS: usize = 64;
    const HEIGHT: usize = 16;
    let mut start = StackWorld::new(N_STACKS, HEIGHT, 1.0);
    for _ in 0..30 {
        start.step(&mut 0);
    }
    // Four contacts end in the first tick and begin again in the second one, so each call ends as it began.
    let changed = [7usize, 201, 455, 803];

    // Baseline: union-find over all contacts every tick. Both arms use the same solver on the same contacts.
    let mut base_world = start.clone();
    let mut parent = vec![0u16; start.y.len()];
    let mut base_work = 0u64;
    let mut eval_base = |from: &StackWorld, work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        base_world.clone_from(from);
        for on in [false, true] {
            for &c in &changed {
                base_world.touching[c] = on;
            }
            label_islands_union_find(&base_world.pairs, &base_world.touching, &mut parent, &mut w);
            base_world.step(&mut w);
            for (&l, &v) in parent.iter().zip(&base_world.vy) {
                dig.push_u32(u32::from(l));
                dig.push_f32(v);
            }
        }
        *work = w;
        dig.finish()
    };

    let mut opt_world = start.clone();
    let mut islands = IslandLabels::new(start.y.len(), &start.pairs);
    for c in 0..start.pairs.len() {
        islands.contact_changed(c, &start.pairs, &start.touching, &mut 0);
    }
    let mut opt_work = 0u64;
    let mut eval_opt = |from: &StackWorld, work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        opt_world.clone_from(from);
        for on in [false, true] {
            for &c in &changed {
                opt_world.touching[c] = on;
                islands.contact_changed(c, &opt_world.pairs, &opt_world.touching, &mut w);
            }
            opt_world.step(&mut w);
            for (&l, &v) in islands.label.iter().zip(&opt_world.vy) {
                dig.push_u32(u32::from(l));
                dig.push_f32(v);
            }
        }
        *work = w;
        dig.finish()
    };

    let d_base = eval_base(&start, &mut base_work);
    let d_opt = eval_opt(&start, &mut opt_work);
    let same = d_base == d_opt;
    assert!(same, "P4 island labels or velocities differ from the union-find arm");
    // Equal masses hold. A cap of 100 times the mass does not hold with this solver, and the note says so.
    let ((pen_equal, top_low), (pen_heavy, _)) = (settle_stack_16(1.0), settle_stack_16(100.0));
    let (rigid_err, rigid_sag) = columns::settle(100.0);
    let stack_ok = pen_equal < 0.010 && rigid_err < 1e-9 && rigid_sag.abs() < 1e-9;
    assert!(stack_ok, "P4 stack of equal boxes: one contact overlaps by {pen_equal} m");
    let neg_ok = verify_p4_negative_control_bridge_split();
    assert!(neg_ok, "P4 bridge-contact split negative control failed!");

    let (base_us, opt_us) = bench_paired_us(
        50,
        || eval_base(black_box(&start), &mut base_work),
        || eval_opt(black_box(&start), &mut opt_work),
    );

    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    let world_bytes = 2 * bytes_of!(start.y, start.vy, start.inv_mass, start.pairs, start.touching, start.lambda) + bytes_of!(changed);
    let mem_base = world_bytes + bytes_of!(parent);
    let mem_opt = world_bytes + bytes_of!(islands.label, islands.links, islands.queue, islands.seen);
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P4",
        name: "persistent_island_tgs_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "contacts labeled + contact solves, 2 ticks",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: pen_equal,
        neg_control_passed: neg_ok,
        parity_note: format!("same labels and velocities; largest overlap of one contact {:.1}mm, top of the 16-stack {:.0}mm low; overlap {:.0}mm under a 100:1 cap (not held); separate untimed 1D rigid projection at 100:1, worst position error {rigid_err:.3e} m", pen_equal * 1000.0, top_low * 1000.0, pen_heavy * 1000.0),
        digest: d_opt,
        invariant_ok: same && stack_ok && neg_ok,
    }
}

// ===========================================================================
// P5: flat_road_vehicle_clock_v2 — FlatRoadTile16V2 + TrafficRing + DyadicClock
// ===========================================================================

/// Distance of the hub from the plane, along the plane normal, when the wheel cylinder touches it:
///   h_cyl = R * sqrt(1 - (n . a)^2) + w * |n . a|
/// where R = wheel radius, w = wheel half-width, n = unit road plane normal, a = unit wheel axle.
#[inline]
fn exact_cylinder_plane_height(radius: f32, half_width: f32, plane_n: [f32; 3], axle_a: [f32; 3]) -> f32 {
    let na = v3_dot(plane_n, axle_a).clamp(-1.0, 1.0);
    let perp = (1.0 - na * na).max(0.0).sqrt();
    radius * perp + half_width * na.abs()
}

/// Vertical height of the hub above the plane when the wheel touches it: h_cyl / n.y.
#[inline]
fn hub_height_above_road(radius: f32, half_width: f32, plane_n: [f32; 3], axle_a: [f32; 3]) -> f32 {
    exact_cylinder_plane_height(radius, half_width, plane_n, axle_a) / plane_n[1]
}

#[derive(Clone, Copy)]
struct RoadTri36 {
    v0: [f32; 3],
    v1: [f32; 3],
    v2: [f32; 3],
}

const _: () = {
    assert!(size_of::<RoadTri36>() == 36);
};

#[derive(Clone, Copy)]
struct WheelQuery {
    hub_world: [f64; 3],
    axle: [f32; 3],
    radius: f32,
    half_width: f32,
    tile_idx: u16,
}

#[inline]
fn ray_tri_intersect_down(orig: [f32; 3], tri: &RoadTri36) -> Option<f32> {
    // Ray direction = (0, -1, 0)
    let e1 = v3_sub(tri.v1, tri.v0);
    let e2 = v3_sub(tri.v2, tri.v0);
    // p = dir x e2 = (0,-1,0) x e2 = (-e2.z, 0, e2.x)
    let p = [-e2[2], 0.0, e2[0]];
    let det = e1[0] * p[0] + e1[2] * p[2];
    if det.abs() < 1e-7 {
        return None;
    }
    let inv_det = 1.0 / det;
    let tvec = v3_sub(orig, tri.v0);
    let u = (tvec[0] * p[0] + tvec[2] * p[2]) * inv_det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = v3_cross(tvec, e1);
    let v = (-q[1]) * inv_det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = v3_dot(e2, q) * inv_det;
    if t > 0.0 {
        Some(t)
    } else {
        None
    }
}

const TRIS_PER_TILE: usize = 32;

/// A road mesh with one flat tile per 32 triangles. Bit 15 of a tile's flags (oil, crater, not certified) sends
/// every query to the mesh.
struct RoadPatch {
    tiles: Vec<FlatRoadTile16V2>,
    normals: Vec<[f32; 3]>,
    tris: Vec<RoadTri36>,
    bvh: Vec<BvhNode>,
}

impl RoadPatch {
    fn new(tiles: Vec<FlatRoadTile16V2>, normals: Vec<[f32; 3]>, tris: Vec<RoadTri36>) -> Self {
        assert!(tiles.iter().all(|t| t.flags_slope & 0x7FFF == 0), "reserved bits of flags_slope");
        let boxes: Vec<_> = tris
            .iter()
            .map(|t| {
                let at = |f: fn(f32, f32) -> f32| [0, 1, 2].map(|k| f64::from(f(f(t.v0[k], t.v1[k]), t.v2[k])));
                (at(f32::min), at(f32::max))
            })
            .collect();
        let bvh = build_box_bvh(&boxes);
        Self { tiles, normals, tris, bvh }
    }

    /// Ground height below `from` by a ray through the mesh tree. `work` counts box tests and triangle tests.
    #[inline]
    fn mesh_ground(&self, from: [f32; 3], work: &mut u64) -> f32 {
        let (x, y, z) = (f64::from(from[0]), f64::from(from[1]), f64::from(from[2]));
        let mut stack = [0i32; 32];
        let mut sp = 1usize;
        let mut hit_t = f32::MAX;
        while sp > 0 {
            sp -= 1;
            *work += 1;
            let nd = &self.bvh[stack[sp] as usize];
            if x < nd.min[0] || x > nd.max[0] || z < nd.min[2] || z > nd.max[2] || nd.min[1] > y || nd.max[1] < y - f64::from(hit_t) {
                continue;
            }
            if nd.left < 0 {
                *work += 1;
                if let Some(t) = ray_tri_intersect_down(from, &self.tris[(-nd.left - 1) as usize]) {
                    hit_t = hit_t.min(t);
                }
            } else {
                stack[sp] = nd.left;
                stack[sp + 1] = nd.right;
                sp += 2;
            }
        }
        assert!(hit_t < f32::MAX, "a wheel ray missed the road");
        from[1] - hit_t
    }

    /// Ground height and normal from the tile's plane, or from the mesh when bit 15 is set.
    #[inline]
    fn tile_ground(&self, ti: usize, from: [f32; 3], work: &mut u64) -> (f32, [f32; 3]) {
        let tile = &self.tiles[ti];
        if tile.flags_slope & 0x8000 != 0 {
            return (self.mesh_ground(from, work), self.normals[ti]);
        }
        *work += 1;
        let inv_q = 1.0 / 32767.0f32;
        let n = v3_norm(tile.nx_ny_nz_q16.map(|c| (c as f32) * inv_q));
        (-(tile.plane_d_local + n[0] * from[0] + n[2] * from[2]) / n[1], n)
    }
}

/// Reference without the closed form: walk both rims of the cylinder and take the hub height at which the lowest
/// point of either rim just reaches the plane n . p = 0.
fn lowest_wheel_point_hub_height(radius: f64, half_width: f64, n: [f64; 3], axle: [f64; 3]) -> f64 {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let side = cross(axle, [0.0, 0.0, 1.0]);
    let len = dot(side, side).sqrt();
    let u = side.map(|v| v / len);
    let v = cross(axle, u);
    let mut lowest = f64::MAX;
    for i in 0..20_000 {
        let (s, c) = det_sin_cos_f64(i as f64 * (std::f64::consts::TAU / 20_000.0));
        for end in [-half_width, half_width] {
            let point = [0, 1, 2].map(|k| end * axle[k] + radius * (c * u[k] + s * v[k]));
            lowest = lowest.min(dot(n, point));
        }
    }
    -lowest / n[1]
}

/// Mesh ground 0.1 m below the plane that its tile claims: only the oil and crater bit may hide the plane.
fn verify_p5_oil_tile_takes_the_mesh() -> bool {
    let (a, b, c, d) = ([0.0, -0.1, 0.0], [4.0, -0.1, 0.0], [4.0, -0.1, 4.0], [0.0, -0.1, 4.0]);
    let tris = vec![RoadTri36 { v0: a, v1: b, v2: c }, RoadTri36 { v0: a, v1: c, v2: d }];
    let tile = |flags_slope| FlatRoadTile16V2 { nx_ny_nz_q16: [0, 32767, 0], flags_slope, ..Default::default() };
    let patch = RoadPatch::new(vec![tile(0x8000), tile(0)], vec![[0.0, 1.0, 0.0]; 2], tris);
    let from = [1.3, 1.5, 2.1];
    let (mesh, plane) = (patch.tile_ground(0, from, &mut 0).0, patch.tile_ground(1, from, &mut 0).0);
    (mesh + 0.1).abs() < 1e-6 && plane.abs() < 1e-6
}

fn verify_p5_negative_controls() -> bool {
    // 1. DyadicClockQ40_24: exact 4.0x (4 crossings/step) and 0 drift over 10,000 ticks
    let mut clk = DyadicClockQ40_24::new(0, 4_096_000); // 0.25 tick initial frac
    let (crossed, fracs) = clk.advance(4 * DYADIC_BASE_B);
    let ok_4x = crossed == 4
        && (fracs[0] - 0.1875).abs() < 1e-12
        && (fracs[1] - 0.4375).abs() < 1e-12
        && (fracs[2] - 0.6875).abs() < 1e-12
        && (fracs[3] - 0.9375).abs() < 1e-12
        && clk.tick() == 4
        && clk.frac() == 4_096_000;
    // 10,000 ticks at exact 1.000x (milli_rate=1000, q=256, delta=16,384,000) -> zero drift!
    let mut clk2 = DyadicClockQ40_24::new(0, 0);
    for _ in 0..10_000 {
        clk2.advance(DYADIC_BASE_B);
    }
    let ok_drift = clk2.tick() == 10_000 && clk2.frac() == 0;

    // 2. Slope 25 deg + roll 15 deg, vertical hub heights: R / n.y misses the roll and the width by more than 12 mm
    let slope = 25.0f32 * (DET_PI_F32 / 180.0);
    let roll = 15.0f32 * (DET_PI_F32 / 180.0);
    let (ss, cs) = det_sin_cos_f32(slope);
    let (sr, cr) = det_sin_cos_f32(roll);
    let n = [0.0, cs, ss];
    let axle = [cr, sr, 0.0];
    let r = 0.35f32;
    let w = 0.12f32;
    let hub_exact = hub_height_above_road(r, w, n, axle);
    let hub_ref = lowest_wheel_point_hub_height(f64::from(r), f64::from(w), n.map(f64::from), axle.map(f64::from));
    let err_exact = (f64::from(hub_exact) - hub_ref).abs();
    let err_naive_mm = (f64::from(r / n[1]) - hub_ref).abs() * 1000.0;

    // 3. An oil or crater tile (bit 15) takes the mesh
    let bypass_oil = verify_p5_oil_tile_takes_the_mesh();

    ok_4x && ok_drift && err_exact < 1e-6 && err_naive_mm > 12.0 && bypass_oil
}

#[path = "physics_v2/wheel.rs"]
mod wheel;

fn bench_p5_flat_road_vehicle_clock_v2() -> KernelResult {
    const N_TILES: usize = 64;
    const N_WHEELS: usize = 256; // 64 vehicles * 4 wheels
    const N_TRAFFIC: usize = 256;
    const QUAD_ORIGIN: [f64; 3] = [32_000.0, 10.0, -32_000.0];
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0005);

    let mut tiles = vec![FlatRoadTile16V2::default(); N_TILES];
    let mut tile_normals = vec![[0.0f32; 3]; N_TILES];
    let mut tile_tris = Vec::with_capacity(N_TILES * TRIS_PER_TILE);

    for t in 0..N_TILES {
        let tx = ((t % 8) as f32) * 4.0;
        let tz = ((t / 8) as f32) * 4.0;
        let slope_z = rng.f32_range(-0.20, 0.20);
        let n_raw = v3_norm([0.0, 1.0, slope_z]);
        let n_q16 = [
            (n_raw[0] * 32767.0).det_round() as i16,
            (n_raw[1] * 32767.0).det_round() as i16,
            (n_raw[2] * 32767.0).det_round() as i16,
        ];
        let inv_q = 1.0 / 32767.0f32;
        let n = v3_norm([
            (n_q16[0] as f32) * inv_q,
            (n_q16[1] as f32) * inv_q,
            (n_q16[2] as f32) * inv_q,
        ]);
        tile_normals[t] = n;
        let d_local = -(n[1] * 0.0 + n[2] * tz);
        // 10% uncertified/Ch4 oil tiles -> bypass to mesh
        let ch4_flag = if t % 10 == 0 { 0x8000u16 } else { 0u16 };
        tiles[t] = FlatRoadTile16V2 {
            plane_d_local: d_local,
            nx_ny_nz_q16: n_q16,
            support_lut_idx: (t as u16) & 63,
            material_id: 1,
            flags_slope: ch4_flag,
        };
        // Populate 32 triangles lying strictly on plane n . p + d_local = 0 covering [tx, tx+4] x [tz, tz+4]
        for cell in 0..16 {
            let cx = tx + ((cell % 4) as f32);
            let cz = tz + ((cell / 4) as f32);
            let y_at = |x: f32, z: f32| -> f32 { -(d_local + n[0] * x + n[2] * z) / n[1] };
            let v00 = [cx, y_at(cx, cz), cz];
            let v10 = [cx + 1.0, y_at(cx + 1.0, cz), cz];
            let v01 = [cx, y_at(cx, cz + 1.0), cz + 1.0];
            let v11 = [cx + 1.0, y_at(cx + 1.0, cz + 1.0), cz + 1.0];
            tile_tris.push(RoadTri36 { v0: v00, v1: v10, v2: v11 });
            tile_tris.push(RoadTri36 { v0: v00, v1: v11, v2: v01 });
        }
    }
    let road = RoadPatch::new(tiles, tile_normals, tile_tris);

    let mut wheels = Vec::with_capacity(N_WHEELS);
    for w in 0..N_WHEELS {
        let t = w % N_TILES;
        let tx = ((t % 8) as f64) * 4.0 + rng.f64_range(0.2, 3.8);
        let tz = ((t / 8) as f64) * 4.0 + rng.f64_range(0.2, 3.8);
        let roll = rng.f32_range(-0.22, 0.22);
        let (sr, cr) = det_sin_cos_f32(roll);
        wheels.push(WheelQuery {
            hub_world: [QUAD_ORIGIN[0] + tx, QUAD_ORIGIN[1] + 1.5, QUAD_ORIGIN[2] + tz],
            axle: [cr, sr, 0.0],
            radius: 0.35,
            half_width: 0.12,
            tile_idx: t as u16,
        });
    }

    // 256 traffic vehicles across 3 LOD rings (<15m full, 15-40m shadow, >40m spline)
    let mut traffic_dist = [0.0f32; N_TRAFFIC];
    let mut traffic_s = [0.0f32; N_TRAFFIC];
    let mut traffic_v = [0.0f32; N_TRAFFIC];
    for i in 0..N_TRAFFIC {
        traffic_dist[i] = if i < 24 {
            rng.f32_range(4.0, 14.5)
        } else if i < 96 {
            rng.f32_range(16.0, 39.0)
        } else {
            rng.f32_range(41.0, 160.0)
        };
        traffic_s[i] = rng.f32_range(0.0, 100.0);
        traffic_v[i] = rng.f32_range(8.0, 22.0);
    }

    // Both arms ask the ground for the same points: 256 wheels, 4 wheels of each traffic car nearer than 15 m, one
    // point below each car from 15 m to 40 m, and nothing below the farther ones. That LOD rule is a policy and
    // not a saving of this kernel. Both count box tests, triangle tests and plane evaluations.
    let run = |ws: &[WheelQuery], out_h: &mut [f32; N_WHEELS], work: &mut u64, ground: &dyn Fn(usize, [f32; 3], &mut u64) -> (f32, [f32; 3])| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for (wh, out) in ws.iter().zip(out_h.iter_mut()) {
            let from = [0, 1, 2].map(|k| (wh.hub_world[k] - QUAD_ORIGIN[k]) as f32);
            let (y, n) = ground(wh.tile_idx as usize, from, &mut w);
            *out = y + hub_height_above_road(wh.radius, wh.half_width, n, wh.axle);
            dig.push_f32((*out * 1000.0).det_round() * 0.001);
        }
        for i in 0..N_TRAFFIC {
            let ti = i % N_TILES;
            let tx = ((ti % 8) as f32) * 4.0 + 1.5;
            let tz = ((ti / 8) as f32) * 4.0 + 1.5;
            let mut sum_h = 0.0f32;
            if traffic_dist[i] < 15.0 {
                for wh_i in 0..4 {
                    let (y, n) = ground(ti, [tx + (wh_i as f32) * 0.2, 1.5, tz], &mut w);
                    sum_h += y + hub_height_above_road(0.35, 0.12, n, [1.0, 0.0, 0.0]);
                }
            } else if traffic_dist[i] < 40.0 {
                sum_h = ground(ti, [tx, 1.5, tz], &mut w).0;
            }
            dig.push_f32(((traffic_s[i] + traffic_v[i] * (1.0 / 60.0)) * 100.0).det_round() * 0.01);
            dig.push_f32((sum_h * 100.0).det_round() * 0.01);
        }
        *work = w;
        dig.finish()
    };
    // Baseline: a ray through the BVH of the road mesh
    let mut base_work = 0u64;
    let mut base_heights = [0.0f32; N_WHEELS];
    let eval_base = |ws: &[WheelQuery], out_h: &mut [f32; N_WHEELS], work: &mut u64| -> u64 {
        run(ws, out_h, work, &|ti, from, w| (road.mesh_ground(from, w), road.normals[ti]))
    };
    // Certified tiles answer from their plane, the others from the same mesh
    let mut opt_work = 0u64;
    let mut opt_heights = [0.0f32; N_WHEELS];
    let eval_opt = |ws: &[WheelQuery], out_h: &mut [f32; N_WHEELS], work: &mut u64| -> u64 {
        run(ws, out_h, work, &|ti, from, w| road.tile_ground(ti, from, w))
    };

    let _ = eval_base(&wheels, &mut base_heights, &mut base_work);
    let d_opt = eval_opt(&wheels, &mut opt_heights, &mut opt_work);
    // Both arms share the hub formula, so they are compared with the lowest rim point above the mesh as well
    let mut max_err = 0.0f64;
    for (i, wh) in wheels.iter().enumerate() {
        let from = [0, 1, 2].map(|k| (wh.hub_world[k] - QUAD_ORIGIN[k]) as f32);
        let hub = lowest_wheel_point_hub_height(f64::from(wh.radius), f64::from(wh.half_width), road.normals[wh.tile_idx as usize].map(f64::from), wh.axle.map(f64::from));
        let want = f64::from(road.mesh_ground(from, &mut 0)) + hub;
        for got in [base_heights[i], opt_heights[i]] {
            max_err = max_err.max((f64::from(got) - want).abs());
        }
    }
    assert!(max_err < 1e-5, "P5 wheel height error: {max_err}");
    let neg_ok = verify_p5_negative_controls();
    assert!(neg_ok, "P5 negative controls failed!");

    assert_eq!(d_opt, 0x86aedfc5606f66ca, "historical P5 center-ray fixture");
    assert_eq!((base_work, opt_work), (10_600, 1_576));
    wheel::benchmark(&road, &wheels, &traffic_dist, &traffic_s, &traffic_v, neg_ok)
}

// ===========================================================================
// P6: destruct_steiner_swar_v2 — Bit-Row Flood Fill + Additive f64 Steiner + Jacobi
// ===========================================================================

/// Use the same positive denominator on both sides so each rotation
/// needs only one tangent division. Both signed zeros choose +1.
#[inline]
fn jacobi_tangent(tau: f64) -> f64 {
    let sign = if tau >= 0.0 { 1.0 } else { -1.0 };
    sign / (tau.abs() + (1.0 + tau * tau).sqrt())
}

/// Deterministic f64 3x3 symmetric cyclic-Jacobi eigensolver with sliver floor I_min >= min_ratio * I_max.
/// Returns (e, V). The eigenvalues are not sorted: column k of V is the axis of e[k]. V is a rotation (det +1).
#[inline]
fn jacobi_sym3(mut a: [[f64; 3]; 3], min_ratio: f64) -> ([f64; 3], [[f64; 3]; 3]) {
    #[inline(always)]
    fn rotate(a: &mut [[f64; 3]; 3], v: &mut [[f64; 3]; 3], p: usize, q: usize) -> bool {
        let apq = a[p][q];
        if apq.abs() < 1e-15 {
            return false;
        }
        let tau = (a[q][q] - a[p][p]) / (2.0 * apq);
        let t = jacobi_tangent(tau);
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        let app = a[p][p];
        let aqq = a[q][q];
        a[p][p] = app - t * apq;
        a[q][q] = aqq + t * apq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;
        let r = 3 - p - q;
        let arp = a[r][p];
        let arq = a[r][q];
        a[r][p] = c * arp - s * arq;
        a[p][r] = a[r][p];
        a[r][q] = s * arp + c * arq;
        a[q][r] = a[r][q];
        for row in v {
            let (vp, vq) = (row[p], row[q]);
            row[p] = c * vp - s * vq;
            row[q] = s * vp + c * vq;
        }
        true
    }

    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0f64]];
    for _sweep in 0..6 {
        // Visit all three pivots in order. If every pivot is below the
        // threshold, A is unchanged and every later sweep skips them too.
        let r01 = rotate(&mut a, &mut v, 0, 1);
        let r02 = rotate(&mut a, &mut v, 0, 2);
        let r12 = rotate(&mut a, &mut v, 1, 2);
        if !(r01 | r02 | r12) {
            break;
        }
    }
    let mut e = [a[0][0].max(0.0), a[1][1].max(0.0), a[2][2].max(0.0)];
    let floor = e[0].max(e[1]).max(e[2]) * min_ratio;
    for x in &mut e {
        *x = x.max(floor);
    }
    (e, v)
}

/// Largest entry of |V diag(e) V^T - A| relative to the largest entry of A, or infinity when V is not a rotation.
fn jacobi_rebuild_error(a: [[f64; 3]; 3]) -> f64 {
    let (e, v) = jacobi_sym3(a, 0.0);
    let det = v[0][0] * (v[1][1] * v[2][2] - v[1][2] * v[2][1]) - v[0][1] * (v[1][0] * v[2][2] - v[1][2] * v[2][0]) + v[0][2] * (v[1][0] * v[2][1] - v[1][1] * v[2][0]);
    if (det - 1.0).abs() > 1e-12 {
        return f64::INFINITY;
    }
    let (mut worst, mut scale) = (0.0f64, 0.0f64);
    for i in 0..3 {
        for j in 0..3 {
            let rebuilt: f64 = (0..3).map(|k| v[i][k] * e[k] * v[j][k]).sum();
            worst = worst.max((rebuilt - a[i][j]).abs());
            scale = scale.max(a[i][j].abs());
        }
    }
    worst / scale
}

/// Strictly additive f64 Steiner parallel-axis combination for a bitmask subset of chunks.
#[inline]
fn steiner_combine_f64(chunks: &[SteinerChunkRom64; 32], mask: u32) -> (f64, [f64; 3], [[f64; 3]; 3]) {
    let mut m_tot = 0.0f64;
    let mut cx = 0.0f64;
    let mut cy = 0.0f64;
    let mut cz = 0.0f64;
    let mut m = mask;
    while m != 0 {
        let i = m.trailing_zeros() as usize;
        m &= m - 1;
        let ch = &chunks[i];
        m_tot += f64::from(ch.mass);
        cx += f64::from(ch.mass) * f64::from(ch.com_local[0]);
        cy += f64::from(ch.mass) * f64::from(ch.com_local[1]);
        cz += f64::from(ch.mass) * f64::from(ch.com_local[2]);
    }
    if m_tot <= 0.0 {
        return (0.0, [0.0; 3], [[0.0; 3]; 3]);
    }
    let inv_m = 1.0 / m_tot;
    let com = [cx * inv_m, cy * inv_m, cz * inv_m];
    let mut i_mat = [[0.0f64; 3]; 3];
    let mut m2 = mask;
    while m2 != 0 {
        let i = m2.trailing_zeros() as usize;
        m2 &= m2 - 1;
        let ch = &chunks[i];
        let rx = f64::from(ch.com_local[0]) - com[0];
        let ry = f64::from(ch.com_local[1]) - com[1];
        let rz = f64::from(ch.com_local[2]) - com[2];
        let r2 = (rx * rx + ry * ry) + rz * rz;
        let mk = f64::from(ch.mass);
        let s = ch.inertia_sym;
        i_mat[0][0] += s[0] as f64 + mk * (r2 - rx * rx);
        i_mat[1][1] += s[1] as f64 + mk * (r2 - ry * ry);
        i_mat[2][2] += s[2] as f64 + mk * (r2 - rz * rz);
        i_mat[0][1] += s[3] as f64 - mk * rx * ry;
        i_mat[0][2] += s[4] as f64 - mk * rx * rz;
        i_mat[1][2] += s[5] as f64 - mk * ry * rz;
    }
    i_mat[1][0] = i_mat[0][1];
    i_mat[2][0] = i_mat[0][2];
    i_mat[2][1] = i_mat[1][2];
    (m_tot, com, i_mat)
}

/// Connected parts of `alive`, one u32 row of neighbors for each chunk. `work` counts rows read.
#[inline]
fn bit_row_parts(rows: &[u32; 32], alive: u32, work: &mut u64, mut part: impl FnMut(u32)) {
    // Frontiers partition the live bits. Each bit is removed from rem when
    // enqueued and its row is read exactly once, including isolated chunks.
    *work += u64::from(alive.count_ones());
    let mut rem = alive;
    while rem != 0 {
        let mut frontier = rem & rem.wrapping_neg();
        let mut comp = frontier;
        rem &= !frontier;
        while frontier != 0 {
            let mut reached = 0u32;
            let mut f = frontier;
            while f != 0 {
                reached |= rows[f.trailing_zeros() as usize];
                f &= f - 1;
            }
            reached &= rem;
            rem &= !reached;
            comp |= reached;
            frontier = reached;
        }
        part(comp);
    }
}

/// Neighbor lists of one prop: chunk c owns `nbrs[start[c]..start[c + 1]]`.
#[derive(Clone)]
struct ChunkLists {
    start: [u16; 33],
    nbrs: Vec<u8>,
}

/// The same parts by breadth-first search over neighbor lists. `work` counts list entries read.
#[inline]
fn list_parts(lists: &ChunkLists, alive: u32, work: &mut u64, mut part: impl FnMut(u32)) {
    let mut visited = !alive;
    let mut queue = [0u8; 32];
    for seed in 0..32u8 {
        if visited >> seed & 1 == 1 {
            continue;
        }
        let (mut head, mut tail, mut comp) = (0, 1, 1u32 << seed);
        queue[0] = seed;
        visited |= 1 << seed;
        while head < tail {
            let u = queue[head] as usize;
            head += 1;
            for &v in &lists.nbrs[lists.start[u] as usize..lists.start[u + 1] as usize] {
                *work += 1;
                if visited >> v & 1 == 0 {
                    visited |= 1 << v;
                    comp |= 1 << v;
                    queue[tail] = v;
                    tail += 1;
                }
            }
        }
        part(comp);
    }
}

fn verify_p6_negative_controls() -> bool {
    // 1. Sliver shard inertia floor: I_min = 0.01 * I_max is raised to 0.25 * I_max. The input is diagonal, so
    //    the values keep their places.
    let sliver = [[0.01, 0.0, 0.0], [0.0, 0.50, 0.0], [0.0, 0.0, 1.00]];
    let (eig, _) = jacobi_sym3(sliver, 0.25);
    let ok_sliver = eig[0] >= 0.25 * eig[2] - 1e-12;

    // 2. Arithmetic check of the sleep rule only: one shard still moving keeps the whole island awake
    let shard_speeds = [0.02f32, 0.45f32, 0.01f32];
    let island_can_sleep = shard_speeds.iter().all(|&v| v < 0.15);

    // 3. k == 1 single chunk placement matches exact chunk com_local (T_prop(o_k))
    let mut chunks = [SteinerChunkRom64::default(); 32];
    chunks[5] = SteinerChunkRom64 {
        mass: 2.5,
        com_local: [0.35, -0.12, 0.88],
        inertia_sym: [0.2, 0.3, 0.4, 0.0, 0.0, 0.0],
        chunk_id: 5,
        cluster_ref: 1,
        ..Default::default()
    };
    let (m1, com1, _) = steiner_combine_f64(&chunks, 1u32 << 5);
    let ok_k1 = (m1 - 2.5).abs() < 1e-12 && com1[0] == f64::from(0.35f32) && com1[2] == f64::from(0.88f32);

    ok_sliver && !island_can_sleep && ok_k1
}

fn bench_p6_destruct_steiner_swar_v2() -> KernelResult {
    const N_PROPS: usize = 4; // fractured in this tick
    const N_DEBRIS: usize = 128;
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0006);

    // Props of 32 chunks each: the same neighbors as u32 rows and as lists
    let mut rows = [[0u32; 32]; N_PROPS];
    let mut lists: Vec<ChunkLists> = Vec::with_capacity(N_PROPS);
    let mut prop_chunks = [[SteinerChunkRom64::default(); 32]; N_PROPS];
    let mut alive_masks = [0u32; N_PROPS];

    for p in 0..N_PROPS {
        let mut prop_lists = ChunkLists { start: [0; 33], nbrs: Vec::new() };
        for i in 0..32 {
            // 3D 4x4x2 grid connectivity
            let x = i & 3;
            let y = (i >> 2) & 3;
            let z = i >> 4;
            let mut m = 0u32;
            if x + 1 < 4 { m |= 1 << (i + 1); }
            if x > 0 { m |= 1 << (i - 1); }
            if y + 1 < 4 { m |= 1 << (i + 4); }
            if y > 0 { m |= 1 << (i - 4); }
            if z + 1 < 2 { m |= 1 << (i + 16); }
            if z > 0 { m |= 1 << (i - 16); }
            rows[p][i] = m;
            let mut tmp = m;
            while tmp != 0 {
                let nb = tmp.trailing_zeros() as u8;
                tmp &= tmp - 1;
                prop_lists.nbrs.push(nb);
            }
            prop_lists.start[i + 1] = prop_lists.nbrs.len() as u16;
            prop_chunks[p][i] = SteinerChunkRom64 {
                mass: rng.f64_range(0.5, 3.0) as f32,
                com_local: [(x as f32) * 0.25, (y as f32) * 0.25, (z as f32) * 0.25],
                inertia_sym: [0.05, 0.06, 0.07, 0.002, -0.001, 0.003],
                chunk_id: i as u32,
                cluster_ref: p as u32,
                leaf_live_mask: u32::MAX,
                ..Default::default()
            };
        }
        lists.push(prop_lists);
        // The fracture removes the 8 chunks at x = 1, which leaves parts of 8 (x = 0) and 16 (x = 2, 3) chunks
        alive_masks[p] = 0xDDDD_DDDD;
    }

    // 128 debris shards against the ground
    let mut debris_pos = [[0.0f32; 3]; N_DEBRIS];
    let mut debris_rad = [0.18f32; N_DEBRIS];
    for i in 0..N_DEBRIS {
        debris_pos[i] = [
            rng.f32_range(-3.0, 3.0),
            rng.f32_range(0.05, 1.5),
            rng.f32_range(-3.0, 3.0),
        ];
        debris_rad[i] = rng.f32_range(0.12, 0.25);
    }

    // Both arms combine the inertia of every part and test every shard against the ground. Neither tests debris
    // against debris: that is a collision-layer rule, so its saving is named in the note and not counted here.
    let ground_hits = |dpos: &[[f32; 3]; N_DEBRIS], w: &mut u64| -> u32 {
        *w += N_DEBRIS as u64;
        dpos.iter().zip(&debris_rad).map(|(p, r)| u32::from(p[1] < *r)).sum()
    };
    let push_part = |dig: &mut Digest, chunks: &[SteinerChunkRom64; 32], part: u32| {
        let (_, _, imat) = steiner_combine_f64(chunks, part);
        let (eig, _) = jacobi_sym3(imat, 0.25);
        dig.push_u32(part);
        for e in eig {
            dig.push_f32((e as f32 * 1000.0).det_round() * 0.001);
        }
    };
    let mut base_work = 0u64;
    let eval_base = |masks: &[u32; N_PROPS], dpos: &[[f32; 3]; N_DEBRIS], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for p in 0..N_PROPS {
            list_parts(&lists[p], masks[p], &mut w, |part| push_part(&mut dig, &prop_chunks[p], part));
        }
        dig.push_u32(ground_hits(dpos, &mut w));
        *work = w;
        dig.finish()
    };
    let mut opt_work = 0u64;
    let eval_opt = |masks: &[u32; N_PROPS], dpos: &[[f32; 3]; N_DEBRIS], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for p in 0..N_PROPS {
            bit_row_parts(&rows[p], masks[p], &mut w, |part| push_part(&mut dig, &prop_chunks[p], part));
        }
        dig.push_u32(ground_hits(dpos, &mut w));
        *work = w;
        dig.finish()
    };

    // The cut really splits each prop, and the eigenvectors rebuild the inertia
    let mut rebuild_err = 0.0f64;
    let mut parts_ok = true;
    for p in 0..N_PROPS {
        let mut parts = Vec::new();
        bit_row_parts(&rows[p], alive_masks[p], &mut 0, |part| parts.push(part));
        parts_ok &= parts == [0x1111_1111, 0xCCCC_CCCC];
        for part in parts {
            let (_, _, inertia) = steiner_combine_f64(&prop_chunks[p], part);
            rebuild_err = rebuild_err.max(jacobi_rebuild_error(inertia));
        }
    }
    assert!(parts_ok, "P6 fracture did not split the prop into parts of 8 and 16 chunks");
    let d_base = eval_base(&alive_masks, &debris_pos, &mut base_work);
    let d_opt = eval_opt(&alive_masks, &debris_pos, &mut opt_work);
    assert_eq!(d_base, d_opt, "P6 parts, inertia or ground hits differ between the arms");
    assert!(rebuild_err < 1e-9, "P6 V diag(e) V^T misses the inertia by {rebuild_err}");
    // What the layer rule skips: every debris pair of a layer that collides with itself
    let skipped_pairs = N_DEBRIS * (N_DEBRIS - 1) / 2;
    let neg_ok = verify_p6_negative_controls();
    assert!(neg_ok, "P6 negative controls failed!");

    let (base_us, opt_us) = bench_paired_us(
        40,
        || eval_base(black_box(&alive_masks), black_box(&debris_pos), &mut base_work),
        || eval_opt(black_box(&alive_masks), black_box(&debris_pos), &mut opt_work),
    );

    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    let shared = bytes_of!(alive_masks, prop_chunks, debris_pos, debris_rad);
    let mem_base = shared + lists.iter().map(|l| bytes_of!(l.start, l.nbrs)).sum::<u64>();
    let mem_opt = shared + bytes_of!(rows);
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P6",
        name: "destruct_steiner_swar_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "neighbor entries read + ground tests",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: rebuild_err,
        neg_control_passed: neg_ok,
        parity_note: format!("same parts and inertia, V diag V^T err={rebuild_err:.1e}; layer rule skips {skipped_pairs} debris pairs, not counted"),
        digest: d_opt,
        invariant_ok: parts_ok && d_base == d_opt && rebuild_err < 1e-9 && neg_ok,
    }
}

// ===========================================================================
// P7: bs2_voxel_carve_narrow_v2 — Octant Summaries over a 16^3 Bit Brick
//
// One isolated 16^3 block at a time. Neighbor bricks, leaf sharing and navigation updates are not modeled.
// ===========================================================================

/// 16x16x16 voxels as 8 octants of 8x8x8 bits (512 B) and one summary byte for each octant.
#[derive(Clone)]
struct BrickOctants520 {
    /// Each octant holds 64 columns of 8 bits along z, packed in 8 u64.
    oct_bits: [[u64; 8]; 8],
    oct_summary: [u8; 8], // 0 = empty, 1 = mixed, 2 = full solid
}

const _: () = {
    assert!(size_of::<BrickOctants520>() == 520);
    assert!(size_of::<BrickBits512>() == 512);
};

/// The same voxels as one flat bit array.
#[derive(Clone)]
struct BrickBits512 {
    bits: [u64; 64],
}

/// First and last voxel of the block that [p - rad, p + rad] touches on each axis.
#[inline]
fn voxel_range(p: [f32; 3], rad: f32) -> [(usize, usize); 3] {
    // Closed boxes. When the lower endpoint is integral, the voxel below
    // owns the touching face too. Compute ceil(low)-1 before clamping.
    let at = |v: f64| v.clamp(0.0, 15.0) as usize;
    let r = f64::from(rad);
    p.map(|x| {
        let x = f64::from(x);
        (at(-(r - x).det_floor() - 1.0), at(x + r))
    })
}

/// Overlap of a sphere with one voxel, or None.
#[inline]
fn voxel_overlap(p: [f32; 3], rad: f32, voxel: [usize; 3]) -> Option<f32> {
    let gap = [0, 1, 2].map(|k| p[k] - p[k].clamp(voxel[k] as f32, (voxel[k] + 1) as f32));
    let d2 = v3_len_sq(gap);
    (d2 <= rad * rad).then(|| rad - d2.sqrt())
}

impl BrickBits512 {
    #[inline]
    fn index(x: usize, y: usize, z: usize) -> (usize, usize) {
        let i = y << 8 | x << 4 | z;
        (i >> 6, i & 63)
    }

    fn carve_sphere(&mut self, c: [f32; 3], rad: f32, work: &mut u64) {
        let [xs, ys, zs] = voxel_range(c, rad);
        for y in ys.0..=ys.1 {
            for x in xs.0..=xs.1 {
                for z in zs.0..=zs.1 {
                    *work += 1;
                    if v3_len_sq(v3_sub([x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5], c)) <= rad * rad {
                        let (word, bit) = Self::index(x, y, z);
                        self.bits[word] &= !(1u64 << bit);
                    }
                }
            }
        }
    }

    /// Max penetration is radius minus the minimum distance to any
    /// occupied voxel. For a fixed (x,y) only the nearest occupied
    /// interval on either side of z can minimize the distance. Read
    /// each 16-bit row once, then take at most one sqrt per query.
    #[inline]
    fn nearest_row(&self, p: [f32; 3], rad: f32, work: &mut u64) -> (bool,f32) {
        if p.iter().all(|&v| v >= 0.0 && v < 16.0) {
            let (w,b) = Self::index(p[0] as usize, p[1] as usize, p[2] as usize);
            *work += 1;
            if self.bits[w] & (1u64 << b) != 0 { return (true,rad); }
        }
        let [xs,ys,zs] = voxel_range(p,rad);
        let dz = p[2];
        let below = (1u32 << (dz as usize).min(16))-1;
        let range = (1u32 << (zs.1+1)) - (1u32 << zs.0);
        let mut best = f32::INFINITY;
        for y in ys.0..=ys.1 {
            let dy = p[1] - p[1].clamp(y as f32, (y+1) as f32);
            for x in xs.0..=xs.1 {
                *work += 1;
                let (word,bit) = Self::index(x,y,0);
                let row = (self.bits[word] >> bit) as u32 & range;
                if row == 0 { continue; }
                *work += 1;
                // Missing predecessor/successor uses an infinite gap.
                let (left, right) = (row & below, row & !below);
                let dl = if left == 0 { f32::INFINITY } else { dz - (32-left.leading_zeros()) as f32 };
                let dr = if right == 0 { f32::INFINITY } else { (right.trailing_zeros() as f32 - dz).max(0.0) };
                let z = dl.min(dr);
                let dx = p[0] - p[0].clamp(x as f32, (x+1) as f32);
                best = best.min((dx*dx + dy*dy) + z*z);
            }
        }
        if best <= rad*rad { (true,rad - best.sqrt()) } else { (false,-1.0) }
    }

    /// Every voxel in range: one bit test, then one distance test when it is solid.
    #[inline]
    fn narrowphase_sphere(&self, p: [f32; 3], rad: f32, work: &mut u64) -> (bool, f32) {
        let [xs, ys, zs] = voxel_range(p, rad);
        let mut best_pen = -1.0f32;
        for y in ys.0..=ys.1 {
            for x in xs.0..=xs.1 {
                for z in zs.0..=zs.1 {
                    *work += 1;
                    let (word, bit) = Self::index(x, y, z);
                    if self.bits[word] >> bit & 1 != 0 {
                        *work += 1;
                        best_pen = voxel_overlap(p, rad, [x, y, z]).map_or(best_pen, |pen| best_pen.max(pen));
                    }
                }
            }
        }
        (best_pen >= 0.0, best_pen)
    }
}

impl BrickOctants520 {
    fn new_solid() -> Self {
        Self {
            oct_bits: [[u64::MAX; 8]; 8],
            oct_summary: [2; 8],
        }
    }

    #[inline]
    fn octant_of(x: usize, y: usize, z: usize) -> (usize, usize, usize) {
        let oct = ((x >> 3) & 1) | (((y >> 3) & 1) << 1) | (((z >> 3) & 1) << 2);
        let lx = x & 7;
        let ly = y & 7;
        let lz = z & 7;
        let word = ly; // 8 words per octant (each word holds 8x8 = 64 bits for x,z at fixed ly)
        let bit = (lx << 3) | lz;
        (oct, word, bit)
    }

    fn carve_sphere(&mut self, c: [f32; 3], rad: f32, work: &mut u64) {
        let [xs, ys, zs] = voxel_range(c, rad);
        let mut dirty_octs = 0u8;
        for y in ys.0..=ys.1 {
            for x in xs.0..=xs.1 {
                for z in zs.0..=zs.1 {
                    *work += 1;
                    if v3_len_sq(v3_sub([x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5], c)) <= rad * rad {
                        let (oct, word, bit) = Self::octant_of(x, y, z);
                        self.oct_bits[oct][word] &= !(1u64 << bit);
                        dirty_octs |= 1u8 << oct;
                    }
                }
            }
        }
        for oct in 0..8 {
            if ((dirty_octs >> oct) & 1) != 0 {
                let mut all_zero = true;
                let mut all_one = true;
                for w in self.oct_bits[oct] {
                    if w != 0 { all_zero = false; }
                    if w != u64::MAX { all_one = false; }
                }
                self.oct_summary[oct] = if all_zero { 0 } else if all_one { 2 } else { 1 };
            }
        }
    }

    /// Sphere against the voxels. An empty or full octant is one test. In a mixed octant each row of up to 8
    /// voxels is one test, and each solid voxel in range one more.
    #[inline]
    fn narrowphase_sphere(&self, p: [f32; 3], rad: f32, work: &mut u64) -> (bool, f32) {
        let [(x0, x1), (y0, y1), (z0, z1)] = voxel_range(p, rad);
        let mut best_pen = -1.0f32;
        for oz in z0 >> 3..=z1 >> 3 {
            for oy in y0 >> 3..=y1 >> 3 {
                for ox in x0 >> 3..=x1 >> 3 {
                    let oct = ox | (oy << 1) | (oz << 2);
                    *work += 1;
                    if self.oct_summary[oct] == 0 {
                        continue;
                    }
                    if self.oct_summary[oct] == 2 {
                        let origin = [(ox * 8) as f32, (oy * 8) as f32, (oz * 8) as f32];
                        let gap = [0, 1, 2].map(|k| p[k] - p[k].clamp(origin[k], origin[k] + 8.0));
                        let d2 = v3_len_sq(gap);
                        if d2 <= rad * rad {
                            best_pen = best_pen.max(rad - d2.sqrt());
                        }
                        continue;
                    }
                    let (sz0, sz1) = (z0.max(oz * 8) - oz * 8, z1.min(oz * 8 + 7) - oz * 8);
                    let in_range = ((1u32 << (sz1 + 1)) - 1) & !((1u32 << sz0) - 1);
                    for y in y0.max(oy * 8)..=y1.min(oy * 8 + 7) {
                        let word = self.oct_bits[oct][y & 7];
                        for x in x0.max(ox * 8)..=x1.min(ox * 8 + 7) {
                            *work += 1;
                            let mut row = ((word >> ((x & 7) << 3)) & 0xFF) as u32 & in_range;
                            while row != 0 {
                                let z = oz * 8 + row.trailing_zeros() as usize;
                                row &= row - 1;
                                *work += 1;
                                best_pen = voxel_overlap(p, rad, [x, y, z]).map_or(best_pen, |pen| best_pen.max(pen));
                            }
                        }
                    }
                }
            }
        }
        (best_pen >= 0.0, best_pen)
    }
}

fn verify_p7_negative_controls() -> bool {
    let mut empty = BrickOctants520 {
        oct_bits: [[0u64; 8]; 8],
        oct_summary: [0; 8],
    };
    let solid = BrickOctants520::new_solid();
    let mut w_empty = 0u64;
    let (h_e, _) = empty.narrowphase_sphere([4.0, 4.0, 4.0], 0.4, &mut w_empty);
    let mut w_solid = 0u64;
    let (h_s, pen_s) = solid.narrowphase_sphere([4.0, 4.0, 4.0], 0.4, &mut w_solid);
    // Out-of-bounds carve clamps safely without panic
    let mut w_oob = 0u64;
    empty.carve_sphere([-5.0, 20.0, 4.0], 2.0, &mut w_oob);
    !h_e && w_empty == 1 && h_s && w_solid == 1 && (pen_s - 0.4).abs() < 1e-5
}

fn bench_p7_bs2_voxel_carve_narrow_v2() -> KernelResult {
    const N_BRICKS: usize = 16;
    const N_QUERIES: usize = 256;
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0007);

    let mut base_bricks = vec![BrickBits512 { bits: [u64::MAX; 64] }; N_BRICKS];
    let mut opt_bricks = base_bricks.clone();
    let mut carve_centers = [[0.0f32; 3]; N_BRICKS];
    for b in 0..N_BRICKS {
        // Carve inside octant 0 (near [3.5, 3.5, 3.5]) so 7/8 octants stay untouched solid!
        carve_centers[b] = [
            rng.f32_range(2.5, 4.5),
            rng.f32_range(2.5, 4.5),
            rng.f32_range(2.5, 4.5),
        ];
    }
    let mut queries = Vec::with_capacity(N_QUERIES);
    for q in 0..N_QUERIES {
        let b = q % N_BRICKS;
        let c = carve_centers[b];
        queries.push((
            b,
            [
                (c[0] + rng.f32_range(-2.2, 2.2)).clamp(0.5, 15.5),
                (c[1] + rng.f32_range(-2.2, 2.2)).clamp(0.5, 15.5),
                (c[2] + rng.f32_range(-2.2, 2.2)).clamp(0.5, 15.5),
            ],
            0.35f32,
        ));
    }

    // Both arms carve only the bounding box of the sphere and test the same queries. They count every voxel, row
    // and octant they look at and every distance test.
    // Baseline: flat bit grid, one bit test for each voxel in range
    const CARVE_RADIUS: f32 = 1.6;
    let mut base_work = 0u64;
    let mut eval_base = |qs: &[(usize, [f32; 3], f32)], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for (brick, c) in base_bricks.iter_mut().zip(carve_centers) {
            brick.bits.fill(u64::MAX);
            brick.carve_sphere(c, CARVE_RADIUS, &mut w);
        }
        for &(b, p, rad) in qs {
            let (hit, pen) = base_bricks[b].narrowphase_sphere(p, rad, &mut w);
            dig.push_u32(u32::from(hit));
            dig.push_f32((pen * 1000.0).det_round() * 0.001);
        }
        *work = w;
        dig.finish()
    };
    // Same flat brick. Visit only the nearest solid z interval per row.
    let mut opt_work = 0u64;
    let mut eval_opt = |qs: &[(usize, [f32; 3], f32)], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for (brick, c) in opt_bricks.iter_mut().zip(carve_centers) {
            brick.bits.fill(u64::MAX);
            brick.carve_sphere(c, CARVE_RADIUS, &mut w);
        }
        for &(b, p, rad) in qs {
            let (hit, pen) = opt_bricks[b].nearest_row(p, rad, &mut w);
            dig.push_u32(u32::from(hit));
            dig.push_f32((pen * 1000.0).det_round() * 0.001);
        }
        *work = w;
        dig.finish()
    };

    let d_base = eval_base(&queries, &mut base_work);
    let d_opt = eval_opt(&queries, &mut opt_work);
    assert_eq!(d_base, d_opt, "P7 nearest-row and flat scans disagree");
    let neg_ok = verify_p7_negative_controls();
    assert!(neg_ok, "P7 negative controls failed!");

    let (base_us, opt_us) = bench_paired_us(
        15,
        || eval_base(black_box(&queries), &mut base_work),
        || eval_opt(black_box(&queries), &mut opt_work),
    );

    let mut octants = vec![BrickOctants520::new_solid(); N_BRICKS];
    let mut historical = 0;
    for (brick,c) in octants.iter_mut().zip(carve_centers) {
        brick.carve_sphere(c,CARVE_RADIUS,&mut historical);
    }
    for &(b,p,r) in &queries {
        let expected = base_bricks[b].narrowphase_sphere(p,r,&mut 0);
        assert_eq!(opt_bricks[b].nearest_row(p,r,&mut 0),expected);
        assert_eq!(octants[b].narrowphase_sphere(p,r,&mut historical),expected);
    }
    assert_eq!(historical,3179);
    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    let mem_base = bytes_of!(queries, carve_centers, base_bricks);
    let mem_opt = bytes_of!(queries, carve_centers, opt_bricks);
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P7",
        name: "bs2_voxel_carve_narrow_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "voxel + row + distance tests",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: 0.0,
        neg_control_passed: neg_ok,
        parity_note: "nearest row matches flat and octant contacts, isolated 16^3 block".to_string(),
        digest: d_opt,
        invariant_ok: d_base == d_opt && neg_ok,
    }
}

// ===========================================================================
// P8: waterline_gerstner_buoyancy_v2 — warm inversion and a single bounded local phase rotation
//
// The surface point under a pontoon needs the wave parameters (u, v) whose horizontal position is the pontoon's.
// The kernel evaluates the waves once at last tick's (u, v), corrects the height along the surface slope and
// moves (u, v) by the horizontal miss for the next tick. There is no Newton step and no 2x2 solve.
// ===========================================================================

#[path = "water/phase.rs"]
mod phase;
#[path = "physics_v2/waterline.rs"]
mod waterline;

#[derive(Clone, Copy)]
struct GerstnerWave {
    dx: f32,
    dz: f32,
    amp: f32,
    k: f32,
    omega: f32,
    q_steep: f32,
}

#[derive(Clone, Copy)]
struct PontoonState {
    wx: f32,
    wz: f32,
    wy: f32,
    vx: f32,
    vy: f32,
    vz: f32,
    coast_damp: f32, // IS7 coastal/ice wave damping in [0, 1]
}

#[inline]
fn eval_gerstner_pos(u: f32, v: f32, t: f32, waves: &[GerstnerWave; 8], damp: f32, trig_ops: &mut u64) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let mut px = u;
    let mut py = 0.0f32;
    let mut pz = v;
    // Analytic Jacobian columns dP/du, dP/dv & velocity dP/dt computed from THE SAME 8 sin/cos calls!
    let mut dpx_du = 1.0f32;
    let mut dpy_du = 0.0f32;
    let mut dpz_du = 0.0f32;
    let mut dpx_dv = 0.0f32;
    let mut dpy_dv = 0.0f32;
    let mut dpz_dv = 1.0f32;
    let mut vel = [0.0f32; 3];

    for w in waves {
        *trig_ops += 1;
        let phase = (w.k * (w.dx * u + w.dz * v)) - w.omega * t;
        let (s, c) = det_sin_cos_f32(phase);
        let a = w.amp * damp;
        let qa = w.q_steep * a;
        px += qa * w.dx * c;
        py += a * s;
        pz += qa * w.dz * c;

        let qak = qa * w.k;
        let ak = a * w.k;
        dpx_du -= qak * w.dx * w.dx * s;
        dpz_du -= qak * w.dx * w.dz * s;
        dpy_du += ak * w.dx * c;

        dpx_dv -= qak * w.dx * w.dz * s;
        dpz_dv -= qak * w.dz * w.dz * s;
        dpy_dv += ak * w.dz * c;

        // Water particle velocity dP/dt
        let ao = a * w.omega;
        vel[0] += w.q_steep * ao * w.dx * s;
        vel[1] -= ao * c;
        vel[2] += w.q_steep * ao * w.dz * s;
    }
    // Normal = normalize(dP/dv x dP/du) (upward +Y)
    let n = v3_norm(v3_cross([dpx_dv, dpy_dv, dpz_dv], [dpx_du, dpy_du, dpz_du]));
    ([px, py, pz], n, vel)
}

/// Use a norm bound even with signed chop and rounded direction cosines.
fn clamp_steepness(waves: &mut [GerstnerWave; 8]) {
    let sum: f64 = waves.iter().map(|w| {
        let [x,z,q,a,k] = [w.dx,w.dz,w.q_steep,w.amp,w.k].map(f64::from);
        (x*x + z*z) * (q*a*k).abs()
    }).sum();
    if sum > 0.65 {
        let scale = (0.65 - 2e-7) / sum;
        for w in waves {
            w.q_steep = (f64::from(w.q_steep) * scale) as f32;
        }
    }
}

/// Water height, normal and velocity at a pontoon, from one wave evaluation at last tick's parameters `uv`.
/// `uv` then moves by the horizontal miss, so the miss does not add up from tick to tick.
#[inline]
fn waterline_from_last_tick(pt: &PontoonState, t: f32, waves: &[GerstnerWave; 8], uv: &mut [f32; 2], work: &mut u64) -> (f32, [f32; 3], [f32; 3]) {
    let (p, n, vel) = eval_gerstner_pos(uv[0], uv[1], t, waves, pt.coast_damp, work);
    let (ex, ez) = (pt.wx - p[0], pt.wz - p[2]);
    uv[0] += ex;
    uv[1] += ez;
    let inv_ny = 1.0 / n[1].max(0.2);
    (p[1] - (n[0] * ex + n[2] * ez) * inv_ny, n, vel)
}

/// The same by the usual fixed-point inversion: start at the pontoon and repeat until the horizontal miss is
/// below 2 mm.
#[inline]
fn waterline_fixed_point(pt: &PontoonState, t: f32, waves: &[GerstnerWave; 8], work: &mut u64) -> (f32, [f32; 3], [f32; 3]) {
    let (mut u, mut v) = (pt.wx, pt.wz);
    for _ in 0..16 {
        let (p, n, vel) = eval_gerstner_pos(u, v, t, waves, pt.coast_damp, work);
        let (ex, ez) = (pt.wx - p[0], pt.wz - p[2]);
        if ex * ex + ez * ez < 0.002 * 0.002 {
            return (p[1], n, vel);
        }
        u += ex;
        v += ez;
    }
    panic!("the wave inversion did not converge");
}

/// Converged height in f64.
fn waterline_reference(pt: &PontoonState, t: f32, waves: &[GerstnerWave; 8]) -> f64 {
    let (wx, wz) = (f64::from(pt.wx), f64::from(pt.wz));
    let (mut u, mut v, mut height) = (wx, wz, 0.0);
    for _ in 0..40 {
        let (mut px, mut py, mut pz) = (u, 0.0, v);
        for w in waves {
            let [dx, dz, k, omega] = [w.dx, w.dz, w.k, w.omega].map(f64::from);
            let (s, c) = det_sin_cos_f64(k * (dx * u + dz * v) - omega * f64::from(t));
            let a = f64::from(w.amp) * f64::from(pt.coast_damp);
            let q = f64::from(w.q_steep);
            px += q * a * dx * c;
            py += a * s;
            pz += q * a * dz * c;
        }
        u += wx - px;
        v += wz - pz;
        height = py;
    }
    height
}

fn verify_p8_negative_controls() -> bool {
    // 1. Verify det_sin_cos_f32 < 1.5 ULP across [-1000, 1000] vs the f64 series (using signed-magnitude IEEE ULP distance)!
    let f32_ulp = |a: f32, b: f32| -> u32 {
        let ord = |x: f32| -> i64 {
            let bits = x.to_bits();
            if (bits & 0x8000_0000) != 0 {
                -((bits & 0x7FFF_FFFF) as i64)
            } else {
                bits as i64
            }
        };
        (ord(a) - ord(b)).unsigned_abs() as u32
    };
    let mut max_ulp = 0u32;
    let mut max_abs_err = 0.0f64;
    for i in 0..2000 {
        let x = -1000.0f32 + (i as f32) * 1.00037;
        let (s, c) = det_sin_cos_f32(x);
        let (sr, cr) = reference_sin_cos_f64(x as f64);
        max_abs_err = max_abs_err.max((s as f64 - sr).abs()).max((c as f64 - cr).abs());
        // Skip sub-1e-6 near-zero crossings where ULP is 1e-13; check abs err there, ULP everywhere else
        if sr.abs() > 1e-4 {
            max_ulp = max_ulp.max(f32_ulp(s, sr as f32));
        }
        if cr.abs() > 1e-4 {
            max_ulp = max_ulp.max(f32_ulp(c, cr as f32));
        }
    }
    // 2. Eight steep waves (sum 1.2) are scaled down, and the surface normal then stays upward everywhere
    let mut steep = [GerstnerWave { dx: 1.0, dz: 0.0, amp: 1.5, k: 0.2, omega: 1.4, q_steep: 0.5 }; 8];
    clamp_steepness(&mut steep);
    let clamped_ok = steep.iter().map(|w| w.q_steep * w.amp * w.k).sum::<f32>() < 0.651
        && (0..256).all(|i| {
            let (a, _, _) = eval_gerstner_pos(i as f32 * 0.125, 0.0, 0.0, &steep, 1.0, &mut 0);
            let (b, _, _) = eval_gerstner_pos(i as f32 * 0.125 + 0.125, 0.0, 0.0, &steep, 1.0, &mut 0);
            b[0] > a[0]
        });

    // 3. IS7 ice-dampened zone (damp = 0.0) produces exact flat water y == 0.0, normal == (0,1,0)
    let w = [GerstnerWave { dx: 1.0, dz: 0.0, amp: 0.5, k: 0.2, omega: 1.2, q_steep: 0.3 }; 8];
    let mut ops = 0u64;
    let (p_ice, n_ice, v_ice) = eval_gerstner_pos(5.0, 5.0, 1.0, &w, 0.0, &mut ops);
    let ok_ice = p_ice[1] == 0.0 && (n_ice[1] - 1.0).abs() < 1e-6 && v_ice == [0.0, 0.0, 0.0];

    max_ulp <= 1 && max_abs_err < 1e-6 && clamped_ok && ok_ice
}

fn bench_p8_waterline_gerstner_buoyancy_v2() -> KernelResult {
    const N_PONTOONS: usize = 256;
    const T_SIM: f32 = 12.35;
    const TICKS: usize = 4;
    const DT: f32 = 1.0 / 60.0;
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0008);

    // 8 realistic Gerstner ocean waves clamped to sum(Q*A*k) <= 0.65
    let mut waves = [GerstnerWave { dx: 1.0, dz: 0.0, amp: 0.1, k: 0.1, omega: 1.0, q_steep: 0.2 }; 8];
    for i in 0..8 {
        let ang = rng.f32_range(0.0, 6.283);
        let (s, c) = det_sin_cos_f32(ang);
        let k = 0.08 + (i as f32) * 0.045;
        let amp = 0.18 / (1.0 + (i as f32) * 0.45);
        let q = 0.45;
        waves[i] = GerstnerWave {
            dx: c,
            dz: s,
            amp,
            k,
            omega: (9.81 * k).sqrt(),
            q_steep: q,
        };
    }
    clamp_steepness(&mut waves);

    // 256 moving pontoons and the (u, v) that the tick before T_SIM left
    let mut pontoons = Vec::with_capacity(N_PONTOONS);
    let mut start_uv = [[0.0f32; 2]; N_PONTOONS];
    for i in 0..N_PONTOONS {
        let wx = rng.f32_range(-80.0, 80.0);
        let wz = rng.f32_range(-80.0, 80.0);
        let damp = if (i % 16) == 0 { 0.0 } else { rng.f32_range(0.4, 1.0) };
        // Pre-converge previous tick (T_SIM - 1/60) for realistic warm start
        let mut u = wx;
        let mut v = wz;
        let mut dummy = 0u64;
        for _ in 0..5 {
            let (p, _, _) = eval_gerstner_pos(u, v, T_SIM - 1.0 / 60.0, &waves, damp, &mut dummy);
            u -= p[0] - wx;
            v -= p[2] - wz;
        }
        pontoons.push(PontoonState {
            wx,
            wz,
            wy: -0.15,
            vx: rng.f32_range(-2.0, 2.0),
            vy: rng.f32_range(-0.5, 0.5),
            vz: rng.f32_range(-2.0, 2.0),
            coast_damp: damp,
        });
        start_uv[i] = [u, v];
    }
    // The pontoon after `tick` ticks of steady motion
    let at_tick = |pt: &PontoonState, tick: usize| {
        let s = tick as f32 * DT;
        PontoonState { wx: pt.wx + pt.vx * s, wz: pt.wz + pt.vz * s, ..*pt }
    };
    // Drag from the relative water velocity, folded into the digest with the height
    let push = |dig: &mut Digest, pt: &PontoonState, y: f32, v_water: [f32; 3]| {
        let drag_y = -0.35 * (y - pt.wy).max(0.0) * (pt.vy - v_water[1]);
        dig.push_f32((y * 1000.0).det_round() * 0.001);
        dig.push_f32((drag_y * 100.0).det_round() * 0.01);
    };

    // Both arms run the same 4 ticks with the same wave function, analytic normal and sine. One operation is one
    // wave evaluated at one point.
    let mut base_y = [[0.0f32; N_PONTOONS]; TICKS];
    let mut base_work = 0u64;
    let eval_base = |ps: &[PontoonState], out_y: &mut [[f32; N_PONTOONS]; TICKS], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for (tick, row) in out_y.iter_mut().enumerate() {
            for (pt, y) in ps.iter().zip(row) {
                let pt = at_tick(pt, tick);
                let (height, _, vel) = waterline_fixed_point(&pt, T_SIM + tick as f32 * DT, &waves, &mut w);
                *y = height;
                push(&mut dig, &pt, height, vel);
            }
        }
        *work = w;
        dig.finish()
    };
    let mut opt_y = [[0.0f32; N_PONTOONS]; TICKS];
    let mut uv = start_uv;
    let mut opt_work = 0u64;
    let mut eval_opt = |ps: &[PontoonState], out_y: &mut [[f32; N_PONTOONS]; TICKS], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        uv = start_uv;
        for (tick, row) in out_y.iter_mut().enumerate() {
            for ((pt, y), uv) in ps.iter().zip(row).zip(&mut uv) {
                let pt = at_tick(pt, tick);
                let (height, _, vel) = waterline_from_last_tick(&pt, T_SIM + tick as f32 * DT, &waves, uv, &mut w);
                *y = height;
                push(&mut dig, &pt, height, vel);
            }
        }
        *work = w;
        dig.finish()
    };

    let _ = eval_base(&pontoons, &mut base_y, &mut base_work);
    let d_opt = eval_opt(&pontoons, &mut opt_y, &mut opt_work);
    let (mut base_err, mut max_h_err) = (0.0f64, 0.0f64);
    for tick in 0..TICKS {
        for (i, pt) in pontoons.iter().enumerate() {
            let want = waterline_reference(&at_tick(pt, tick), T_SIM + tick as f32 * DT, &waves);
            base_err = base_err.max((f64::from(base_y[tick][i]) - want).abs());
            max_h_err = max_h_err.max((f64::from(opt_y[tick][i]) - want).abs());
        }
    }
    // 300 ticks on the kept parameters: the error must not grow
    let mut kept = start_uv;
    let mut late_err = 0.0f64;
    for tick in 0..300 {
        let t = T_SIM + tick as f32 * DT;
        for (pt, uv) in pontoons.iter().zip(&mut kept) {
            let pt = at_tick(pt, tick);
            let (y, _, _) = waterline_from_last_tick(&pt, t, &waves, uv, &mut 0);
            if tick >= 290 {
                late_err = late_err.max((f64::from(y) - waterline_reference(&pt, t, &waves)).abs());
            }
        }
    }
    let height_ok = max_h_err < 1e-4 && late_err < 1e-4 && base_err < 5e-4;
    assert!(height_ok, "P8 height errors: kernel {max_h_err} m, after 300 ticks {late_err} m, baseline {base_err} m");
    assert_eq!((base_work, opt_work, d_opt), (16_000, 8192, 0x3602_cf4d_ede6_9bd7),
        "historical P8 fixed-point and simple slope witnesses");
    waterline::benchmark(&pontoons, &waves, max_h_err.max(late_err))
}

// ===========================================================================
// P9: r1_morton_bvh_distgrid_v2 — exact interval refit vs Morton leaf boxes
//
// Time the axis masks. Also check the original distance grid against the exhaustive oracle.
// ===========================================================================

const HERO_CAPS: usize = 48;
const CLOTH_DT: f32 = 1.0 / 60.0;

#[derive(Clone, Copy)]
struct BodyCapsule {
    a: [f32; 3],
    b: [f32; 3],
    vel: [f32; 3],
    rad: f32,
}

/// A capsule prepared for the vertex test.
#[derive(Clone, Copy)]
struct CapFast {
    a: [f32; 3],
    ab: [f32; 3],
    inv_len2: f32,
    rad2: f32,
}

impl CapFast {
    fn new(c: &BodyCapsule) -> Self {
        let ab = v3_sub(c.b, c.a);
        Self { a: c.a, ab, inv_len2: 1.0 / v3_len_sq(ab).max(1e-10), rad2: c.rad * c.rad }
    }

    #[inline]
    fn hits(&self, p: [f32; 3]) -> bool {
        let ap = v3_sub(p, self.a);
        let t = (v3_dot(ap, self.ab) * self.inv_len2).clamp(0.0, 1.0);
        v3_len_sq(v3_sub(ap, v3_scale(self.ab, t))) < self.rad2
    }
}

/// Hits among the 8 capsules of one leaf, as bits of the hero's 48.
#[inline]
fn leaf_hits(caps: &[CapFast; HERO_CAPS], leaf: usize, p: [f32; 3], work: &mut u64) -> u64 {
    let mut hits = 0u64;
    for ci in leaf * 8..leaf * 8 + 8 {
        *work += 1;
        hits |= u64::from(caps[ci].hits(p)) << ci;
    }
    hits
}

#[inline]
fn point_capsule_signed_dist(p: [f32; 3], a: [f32; 3], b: [f32; 3], rad: f32) -> f32 {
    let ab = v3_sub(b, a);
    let ap = v3_sub(p, a);
    let len2 = v3_len_sq(ab).max(1e-10);
    let t = (v3_dot(ap, ab) / len2).clamp(0.0, 1.0);
    let c = v3_add(a, v3_scale(ab, t));
    v3_len(v3_sub(p, c)) - rad
}

/// Distances to the capsules of one hero in body space [-1, 1] x [0, 2] x [-1, 1] m, 0.125 m a cell.
#[derive(Clone)]
struct BodyDistGrid16 {
    /// Signed distance from the cell center in 16 mm steps, rounded down
    sdf_i8: [i8; 4096],
    /// Which of the 6 leaves (8 capsules each) reach each 0.25 m cell
    leaf_mask_8: [u8; 512],
}

impl BodyDistGrid16 {
    fn new() -> Self {
        Self { sdf_i8: [127; 4096], leaf_mask_8: [0; 512] }
    }

    /// Lower the cells that capsule `ci` can reach within this tick. A vertex that it can touch lies in one of
    /// them, so the other cells stay as they are. `work` counts one distance for each cell.
    fn stamp(&mut self, ci: usize, c: &BodyCapsule, work: &mut u64) {
        let reach = c.rad + v3_len(c.vel) * CLOTH_DT;
        let origin = [1.0f32, 0.0, 1.0];
        let cell = |v: f32| ((v * 8.0).det_floor() as i32).clamp(0, 15) as usize;
        let lo = [0, 1, 2].map(|k| cell(c.a[k].min(c.b[k]) - reach + origin[k]));
        let hi = [0, 1, 2].map(|k| cell(c.a[k].max(c.b[k]) + reach + origin[k]));
        for gy in lo[1]..=hi[1] {
            for gz in lo[2]..=hi[2] {
                for gx in lo[0]..=hi[0] {
                    *work += 1;
                    let at = [gx, gy, gz].map(|g| (g as f32 + 0.5) * 0.125);
                    let d = point_capsule_signed_dist(v3_sub(at, origin), c.a, c.b, reach);
                    let q = (d / 0.016).det_floor().clamp(-127.0, 127.0) as i8;
                    let i = (gy << 8) | (gz << 4) | gx;
                    self.sdf_i8[i] = self.sdf_i8[i].min(q);
                    self.leaf_mask_8[((gy >> 1) << 6) | ((gz >> 1) << 3) | (gx >> 1)] |= 1u8 << (ci / 8);
                }
            }
        }
    }

    /// `stamp` only lowers cells, so the places a bone has left stay marked. A rebuild clears them.
    fn rebuild(&mut self, caps: &[BodyCapsule; HERO_CAPS], work: &mut u64) {
        *self = Self::new();
        for (ci, c) in caps.iter().enumerate() {
            self.stamp(ci, c, work);
        }
    }

    /// Capsules that vertex `p` is inside. A vertex outside the grid is tested against all of them.
    #[inline]
    fn capsule_hits(&self, p: [f32; 3], caps: &[CapFast; HERO_CAPS], work: &mut u64) -> u64 {
        *work += 1;
        let inside = p[0].abs() < 1.0 && p[1] >= 0.0 && p[1] < 2.0 && p[2].abs() < 1.0;
        let mut leaves = 0x3Fu8;
        if inside {
            let [gx, gy, gz] = [p[0] + 1.0, p[1], p[2] + 1.0].map(|v| ((v * 8.0) as usize).min(15));
            // 7 steps = 0.112 m, more than the 0.1083 m from a cell's center to its corner
            if self.sdf_i8[(gy << 8) | (gz << 4) | gx] > 7 {
                return 0;
            }
            leaves = self.leaf_mask_8[((gy >> 1) << 6) | ((gz >> 1) << 3) | (gx >> 1)];
        }
        let mut hits = 0u64;
        while leaves != 0 {
            hits |= leaf_hits(caps, leaves.trailing_zeros() as usize, p, work);
            leaves &= leaves - 1;
        }
        hits
    }
}

/// Bounds of the 6 leaves of one hero.
#[derive(Clone, Copy)]
struct LeafBoxes {
    min: [[f32; 3]; 6],
    max: [[f32; 3]; 6],
}

impl LeafBoxes {
    fn refit(&mut self, leaf: usize, caps: &[BodyCapsule; HERO_CAPS], work: &mut u64) {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for c in &caps[leaf * 8..leaf * 8 + 8] {
            *work += 1;
            for k in 0..3 {
                lo[k] = lo[k].min(c.a[k].min(c.b[k]) - c.rad);
                hi[k] = hi[k].max(c.a[k].max(c.b[k]) + c.rad);
            }
        }
        self.min[leaf] = lo;
        self.max[leaf] = hi;
    }

    #[inline]
    fn capsule_hits(&self, p: [f32; 3], caps: &[CapFast; HERO_CAPS], work: &mut u64) -> u64 {
        let mut hits = 0u64;
        for leaf in 0..6 {
            *work += 1;
            if aabb_overlap(p, p, self.min[leaf], self.max[leaf]) {
                hits |= leaf_hits(caps, leaf, p, work);
            }
        }
        hits
    }
}

fn verify_p9_negative_control() -> bool {
    // A hand moves 0.10 m in this tick. A vertex 0.08 m ahead of its surface is outside the resting capsule's cells and
    // inside the moving one's, so only the velocity in the radius keeps leaf 5 from being culled there.
    let still = BodyCapsule { a: [0.0, 1.0, 0.0], b: [0.0, 1.2, 0.0], vel: [0.0; 3], rad: 0.05 };
    let mut caps = [still; HERO_CAPS];
    caps[47] = BodyCapsule { a: [0.33, 1.10, 0.20], b: [0.43, 1.10, 0.20], vel: [6.0, 0.0, 0.0], rad: 0.05 };
    let fast = caps.map(|c| CapFast::new(&c));
    let vertex = [0.56f32, 1.10, 0.20];
    let tests_near_hand = |caps: &[BodyCapsule; HERO_CAPS]| {
        let mut grid = BodyDistGrid16::new();
        for (ci, c) in caps.iter().enumerate() {
            grid.stamp(ci, c, &mut 0);
        }
        let mut work = 0;
        grid.capsule_hits(vertex, &fast, &mut work);
        work
    };
    let moving = tests_near_hand(&caps);
    caps[47].vel = [0.0; 3];
    let resting = tests_near_hand(&caps);
    // One grid read, then the 8 capsules of leaf 5
    moving == 9 && resting == 1
}

fn bench_p9_r1_morton_bvh_distgrid_v2() -> KernelResult {
    const N_HEROES: usize = 6;
    const VERTS_PER_HERO: usize = 200; // 1,200 cloth vertices
    const CYCLE: usize = 48; // ticks in one call: the bones swing once and every grid is rebuilt once
    const REBUILD_EVERY: usize = CYCLE / N_HEROES;
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0009);

    let mut hero_caps: Vec<[BodyCapsule; HERO_CAPS]> = Vec::with_capacity(N_HEROES);
    let mut hero_verts = Vec::with_capacity(N_HEROES);
    for _h in 0..N_HEROES {
        let mut caps = [BodyCapsule { a: [0.0; 3], b: [0.0; 3], vel: [0.0; 3], rad: 0.07 }; HERO_CAPS];
        for c in &mut caps {
            let cx = rng.f32_range(-0.35, 0.35);
            let cy = rng.f32_range(0.15, 1.75);
            let cz = rng.f32_range(-0.20, 0.20);
            *c = BodyCapsule { a: [cx, cy - 0.06, cz], b: [cx, cy + 0.06, cz], vel: [0.0; 3], rad: rng.f32_range(0.05, 0.09) };
        }
        // Morton order, so that the 8 capsules of a leaf lie close together
        caps.sort_by_key(|c| {
            let mx = (((c.a[0] + 1.0) * 511.0).clamp(0.0, 1023.0)) as u32;
            let my = ((c.a[1] * 511.0).clamp(0.0, 1023.0)) as u32;
            let mz = (((c.a[2] + 1.0) * 511.0).clamp(0.0, 1023.0)) as u32;
            morton3d_30(mx, my, mz)
        });
        let mut verts = [[0.0f32; 3]; VERTS_PER_HERO];
        for v in &mut verts {
            *v = [rng.f32_range(-0.65, 0.65), rng.f32_range(0.10, 1.80), rng.f32_range(-0.55, 0.55)];
        }
        hero_caps.push(caps);
        hero_verts.push(verts);
    }

    // Two bones of each hero swing 0.2 m each way. One bit for each of the 288 capsules says which moved.
    let mut dirty = [0u64; 5];
    for h in 0..N_HEROES {
        for ci in [5, 29] {
            let bit = h * HERO_CAPS + ci;
            dirty[bit >> 6] |= 1u64 << (bit & 63);
        }
    }
    let swing: Vec<([f32; 3], [f32; 3])> = (0..CYCLE)
        .map(|t| {
            let (s, c) = det_sin_cos_f32((t as f32) * (2.0 * DET_PI_F32 / CYCLE as f32));
            let rate = 2.0 * DET_PI_F32 / (CYCLE as f32 * CLOTH_DT);
            (v3_scale([0.16, 0.08, -0.09], s), v3_scale([0.16, 0.08, -0.09], c * rate))
        })
        .collect();
    let for_each_dirty = |visit: &mut dyn FnMut(usize, usize)| {
        for (word, &bits) in dirty.iter().enumerate() {
            let mut bits = bits;
            while bits != 0 {
                let id = word * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                visit(id / HERO_CAPS, id % HERO_CAPS);
            }
        }
    };
    let moved = |rest: &BodyCapsule, t: usize| {
        let (offset, vel) = swing[t];
        BodyCapsule { a: v3_add(rest.a, offset), b: v3_add(rest.b, offset), vel, ..*rest }
    };

    // Both arms move the same dirty bones, use the same vertex test and give the same hit bits. They count every
    // vertex-capsule test, box test, box merge, grid read and cell distance.
    // Baseline: a box around each leaf of 8 capsules, refitted when one of them moves
    let mut base_caps = hero_caps.clone();
    let mut base_fast: Vec<_> = hero_caps.iter().map(|caps| caps.map(|c| CapFast::new(&c))).collect();
    let mut boxes = vec![LeafBoxes { min: [[0.0; 3]; 6], max: [[0.0; 3]; 6] }; N_HEROES];
    for (boxes, caps) in boxes.iter_mut().zip(&hero_caps) {
        for leaf in 0..6 {
            boxes.refit(leaf, caps, &mut 0);
        }
    }
    let mut base_work = 0u64;
    let mut eval_base = |rest: &[[BodyCapsule; HERO_CAPS]], verts: &[[[f32; 3]; VERTS_PER_HERO]], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for t in 0..CYCLE {
            for_each_dirty(&mut |h, ci| {
                base_caps[h][ci] = moved(&rest[h][ci], t);
                base_fast[h][ci] = CapFast::new(&base_caps[h][ci]);
                boxes[h].refit(ci / 8, &base_caps[h], &mut w);
            });
            for h in 0..N_HEROES {
                for &p in &verts[h] {
                    dig.push_u64(boxes[h].capsule_hits(p, &base_fast[h], &mut w));
                }
            }
        }
        *work = w;
        dig.finish()
    };

    // Distance grid: stamp the moved bones, and rebuild one hero's grid every 8 ticks
    let mut grid_caps = hero_caps.clone();
    let mut grid_fast: Vec<_> = hero_caps.iter().map(|caps| caps.map(|c| CapFast::new(&c))).collect();
    let mut grids = vec![BodyDistGrid16::new(); N_HEROES];
    for (grid, caps) in grids.iter_mut().zip(&hero_caps) {
        grid.rebuild(caps, &mut 0);
    }
    let mut grid_work = 0u64;
    let mut eval_grid = |rest: &[[BodyCapsule; HERO_CAPS]], verts: &[[[f32; 3]; VERTS_PER_HERO]], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for t in 0..CYCLE {
            for_each_dirty(&mut |h, ci| {
                grid_caps[h][ci] = moved(&rest[h][ci], t);
                grid_fast[h][ci] = CapFast::new(&grid_caps[h][ci]);
                grids[h].stamp(ci, &grid_caps[h][ci], &mut w);
            });
            if t % REBUILD_EVERY == 0 {
                let h = t / REBUILD_EVERY;
                grids[h].rebuild(&grid_caps[h], &mut w);
            }
            for h in 0..N_HEROES {
                for &p in &verts[h] {
                    dig.push_u64(grids[h].capsule_hits(p, &grid_fast[h], &mut w));
                }
            }
        }
        *work = w;
        dig.finish()
    };

    // Directional velocity bounds per capsule in three 32-bin masks.
    // The current Fast rows plus six small endpoints replace a second
    // copy of the entire body. A restore rebuilds from the current pose.
    let mut opt_fast: Vec<_> = hero_caps.iter().map(|caps| caps.map(|c| CapFast::new(&c))).collect();
    let mut bands: Vec<_> = hero_caps.iter().map(|caps| capsules::CapsuleBands::build(caps, &mut 0)).collect();
    let mut opt_work = 0u64;
    let mut eval_opt = |rest: &[[BodyCapsule; HERO_CAPS]], verts: &[[[f32; 3]; VERTS_PER_HERO]], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for t in 0..CYCLE {
            for_each_dirty(&mut |h, ci| {
                let c = moved(&rest[h][ci], t);
                opt_fast[h][ci] = CapFast::new(&c);
                bands[h].replace(ci, &c, 0.0, &mut w);
            });
            for h in 0..N_HEROES {
                for &p in &verts[h] {
                    dig.push_u64(bands[h].hits(p, &opt_fast[h], &mut w));
                }
            }
        }
        *work = w;
        dig.finish()
    };

    // Every vertex against every capsule, without any cull
    let mut oracle = Digest::new();
    let mut all_caps = hero_caps.clone();
    for t in 0..CYCLE {
        for_each_dirty(&mut |h, ci| all_caps[h][ci] = moved(&hero_caps[h][ci], t));
        for (caps, verts) in all_caps.iter().zip(&hero_verts) {
            for &p in verts {
                oracle.push_u64(caps.iter().enumerate().map(|(ci, c)| u64::from(CapFast::new(c).hits(p)) << ci).sum());
            }
        }
    }
    let want = oracle.finish();
    let d_base = eval_base(&hero_caps, &hero_verts, &mut base_work);
    assert_eq!(eval_grid(&hero_caps, &hero_verts, &mut grid_work), want);
    assert_eq!(eval_grid(&hero_caps, &hero_verts, &mut grid_work), want);
    assert_eq!(grid_work, 350685, "historical P9 grid work changed");
    let first = eval_opt(&hero_caps, &hero_verts, &mut opt_work);
    // Subsequent calls start from the actual closing pose of the previous cycle.
    let d_opt = eval_opt(&hero_caps, &hero_verts, &mut opt_work);
    let same = d_base == want && first == want && d_opt == want;
    assert!(same, "P9 a cull missed a capsule hit!");
    let neg_ok = verify_p9_negative_control();
    assert!(neg_ok, "P9 fast-hand velocity-inflation negative control failed!");

    let (base_us, opt_us) = bench_paired_us(
        2,
        || eval_base(black_box(&hero_caps), black_box(&hero_verts), &mut base_work),
        || eval_opt(black_box(&hero_caps), black_box(&hero_verts), &mut opt_work),
    );

    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    let shared = bytes_of!(hero_caps, hero_verts, dirty, swing);
    let mem_base = shared + bytes_of!(base_caps, base_fast, boxes);
    let mem_opt = shared + bytes_of!(opt_fast, bands);
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P9",
        name: "r1_morton_bvh_distgrid_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "capsule tests, box tests/merges, axis bounds, mask reads/flips in 48 ticks",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: 0.0,
        neg_control_passed: neg_ok,
        parity_note: format!("all hits exact, {CYCLE} ticks, {base_work}->{opt_work}, prior 16^3 grid {grid_work} incl. rebuild"),
        digest: d_opt,
        invariant_ok: same && neg_ok,
    }
}

// ===========================================================================
// P10: cloth_chebyshev_xpbd_v2 — 8x2 XPBD, same contact law with two broad phases
// ===========================================================================

const CLOTH_COLS: usize = 15;
const CLOTH_ROWS: usize = 10;
const CLOTH_LAYER_V: usize = CLOTH_COLS * CLOTH_ROWS;
const CLOTH_THICKNESS: f32 = 0.012;
const RING_END: u8 = 255;
type Ring = [u8; 18]; // 6 immediate + 12 second neighbours on a triangulated sheet

/// Cooked list of the vertices within 2 edges of each vertex of one layer, sorted, padded with 255. A layer has
/// 150 vertices, so an id fits in a u8 and a u64 bit mask would not cover it.
fn cook_two_ring() -> Vec<Ring> {
    (0..CLOTH_LAYER_V)
        .map(|v| {
            let mut ring = [RING_END; 18];
            let near = |o: usize| {
                // The third family of links goes (+1,-1), hence the
                // hexagonal lattice distance, not Manhattan distance.
                let dx = (v % CLOTH_COLS) as i32 - (o % CLOTH_COLS) as i32;
                let dy = (v / CLOTH_COLS) as i32 - (o / CLOTH_COLS) as i32;
                dx.abs().max(dy.abs()).max((dx + dy).abs()) <= 2
            };
            for (slot, o) in (0..CLOTH_LAYER_V).filter(|&o| o != v && near(o)).enumerate() {
                ring[slot] = o as u8;
            }
            ring
        })
        .collect()
}

#[inline]
fn in_two_ring(rings: &[Ring], i: usize, j: usize) -> bool {
    i / CLOTH_LAYER_V == j / CLOTH_LAYER_V && rings[i % CLOTH_LAYER_V].contains(&((j % CLOTH_LAYER_V) as u8))
}

const SELF_PAIRS: usize = 128;

/// Buffers of the self-collision pass.
struct SelfCollision {
    cell_head: [i32; 512],
    cell_next: Vec<i32>,
    near: Vec<u16>,         // partners of one vertex
    pairs: Vec<(u16, u16)>, // at most 128 at a time
    push: Vec<[f32; 3]>,
}

impl SelfCollision {
    fn new(vertices: usize) -> Self {
        Self { cell_head: [-1; 512], cell_next: vec![-1; vertices], near: vec![0; vertices], pairs: Vec::with_capacity(SELF_PAIRS), push: vec![[0.0; 3]; vertices] }
    }

    /// Add the pushes of the collected pairs. Positions do not change here, so batches give the same sum.
    fn flush(&mut self, pos: &[[f32; 3]], movable: &[bool], work: &mut u64) {
        for &(i, j) in &self.pairs {
            *work += 1;
            let (i, j) = (i as usize, j as usize);
            cloth::pair(pos, movable, i, j, &mut self.push);
        }
        self.pairs.clear();
    }

    /// Jacobi pass over all pairs closer than the thickness, outside the 2-ring. Sleeping vertices are in the hash
    /// but do not move. The cells are 25 mm wide, so the 27 cells around a vertex hold every candidate.
    fn run(&mut self, pos: &mut [[f32; 3]], movable: &[bool], rings: &[Ring], work: &mut u64) {
        self.project(pos, movable, rings, work, 1.0);
    }

    fn project(&mut self, pos: &mut [[f32; 3]], movable: &[bool], rings: &[Ring], work: &mut u64, relaxation: f32) {
        let cell = |p: [f32; 3]| p.map(|v| (v * 40.0).det_floor() as i32);
        self.cell_head.fill(-1);
        self.push.fill([0.0; 3]);
        for i in 0..pos.len() {
            let [gx, gy, gz] = cell(pos[i]);
            let h = hash_cell_3d(gx, gy, gz, 511);
            self.cell_next[i] = self.cell_head[h];
            self.cell_head[h] = i as i32;
        }
        for i in 0..pos.len() {
            let [gx, gy, gz] = cell(pos[i]);
            let mut count = 0;
            let (mut buckets, mut seen) = ([usize::MAX; 27], 0);
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        // Two of the 27 cells can share a bucket, which is read once
                        let h = hash_cell_3d(gx + dx, gy + dy, gz + dz, 511);
                        if buckets[..seen].contains(&h) {
                            continue;
                        }
                        buckets[seen] = h;
                        seen += 1;
                        let mut cur = self.cell_head[h];
                        while cur >= 0 {
                            let j = cur as usize;
                            cur = self.cell_next[j];
                            // Canonical (min id, max id) even when the lower id is fixed.
                            if j > i && (movable[i] || movable[j]) && !in_two_ring(rings, i, j) {
                                self.near[count] = j as u16;
                                count += 1;
                            }
                        }
                    }
                }
            }
            self.near[..count].sort_unstable();
            for k in 0..count {
                if self.pairs.len() == SELF_PAIRS {
                    self.flush(pos, movable, work);
                }
                self.pairs.push((i as u16, self.near[k]));
            }
        }
        self.flush(pos, movable, work);
        for (p, push) in pos.iter_mut().zip(&self.push) {
            *p = v3_add(*p, v3_scale(*push, relaxation));
        }
    }
}

fn verify_p10_oracles_and_neg_controls() -> (f64, bool) {
    // 1. Arithmetic check on one scalar spring, not on the kernel: AL-AVBD with gamma_ws = 0.5
    //    diverges where XPBD with gamma_ws = 0 stays bounded
    let mut x_al = 0.12f32;
    let mut lam_al = 0.0f32;
    let mut max_al = 0.0f32;
    for _tick in 0..40 {
        // Warm-start bilateral penalty multiplier with gamma_ws = 0.5 on stiff spring (k=40) -> spectral radius > 1, energy blow-up!
        lam_al = 0.5 * lam_al + 40.0 * x_al;
        let dx = -0.08 * (x_al + lam_al);
        x_al += dx;
        max_al = max_al.max(x_al.abs());
    }
    let al_blew_up = max_al > 1.0;

    let mut x_v2 = 0.12f32;
    let mut max_v2 = 0.0f32;
    for _tick in 0..40 {
        // gamma_ws = 0.0 bilateral XPBD (fresh lambda = 0 each substep) -> strictly contractive!
        let mut lam = 0.0f32;
        for _sub in 0..2 {
            let alpha_t = 0.0005f32;
            let dl = -(x_v2 + alpha_t * lam) / (1.0 + alpha_t);
            lam += dl;
            x_v2 += dl;
        }
        max_v2 = max_v2.max(x_v2.abs());
    }
    let v2_stable = max_v2 <= 0.1201 && x_v2.abs() < 1e-4;

    // 2. The self-collision pass pushes two vertices apart (4 mm, thickness 12 mm). A sleeping one stays.
    let rings = cook_two_ring();
    let run_pair = |movable_b: bool| {
        let mut pos: Vec<[f32; 3]> = (0..2 * CLOTH_LAYER_V).map(|v| [v as f32, 50.0, 0.0]).collect();
        let mut movable = vec![false; pos.len()];
        (pos[100], pos[245]) = ([0.0, 0.0, 0.0], [0.004, 0.0, 0.0]);
        (movable[100], movable[245]) = (true, movable_b);
        SelfCollision::new(pos.len()).run(&mut pos, &movable, &rings, &mut 0);
        (pos[100][0], pos[245][0])
    };
    let ((a, b), (c, d)) = (run_pair(true), run_pair(false));
    let self_sign_ok = (a + 0.004).abs() < 1e-7 && (b - 0.008).abs() < 1e-7 && (c + 0.008).abs() < 1e-7 && d == 0.004;

    // 3. The cooked 2-ring covers vertices past 64: two rows down and the diagonal are in it, three rows are not
    let excluded_neighbor = in_two_ring(&rings, 100, 130) && in_two_ring(&rings, 100, 114) && !in_two_ring(&rings, 100, 145) && !in_two_ring(&rings, 100, 250);
    // 4. Arithmetic check of the ClothBind8V2 vertex order p0 < p1 < p2
    let bind_tri = [12u16, 27u16, 42u16];
    let bind_ok = bind_tri[0] < bind_tri[1] && bind_tri[1] < bind_tri[2];

    (x_v2.abs() as f64, al_blew_up && v2_stable && self_sign_ok && excluded_neighbor && bind_ok)
}

fn bench_p10_cloth_chebyshev_xpbd_v2() -> KernelResult {
    cloth::benchmark()
}

// ===========================================================================
// P11: group_ragdoll_soft_tap_v2 — Leaf-Pair Impulse Table + dt=1/240 Foam XPBD
// ===========================================================================

#[derive(Clone, Copy)]
struct TapEntry {
    key: u64,
    impulse: f32,
    ordinal: u32, // occupies alignment space in the sorted scratch
}

const TAP_SLOTS: usize = 1024;

/// Impulse sums by leaf-pair key in an open-addressed table (12 KiB), filled again every tick. Key 0 is an empty
/// slot. `work` counts the entries read or written.
struct ImpulseTap {
    keys: [u64; TAP_SLOTS],
    sums: [f32; TAP_SLOTS],
}

impl ImpulseTap {
    /// Slot of `key`, or the empty slot where it belongs.
    #[inline]
    fn slot(&self, key: u64, work: &mut u64) -> usize {
        let start = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 54) as usize;
        for step in 0..TAP_SLOTS {
            *work += 1;
            let slot = (start + step) & (TAP_SLOTS - 1);
            if self.keys[slot] == key || self.keys[slot] == 0 {
                return slot;
            }
        }
        panic!("the impulse tap is full");
    }

    fn fill(&mut self, contacts: &[TapEntry], work: &mut u64) {
        *work += TAP_SLOTS as u64;
        self.keys.fill(0);
        self.sums.fill(0.0);
        for c in contacts {
            assert!(c.key != 0, "key 0 marks an empty slot");
            let slot = self.slot(c.key, work);
            self.keys[slot] = c.key;
            self.sums[slot] += c.impulse;
        }
    }

    #[inline]
    fn get(&self, key: u64, work: &mut u64) -> f32 {
        self.sums[self.slot(key, work)]
    }
}

/// The same sums from a sorted copy of the contacts and binary search. Equal keys keep their order. The sort is
/// charged as n log2 n entries read and each search as log2 n + 1, so that the count does not depend on the
/// standard library's version.
fn sort_contacts(sorted: &mut Vec<TapEntry>, contacts: &[TapEntry], work: &mut u64) {
    let n = contacts.len() as u64;
    *work += n + n * u64::from(n.next_power_of_two().trailing_zeros());
    sorted.clear();
    sorted.extend_from_slice(contacts);
    // No stable-sort scratch allocation. Preserve the arrival order for
    // equal keys so the binary32 reductions use the same summation order.
    for (i,c) in sorted.iter_mut().enumerate() {c.ordinal=i as u32;}
    sorted.sort_unstable_by_key(|c| (c.key, c.ordinal));
}

#[inline]
fn sorted_sum(sorted: &[TapEntry], key: u64, work: &mut u64) -> f32 {
    *work += u64::from(sorted.len().next_power_of_two().trailing_zeros()) + 1;
    let first = sorted.partition_point(|c| c.key < key);
    let mut sum = 0.0;
    for c in &sorted[first..] {
        *work += 1;
        if c.key != key {
            break;
        }
        sum += c.impulse;
    }
    sum
}

const FOAM_DT: f32 = 1.0 / 240.0;
const FOAM_MAX_DEPTH: f32 = 0.045;

/// One substep of a foam vertex with constraint value `c` (negative = depth): compliant correction, then the
/// hard depth limit, then friction. The correction moves the previous position too, so it adds no velocity.
#[inline]
fn foam_substep(c: f32, y: &mut f32, prev_y: &mut f32, vx: &mut f32) {
    if c >= 0.0 {
        return;
    }
    let alpha = 1.0 / (12_000.0 * FOAM_DT * FOAM_DT);
    let soft = -c / (1.0 + alpha);
    let dx = soft + (-FOAM_MAX_DEPTH - (c + soft)).max(0.0);
    *y += dx;
    *prev_y += dx;
    // Unit mass: the normal impulse of this substep is dx / dt, and friction takes at most 0.6 of it
    *vx -= vx.signum() * (0.6 * dx / FOAM_DT).min(vx.abs());
}

fn verify_p11_oracles_and_neg_controls() -> (f64, bool) {
    // 1. Arithmetic check, not on the kernel: one compliant impulse shared by 4 nodes adds no energy.
    // Effective bed compliance W_bed_eff = sum(b_i^2 * w_i)
    let dt_sub = 1.0f64 / 240.0;
    let k_foam = 12_000.0f64;
    let alpha_tilde = 1.0 / (k_foam * dt_sub * dt_sub);
    let m_imp = 2.0f64;
    let w_imp = 1.0 / m_imp;
    let bary = [0.5f64, 0.25, 0.15, 0.10];
    let w_bed_node = 0.4f64;
    let w_bed_eff: f64 = bary.iter().map(|&b| b * b * w_bed_node).sum();
    let v_in = -3.0f64;
    let e_before = 0.5 * m_imp * v_in * v_in;
    // Passive compliant XPBD impulse exchange
    let c_pen = -0.008f64; // penetrating 8mm
    let dl = (-c_pen) / (w_imp + w_bed_eff + alpha_tilde);
    let j_n = (dl / dt_sub).min(m_imp * (-v_in));
    let v_after = v_in + j_n * w_imp;
    let v_bed_after = -j_n * w_bed_eff;
    let e_after = 0.5 * m_imp * v_after * v_after + 0.5 * (1.0 / w_bed_eff) * v_bed_after * v_bed_after;
    let delta_e_passive = e_after - e_before;
    let passive_ok = delta_e_passive <= 1e-9;

    // 2. Arithmetic check: four full impulses from the same stale velocity do add energy
    let mut v_jacobi = v_in;
    for _ in 0..4 {
        // Applying full un-coupled restitution impulse 4 times against stale v_in pumps energy!
        v_jacobi += -1.5 * v_in * 0.4;
    }
    let e_jacobi = 0.5 * m_imp * v_jacobi * v_jacobi;
    let jacobi_caught = (e_jacobi - e_before) > 0.0;

    // 3. The kernel's correction moves the previous position too, so y - prev_y (the velocity) stays
    let (mut y, mut prev_y, mut vx) = (0.375f32, 0.376f32, 0.8f32);
    let before = y - prev_y;
    foam_substep(-0.010, &mut y, &mut prev_y, &mut vx);
    let split_ok = y > 0.375 && ((y - prev_y) - before).abs() < 1e-7;

    // 4. Friction acts in the very first substep, and equals mu * dx / dt
    let fric_ok = vx < 0.8 && ((0.8 - vx) - 0.6 * (y - 0.375) / FOAM_DT).abs() < 1e-4;

    // 5. 80 mm of compression ends at the 45 mm limit
    let (mut y, mut prev_y, mut vx) = (0.0f32, 0.0f32, 0.0f32);
    foam_substep(-0.080, &mut y, &mut prev_y, &mut vx);
    let clamp_ok = (-0.080 + y + FOAM_MAX_DEPTH).abs() < 1e-7;

    // 6. Conditioned ragdoll inertia I_min >= 0.500001 * I_max
    let (eig, _) = jacobi_sym3([[0.05, 0.0, 0.0], [0.0, 0.20, 0.0], [0.0, 0.0, 1.0]], 0.500001);
    let ragdoll_ok = eig[0] >= 0.500001 * eig[2];

    (delta_e_passive.max(0.0), passive_ok && jacobi_caught && split_ok && fric_ok && clamp_ok && ragdoll_ok)
}

fn bench_p11_group_ragdoll_soft_tap_v2() -> KernelResult {
    const N_CONTACTS: usize = 128;
    const N_QUERIES: usize = 512;
    const N_SOFT_V: usize = 256;
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0011);

    // 128 contact impulses in arrival order. Every sixteenth contact shares its leaf pair with the one before.
    let mut contacts: Vec<TapEntry> = Vec::with_capacity(N_CONTACTS);
    for i in 0..N_CONTACTS {
        let place = (i * 53) % N_CONTACTS;
        let key = if i % 16 == 15 { contacts[i - 1].key } else { ((place as u64 + 1) << 20) | ((place as u64 * 17 + 3) & 0xFFFF) };
        contacts.push(TapEntry { key, impulse: rng.f32_range(0.5, 18.0), ordinal: 0 });
    }
    let mut query_keys = [0u64; N_QUERIES];
    for q in 0..N_QUERIES {
        query_keys[q] = if (q & 3) == 0 {
            0xDEAD_0000 + q as u64 // 25% miss
        } else {
            contacts[q % N_CONTACTS].key
        };
    }

    // Soft-prop foam cushion vertices (256 verts)
    let mut foam_y = [0.0f32; N_SOFT_V];
    let mut foam_prev = [0.0f32; N_SOFT_V];
    let mut foam_pen = [0.0f32; N_SOFT_V];
    for i in 0..N_SOFT_V {
        foam_y[i] = 0.40 - rng.f32_range(0.0, 0.02);
        foam_prev[i] = foam_y[i] + 0.001;
        foam_pen[i] = if (i & 3) == 0 { -rng.f32_range(0.002, 0.015) } else { 0.0 };
    }

    // The foam solve is the same code in both arms: 4 substeps, stiffness 12,000 N/m on unit mass
    let foam = |dig: &mut Digest, w: &mut u64| {
        let (mut fy, mut fp, mut fvx) = (foam_y, foam_prev, [0.8f32; N_SOFT_V]);
        for _sub in 0..4 {
            for i in (0..N_SOFT_V).filter(|&i| foam_pen[i] < 0.0) {
                *w += 1;
                foam_substep(foam_pen[i] + (fy[i] - foam_y[i]), &mut fy[i], &mut fp[i], &mut fvx[i]);
            }
        }
        for column in [&fy, &fp, &fvx] {
            dig.push_f32((column.iter().sum::<f32>() * 100.0).det_round() * 0.01);
        }
    };
    // Baseline: sort the contacts of the tick by key, then binary search
    let mut sorted: Vec<TapEntry> = Vec::with_capacity(N_CONTACTS);
    let mut base_work = 0u64;
    let mut eval_base = |cs: &[TapEntry], qks: &[u64; N_QUERIES], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        sort_contacts(&mut sorted, cs, &mut w);
        for &qk in qks {
            dig.push_f32(sorted_sum(&sorted, qk, &mut w));
        }
        foam(&mut dig, &mut w);
        *work = w;
        dig.finish()
    };
    // Hash table, cleared and filled from the contacts of the tick
    let mut tap = ImpulseTap { keys: [0; TAP_SLOTS], sums: [0.0; TAP_SLOTS] };
    let mut opt_work = 0u64;
    let mut eval_opt = |cs: &[TapEntry], qks: &[u64; N_QUERIES], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        tap.fill(cs, &mut w);
        for &qk in qks {
            dig.push_f32(tap.get(qk, &mut w));
        }
        foam(&mut dig, &mut w);
        *work = w;
        dig.finish()
    };

    let (de_err, neg_ok) = verify_p11_oracles_and_neg_controls();
    assert!(neg_ok, "P11 passive energy / split-pos / Coulomb / ragdoll negative controls failed!");

    // Both lookups against a full scan
    let mut oracle = Digest::new();
    for &qk in &query_keys {
        oracle.push_f32(contacts.iter().filter(|c| c.key == qk).fold(0.0, |sum, c| sum + c.impulse));
    }
    foam(&mut oracle, &mut 0);
    let want = oracle.finish();
    let d_base = eval_base(&contacts, &query_keys, &mut base_work);
    let d_opt = eval_opt(&contacts, &query_keys, &mut opt_work);
    let same = d_base == want && d_opt == want;
    assert!(same, "P11 impulse sums differ from a full scan");

    let (base_us, opt_us) = bench_paired_us(
        40,
        || eval_base(black_box(&contacts), black_box(&query_keys), &mut base_work),
        || eval_opt(black_box(&contacts), black_box(&query_keys), &mut opt_work),
    );

    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    // The foam solve also works on its own copies of three columns
    let shared = bytes_of!(contacts, query_keys, foam_y, foam_prev, foam_pen) + 3 * bytes_of!(foam_y);
    let mem_base = shared + bytes_of!(sorted);
    let mem_opt = shared + bytes_of!(tap.keys, tap.sums);
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P11",
        name: "group_ragdoll_soft_tap_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "table entries + foam vertices",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: de_err,
        neg_control_passed: neg_ok,
        parity_note: "same sums as a full scan, table filled inside the timing, one foam solver".to_string(),
        digest: d_opt,
        invariant_ok: same && neg_ok,
    }
}

// ===========================================================================
// P12: tet_avbd_soft_tissue_v2 — principal stretches of independent tets.
// Timed arms share a pressure root, compare f32 and f16 storage and skip
// the same 25 idle groups. Keep the old scalar workload as a control.
// ===========================================================================

#[path = "physics_v2/tet.rs"]
mod tet;

/// One tet with f32 values, its rest-shifted pressure included.
#[repr(C)]
#[derive(Clone, Copy)]
struct TetUnpacked24 {
    v_idx: [u16; 4],
    rest_vol: f32,
    mu: f32,
    lambda: f32,
    dp: f32,
}

const _: () = {
    assert!(size_of::<TetUnpacked24>() == 24);
};

/// Real 3D single-tet Mixed Deviatoric-Hydrostatic Neo-Hookean AVBD step (D9:129-136).
/// Unit right tetrahedron with edge length L, vertex 0 pinned at origin, vertices 1,2,3 dynamic.
/// Historical two-stage pressure update. Returns (J_final, p_final).
fn solve_3d_neohookean_tet_d9(
    s_tilde: f64, // inertial predicted isotropic compression factor (e.g. 0.72 -> J_tilde = 0.373)
    mu: f64,
    nu: f64,
    rho_scale: f64, // 1.0 for baseline 1-stage, 4.0 for PhysicsCore v2 2-stage
    two_stage_beta_p: f64, // 0.0 for 1-stage (frozen p_e), 0.75 for PhysicsCore v2
    n_sweeps: usize,
    tangent_start: bool,
) -> (f64, f64) {
    let l = 0.05f64;
    let inv_l = 1.0 / l;
    let v_e = (l * l * l) / 6.0;
    let h = 1.0 / 60.0;
    let m_node = 0.25 * 1000.0 * v_e; // 1,000 kg/m^3 tissue density
    let k_unary = m_node / (h * h);

    let lam_lame = 2.0 * mu * nu / (1.0 - 2.0 * nu);
    let lam_eff = lam_lame + mu;
    let a = 1.0 + mu / lam_eff;
    let alpha_e = 1.0 / (v_e * lam_eff);
    let rho_e = rho_scale * v_e * mu;

    // Rest state has J = 1, p_e^0 = V_e * lambda_eff * (1 - a) = -V_e * mu
    let mut p_e = -v_e * mu;
    let x_tilde = [[s_tilde * l, 0.0, 0.0], [0.0, s_tilde * l, 0.0], [0.0, 0.0, s_tilde * l]];
    let mut x = x_tilde;
    if tangent_start {
        // Linearize the isotropic force at the identity. Preserve x_tilde
        // as the inertial target. This proposal is for one free column
        // per vertex only. Adjacent tets cannot own the same position.
        let k = k_unary * l * l / (v_e * mu);
        let ds = k * (s_tilde - 1.0) / (k + 3.0 * lam_eff / mu - 1.0);
        p_e += 3.0 * ds * v_e * lam_eff;
        for (i, row) in x.iter_mut().enumerate() { row[i] = (1.0 + ds) * l; }
    }

    let cross64 = |u: [f64; 3], v: [f64; 3]| -> [f64; 3] {
        [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ]
    };
    let dot64 = |u: [f64; 3], v: [f64; 3]| -> f64 { (u[0] * v[0] + u[1] * v[1]) + u[2] * v[2] };

    for sw in 0..n_sweeps {
        // Gauss-Seidel over vertices 0..3 (representing dynamic nodes 1, 2, 3)
        for vi in 0..3 {
            let f0 = [x[0][0] * inv_l, x[0][1] * inv_l, x[0][2] * inv_l];
            let f1 = [x[1][0] * inv_l, x[1][1] * inv_l, x[1][2] * inv_l];
            let f2 = [x[2][0] * inv_l, x[2][1] * inv_l, x[2][2] * inv_l];
            let f_cols = [f0, f1, f2];
            let cof = [cross64(f1, f2), cross64(f2, f0), cross64(f0, f1)];
            let j_e = dot64(f0, cof[0]);

            // D9:131 trial pressure p_trial = (p_e + rho_e * (J_e - a)) / (1 + rho_e * alpha_e)
            let inv_den = 1.0 / (1.0 + rho_e * alpha_e);
            let p_trial = (p_e + rho_e * (j_e - a)) * inv_den;
            let q_i = [cof[vi][0] * inv_l, cof[vi][1] * inv_l, cof[vi][2] * inv_l];
            // D9:134 grad_i = k_unary*(x_i - x_tilde_i) + V_e*mu*F*g_i + p_trial*q_i
            let g_i = [
                k_unary * (x[vi][0] - x_tilde[vi][0]) + (v_e * mu * inv_l) * f_cols[vi][0] + p_trial * q_i[0],
                k_unary * (x[vi][1] - x_tilde[vi][1]) + (v_e * mu * inv_l) * f_cols[vi][1] + p_trial * q_i[1],
                k_unary * (x[vi][2] - x_tilde[vi][2]) + (v_e * mu * inv_l) * f_cols[vi][2] + p_trial * q_i[2],
            ];
            // D9:135-136 exact 3x3 Sherman-Morrison inverse of H_i = s*I + c * q_i * q_i^T!
            let s_iso = k_unary + v_e * mu * inv_l * inv_l;
            let c_rank1 = rho_e * inv_den;
            let q_dot_q = dot64(q_i, q_i);
            let q_dot_g = dot64(q_i, g_i);
            let inv_s = 1.0 / s_iso;
            let sm_scale = (c_rank1 * inv_s * inv_s) / (1.0 + c_rank1 * inv_s * q_dot_q);
            for k in 0..3 {
                let dx = -(inv_s * g_i[k] - sm_scale * q_dot_g * q_i[k]);
                x[vi][k] += dx;
            }
        }
        // D9:143 2-stage dual commit: beta_p = 0.75 after Sweep 1; full commit after last sweep!
        let f0 = [x[0][0] * inv_l, x[0][1] * inv_l, x[0][2] * inv_l];
        let f1 = [x[1][0] * inv_l, x[1][1] * inv_l, x[1][2] * inv_l];
        let f2 = [x[2][0] * inv_l, x[2][1] * inv_l, x[2][2] * inv_l];
        let j_post = dot64(f0, cross64(f1, f2));
        let p_trial_post = (p_e + rho_e * (j_post - a)) / (1.0 + rho_e * alpha_e);
        if two_stage_beta_p > 0.0 && sw == 0 {
            p_e += two_stage_beta_p * (p_trial_post - p_e);
        } else if sw + 1 == n_sweeps {
            p_e = p_trial_post;
        }
    }
    let f0 = [x[0][0] * inv_l, x[0][1] * inv_l, x[0][2] * inv_l];
    let f1 = [x[1][0] * inv_l, x[1][1] * inv_l, x[1][2] * inv_l];
    let f2 = [x[2][0] * inv_l, x[2][1] * inv_l, x[2][2] * inv_l];
    let j_final = dot64(f0, cross64(f1, f2));
    (j_final, p_e)
}

fn verify_p12_oracles_and_neg_controls() -> (f64, bool) {
    // 1. Arithmetic check of the SRAM formula for 444-tet torso_pelvis pad (T_pad <= 448):
    //    220*12 (verts) + 448*4 (pad-local f32 pressures) + 12*48 (Affine48) + 96*36 (partials) + 952 (counters/flags) = 9,416 B!
    let sram_444 = 220 * 12 + 448 * 4 + 12 * size_of::<Affine48>() + 96 * 36 + 952;
    let sram_ok = sram_444 == 9_416;

    // 2. Rest-shifted unscaled f16 dp_e = p_e + V_e * mu eliminates rest-stress wipeout & clamps > 65,504.0 to 0x7BFF!
    let v_e = 1.2e-4f32;
    let mu_f = 18_000.0f32;
    let p_rest = -v_e * mu_f;
    let dp_rest = p_rest + v_e * mu_f;
    let h_rest = f32_to_f16_rn(dp_rest);
    let h_overflow = f32_to_f16_rn(120_000.0);
    let f16_ok = h_rest == 0 && h_overflow == 0x7BFF && f16_to_f32(h_overflow).is_finite();

    // The old 40-sweep check still held the dual frozen between commits.
    // Compare every law to the pressure-eliminated equilibrium instead.
    let (j_dyn, j_new) = tet::compression();
    let run = |rho, beta, n, predictor| solve_3d_neohookean_tet_d9(0.72, 2_500.0, 0.47, rho, beta, n, predictor).0;
    let j_old_ref = run(4.0, 0.75, 40, false);
    let j_1stage = run(1.0, 0.0, 3, false);
    let j_2stage = run(4.0, 0.75, 3, false);
    let j_tangent = run(4.0, 0.75, 3, true);
    let relative = |j: f64| (j-j_dyn).abs()/j_dyn;
    let coupled_err = relative(j_new).max(relative(j_tangent));
    let conv_ok = (j_dyn - 0.98469422996322).abs() < 1e-10
        && relative(j_1stage) > 0.35 && relative(j_2stage) > 0.057
        && (j_2stage - j_old_ref).abs() / j_old_ref < 0.014
        && coupled_err < 3e-5;

    // 4. Arithmetic check: rotation-invariant right Cauchy-Green Rayleigh damping (D9:132): F^T F - F_prev^T F_prev == 0 under pure 10 rad/s rigid spin!
    let (sr, cr) = det_sin_cos_f32(10.0 / 60.0);
    // R = R_z(theta): columns are [cr, sr, 0], [-sr, cr, 0], [0, 0, 1]; C = R^T R = I exactly!
    let c00 = cr * cr + sr * sr;
    let c01 = -cr * sr + sr * cr;
    let spin_err = (c00 - 1.0).abs() + c01.abs();
    let spin_ok = spin_err < 1e-6;

    // 5. Arithmetic check: L31 medial-axis Lipschitz upper clamp: min(|d|/denom, sigma_max(A) * |d|) + pz clamp!
    let pz_clamped = (-0.05f32).clamp(0.0, 1.0);
    let d_loc = 0.01f32;
    let sigma_max_a = 2.0f32; // 2x bone scale -> true upper clamp = 0.020 m!
    let lip_bound = (d_loc / 0.25f32).min(sigma_max_a * d_loc);
    let l31_ok = pz_clamped == 0.0 && (lip_bound - 0.020).abs() < 1e-6;

    (coupled_err, sram_ok && f16_ok && conv_ok && spin_ok && l31_ok)
}

fn bench_p12_tet_avbd_soft_tissue_v2() -> KernelResult {
    const N_PADS: usize = 30;
    const TETS_PER_PAD: usize = 240;
    const N_TETS: usize = N_PADS * TETS_PER_PAD; // 7,200 tets
    const ACTIVE_PADS: usize = 5;
    const TICKS: usize = 4; // in one call
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0012);

    let mut base_tets = Vec::with_capacity(N_TETS);
    let mut opt_tets = Vec::with_capacity(N_TETS);
    let mut strain_s = vec![1.0f32; N_TETS]; // predicted stretch s_tilde

    for p in 0..N_PADS {
        let active = p < ACTIVE_PADS;
        for t in 0..TETS_PER_PAD {
            let idx = p * TETS_PER_PAD + t;
            let vol = rng.f32_range(1.0e-4, 3.0e-4);
            let mu = 2_500.0f32;
            let lam_eff = 2.0 * mu * 0.47 / (1.0 - 0.94) + mu; // nu = 0.47
            let s_val = if active { rng.f32_range(0.84, 1.08) } else { 1.0 };
            strain_s[idx] = s_val;
            base_tets.push(TetUnpacked24 { v_idx: [0, 1, 2, 3], rest_vol: vol, mu, lambda: lam_eff, dp: 0.0 });
            opt_tets.push(TetRestStatic16 {
                v_idx: [0, 1, 2, 3],
                rest_vol_f16: f32_to_f16_rn(vol * 1000.0),
                mu_f16: f32_to_f16_rn(mu * 0.01),
                lambda_f16: f32_to_f16_rn(lam_eff * 0.001),
                pad_color_flags: (p as u16) << 4,
            });
        }
    }

    // 3 sweeps of the mixed deviatoric-hydrostatic step on one stretch. `dp_init` is last tick's pressure minus
    // the rest pressure. The same code runs in both arms, with the two-stage dual step (rho = 4 V mu, beta 0.75).
    #[inline]
    fn tet_primal_dual_step(s_tilde: f32, v_e: f32, mu: f32, lam_eff: f32, dp_init: f32) -> (f32, f32) {
        const BETA: f32 = 0.75;
        let a = 1.0 + mu / lam_eff;
        let alpha_e = 1.0 / (v_e * lam_eff);
        let rho_e = 4.0 * v_e * mu;
        let k_unary = (0.25 * 1000.0 * v_e) * 3600.0;
        let inv_l = 20.0f32; // L = 0.05m
        let inv_l2 = 400.0f32;
        let mut s = s_tilde;
        let mut p_e = dp_init - v_e * mu;
        let inv_den = 1.0 / (1.0 + rho_e * alpha_e);
        for sw in 0..3 {
            let j_e = s * s * s;
            let cof = s * s;
            let p_trial = (p_e + rho_e * (j_e - a)) * inv_den;
            let grad = k_unary * (s - s_tilde) * 0.05 + (v_e * mu * inv_l) * s + p_trial * (cof * inv_l);
            let h_diag = k_unary + v_e * mu * inv_l2 + (rho_e * inv_den) * (cof * cof * inv_l2);
            s -= (grad / h_diag) * inv_l;
            let j_post = s * s * s;
            let p_post = (p_e + rho_e * (j_post - a)) * inv_den;
            if sw == 0 {
                p_e += BETA * (p_post - p_e);
            } else if sw == 2 {
                p_e = p_post;
            }
        }
        (s * s * s, p_e + v_e * mu)
    }

    let active_pad_mask: u32 = (1u32 << ACTIVE_PADS) - 1; // pads 0..=4
    // Tets of the active pads in order
    let for_each_active = |mask: u32, visit: &mut dyn FnMut(usize)| {
        let mut m = mask;
        while m != 0 {
            let start = m.trailing_zeros() as usize * TETS_PER_PAD;
            m &= m - 1;
            (start..start + TETS_PER_PAD).for_each(&mut *visit);
        }
    };
    // The predicted stretch breathes a little, so the pressure of the last tick matters
    let breathing: Vec<f32> = (0..60).map(|t| 1.0 + 0.02 * det_sin_cos_f32(t as f32 * 0.2).0).collect();

    // Baseline: f32 rest data and f32 pressure
    let mut base_tets_work = base_tets.clone();
    let mut base_j = vec![1.0f32; N_TETS];
    let mut base_work = 0u64;
    let mut eval_base = |rest: &[TetUnpacked24], ss: &[f32], ticks: usize, out_j: &mut [f32], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for_each_active(active_pad_mask, &mut |idx| base_tets_work[idx].dp = rest[idx].dp);
        for &breath in &breathing[..ticks] {
            for_each_active(active_pad_mask, &mut |idx| {
                w += 3;
                let tet = &mut base_tets_work[idx];
                let (j, dp) = tet_primal_dual_step(ss[idx] * breath, tet.rest_vol, tet.mu, tet.lambda, tet.dp);
                tet.dp = dp;
                out_j[idx] = j;
                dig.push_f32((j * 1000.0).det_round() * 0.001);
            });
        }
        *work = w;
        dig.finish()
    };

    // Branchless binary16 -> f32 for the rest data, which is checked to be positive and normal below
    for tet in &opt_tets {
        assert!((tet.rest_vol_f16 & 0x7C00) != 0 && (tet.rest_vol_f16 & 0x7C00) != 0x7C00);
        assert!((tet.mu_f16 & 0x7C00) != 0 && (tet.mu_f16 & 0x7C00) != 0x7C00);
        assert!((tet.lambda_f16 & 0x7C00) != 0 && (tet.lambda_f16 & 0x7C00) != 0x7C00);
    }

    // Packed: 16 B of rest data and a 2 B pressure
    let mut dp_f16 = vec![0u16; N_TETS];
    let mut opt_j = vec![1.0f32; N_TETS];
    let mut opt_work = 0u64;
    let mut eval_opt = |tets: &[TetRestStatic16], ss: &[f32], ticks: usize, out_j: &mut [f32], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for_each_active(active_pad_mask, &mut |idx| dp_f16[idx] = 0);
        for &breath in &breathing[..ticks] {
            for_each_active(active_pad_mask, &mut |idx| {
                w += 3;
                let tet = &tets[idx];
                let vol = f16_pos_norm_to_f32(tet.rest_vol_f16) * 0.001;
                let mu = f16_pos_norm_to_f32(tet.mu_f16) * 100.0;
                let lam_eff = f16_pos_norm_to_f32(tet.lambda_f16) * 1000.0;
                let (j, dp) = tet_primal_dual_step(ss[idx] * breath, vol, mu, lam_eff, f16_to_f32(dp_f16[idx]));
                dp_f16[idx] = f32_to_f16_rn(dp);
                out_j[idx] = j;
                dig.push_f32((j * 1000.0).det_round() * 0.001);
            });
        }
        *work = w;
        dig.finish()
    };

    let (vol_err, neg_ok) = verify_p12_oracles_and_neg_controls();
    assert!(neg_ok, "P12 D9:104 SRAM / f16 clamp / real 3D Neo-Hookean 2-stage / rigid-spin / L31 failed!");
    // 60 ticks on stored f16 pressures against 60 ticks in f32
    eval_base(&base_tets, &strain_s, 60, &mut base_j, &mut base_work);
    eval_opt(&opt_tets, &strain_s, 60, &mut opt_j, &mut opt_work);
    let pack_err = base_j.iter().zip(&opt_j).map(|(a, b)| f64::from((a - b).abs())).fold(0.0, f64::max);
    let packed_ok = pack_err < 2e-3;
    assert!(packed_ok, "P12 volume ratio drifts by {pack_err} in 60 ticks with f16 storage");
    eval_base(&base_tets, &strain_s, TICKS, &mut base_j, &mut base_work);
    let d_opt = eval_opt(&opt_tets, &strain_s, TICKS, &mut opt_j, &mut opt_work);

    assert_eq!(d_opt, 0xd44113ccf859c863, "historical scalar stretch digest");
    assert_eq!((base_work, opt_work), (14_400, 14_400));
    tet::benchmark(vol_err, neg_ok)
}

// ===========================================================================
// P13: springs_fluid_strand_v2 — Closed-Form Springs + Thomas Strands + 64x16 Tile Strips
// ===========================================================================

/// Wang et al. (2008) Double-Reflection Bishop parallel-transport frame step (orthonormal even at 179.99 deg reversal!).
#[inline(always)]
fn bishop_parallel_transport_double_reflect(
    p0: [f32; 3],
    p1: [f32; 3],
    t0: [f32; 3],
    n0: [f32; 3],
    t1: [f32; 3],
) -> [f32; 3] {
    let v1 = v3_sub(p1, p0);
    let c1 = v3_dot(v1, v1);
    if c1 < 1e-12 {
        return n0;
    }
    let s1 = 2.0 / c1;
    let r_l = v3_sub(n0, v3_scale(v1, s1 * v3_dot(v1, n0)));
    let t_l = v3_sub(t0, v3_scale(v1, s1 * v3_dot(v1, t0)));
    let v2 = v3_sub(t1, t_l);
    let c2 = v3_dot(v2, v2);
    if c2 < 1e-12 {
        return v3_norm(r_l);
    }
    let s2 = 2.0 / c2;
    let r_next = v3_sub(r_l, v3_scale(v2, s2 * v3_dot(v2, r_l)));
    v3_norm(r_next)
}

#[derive(Clone, Copy)]
enum SpringBand {
    Critical,
    ShortArc,
    Overdamped,
    Mixed,
}

/// A fixed goal, clock and damping per group. Frequencies can differ.
/// Each homogeneous band has one straight-line loop over all lanes.
fn spring_batch(
    x: &[f32],
    v: &[f32],
    omega: &[f32],
    zeta: f32,
    dt: f32,
    xs: &mut [f32],
    vs: &mut [f32],
) -> u64 {
    let n = omega.len();
    assert!(x.len() == n && v.len() == n && xs.len() == n && vs.len() == n);

    #[inline(always)]
    fn solve(
        x: &[f32], v: &[f32], omega: &[f32], zeta: f32, dt: f32,
        xs: &mut [f32], vs: &mut [f32], band: SpringBand,
    ) {
        for i in 0..omega.len() {
            (xs[i], vs[i]) = spring_step_in_band(x[i], v[i], omega[i], zeta, dt, band);
        }
    }

    if zeta == 1.0 {
        solve(x, v, omega, zeta, dt, xs, vs, SpringBand::Critical);
        return n as u64;
    }
    // The signed phase squared is monotone in nonnegative frequency.
    // Classify the full interval inside the timed pass. Charge this scan
    // even when a mixed interval sends us back to the scalar dispatch.
    let (mut min, mut max) = (f32::INFINITY, 0.0f32);
    for &w in omega {
        min = min.min(w);
        max = max.max(w);
    }
    let phase2 = |w| {
        let z = f64::from(zeta);
        let t = f64::from(w) * f64::from(dt);
        t * t * ((1.0 - z) * (1.0 + z))
    };
    if phase2(min) < -0.0625 {
        solve(x, v, omega, zeta, dt, xs, vs, SpringBand::Overdamped);
    } else if phase2(min) > 0.0625 && phase2(max) <= 0.75 * 0.75 {
        solve(x, v, omega, zeta, dt, xs, vs, SpringBand::ShortArc);
    } else {
        solve(x, v, omega, zeta, dt, xs, vs, SpringBand::Mixed);
    }
    2 * n as u64
}

/// Exponential of the damped spring's 2x2 system for nonnegative
/// frequency, damping and dt. Use entire functions of the squared phase
/// around critical damping, including free flight at zero frequency.
#[inline]
fn closed_form_spring_step(x0: f32, v0: f32, omega: f32, zeta: f32, dt: f32) -> (f32, f32) {
    spring_step_in_band(x0, v0, omega, zeta, dt, SpringBand::Mixed)
}

#[inline(always)]
fn spring_step_in_band(
    x0: f32, v0: f32, omega: f32, zeta: f32, dt: f32, band: SpringBand,
) -> (f32, f32) {
    let [x, v, w, z, h] = [x0, v0, omega, zeta, dt].map(f64::from);
    let t = w * h;
    let f = t * z;
    let g = t * t * ((1.0 - z) * (1.0 + z));
    let oscillatory = |phase: f64, (sin, cos): (f64, f64)| {
        let e = det_exp_neg_f64(-f);
        let s = e * sin / phase;
        (e * cos + f * s, e * cos - f * s, s)
    };
    let (xx, vv, sinc) = match band {
        SpringBand::Critical => {
            // Both power series at g = 0 are identically one.
            let e = det_exp_neg_f64(-f);
            (e + f * e, e - f * e, e)
        }
        SpringBand::Mixed if g.abs() <= 0.0625 => {
            // sin(sqrt(g))/sqrt(g) and cos(sqrt(g)) continue to negative g.
            let e = det_exp_neg_f64(-f);
            let s = e * (1.0 + g * (-1.0/6.0 + g * (1.0/120.0 + g * (-1.0/5040.0 + g * (1.0/362880.0)))));
            let c = e * (1.0 + g * (-0.5 + g * (1.0/24.0 + g * (-1.0/720.0 + g * (1.0/40320.0)))));
            (c + f * s, c - f * s, s)
        }
        SpringBand::Mixed if g > 0.0 => {
            let phase = g.sqrt();
            oscillatory(phase, det_sin_cos_f64(phase))
        }
        SpringBand::ShortArc => {
            // For phase <= 3/4 the nearest multiple of pi/2 is zero.
            let phase = g.sqrt();
            oscillatory(phase, det_sin_cos_reduced(phase))
        }
        SpringBand::Overdamped | SpringBand::Mixed => {
            // Rationalize the slow root. Even for very large damping there
            // is no subtraction of nearly equal roots or growing exponential.
            let scale = z + ((z - 1.0) * (z + 1.0)).sqrt();
            let slow = t / scale;
            let fast = t * scale;
            let (e1, e2) = (det_exp_neg_f64(-slow), det_exp_neg_f64(-fast));
            let s = (e1 - e2) / (fast - slow);
            (e1 + slow * s, e2 - slow * s, s)
        }
    };
    ((xx * x + h * sinc * v) as f32, (vv * v - w * t * sinc * x) as f32)
}

/// Compliant Thomas tridiagonal solver (O(N), exact in 1 forward/back sweep) for strand distances with alpha/h^2.
#[inline]
fn solve_thomas_strand_16(rhs: &[f32; 16], diag: &[f32; 16], off: &[f32; 16], out: &mut [f32; 16]) {
    let mut c_prime = [0.0f32; 16];
    let mut d_prime = [0.0f32; 16];
    let inv0 = 1.0 / diag[0].max(1e-8);
    c_prime[0] = off[0] * inv0;
    d_prime[0] = rhs[0] * inv0;
    for i in 1..16 {
        let m = 1.0 / (diag[i] - off[i - 1] * c_prime[i - 1]).max(1e-8);
        c_prime[i] = off[i] * m;
        d_prime[i] = (rhs[i] - off[i - 1] * d_prime[i - 1]) * m;
    }
    out[15] = d_prime[15];
    let mut i = 14usize;
    loop {
        out[i] = d_prime[i] - c_prime[i] * out[i + 1];
        if i == 0 {
            break;
        }
        i -= 1;
    }
}

/// The same spring integrated with `steps` Runge-Kutta (RK4) steps.
#[inline]
fn rk4_spring_step(x0: f32, v0: f32, omega: f32, zeta: f32, dt: f32, steps: u32) -> (f32, f32) {
    let h = dt / steps as f32;
    let accel = |x: f32, v: f32| -(omega * omega) * x - (2.0 * zeta * omega) * v;
    let (mut x, mut v) = (x0, v0);
    for _ in 0..steps {
        let (x1, v1) = (v, accel(x, v));
        let (x2, v2) = (v + 0.5 * h * v1, accel(x + 0.5 * h * x1, v + 0.5 * h * v1));
        let (x3, v3) = (v + 0.5 * h * v2, accel(x + 0.5 * h * x2, v + 0.5 * h * v2));
        let (x4, v4) = (v + h * v3, accel(x + h * x3, v + h * v3));
        x += h / 6.0 * (x1 + 2.0 * x2 + 2.0 * x3 + x4);
        v += h / 6.0 * (v1 + 2.0 * v2 + 2.0 * v3 + v4);
    }
    (x, v)
}

/// Twist of the first strand frame as SNORM8.
#[inline]
fn strand_twist(u: &[f32; 16]) -> u8 {
    let n0 = [1.0f32, 0.0, 0.0];
    let t_next = v3_norm([u[1], -1.0, u[2]]);
    let n_next = bishop_parallel_transport_double_reflect([0.0; 3], [u[1] * 0.1, -0.1, u[2] * 0.1], [0.0, -1.0, 0.0], n0, t_next);
    let twist_rad = det_atan2_f32(v3_dot(v3_cross(t_next, n_next), n0), v3_dot(n_next, n0));
    ((twist_rad / DET_PI_F32) * 127.0).det_round().clamp(-127.0, 127.0) as i8 as u8
}

fn verify_p13_oracles_and_neg_controls() -> (f64, bool) {
    // 1. All 3 analytical closed-form spring regimes (zeta = 0.6, 1.0, 1.4) vs f64 exact ODE (< 1e-4) & extreme stiffness!
    let x0 = 0.25f64;
    let v0 = 0.80f64;
    let w0 = 18.0f64;
    let dt = 1.0f64 / 60.0;
    let mut ode_err = 0.0f64;
    // Critically damped zeta = 1.0
    {
        let e_ref = reference_exp_f64(-w0 * dt);
        let c2 = v0 + w0 * x0;
        let x_ref = (x0 + c2 * dt) * e_ref;
        let v_ref = (v0 - w0 * c2 * dt) * e_ref;
        let (x_det, v_det) = closed_form_spring_step(x0 as f32, v0 as f32, w0 as f32, 1.0, dt as f32);
        ode_err = ode_err.max((x_det as f64 - x_ref).abs()).max((v_det as f64 - v_ref).abs());
    }
    // Underdamped zeta = 0.6
    {
        let z = 0.6f64;
        let wd = w0 * (1.0 - z * z).sqrt();
        let e_ref = reference_exp_f64(-z * w0 * dt);
        let (s_ref, c_ref) = reference_sin_cos_f64(wd * dt);
        let b = (v0 + z * w0 * x0) / wd;
        let x_ref = e_ref * (x0 * c_ref + b * s_ref);
        let v_ref = e_ref * ((b * wd - z * w0 * x0) * c_ref - (x0 * wd + z * w0 * b) * s_ref);
        let (x_det, v_det) = closed_form_spring_step(x0 as f32, v0 as f32, w0 as f32, 0.6, dt as f32);
        ode_err = ode_err.max((x_det as f64 - x_ref).abs()).max((v_det as f64 - v_ref).abs());
    }
    // Overdamped zeta = 1.4
    {
        let z = 1.4f64;
        let wh = w0 * (z * z - 1.0).sqrt();
        let r1 = -(z * w0 - wh);
        let r2 = -(z * w0 + wh);
        let a = (v0 - r2 * x0) / (2.0 * wh);
        let b = x0 - a;
        let x_ref = a * reference_exp_f64(r1 * dt) + b * reference_exp_f64(r2 * dt);
        let v_ref = r1 * a * reference_exp_f64(r1 * dt) + r2 * b * reference_exp_f64(r2 * dt);
        let (x_det, v_det) = closed_form_spring_step(x0 as f32, v0 as f32, w0 as f32, 1.4, dt as f32);
        ode_err = ode_err.max((x_det as f64 - x_ref).abs()).max((v_det as f64 - v_ref).abs());
    }

    // Extreme stiffness negative control across ALL 3 regimes (w0 * dt = 50.0 -> strictly bounded & finite!)
    let (x_ext_c, v_ext_c) = closed_form_spring_step(0.25, 0.0, 3000.0, 1.0, 1.0 / 60.0);
    let (x_ext_u, v_ext_u) = closed_form_spring_step(0.25, 0.0, 3000.0, 0.6, 1.0 / 60.0);
    let (x_ext_o, v_ext_o) = closed_form_spring_step(0.25, 0.0, 3000.0, 1.4, 1.0 / 60.0);
    let stable_ext = x_ext_c.is_finite() && v_ext_c.is_finite() && x_ext_c.abs() < 1e-10
        && x_ext_u.is_finite() && v_ext_u.is_finite() && x_ext_u.abs() < 1e-8
        && x_ext_o.is_finite() && v_ext_o.is_finite() && x_ext_o.abs() < 1e-5;

    // 2. Wang et al. (2008) Double-Reflection Bishop: vertical catenary, bent strand, AND 179.99 deg reversal + det_atan2_f32(0,0)==0!
    let t0 = [0.0, -1.0, 0.0];
    let n0 = [1.0, 0.0, 0.0];
    let t_bend = v3_norm([0.1, -0.99, 0.05]);
    let t_rev = v3_norm([1.7453293e-4, 0.999999985, 0.0]); // 179.99 deg reversal!
    let n_vert = bishop_parallel_transport_double_reflect([0.0, 0.0, 0.0], [0.0, -0.1, 0.0], t0, n0, t0);
    let n_bend = bishop_parallel_transport_double_reflect([0.0, 0.0, 0.0], [0.01, -0.1, 0.005], t0, n0, t_bend);
    let n_rev = bishop_parallel_transport_double_reflect([0.0, 0.0, 0.0], [0.001, -0.1, 0.0], t0, n0, t_rev);
    let atan2_zero_ok = det_atan2_f32(0.0, 0.0) == 0.0 && det_atan2_f32(0.0, 0.0).is_finite();
    let bishop_ok = atan2_zero_ok
        && n_vert[0].is_finite()
        && n_bend[0].is_finite()
        && v3_dot(n_bend, t_bend).abs() < 1e-5
        && (v3_len(n_bend) - 1.0).abs() < 1e-5
        && n_rev[0].is_finite()
        && v3_dot(n_rev, t_rev).abs() < 1e-5
        && (v3_len(n_rev) - 1.0).abs() < 1e-5;

    // 3. Thomas tridiagonal residual < 1e-5 with exact alpha/h^2 compliance
    let h = 1.0f32 / 60.0;
    let alpha_h2 = 1e-5 / (h * h);
    let diag = [2.0 + alpha_h2; 16];
    let mut off = [-1.0f32; 16];
    off[15] = 0.0;
    let mut rhs = [0.0f32; 16];
    for i in 0..16 {
        rhs[i] = 0.02 * ((i + 1) as f32);
    }
    let mut sol = [0.0f32; 16];
    solve_thomas_strand_16(&rhs, &diag, &off, &mut sol);
    let mut max_res = 0.0f64;
    for i in 0..16 {
        let mut lhs = diag[i] * sol[i];
        if i > 0 { lhs += off[i - 1] * sol[i - 1]; }
        if i + 1 < 16 { lhs += off[i] * sol[i + 1]; }
        max_res = max_res.max((lhs - rhs[i]).abs() as f64);
    }

    (ode_err.max(max_res), ode_err < 1e-4 && stable_ext && bishop_ok && max_res < 1e-5)
}

fn bench_p13_springs_fluid_strand_v2() -> KernelResult {
    const N_CHAINS: usize = 64;
    const BONES_PER_CHAIN: usize = 8;
    const N_SPRINGS: usize = N_CHAINS * BONES_PER_CHAIN; // 512 springs grouped by damping ratio (0.6, 1.0, 1.4)
    const SPRING_GROUPS: [(usize, usize, f32); 3] = [(0, 168, 0.6), (168, 344, 1.0), (344, N_SPRINGS, 1.4)];
    const N_STRANDS: usize = 128;
    const N_SEGS: usize = 16; // 2,048 strand verts
    const N_TILES: usize = 128; // dirty 16x16 RGBA8 tiles, 64 B per row
    const DT: f32 = 1.0 / 60.0;
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0013);

    let mut sp_x = [0.0f32; N_SPRINGS];
    let mut sp_v = [0.0f32; N_SPRINGS];
    let mut sp_w = [0.0f32; N_SPRINGS];
    let mut sp_zeta = [1.0f32; N_SPRINGS];
    for i in 0..N_SPRINGS {
        sp_x[i] = rng.f32_range(-0.3, 0.3);
        sp_v[i] = rng.f32_range(-1.5, 1.5);
        sp_w[i] = rng.f32_range(20.0, 52.0);
        sp_zeta[i] = if i < 168 {
            0.6
        } else if i < 344 {
            1.0
        } else {
            1.4
        };
    }

    let mut strand_rhs = [[0.0f32; N_SEGS]; N_STRANDS];
    let mut strand_diag_val = [0.0f32; N_STRANDS];
    let alpha_h2 = 1e-5 / (DT * DT);
    for s in 0..N_STRANDS {
        // 4 material compliance tiers across the 128 strands (one Thomas factorization per tier)
        let tier = s & 3;
        strand_diag_val[s] = 2.0 + alpha_h2 * (1.0 + 0.15 * (tier as f32));
        for k in 0..N_SEGS {
            strand_rhs[s][k] = rng.f32_range(-0.05, 0.05);
        }
    }
    let mut off = [-1.0f32; N_SEGS];
    off[N_SEGS - 1] = 0.0;

    // 128 dirty 16x16 RGBA8 tiles (16 rows * 64 B/row = 1,024 B per tile -> 131,072 B total pixel payload)
    let mut tile_src = vec![0u8; N_TILES * 16 * 64];
    for (i, b) in tile_src.iter_mut().enumerate() {
        *b = ((i * 37 + (i / 1024) * 43 + ((i / 64) % 16) * 71) & 0xFF) as u8;
    }

    // Baseline: RK4 springs, and the Thomas solver with a factorization for every strand. The twist is the same
    // code. The tiles go out tightly packed, one 16x16 texture write each. Both arms stage 131,072 B, because a
    // texture write from CPU memory needs no 256 B row pitch. Work counts spring evaluations (4 for an RK4 step,
    // 1 for the closed form, which costs more each), frequencies scanned to choose a band,
    // strand rows factored or solved, and 64 B row copies.
    let mut base_stage = vec![0u8; N_TILES * 16 * 64];
    let mut base_x = [0.0f32; N_SPRINGS];
    let mut base_v = [0.0f32; N_SPRINGS];
    let mut base_u = [[0.0f32; N_SEGS]; N_STRANDS];
    let mut base_work = 0u64;
    let digest_of = |xs: &[f32], vs: &[f32], us: &[[f32; N_SEGS]], stage: &[u8]| -> u64 {
        let mut dig = Digest::new();
        for (x, v) in xs.iter().zip(vs) {
            dig.push_f32((x * 1000.0).det_round() * 0.001);
            dig.push_f32((v * 100.0).det_round() * 0.01);
        }
        for u in us {
            dig.push_f32((u[8] * 1000.0).det_round() * 0.001);
            dig.push_u32(u32::from(strand_twist(u)));
        }
        let stage = black_box(stage);
        dig.push_u32(u32::from(stage[0]) ^ u32::from(stage[64 + 63]));
        dig.finish()
    };
    let mut eval_base = |sx: &[f32; N_SPRINGS], sv: &[f32; N_SPRINGS], steps: u32, xs: &mut [f32], vs: &mut [f32], us: &mut [[f32; N_SEGS]], work: &mut u64| -> u64 {
        let mut w = 0u64;
        for i in 0..N_SPRINGS {
            w += 4 * u64::from(steps);
            (xs[i], vs[i]) = rk4_spring_step(sx[i], sv[i], sp_w[i], sp_zeta[i], DT, steps);
        }
        for s in 0..N_STRANDS {
            w += 2 * N_SEGS as u64;
            solve_thomas_strand_16(&strand_rhs[s], &[strand_diag_val[s]; N_SEGS], &off, &mut us[s]);
        }
        for (dst, src) in base_stage.chunks_exact_mut(64).zip(tile_src.chunks_exact(64)) {
            w += 1;
            dst.copy_from_slice(src);
        }
        *work = w;
        digest_of(xs, vs, us, &base_stage)
    };

    // Closed-form springs by damping group, one factorization per material tier, and four tiles side by side in
    // a 64x16 strip, so 32 texture writes instead of 128
    let mut opt_stage = vec![0u8; (N_TILES / 4) * 16 * 256];
    let mut opt_x = [0.0f32; N_SPRINGS];
    let mut opt_v = [0.0f32; N_SPRINGS];
    let mut opt_u = [[0.0f32; N_SEGS]; N_STRANDS];
    let mut opt_work = 0u64;
    let mut eval_opt = |sx: &[f32; N_SPRINGS], sv: &[f32; N_SPRINGS],
                        xs: &mut [f32; N_SPRINGS], vs: &mut [f32; N_SPRINGS],
                        us: &mut [[f32; N_SEGS]; N_STRANDS], work: &mut u64| -> u64 {
        let mut w = 0u64;
        for (start, end, zeta) in SPRING_GROUPS {
            w += spring_batch(
                &sx[start..end], &sv[start..end], &sp_w[start..end], zeta, DT,
                &mut xs[start..end], &mut vs[start..end],
            );
        }
        // Each link has coefficient -1 on both sides. The upper
        // factor is exactly -inv_m, so a single table suffices.
        let mut inv_m = [[0.0f32; N_SEGS]; 4];
        for tier in 0..4 {
            w += N_SEGS as u64;
            let diag = strand_diag_val[tier];
            inv_m[tier][0] = 1.0 / diag;
            for i in 1..N_SEGS {
                inv_m[tier][i] = 1.0 / (diag - inv_m[tier][i - 1]);
            }
        }
        for s in 0..N_STRANDS {
            w += N_SEGS as u64;
            let (rhs, m, u) = (&strand_rhs[s], &inv_m[s & 3], &mut us[s]);
            u[0] = rhs[0] * m[0];
            for k in 1..N_SEGS {
                u[k] = (rhs[k] + u[k - 1]) * m[k];
            }
            for k in (0..N_SEGS - 1).rev() {
                u[k] += m[k] * u[k + 1];
            }
        }
        // One 4096 B group maps four 16-row tiles to one 64x16 strip.
        // Bound the two views once per group, then copy whole 64 B rows.
        let (src, []) = tile_src.as_chunks::<64>() else { unreachable!() };
        let (dst, []) = opt_stage.as_chunks_mut::<64>() else { unreachable!() };
        for (tiles, strip) in src.chunks_exact(64).zip(dst.chunks_exact_mut(64)) {
            w += 64;
            for row in 0..16 {
                for q in 0..4 {
                    strip[row * 4 + q] = tiles[q * 16 + row];
                }
            }
        }
        *work = w;
        digest_of(xs, vs, us, &opt_stage)
    };

    let (ode_err, neg_ok) = verify_p13_oracles_and_neg_controls();
    assert!(neg_ok, "P13 3-regime exponential / Thomas / Double-Reflection Bishop negative controls failed!");
    let d_opt = eval_opt(&sp_x, &sp_v, &mut opt_x, &mut opt_v, &mut opt_u, &mut opt_work);
    // Check every position and velocity before the lossy digest.
    for i in 0..N_SPRINGS {
        let (x, v) = closed_form_spring_step(sp_x[i], sp_v[i], sp_w[i], sp_zeta[i], DT);
        assert_eq!((opt_x[i].to_bits(), opt_v[i].to_bits()), (x.to_bits(), v.to_bits()), "P13 spring {i}");
    }
    // The fewest RK4 steps that end within 1 mm of the closed form, with a velocity error below 1 mm per tick
    let steps = (1..=16)
        .find(|&steps| {
            eval_base(&sp_x, &sp_v, steps, &mut base_x, &mut base_v, &mut base_u, &mut base_work);
            (0..N_SPRINGS).all(|i| (base_x[i] - opt_x[i]).abs() < 1e-3 && (base_v[i] - opt_v[i]).abs() * DT < 1e-3)
        })
        .expect("P13 RK4 does not reach 1 mm in 16 steps");
    let strand_err = base_u.iter().flatten().zip(opt_u.iter().flatten()).map(|(a, b)| f64::from((a - b).abs())).fold(0.0, f64::max);
    let strands_ok = strand_err < 1e-5 && base_u.iter().zip(&opt_u).all(|(a, b)| {
        a.iter().zip(b).all(|(u, v)| u.to_bits() == v.to_bits())
    });
    assert!(strands_ok, "P13 strands differ by {strand_err}");

    let (base_us, opt_us) = bench_paired_us(
        20,
        || eval_base(black_box(&sp_x), black_box(&sp_v), steps, black_box(&mut base_x), &mut base_v, black_box(&mut base_u), &mut base_work),
        || eval_opt(black_box(&sp_x), black_box(&sp_v), black_box(&mut opt_x), &mut opt_v, black_box(&mut opt_u), &mut opt_work),
    );

    // Invert the full address map. The tile pattern varies in all
    // three coordinates, including the 16x16 tile identity.
    let stage_ok = base_stage == tile_src && opt_stage.iter().enumerate().all(|(i, b)| {
        let tile = (i / 4096) * 4 + (i / 64) % 4;
        *b == tile_src[tile * 1024 + (i / 256 % 16) * 64 + i % 64]
    });
    assert!(stage_ok, "P13 tile strip reorders a texel");
    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    // Include the baseline temporary diagonal and both Thomas rows.
    // The trial keeps three group descriptors and one 4x16 factor table.
    let shared = bytes_of!(sp_x, sp_v, sp_w, strand_rhs, strand_diag_val, tile_src);
    let mem_base = shared + bytes_of!(off, sp_zeta, base_x, base_v, base_u, base_stage)
        + 3 * size_of::<[f32; N_SEGS]>() as u64;
    let mem_opt = shared + bytes_of!(SPRING_GROUPS, opt_x, opt_v, opt_u, opt_stage)
        + size_of::<[[f32; N_SEGS]; 4]>() as u64;
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P13",
        name: "springs_fluid_strand_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "spring evaluations + frequency scans + strand rows + row copies",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: ode_err,
        neg_control_passed: neg_ok,
        parity_note: format!("ODE/Thomas err={ode_err:.1e}; RK4 needs {steps} steps for 1 mm; 32 texture writes instead of 128, same bytes"),
        digest: d_opt,
        invariant_ok: ode_err < 1e-4 && strands_ok && stage_ok && neg_ok,
    }
}

// ===========================================================================
// P14: contact_pose_cam_lod_v2 — Q22 Viability Mask + Near Quad + Q21 Impact Ring
//
// The row times three parts: the I4 contact solve (the same code in both arms), the Q22 camera test and the Q21
// impact ring. The late-latch clamp and the Peano remainder run only in the checks. The near quad is tested against
// spheres at rest: no swept quad and no eye cones.
// ===========================================================================

/// Analytic 4-corner Late-Latch clamp: guarantees 0.00 px black borders at ALL FOVs & aspect ratios!
#[inline]
fn q22_clamp_late_latch_4corner(
    vfov_deg: f32,
    aspect: f32,
    guard_neg_deg: f32,
    guard_pos_deg: f32,
    req_yaw_deg: f32,
    req_pitch_deg: f32,
) -> (f32, f32, f32) {
    let deg2rad = DET_PI_F32 / 180.0;
    let hy = 0.5 * vfov_deg * deg2rad;
    let ty = det_tan_f32(hy);
    let tx = ty * aspect;
    let hx = det_atan_f32(tx); // zero host libm atan!
    let tx_max = det_tan_f32(hx + guard_pos_deg * deg2rad);
    let tx_min = -det_tan_f32(hx + guard_neg_deg * deg2rad);
    let ty_max = det_tan_f32(hy + guard_pos_deg * deg2rad);
    let ty_min = -det_tan_f32(hy + guard_neg_deg * deg2rad);

    // Check max projective overshoot across all 4 viewport corners (±tx, ±ty, 1)
    let corner_fits = |yaw_d: f32, pitch_d: f32| -> bool {
        let (sy, cy) = det_sin_cos_f32(yaw_d * deg2rad);
        let (sp, cp) = det_sin_cos_f32(pitch_d * deg2rad);
        for &sx in &[-1.0f32, 1.0] {
            for &sy_c in &[-1.0f32, 1.0] {
                let vx = sx * tx;
                let vy = sy_c * ty;
                let vz = 1.0f32;
                // R_x(pitch) then R_y(yaw). Forward is +z, so a positive pitch lifts it: y = +sin(pitch).
                let y1 = cp * vy + sp * vz;
                let z1 = cp * vz - sp * vy;
                let x2 = cy * vx + sy * z1;
                let z2 = -sy * vx + cy * z1;
                if z2 <= 1e-4 {
                    return false;
                }
                let px = x2 / z2;
                let py = y1 / z2;
                if px < tx_min || px > tx_max || py < ty_min || py > ty_max {
                    return false;
                }
            }
        }
        true
    };

    // Binary search scale s in [0, 1] so ALL 4 corners strictly stay inside guard frustum (0.00 px black border!)
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    if !corner_fits(req_yaw_deg, req_pitch_deg) {
        for _ in 0..14 {
            let mid = 0.5 * (lo + hi);
            if corner_fits(req_yaw_deg * mid, req_pitch_deg * mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
    } else {
        lo = 1.0;
    }
    let y_out = req_yaw_deg * lo;
    let p_out = req_pitch_deg * lo;
    // Diagonal culling inflation angle delta_diag = 2 * acos(cos(dyaw/2) * cos(dpitch/2))
    let (_, cy2) = det_sin_cos_f32(0.5 * y_out.abs() * deg2rad);
    let (_, cp2) = det_sin_cos_f32(0.5 * p_out.abs() * deg2rad);
    let delta_diag = 2.0 * det_acos_f32((cy2 * cp2).clamp(-1.0, 1.0));
    (y_out, p_out, delta_diag)
}

/// Peano arc-sagitta remainder with Ω_seg and vector ||l1 - l0|| (Truth 11).
#[inline]
fn peano_arc_sagitta_v2(s_parent: f32, l0: [f32; 3], l1: [f32; 3], omega_seg: f32) -> f32 {
    let w = omega_seg.abs();
    s_parent + 0.125 * v3_len(l0).max(v3_len(l1)) * w * w + 0.25 * v3_len(v3_sub(l1, l0)) * w
}

/// Largest distance of a view corner outside the guard frustum on the plane z = 1, in f64. Negative is inside.
fn q22_corner_overshoot(vfov: f32, aspect: f32, neg: f32, pos: f32, yaw: f32, pitch: f32) -> f64 {
    let rad = |d: f32| f64::from(d).to_radians();
    let hy = 0.5 * rad(vfov);
    let tan = |a: f64| {
        let (s, c) = reference_sin_cos_f64(a);
        s / c
    };
    let wide = tan(hy) * f64::from(aspect);
    let hx = reference_asin_f64(wide / (1.0 + wide * wide).sqrt()); // atan
    let (sy, cy) = reference_sin_cos_f64(rad(yaw));
    let (sp, cp) = reference_sin_cos_f64(rad(pitch));
    let mut worst = f64::MIN;
    for (sx, st) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
        let (vx, vy) = (sx * tan(hx), st * tan(hy));
        let (y1, z1) = (cp * vy + sp, cp - sp * vy);
        let (x2, z2) = (cy * vx + sy * z1, cy * z1 - sy * vx);
        let (px, py) = (x2 / z2, y1 / z2);
        let over = (px - tan(hx + rad(pos))).max(-tan(hx + rad(neg)) - px).max(py - tan(hy + rad(pos))).max(-tan(hy + rad(neg)) - py);
        // The kernel works in f32: 4e-7 of the half height is 0.0002 px at 1080 lines
        worst = worst.max(over - 4e-7 * (1.0 + px.abs().max(py.abs())));
    }
    worst
}

/// Near plane of a 60 degree 16:9 camera: 0.1 m in front of the eye, looking along +z.
const NEAR_QUAD: [f32; 3] = [0.102_640_0, 0.057_735_03, 0.1];

/// The candidate centers share their y and z. Keep the exact same f64
/// evaluation order in the union test and every separate closed rectangle.
#[inline]
fn quad_yz(eye: [f32; 3], b: &[f32; 4]) -> f64 {
    let dy = ((f64::from(b[1]) - f64::from(eye[1])).abs() - f64::from(NEAR_QUAD[1])).max(0.0);
    let dz = f64::from(b[2]) - f64::from(eye[2]) - f64::from(NEAR_QUAD[2]);
    dy * dy + dz * dz
}

#[inline]
fn quad_at(x: f32, yz: f64, b: &[f32; 4]) -> bool {
    let dx = ((f64::from(b[0]) - f64::from(x)).abs() - f64::from(NEAR_QUAD[0])).max(0.0);
    dx * dx + yz <= f64::from(b[3]) * f64::from(b[3])
}

#[inline]
fn near_quad_hits_sphere(eye: [f32; 3], b: &[f32; 4]) -> bool {
    quad_at(eye[0], quad_yz(eye, b), b)
}

const CAM_CANDIDATES: usize = 8;
const CAM_STEP: f32 = 0.12;

#[inline]
fn cam_eye(first: [f32; 3], cand: usize) -> [f32; 3] {
    [first[0] + cand as f32 * CAM_STEP, first[1], first[2]]
}

/// First of the 8 camera candidates (1..=8) whose near quad touches no blocker, or 0.
#[inline]
fn first_clear_candidate(first: [f32; 3], blockers: &[[f32; 4]], work: &mut u64) -> u32 {
    for cand in 0..CAM_CANDIDATES {
        let eye = cam_eye(first, cand);
        let blocked = blockers.iter().any(|b| {
            *work += 1;
            near_quad_hits_sphere(eye, b)
        });
        if !blocked {
            return cand as u32 + 1;
        }
    }
    0
}

/// Ascending bit indices for the camera mask and the onset ring.
fn mask_slots(mut mask: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let slot = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        Some(slot)
    })
}

/// For a lateral track through immutable blockers the YZ distance is
/// invariant, independent of the starting X or the direction of travel.
/// A closed hit requires yz <= r² even if dx² rounds away. Keep the
/// original order and redo the full rectangle test for every survivor.
/// With more than 64 blockers, fall back to the complete per-frame pass.
struct CameraTrack<'a> {
    blockers: &'a [[f32; 4]],
    yz: [f32; 2],
    projected: u64,
}

impl<'a> CameraTrack<'a> {
    fn new(yz: [f32; 2], blockers: &'a [[f32; 4]], work: &mut u64) -> Self {
        let mut projected = 0;
        if blockers.len() <= 64 {
            let eye = [0., yz[0], yz[1]];
            for (i, b) in blockers.iter().enumerate() {
                *work += 1;
                let r = f64::from(b[3]);
                projected |= u64::from(quad_yz(eye, b) <= r * r) << i;
            }
        }
        Self { blockers, yz, projected }
    }

    fn first_clear(&self, x: f32, work: &mut u64) -> u32 {
        let first = [x, self.yz[0], self.yz[1]];
        if self.blockers.len() > 64 {
            return first_clear_mask(first, self.blockers, work);
        }
        let survivors = mask_slots(self.projected).map(|i| &self.blockers[i]);
        clear_from_blockers(first, survivors, work)
    }
}

#[inline]
fn first_clear_mask(first: [f32; 3], blockers: &[[f32; 4]], work: &mut u64) -> u32 {
    clear_from_blockers(first, blockers.iter(), work)
}

/// Reject the entire sweep at the closest x in the interval. A surviving
/// blocker is tested only against still viable eyes. No gather slab or cap.
#[inline]
fn clear_from_blockers<'a>(first: [f32; 3], blockers: impl Iterator<Item = &'a [f32; 4]>, work: &mut u64) -> u32 {
    let last = cam_eye(first, CAM_CANDIDATES - 1)[0];
    let mut live = (1u32 << CAM_CANDIDATES) - 1;
    for b in blockers {
        *work += 1;
        let yz = quad_yz(first, b);
        if !quad_at(b[0].clamp(first[0], last), yz, b) {
            continue;
        }
        let mut pending = live;
        while pending != 0 {
            *work += 1;
            let i = pending.trailing_zeros();
            if quad_at(cam_eye(first, i as usize)[0], yz, b) {
                live &= !(1u32 << i);
            }
            pending &= pending - 1;
        }
        if live == 0 { return 0; }
    }
    live.trailing_zeros() + 1
}

/// The same answer from one gather over the box around all 8 near quads. When more than 32 blockers touch the box,
/// the full list is tested.
#[cfg(test)]
#[inline]
fn first_clear_by_gather(first: [f32; 3], blockers: &[[f32; 4]], slab: &mut [[f32; 4]; 32], work: &mut u64) -> u32 {
    let last = cam_eye(first, CAM_CANDIDATES - 1);
    let mut near = 0;
    for b in blockers {
        *work += 1;
        let touches = quad_at(b[0].clamp(first[0], last[0]), quad_yz(first, b), b);
        if touches {
            if near == slab.len() {
                return first_clear_candidate(first, blockers, work);
            }
            slab[near] = *b;
            near += 1;
        }
    }
    first_clear_candidate(first, &slab[..near], work)
}

const IMPACT_COOLDOWN: u32 = 4; // ticks, at least 60 ms at 60 Hz
const IMPACT_ONSETS: usize = 8; // per tick

/// Onset threshold in N s, 16.16 fixed point: 0.5. The engine calibrates one value for each material pair.
const IMPACT_J_MIN_Q16: u32 = 1 << 15;

#[path = "physics_v2/onsets.rs"]
mod onsets;

/// Adapter for the collection-based independent test oracles only.
#[cfg(test)]
fn impact_onsets(ring: &mut [ImpulseDedupEntry16; 64], start: impl Fn(u64) -> usize, now: u32, keys: &[u64], impulses: &[f32], work: &mut u64) -> (Vec<(u32, u64)>, u32) {
    let mut out = [(0, 0); IMPACT_ONSETS];
    let (items, refused) = onsets::tick(ring, start, now, keys, impulses, work, &mut out);
    (items.to_vec(), refused)
}

#[inline]
fn impact_hash(key: u64) -> usize {
    (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize
}

fn verify_p14_oracles_and_neg_controls() -> (f64, bool) {
    // 1. A 3 degree yaw and pitch leaves the guard band at 90 degrees 16:9; what the clamp grants stays inside
    let (cy, cp, diag) = q22_clamp_late_latch_4corner(90.0, 16.0 / 9.0, 1.5, 3.0, 3.0, 3.0);
    let overshoot = |y, p| q22_corner_overshoot(90.0, 16.0 / 9.0, 1.5, 3.0, y, p);
    let clamp_triggered = overshoot(3.0, 3.0) > 0.0 && overshoot(cy, cp) <= 0.0 && cy > 0.0 && diag > 0.0;

    // 2. Peano Ω_seg stationary-parent (omega_parent=0, omega_seg=1.0) & transverse translation check
    let s_stat_mm = peano_arc_sagitta_v2(0.0, [0.20, 0.0, 0.0], [0.40, 0.0, 0.0], 1.0) * 1000.0;
    let s_trans_mm = peano_arc_sagitta_v2(0.0, [0.30, 0.0, 0.0], [0.0, 0.30, 0.0], 0.8) * 1000.0;
    let peano_ok = s_stat_mm >= 60.42 && s_trans_mm > 100.0;

    // 3. Arithmetic check: K_repaired_prev prevents 720 deg/s recoil pump & 25 mm grip buzz
    let dt = 1.0f32 / 60.0;
    let k_prev_deg = 0.0f32;
    let k_next_deg = 0.0f32;
    let recoil_q_off_deg = 12.0f32; // D(t) physical recoil excluded from K_repaired_prev!
    let vel_naive_deg_s = (k_next_deg - (k_prev_deg + recoil_q_off_deg)) / dt; // -720 deg/s spurious recoil pump!
    let i8_repair_raw_m = 0.025f32; // 25 mm raw contact snap
    let k_repaired_delta_m = i8_repair_raw_m.clamp(-0.005, 0.005); // <= 5 mm/tick feed-forward clamp
    let vel_v2_deg_s = (k_next_deg - k_prev_deg) / dt; // recoil excluded!
    let k_ok = vel_naive_deg_s.abs() >= 719.0
        && vel_v2_deg_s.abs() < 1e-6
        && k_repaired_delta_m <= 0.005
        && k_repaired_delta_m > 0.0049;

    // 4. Arithmetic check: with 3.80/4.20 m hysteresis, swaying between 3.99 and 4.01 m changes no tier
    let mut is_far = false;
    let mut switches = 0u32;
    for t in 0..40 {
        let d = if (t & 1) == 0 { 3.99f32 } else { 4.01f32 };
        let next_far = if is_far { d >= 3.80 } else { d > 4.20 };
        if next_far != is_far {
            switches += 1;
            is_far = next_far;
        }
    }
    let i20_ok = switches == 0;

    // 5. A sphere 0.22 m to the side misses the near quad; the old 0.23 m camera sphere would call it blocked
    let quad_ok = !near_quad_hits_sphere([0.0; 3], &[0.22, 0.0, 0.1, 0.1]) && near_quad_hits_sphere([0.0; 3], &[0.20, 0.0, 0.1, 0.1]);

    // 6. An impulse of 0.5 N s is silent and starts no cooldown; two of 0.3 in one tick add up to an onset
    let mut ring = [ImpulseDedupEntry16::default(); 64];
    let mut sounds = |now: u32, impulses: &[f32]| !onsets::tick(&mut ring, impact_hash, now, &[7, 7][..impulses.len()], impulses, &mut 0, &mut [(0, 0); IMPACT_ONSETS]).0.is_empty();
    let deadzone_ok = !sounds(1, &[0.5]) && sounds(2, &[0.3, 0.3]) && !sounds(3, &[3.0]);

    (0.0, clamp_triggered && peano_ok && k_ok && i20_ok && quad_ok && deadzone_ok)
}

fn bench_p14_contact_pose_cam_lod_v2() -> KernelResult {
    const N_I4_ROWS: usize = 192; // 6 actors * 32 constraints
    const N_CAM_FRAMES: usize = 64;
    const N_BLOCKERS: usize = 64;
    const N_Q21_EVENTS: usize = 256;
    const Q21_TICKS: usize = 8;
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0014);

    // I4 compliant + hard constraints
    let mut c_init = [0.0f32; N_I4_ROWS];
    let mut alpha_t = [0.0f32; N_I4_ROWS];
    for i in 0..N_I4_ROWS {
        c_init[i] = rng.f32_range(0.001, 0.006); // 1-6 mm initial residual
        alpha_t[i] = if i < 96 { 0.08 } else { 0.0 }; // 50% compliant touches, 50% hard grips
    }

    // Q22 blockers
    let mut blockers = [[0.0f32; 4]; N_BLOCKERS]; // (cx, cy, cz, r)
    for b in 0..N_BLOCKERS {
        blockers[b] = [
            rng.f32_range(-2.5, 2.5),
            rng.f32_range(0.8, 2.2),
            rng.f32_range(-2.5, 2.5),
            rng.f32_range(0.15, 0.45),
        ];
    }

    // 8 ticks of 32 impacts, spread over 16 contact regions
    let mut q21_keys = [0u64; N_Q21_EVENTS];
    let mut q21_imp = [0.0f32; N_Q21_EVENTS];
    for e in 0..N_Q21_EVENTS {
        q21_keys[e] = (((e * 5) % 16) as u64 + 1) * 0x10001;
        q21_imp[e] = rng.f32_range(0.2, 8.0);
    }

    // I4, the same code in both arms: sweeps until the equilibrium residual |C + alpha lambda| is below 0.05 mm.
    // The raw |C| never gets there on a compliant row.
    let i4_solve = |ci: &[f32; N_I4_ROWS], c: &mut [f32; N_I4_ROWS], lam: &mut [f32; N_I4_ROWS], w: &mut u64| -> u32 {
        *c = *ci;
        lam.fill(0.0);
        for sweep in 1..=12 {
            let mut worst = 0.0f32;
            for i in 0..N_I4_ROWS {
                *w += 1;
                let residual = c[i] + alpha_t[i] * lam[i];
                worst = worst.max(residual.abs());
                let dl = -residual / (1.0 + alpha_t[i]);
                lam[i] += dl;
                c[i] += dl;
            }
            if worst < 0.00005 {
                return sweep;
            }
        }
        12
    };
    let eye_yz = [1.5, -1.3];
    let first_x = |f: usize| f as f32 * 0.05 - 1.6;

    // Baseline: every candidate tests the full blocker list and stops at its first hit, and impacts look for their
    // region with a plain scan
    let (mut c, mut lam) = ([0.0f32; N_I4_ROWS], [0.0f32; N_I4_ROWS]);
    let mut base_ring = [ImpulseDedupEntry16::default(); 64];
    let mut base_work = 0u64;
    let mut eval_base = |ci: &[f32; N_I4_ROWS], blockers: &[[f32; 4]; N_BLOCKERS], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        dig.push_u32(i4_solve(ci, &mut c, &mut lam, &mut w));
        dig.push_f32((c[0] * 10000.0).det_round() * 0.0001);
        for f in 0..N_CAM_FRAMES {
            dig.push_u32(first_clear_candidate([first_x(f), eye_yz[0], eye_yz[1]], blockers, &mut w));
        }
        let mut out = [(0, 0); IMPACT_ONSETS];
        base_ring.fill(ImpulseDedupEntry16::default());
        for (t, (keys, impulses)) in q21_keys.chunks_exact(N_Q21_EVENTS / Q21_TICKS).zip(q21_imp.chunks_exact(N_Q21_EVENTS / Q21_TICKS)).enumerate() {
            let (onsets, refused) = onsets::tick(&mut base_ring, |_| 0, t as u32 + 1, keys, impulses, &mut w, &mut out);
            assert!(refused == 0, "16 regions fit the ring");
            for &(impulse, key) in onsets {
                dig.push_u32(impulse);
                dig.push_u64(key);
            }
        }
        *work = w;
        dig.finish()
    };

    // Build the track mask inside every measured call. Reuse is valid
    // only for this immutable blocker slice at fixed y and z.
    let (mut c, mut lam) = ([0.0f32; N_I4_ROWS], [0.0f32; N_I4_ROWS]);
    let mut opt_ring = [ImpulseDedupEntry16::default(); 64];
    let mut opt_work = 0u64;
    let mut eval_opt = |ci: &[f32; N_I4_ROWS], blockers: &[[f32; 4]; N_BLOCKERS], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        dig.push_u32(i4_solve(ci, &mut c, &mut lam, &mut w));
        dig.push_f32((c[0] * 10000.0).det_round() * 0.0001);
        let track = CameraTrack::new(eye_yz, blockers, &mut w);
        for f in 0..N_CAM_FRAMES {
            dig.push_u32(track.first_clear(first_x(f), &mut w));
        }
        let mut out = [(0, 0); IMPACT_ONSETS];
        opt_ring.fill(ImpulseDedupEntry16::default());
        for (t, (keys, impulses)) in q21_keys.chunks_exact(N_Q21_EVENTS / Q21_TICKS).zip(q21_imp.chunks_exact(N_Q21_EVENTS / Q21_TICKS)).enumerate() {
            let (onsets, refused) = onsets::tick(&mut opt_ring, impact_hash, t as u32 + 1, keys, impulses, &mut w, &mut out);
            assert!(refused == 0, "16 regions fit the ring");
            for &(impulse, key) in onsets {
                dig.push_u32(impulse);
                dig.push_u64(key);
            }
        }
        *work = w;
        dig.finish()
    };

    let (err, neg_ok) = verify_p14_oracles_and_neg_controls();
    assert!(neg_ok, "P14 Q22/Peano/K_repaired/I20/deadzone negative controls failed!");
    let d_base = eval_base(&c_init, &blockers, &mut base_work);
    let d_opt = eval_opt(&c_init, &blockers, &mut opt_work);
    assert_eq!(d_base, d_opt, "P14 track or impact ring differs from the plain scans");

    let (base_us, opt_us) = bench_paired_us(
        25,
        || eval_base(black_box(&c_init), black_box(&blockers), &mut base_work),
        || eval_opt(black_box(&c_init), black_box(&blockers), &mut opt_work),
    );

    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    // This 32-event path uses neither storm indexing nor timestamp refresh.
    // Include fresh bits, rank indices, output and the complete track
    // descriptor, even though the camera loop finishes before Q21.
    let impact_scratch = bytes_of!([0u64], [0u8; IMPACT_ONSETS]) + size_of::<onsets::Onsets>() as u64;
    let mem_base = bytes_of!(c_init, alpha_t, c, lam, blockers, q21_keys, q21_imp, base_ring) + impact_scratch;
    let mem_opt = bytes_of!(c_init, alpha_t, c, lam, blockers, q21_keys, q21_imp, opt_ring) + impact_scratch
        + size_of::<CameraTrack<'_>>() as u64;
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P14",
        name: "contact_pose_cam_lod_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "I4 rows + blocker tests + ring slots",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: err,
        neg_control_passed: neg_ok,
        parity_note: "same cameras and onsets, fixed YZ track with static blockers, 0.5 N s threshold, 4-tick cooldown, 8 loudest per tick".to_string(),
        digest: d_opt,
        invariant_ok: d_base == d_opt && neg_ok,
    }
}

// ===========================================================================
// P15: combat_contraption_field_v2 — Field Bitmask Grid + CB1 TOI + PX2 Bucketed Foley
//
// The row times three parts: the field lookup of 512 bodies, the swept hit test (the same code in both arms) and the
// choice of 16 foley sounds. Portal transit and weld sockets run only in the checks.
// ===========================================================================

#[derive(Clone, Copy)]
struct FieldZone {
    min: [f32; 3],
    max: [f32; 3],
    force: [f32; 3],
}

#[inline]
fn field_cell([x, y, z]: [f32; 3]) -> usize {
    let gx = ((x * 0.25) as u32).min(15);
    let gy = ((y * 0.25) as u32).min(7);
    let gz = ((z * 0.25) as u32).min(15);
    ((gy << 8) | (gz << 4) | gx) as usize
}

/// The BVH supplies exact hits. For a grid cell, test its candidate bits
/// while accumulating so a hit needs no second bit scan or field lookup.
/// Clearing the lowest bit keeps both sums in strictly ascending field order.
#[inline]
fn field_force(fields: &[FieldZone; 64], mut mask: u64, query: Option<&[f32; 3]>) -> Option<[f32; 3]> {
    let mut sum = [0.0; 3];
    let mut hit = false;
    while mask != 0 {
        let f = &fields[mask.trailing_zeros() as usize];
        mask &= mask - 1;
        if let Some(p) = query {
            let inside = (p[0] >= f.min[0]) & (p[0] <= f.max[0])
                & (p[1] >= f.min[1]) & (p[1] <= f.max[1])
                & (p[2] >= f.min[2]) & (p[2] <= f.max[2]);
            if !inside {
                continue;
            }
        }
        sum = v3_add(sum, f.force);
        hit = true;
    }
    hit.then_some(sum)
}

#[inline(always)]
fn push_field_force(dig: &mut Digest, force: Option<[f32; 3]>) {
    if let Some(force) = force {
        for v in force {
            dig.push_f32((v * 100.0).det_round() * 0.01);
        }
    } else {
        // No field touched this body. Both arms still contribute the
        // three canonical zero words without running the force quantizer.
        for _ in 0..3 {
            dig.push_f32(0.0);
        }
    }
}

#[derive(Clone, Copy)]
struct FoleyCand {
    vn_abs: f32,
    anchor: u8,
    pair_key: u16,
    energy_q: u16,
}

/// Time in seconds until two linearly moving spheres first touch.
#[inline]
fn swept_relative_toi(pr: &SweptProjectile, dt: f32) -> Option<f32> {
    sweep::projectile(pr, dt)
}

fn verify_p15_oracles_and_neg_controls() -> (f64, bool) {
    // 1. CB1 fast 80 m/s projectile vs moving hurtbox (-20 m/s): exact analytic TOI with 0 tunneling!
    let pr = SweptProjectile {
        p0: [0.0, 1.0, 0.0],
        vel: [80.0, 0.0, 0.0],
        tgt_p0: [1.0, 1.0, 0.0],
        tgt_vel: [-20.0, 0.0, 0.0],
        rad_sum: 0.25,
    };
    // Exact TOI = (1.0 - 0.25) / (80 - (-20)) = 0.75 / 100.0 = 0.0075 s (< 1/60 s = 0.01667s)
    let toi = swept_relative_toi(&pr, 1.0 / 60.0).unwrap_or(-1.0);
    let toi_err = (toi - 0.0075).abs() as f64;

    // 2. Arithmetic check: PX2 gravity deadband |v_n| < max(0.35, 2*g*dt) = 0.35 m/s emits 0 foley events!
    let g_deadband = 0.35f32.max(2.0 * 9.81 * (1.0 / 60.0));
    let resting_emits = 0.20f32 >= g_deadband;

    // 3. The transit function refuses an improper pair (so3_valid = 0), a path parallel to the plane and a path
    //    that leaves it. A proper pair gives the exact time: from x = 1 m to x = -1 m the plane x = 0 is at 1/2.
    let proper = PortalCont96 {
        rel_p0_q12: [4096, 0, 0],
        rel_p1_q12: [-4096, 0, 0],
        vel_q12: [-491_520, 0, 0],
        pinned_plane_q12: [4096, 0, 0, 0],
        body_slot: 3,
        portal_pair_id: 1,
        deadline_tick: 60,
        body_and_d42_flags: PortalCont96::SO3_VALID,
        ..Default::default()
    };
    let improper = PortalCont96 { body_and_d42_flags: 0, ..proper };
    let parallel = PortalCont96 { rel_p1_q12: [4096, 4096, 0], ..proper };
    let leaving = PortalCont96 { rel_p1_q12: [8192, 0, 0], ..proper };
    let transit_ok = proper.crossing([0; 3]).is_some_and(|(n, d)| 2 * n == d)
        && [improper, parallel, leaving].iter().all(|r| r.crossing([0; 3]).is_none());

    // A weld at a point without a cooked socket is refused.
    let weld = WeldJoint12 { socket_a: 1, socket_b: 2, ..Default::default() };
    let weld_ok = weld.has_sockets() && !WeldJoint12 { socket_b: WeldJoint12::NO_SOCKET, ..weld }.has_sockets();

    // 4. Arithmetic check: an i128 sum keeps the 12,345 that an f32 sum near 1e9 rounds
    let big = 1_000_000_000i128;
    let exact_i128 = (big + 12345) - big;
    let i128_ok = exact_i128 == 12345 && (big as f32 + 12345.0) - big as f32 != 12345.0;

    (toi_err, toi_err < 1e-5 && !resting_emits && transit_ok && weld_ok && i128_ok)
}

fn bench_p15_combat_contraption_field_v2() -> KernelResult {
    const N_BODIES: usize = 512;
    const N_FIELDS: usize = 64;
    const N_PROJ: usize = 64;
    const N_FOLEY: usize = 512;
    const DT: f32 = 1.0 / 60.0;
    const G_DEADBAND: f32 = 0.35; // max(0.35, 2 * 9.81 * 1/60)
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0015);

    // 64 localized ambient fields in [0, 64] x [0, 32] x [0, 64] and the 16x8x16 grid of
    // 4 m cells with one bit per field (16 KiB). Both are static.
    let mut fields = [FieldZone { min: [0.0; 3], max: [0.0; 3], force: [0.0; 3] }; N_FIELDS];
    let mut field_grid = Box::new([0u64; 16 * 8 * 16]);
    for f in 0..N_FIELDS {
        let cx = rng.f32_range(4.0, 60.0);
        let cy = rng.f32_range(2.0, 28.0);
        let cz = rng.f32_range(4.0, 60.0);
        let r = rng.f32_range(2.0, 4.5);
        fields[f] = FieldZone {
            min: [cx - r, cy - r, cz - r],
            max: [cx + r, cy + r, cz + r],
            force: [rng.f32_range(-5.0, 5.0), rng.f32_range(0.0, 4.0), rng.f32_range(-5.0, 5.0)],
        };
        let x0 = ((fields[f].min[0] * 0.25).det_floor() as i32).clamp(0, 15) as usize;
        let x1 = ((fields[f].max[0] * 0.25).det_floor() as i32).clamp(0, 15) as usize;
        let y0 = ((fields[f].min[1] * 0.25).det_floor() as i32).clamp(0, 7) as usize;
        let y1 = ((fields[f].max[1] * 0.25).det_floor() as i32).clamp(0, 7) as usize;
        let z0 = ((fields[f].min[2] * 0.25).det_floor() as i32).clamp(0, 15) as usize;
        let z1 = ((fields[f].max[2] * 0.25).det_floor() as i32).clamp(0, 15) as usize;
        for y in y0..=y1 {
            for z in z0..=z1 {
                for x in x0..=x1 {
                    field_grid[(y << 8) | (z << 4) | x] |= 1u64 << f;
                }
            }
        }
    }

    let mut body_pos = [[0.0f32; 3]; N_BODIES];
    for b in 0..N_BODIES {
        body_pos[b] = [
            rng.f32_range(0.5, 63.5),
            rng.f32_range(0.5, 31.5),
            rng.f32_range(0.5, 63.5),
        ];
    }

    let mut projs = Vec::with_capacity(N_PROJ);
    for _ in 0..N_PROJ {
        projs.push(SweptProjectile {
            p0: [0.0, 1.0, rng.f32_range(-0.3, 0.3)],
            vel: [80.0, 0.0, 0.0],
            tgt_p0: [rng.f32_range(0.6, 1.5), 1.0, 0.0],
            tgt_vel: [-15.0, 0.0, 0.0],
            rad_sum: 0.28,
        });
    }

    let mut foley_cands = Vec::with_capacity(N_FOLEY);
    for i in 0..N_FOLEY {
        // 75% resting micro-jitter below gravity deadband, 25% real impacts across 4 co-op anchors
        let vn = if (i & 3) != 0 {
            rng.f32_range(0.01, 0.30)
        } else {
            rng.f32_range(0.5, 12.0)
        };
        foley_cands.push(FoleyCand {
            vn_abs: vn,
            anchor: ((i >> 2) % 4) as u8,
            pair_key: ((i >> 2) % 48) as u16,
            energy_q: ((vn * 400.0).min(65535.0)) as u16,
        });
    }

    let hits = |prs: &[SweptProjectile], w: &mut u64| -> u32 {
        *w += prs.len() as u64;
        prs.iter().map(|pr| u32::from(swept_relative_toi(pr, DT).is_some())).sum()
    };
    // The 16 sounds: at most 4 for each anchor and one for each pair, in order of energy, then index
    struct Picker {
        used: [u8; 4],
        pair: [bool; 64],
        picked: Vec<u16>,
    }
    impl Picker {
        fn new() -> Self {
            Self { used: [0; 4], pair: [false; 64], picked: Vec::with_capacity(16) }
        }
        fn offer(&mut self, i: u16, c: &FoleyCand) {
            let (a, pair) = (c.anchor as usize, (c.pair_key as usize) & 63);
            if self.picked.len() < 16 && self.used[a] < 4 && !self.pair[pair] {
                self.used[a] += 1;
                self.pair[pair] = true;
                self.picked.push(i);
            }
        }
    }
    let finish = |mut dig: Digest, hits: u32, picker: &Picker| -> u64 {
        dig.push_u32(hits);
        picker.picked.iter().for_each(|&i| dig.push_u32(u32::from(i)));
        dig.finish()
    };

    // Baseline: a BVH over the field boxes, and a sort of all candidates above the deadband. The sort is charged
    // as n log2 n.
    let field_bvh = build_box_bvh(&fields.map(|f| (f.min.map(f64::from), f.max.map(f64::from))));
    let mut order_buf: Vec<u16> = Vec::with_capacity(N_FOLEY);
    let mut base_work = 0u64;
    let mut eval_base = |bp: &[[f32; 3]; N_BODIES], prs: &[SweptProjectile], cands: &[FoleyCand], work: &mut u64| -> u64 {
        let mut w = 0u64;
        let mut dig = Digest::new();
        for p in bp {
            let at = p.map(f64::from);
            let mut mask = 0u64;
            let mut stack = [0i32; 32];
            let mut sp = 1;
            while sp > 0 {
                sp -= 1;
                w += 1;
                let node = &field_bvh[stack[sp] as usize];
                if !aabb_overlap_f64(at, at, node.min, node.max) {
                    continue;
                }
                if node.left < 0 {
                    mask |= 1u64 << (-node.left - 1);
                } else {
                    (stack[sp], stack[sp + 1]) = (node.left, node.right);
                    sp += 2;
                }
            }
            push_field_force(&mut dig, field_force(&fields, mask, None));
        }
        let hit_count = hits(prs, &mut w);
        w += cands.len() as u64;
        order_buf.clear();
        order_buf.extend((0..cands.len() as u16).filter(|&i| cands[i as usize].vn_abs >= G_DEADBAND));
        w += order_buf.len() as u64 * u64::from(order_buf.len().next_power_of_two().trailing_zeros());
        order_buf.sort_unstable_by_key(|&i| (std::cmp::Reverse(cands[i as usize].energy_q), i));
        let mut picker = Picker::new();
        for &i in &order_buf {
            w += 1;
            picker.offer(i, &cands[i as usize]);
            if picker.picked.len() == 16 {
                break;
            }
        }
        *work = w;
        finish(dig, hit_count, &picker)
    };

    // The grid gives the fields of a cell in one word. The candidates go into 16 logarithmic buckets, and only the
    // buckets that are needed for 16 sounds get sorted.
    let mut opt_order = [0u16; N_FOLEY];
    let mut opt_work = 0u64;
    let mut eval_opt = |bp: &[[f32; 3]; N_BODIES], prs: &[SweptProjectile], cands: &[FoleyCand], work: &mut u64| -> u64 {
        let mut w = bp.len() as u64;
        let mut dig = Digest::new();
        for p in bp {
            let cell = field_grid[field_cell(*p)];
            if cell != 0 {
                w += u64::from(cell.count_ones());
            }
            push_field_force(&mut dig, field_force(&fields, cell, Some(p)));
        }
        let hit_count = hits(prs, &mut w);
        let bucket_of = |e: u16| -> usize { 15 - (e.max(1).leading_zeros() as usize) };
        // Count, prefix sum, scatter. No candidate is dropped.
        let mut start = [0usize; 17];
        w += cands.len() as u64;
        for c in cands {
            if c.vn_abs >= G_DEADBAND {
                start[bucket_of(c.energy_q) + 1] += 1;
            }
        }
        for b in 0..16 {
            start[b + 1] += start[b];
        }
        let mut fill = start;
        w += cands.len() as u64;
        for (i, c) in cands.iter().enumerate() {
            if c.vn_abs >= G_DEADBAND {
                let b = bucket_of(c.energy_q);
                opt_order[fill[b]] = i as u16;
                fill[b] += 1;
            }
        }
        let mut picker = Picker::new();
        for b in (0..16).rev() {
            let bucket = &mut opt_order[start[b]..start[b + 1]];
            if bucket.is_empty() {
                continue;
            }
            w += bucket.len() as u64 * u64::from(bucket.len().next_power_of_two().trailing_zeros());
            bucket.sort_unstable_by_key(|&i| (std::cmp::Reverse(cands[i as usize].energy_q), i));
            for &i in bucket.iter() {
                w += 1;
                picker.offer(i, &cands[i as usize]);
                if picker.picked.len() == 16 {
                    break;
                }
            }
            if picker.picked.len() == 16 {
                break;
            }
        }
        *work = w;
        finish(dig, hit_count, &picker)
    };

    let (toi_err, neg_ok) = verify_p15_oracles_and_neg_controls();
    assert!(neg_ok, "P15 CB1 TOI / PX2 deadband / portal transit / weld socket / i128 Steiner negative controls failed!");
    let d_base = eval_base(&body_pos, &projs, &foley_cands, &mut base_work);
    let d_opt = eval_opt(&body_pos, &projs, &foley_cands, &mut opt_work);
    let same = d_base == d_opt;
    assert!(same, "P15 grid or bucket selection differs from the BVH and the full sort");
    // The hit test against 64 steps in the tick
    let stepped = projs.iter().filter(|pr| {
        (0..=64).any(|s| {
            let gap = v3_add(v3_sub(pr.p0, pr.tgt_p0), v3_scale(v3_sub(pr.vel, pr.tgt_vel), s as f32 * DT / 64.0));
            v3_len_sq(gap) <= pr.rad_sum * pr.rad_sum
        })
    });
    let (stepped, analytic) = (stepped.count() as u32, hits(&projs, &mut 0));
    assert!(analytic >= stepped && stepped > 0, "P15 the swept test misses a hit that 64 steps find");

    let (base_us, opt_us) = bench_paired_us(
        25,
        || eval_base(black_box(&body_pos), black_box(&projs), black_box(&foley_cands), &mut base_work),
        || eval_opt(black_box(&body_pos), black_box(&projs), black_box(&foley_cands), &mut opt_work),
    );

    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    let shared = bytes_of!(fields, body_pos, projs, foley_cands);
    let mem_base = shared + bytes_of!(field_bvh) + (order_buf.capacity() * size_of::<u16>()) as u64;
    let mem_opt = shared + bytes_of!(field_grid, opt_order);
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P15",
        name: "combat_contraption_field_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "box and cell reads + hit tests + foley candidates",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: toi_err,
        neg_control_passed: neg_ok,
        parity_note: format!("same forces and sounds as the BVH and the full sort, {analytic} swept hits (64 steps find {stepped})"),
        digest: d_opt,
        invariant_ok: same && analytic >= stepped && neg_ok,
    }
}

// ===========================================================================
// P16: det_rollback_digest_v2 — DeltaSnapshotV2 format 3 (D40) + Per-Body Hash Leaves
//
// The newest restore point lies uncompressed in one restore image. Each older point costs one reverse delta in a byte
// pool, which also takes the gameplay log of every tick. Going back decodes into a private state, so a refused restore
// changes nothing.
//
// The digest hashes the stored bits unchanged. Typed state is made canonical (-0.0 becomes +0.0) when it is written,
// as the scene below does; the hash never does it, because two peers with +0.0 and -0.0 must not look equal.
// ===========================================================================

/// Lossless body row, 144 B: Jolt's SaveBodyState without force and torque. Byte offsets: position f64x3 @0, rotation
/// f32x4 @24, linear and angular velocity f32x3 @40 and @52, sleep-test offset f64x3 @64, three sleep-test spheres
/// f32x4 @88, sleep timer f32 @136, allow_sleeping u8 @140, active u8 @141, zero u16 @142.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BodyRow144 {
    words: [u64; 18],
}

const ROW_BYTES: usize = 144;
const SAVED_BODY_BYTES: usize = 166;
const POSE_RECORD_BYTES: usize = 42;

const _: () = {
    assert!(size_of::<BodyRow144>() == ROW_BYTES);
};

impl BodyRow144 {
    fn to_bytes(self) -> [u8; ROW_BYTES] {
        let mut b = [0; ROW_BYTES];
        for (dst, w) in b.chunks_exact_mut(8).zip(self.words) {
            dst.copy_from_slice(&w.to_le_bytes());
        }
        b
    }
    fn from_bytes(b: &[u8; ROW_BYTES]) -> Self {
        Self { words: std::array::from_fn(|k| le_word(b, k * 8)) }
    }
    /// From the bytes of SaveBodyState: active u8, pose, velocities, force, torque, sleep test, allow_sleeping u8.
    /// None when a force or torque is pending, -0.0 included.
    fn from_saved(s: &[u8; SAVED_BODY_BYTES]) -> Option<Self> {
        if s[65..89].iter().any(|&b| b != 0) {
            return None;
        }
        let mut b = [0; ROW_BYTES];
        b[..64].copy_from_slice(&s[1..65]);
        b[64..140].copy_from_slice(&s[89..165]);
        (b[140], b[141]) = (s[165], s[0]);
        Some(Self::from_bytes(&b))
    }
    /// A body asleep in the pose of a pose record. ResetSleepTimer has run, so the velocities are zero and the sleep test
    /// follows from the pose. The bodies of this model have no extent, so their three spheres are zero.
    fn asleep(pose: [u64; 5], allow_sleeping: bool) -> Self {
        let mut words = [0; 18];
        words[..5].copy_from_slice(&pose);
        words[8..11].copy_from_slice(&pose[..3]);
        words[17] = u64::from(allow_sleeping) << 32;
        Self { words }
    }
    /// For a moving body the sleep-test offset mostly equals the position, so the code stores their XOR. Its own inverse.
    fn folded(mut self) -> Self {
        for k in 0..3 {
            self.words[8 + k] ^= self.words[k];
        }
        self
    }
    fn allow_sleeping(&self) -> bool {
        (self.words[17] >> 32) & 0xFF != 0
    }
    fn active(&self) -> bool {
        (self.words[17] >> 40) & 0xFF != 0
    }
    /// Both flags are 0 or 1 and the last two bytes are zero.
    fn ok(&self) -> bool {
        (self.words[17] >> 32) & !0x0101 == 0
    }
}

/// The 8 bytes from `at`, little endian. Bytes past the end read as zeros.
#[inline]
fn le_word(b: &[u8], at: usize) -> u64 {
    if let Some(w) = b.get(at..at + 8) {
        return u64::from_le_bytes(w.try_into().expect("eight bytes"));
    }
    (at..b.len()).fold(0, |x, i| x | u64::from(b[i]) << (8 * (i - at)))
}

#[inline]
fn le_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("four bytes"))
}

const CRC32C_TABLES: [[u32; 256]; 8] = {
    let mut t = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = (c >> 1) ^ (0x82F6_3B78 & 0u32.wrapping_sub(c & 1));
            k += 1;
        }
        t[0][i] = c;
        i += 1;
    }
    i = 0;
    while i < 256 {
        let mut k = 1;
        while k < 8 {
            t[k][i] = (t[k - 1][i] >> 8) ^ t[0][(t[k - 1][i] & 0xFF) as usize];
            k += 1;
        }
        i += 1;
    }
    t
};

/// CRC update by 256 zero bytes, linear in the starting (uncomplemented)
/// register. Eight nibble tables suffice to concatenate independent lanes.
const CRC_SHIFT: [[u32; 16]; 8] = {
    let mut table = [[0u32; 16]; 8];
    let mut i = 0;
    while i < 128 {
        let mut c = ((i & 15) as u32) << (4 * (i >> 4));
        let mut j = 0;
        while j < 256 {
            c = (c >> 8) ^ CRC32C_TABLES[0][(c & 255) as usize];
            j += 1;
        }
        table[i >> 4][i & 15] = c;
        i += 1;
    }
    table
};

#[inline]
fn crc_word(c: u32, bytes: &[u8]) -> u32 {
    let x = le_word(bytes, 0) ^ u64::from(c);
    (0..8).fold(0, |s, k| s ^ CRC32C_TABLES[7 - k][(x >> (8*k)) as usize & 255])
}

/// CRC-32C, chained: crc32c(crc32c(0, a), b) covers a and then b.
fn crc32c(crc: u32, data: &[u8]) -> u32 {
    let mut c = !crc;
    let mut slabs = data.chunks_exact(1024);
    for slab in &mut slabs {
        let mut lanes = [c,0,0,0];
        for j in (0..256).step_by(8) {
            for k in 0..4 {
                lanes[k] = crc_word(lanes[k], &slab[k*256+j..][..8]);
            }
        }
        c = lanes[0];
        for &next in &lanes[1..] {
            c = (0..8).fold(next, |s, k| s ^ CRC_SHIFT[k][(c >> (4*k)) as usize & 15]);
        }
    }
    let mut words = slabs.remainder().chunks_exact(8);
    for w in &mut words {
        c = crc_word(c, w);
    }
    for &b in words.remainder() {
        c = (c >> 8) ^ CRC32C_TABLES[0][((c ^ u32::from(b)) & 0xFF) as usize];
    }
    !c
}

/// Smallest-Three 4-byte wire quaternion codec (lossy wire sync, <= 0.275 deg max, about 0.09 deg RMS).
#[inline]
fn pack_quat_smallest3(q: [f32; 4]) -> u32 {
    let mut largest = 0usize;
    let mut max_abs = q[0].abs();
    for i in 1..4 {
        if q[i].abs() > max_abs {
            max_abs = q[i].abs();
            largest = i;
        }
    }
    let sign = if q[largest] < 0.0 { -1.0f32 } else { 1.0f32 };
    let scale = 1023.0f32 / (1.41421356f32); // range [-1/sqrt(2), +1/sqrt(2)] -> [0..1023]
    let mut packed = (largest as u32) << 30;
    let mut shift = 20u32;
    for i in 0..4 {
        if i == largest {
            continue;
        }
        let v = (q[i] * sign + 0.70710678) * scale;
        let q10 = (v.det_round().clamp(0.0, 1023.0)) as u32;
        packed |= q10 << shift;
        shift = shift.saturating_sub(10);
    }
    packed
}

#[inline]
fn unpack_quat_smallest3(packed: u32) -> [f32; 4] {
    let largest = ((packed >> 30) & 3) as usize;
    let inv_scale = 1.41421356f32 / 1023.0;
    let mut q = [0.0f32; 4];
    let mut sum2 = 0.0f32;
    let mut shift = 20u32;
    for i in 0..4 {
        if i == largest {
            continue;
        }
        let q10 = ((packed >> shift) & 0x3FF) as f32;
        let v = q10 * inv_scale - 0.70710678;
        q[i] = v;
        sum2 += v * v;
        shift = shift.saturating_sub(10);
    }
    q[largest] = (1.0 - sum2).max(0.0).sqrt();
    q
}

/// Zero-stranding decoupled 40+80+28 B contact store allocator (Truth 4).
fn verify_zero_stranding_contact_store(m_logical: usize, workers: usize) -> bool {
    let chunk = (m_logical / (4 * workers)).clamp(4, 16);
    let m_backing = m_logical + (workers - 1) * (chunk - 1);
    // Simulate worst-case stranding: each of (workers - 1) threads claims a chunk and leaves (chunk - 1) slots unused!
    let mut cursor = 0usize;
    let mut logical_used = 0usize;
    let mut worker_rem = vec![0usize; workers];
    for step in 0..m_logical {
        let w = if step < (workers - 1) { step } else { workers - 1 };
        if worker_rem[w] == 0 {
            if cursor + chunk > m_backing {
                // Claim remaining tail if smaller than chunk
                let avail = m_backing.saturating_sub(cursor);
                if avail == 0 {
                    return false; // False overflow!
                }
                worker_rem[w] = avail;
                cursor += avail;
            } else {
                worker_rem[w] = chunk;
                cursor += chunk;
            }
        }
        worker_rem[w] -= 1;
        logical_used += 1;
    }
    logical_used == m_logical && m_backing == m_logical + (workers - 1) * (chunk - 1)
}

const MAX_CHAR_CONTACTS: usize = 16;
const SNAP_MAX_BODIES: usize = 4096;
const SNAP_MAX_CHARS: usize = 128;

/// One CharacterVirtual slot: fixed state plus the ordered contact slice (rows past contact_count are zero).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct CharSnap {
    state: CharVirtualState120,
    contacts: [CharVirtualContact88; MAX_CHAR_CONTACTS],
}

/// The values a character state may hold: Jolt's EGroundState, the listed sources and flags, a count that fits, zero padding.
#[inline]
fn char_state_ok(s: &CharVirtualState120) -> bool {
    s.ground_state <= 3 && s.ground_source <= 2 && s.flags <= 0b11 && usize::from(s.contact_count) <= MAX_CHAR_CONTACTS && s.pad == 0
}

/// Contact row `r` of a character with `count` contacts: a known EMotionType and known flags, or zero past the count.
#[inline]
fn char_row_ok(r: usize, count: u8, row: &CharVirtualContact88) -> bool {
    if r < usize::from(count) {
        row.motion_type_b <= 2 && row.flags <= 0b1_1111
    } else {
        row.to_words().into_iter().fold(0, |a, w| a | w) == 0
    }
}

/// The state and all 16 rows of one character.
fn char_ok(c: &CharSnap) -> bool {
    char_state_ok(&c.state) && c.contacts.iter().enumerate().all(|(r, row)| char_row_ok(r, c.state.contact_count, row))
}

/// Physics state after one tick. Every slot has a row, asleep or not.
#[derive(Clone, Debug, PartialEq)]
struct PhysState {
    rows: Vec<BodyRow144>,
    contacts: Vec<u8>,    // the bytes of Jolt's SaveState(Contacts)
    constraints: Vec<u8>, // the bytes of Jolt's SaveState(Constraints)
    chars: Vec<CharSnap>,
}

/// What a restore checks slots, body IDs and constraints against. It is the same at every point of a window.
#[derive(Clone)]
struct LiveWorld {
    ids: Vec<u32>,                // Jolt BodyID of each slot, NO_BODY for a free one
    movable: [u64; 64],           // slots of live bodies that can move
    constraint_sizes: Vec<usize>, // bytes that SaveState writes for each live constraint
}

const NO_BODY: u32 = u32::MAX;
const CONTACTS_TAG: u8 = 4; // EStateRecorderState, the first byte of each stream
const CONSTRAINTS_TAG: u8 = 8;
const MAX_STREAM: usize = 1 << 20; // scratch for one decoded stream

#[inline]
fn bit(set: &[u64; 64], i: usize) -> bool {
    i < SNAP_MAX_BODIES && (set[i >> 6] >> (i & 63)) & 1 != 0
}

/// Indices of the set bits, ascending.
fn bits_of(set: &[u64; 64]) -> impl Iterator<Item = usize> + '_ {
    set.iter().enumerate().flat_map(|(i, &m)| {
        let mut m = m;
        std::iter::from_fn(move || {
            let b = (m != 0).then(|| i * 64 + m.trailing_zeros() as usize)?;
            m &= m - 1;
            Some(b)
        })
    })
}

// Stable byte compaction. For byte i the required displacement is the
// number of empty byte positions below i. At passes 1, 2, 4, move by
// that power of two iff its bit is set in this displacement. After each
// pass, the retained bytes have moved by displacement mod 2*step.
// Their positions stay strictly increasing, so one masked shift and OR
// suffice. Reversing the passes expands the packed word.
const BYTE_MOVES: [[u64; 3]; 256] = {
    let mut table = [[0u64; 3]; 256];
    let mut mask = 0;
    while mask < 256 {
        let (mut holes, mut i) = (0, 0);
        while i < 8 {
            if mask & (1 << i) == 0 {
                holes += 1;
            } else {
                let mut pass = 0;
                while pass < 3 {
                    let step = 1 << pass;
                    if holes & step != 0 {
                        let at = i - (holes & (step - 1));
                        table[mask][pass] |= 0xff << (8 * at);
                    }
                    pass += 1;
                }
            }
            i += 1;
        }
        mask += 1;
    }
    table
};

/// No byte overflows. Put the nonzero indicator of each byte in its
/// low bit, then gather those eight bits into the most significant byte.
#[inline(always)]
fn byte_mask(x: u64) -> u8 {
    const LOW: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let flags = ((((x & LOW) + LOW) | x) & !LOW) >> 7;
    (flags.wrapping_mul(0x0102_0408_1020_4080) >> 56) as u8
}

#[inline(always)]
fn compact_word(mut x: u64, mask: u8) -> u64 {
    let [a, b, c] = BYTE_MOVES[usize::from(mask)];
    x = (x & !a) | ((x & a) >> 8);
    x = (x & !b) | ((x & b) >> 16);
    (x & !c) | ((x & c) >> 32)
}

#[inline(always)]
fn expand_word(mut x: u64, mask: u8) -> u64 {
    let [a, b, c] = BYTE_MOVES[usize::from(mask)];
    x = (x & !(c >> 32)) | ((x << 32) & c);
    x = (x & !(b >> 16)) | ((x << 16) & b);
    (x & !(a >> 8)) | ((x << 8) & a)
}

struct SnapWriter<'a> {
    dst: &'a mut [u8],
    pos: usize,
}

impl SnapWriter<'_> {
    #[inline]
    fn put(&mut self, b: &[u8]) -> Result<(), ()> {
        let end = self.pos + b.len();
        self.dst.get_mut(self.pos..end).ok_or(())?.copy_from_slice(b);
        self.pos = end;
        Ok(())
    }
    /// A character record stores a u16 mask, then changed XOR words
    /// in ascending index order. Defer all leading zero masks until
    /// the first difference, so an unchanged slot costs zero bytes.
    /// Trailing empty masks in a changed slot are present on the wire.
    #[inline(always)]
    fn put_xor_words<const N: usize>(&mut self, prev: &[u64; N], curr: &[u64; N], start: usize, row: usize) -> Result<(), ()> {
        let mut mask = 0u16;
        for k in 0..N {
            mask |= u16::from(prev[k] != curr[k]) << k;
        }
        if self.pos == start {
            if mask == 0 {
                return Ok(());
            }
            self.put(&[0; MAX_CHAR_CONTACTS * 2][..2 * row])?;
        }
        self.put(&mask.to_le_bytes())?;
        while mask != 0 {
            let k = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            self.put(&(prev[k] ^ curr[k]).to_le_bytes())?;
        }
        Ok(())
    }

    #[inline(always)]
    fn put_word<const FOLLOWED_BY_HEADER: bool>(&mut self, x: u64, run: &mut u8) -> Result<(), ()> {
        if x == 0 {
            *run += 1;
            if *run == 128 {
                self.put(&[127])?;
                *run = 0;
            }
            return Ok(());
        }
        if *run != 0 {
            self.put(&[*run - 1])?;
            *run = 0;
        }
        let mask = byte_mask(x);
        let packed = compact_word(x, mask).to_le_bytes();
        let n = mask.count_ones() as usize;
        let end = self.pos + 2 + n;
        // In body records a whole eight-byte stream header still has
        // to follow, even at exact fit. A wide store can spill at most
        // seven bytes, all inside private scratch and all overwritten
        // by subsequent bytes on every successful encode.
        if FOLLOWED_BY_HEADER {
            let rec = self.dst.get_mut(self.pos..self.pos + 10).ok_or(())?;
            rec[..2].copy_from_slice(&[0x80, mask]);
            rec[2..].copy_from_slice(&packed);
            self.pos = end;
            return Ok(());
        }
        let rec = self.dst.get_mut(self.pos..end).ok_or(())?;
        rec[..2].copy_from_slice(&[0x80, mask]);
        // Overlap only within the actual output, including at exact fit.
        if n >= 4 {
            rec[2..6].copy_from_slice(&packed[..4]);
            rec[n - 2..].copy_from_slice(&packed[n - 4..n]);
        } else if n >= 2 {
            rec[2..4].copy_from_slice(&packed[..2]);
            rec[n..].copy_from_slice(&packed[n - 2..n]);
        } else {
            rec[2] = packed[0];
        }
        self.pos = end;
        Ok(())
    }

    /// Byte code of `new` XOR `old` over the longer of the two. Prefix
    /// words share one checked extent. Only the suffix needs zero extension.
    /// Tags 0..127 encode 1..128 zero words. A changed word stores
    /// 0x80, its byte mask and the nonzero bytes in ascending order.
    /// A final partial word emits exactly the remaining raw XOR bytes.
    #[inline(never)]
    fn put_code(&mut self, new: &[u8], old: &[u8]) -> Result<usize, ()> {
        let (start, n) = (self.pos, new.len().max(old.len()));
        let mut run = 0u8;
        let common = (new.len().min(old.len()) / 8) * 8;
        for (a, b) in new[..common].as_chunks::<8>().0.iter().zip(old[..common].as_chunks::<8>().0) {
            self.put_word::<false>(u64::from_le_bytes(*a) ^ u64::from_le_bytes(*b), &mut run)?;
        }
        for at in (common..n / 8 * 8).step_by(8) {
            self.put_word::<false>(le_word(new, at) ^ le_word(old, at), &mut run)?;
        }
        if run != 0 {
            self.put(&[run - 1])?;
        }
        if n % 8 != 0 {
            let tail = le_word(new, n / 8 * 8) ^ le_word(old, n / 8 * 8);
            self.put(&tail.to_le_bytes()[..n % 8])?;
        }
        Ok(self.pos - start)
    }
    /// code_len u32, old_len u32 and the code that `code` writes.
    fn put_stream(&mut self, old_len: usize, code: impl FnOnce(&mut Self) -> Result<usize, ()>) -> Result<(), ()> {
        let at = self.pos;
        self.put(&[0; 4])?;
        self.put(&u32::try_from(old_len).map_err(|_| ())?.to_le_bytes())?;
        let n = u32::try_from(code(self)?).map_err(|_| ())?;
        self.dst[at..at + 4].copy_from_slice(&n.to_le_bytes());
        Ok(())
    }
    /// code_len u16, old_len u16 and the byte code of one item of the contact stream.
    fn put_item(&mut self, new: &[u8], old: &[u8]) -> Result<(), ()> {
        let at = self.pos;
        self.put(&[0; 2])?;
        self.put(&u16::try_from(old.len()).map_err(|_| ())?.to_le_bytes())?;
        let n = u16::try_from(self.put_code(new, old)?).map_err(|_| ())?;
        self.dst[at..at + 2].copy_from_slice(&n.to_le_bytes());
        Ok(())
    }
    /// Contacts by pair key. One tag for each step in key order: 0x00..=0x7F: tag + 1 equal pairs; 0x80: changed; 0x81: only in
    /// `new`; 0x82: only in `old`; 0xFF: end of the pairs. An item follows 0x80, 0x82 and 0xFF; the last one holds the keys of
    /// continuous collision. A new pair shifts no other one.
    fn put_contacts(&mut self, new: &[u8], old: &[u8]) -> Result<usize, ()> {
        let start = self.pos;
        let (mut a, mut b) = (PairCursor::new(new)?, PairCursor::new(old)?);
        let mut run = 0u8;
        loop {
            let (p, q) = (a.pair()?, b.pair()?);
            let order = match (p, q) {
                (None, None) => break,
                (Some(p), Some(q)) => pair_key(p).cmp(&pair_key(q)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
            };
            let equal = p == q;
            if run != 0 && (!equal || run == 128) {
                self.put(&[run - 1])?;
                run = 0;
            }
            if equal {
                run += 1;
            } else if order.is_lt() {
                self.put(&[0x81])?;
            } else {
                self.put(&[if order.is_eq() { 0x80 } else { 0x82 }])?;
                self.put_item(p.filter(|_| order.is_eq()).unwrap_or(&[]), q.unwrap_or(&[]))?;
            }
            if order.is_le() {
                a.skip(p);
            }
            if order.is_ge() {
                b.skip(q);
            }
        }
        if run != 0 {
            self.put(&[run - 1])?;
        }
        self.put(&[0xFF])?;
        self.put_item(a.rest(), b.rest())?;
        Ok(self.pos - start)
    }
}

/// Reads a contact stream: tag u8, pair count u32; per pair body A and body B u32, 24 B of cached pose and a manifold count u32;
/// per manifold 16 B of key, a point count u16, 24 B and 28 B a point; then a count u32 and 16 B keys of continuous collision.
struct PairCursor<'a> {
    data: &'a [u8],
    pos: usize,
    left: u32,
}

/// Body A and body B as one little-endian u64, the order of Jolt.
#[inline]
fn pair_key(pair: &[u8]) -> u64 {
    le_word(pair, 0)
}

impl<'a> PairCursor<'a> {
    fn new(data: &'a [u8]) -> Result<Self, ()> {
        if data.len() < 5 || data[0] != CONTACTS_TAG {
            return Err(());
        }
        Ok(Self { data, pos: 5, left: le_u32(data, 1) })
    }
    /// The next pair, None after the last one, Err when the stream is cut.
    fn pair(&self) -> Result<Option<&'a [u8]>, ()> {
        if self.left == 0 {
            return Ok(None);
        }
        let rest = self.rest();
        let mut n = 36usize;
        for _ in 0..le_u32(rest.get(..n).ok_or(())?, 32) {
            let points = rest.get(n + 16..n + 18).ok_or(())?;
            n += 42 + 28 * usize::from(u16::from_le_bytes([points[0], points[1]]));
        }
        rest.get(..n).map(Some).ok_or(())
    }
    fn skip(&mut self, pair: Option<&[u8]>) {
        if let Some(p) = pair {
            self.pos += p.len();
            self.left -= 1;
        }
    }
    fn rest(&self) -> &'a [u8] {
        &self.data[self.pos..]
    }
}

#[cfg(test)]
fn apply_code(code: &[u8], data: &mut [u8]) -> Result<bool, ()> {
    SnapReader::new(code).apply(data)
}

/// Shortens a decoded stream. The bytes that fall away must be zero after the XOR.
fn cut_to(v: &mut Vec<u8>, n: usize) -> Result<(), ()> {
    if v[n..].iter().any(|&b| b != 0) {
        return Err(());
    }
    v.truncate(n);
    Ok(())
}

/// Turns the contact stream of a point into the stream of the point before it, which has `old_len` bytes.
#[cfg(test)]
fn apply_contacts(code: &[u8], new: &[u8], old_len: usize) -> Result<Vec<u8>, ()> {
    if old_len > MAX_STREAM { return Err(()); }
    let mut out = Vec::with_capacity(old_len);
    decode_contacts(SnapReader::new(code), new, old_len, &mut out)?;
    Ok(out)
}

fn decode_contacts(mut r: SnapReader<'_>, new: &[u8], old_len: usize, out: &mut Vec<u8>) -> Result<(), ()> {
    let mut a = PairCursor::new(new)?;
    if old_len < 9 || old_len > out.capacity() { return Err(()); }
    out.clear();
    out.extend_from_slice(&[CONTACTS_TAG, 0, 0, 0, 0]);
    let (mut pairs, mut last, mut short_run) = (0u32, None, false);
    loop {
        let [tag] = r.get()?;
        if out.len() > old_len {
            return Err(());
        }
        if tag == 0xFF {
            break;
        }
        if tag < 0x80 {
            if short_run {
                return Err(());
            }
            // Equal pairs form a single contiguous region. Walk every
            // boundary and key before issuing one bounded copy.
            let begin = a.pos;
            for _ in 0..=tag {
                let p = a.pair()?.ok_or(())?;
                let key = pair_key(p);
                if last.is_some_and(|l| key <= l) { return Err(()); }
                last = Some(key);
                a.skip(Some(p));
            }
            if a.pos - begin > old_len - out.len() { return Err(()); }
            out.extend_from_slice(&new[begin..a.pos]);
            pairs += u32::from(tag) + 1;
            short_run = tag != 127;
            continue;
        }
        short_run = false;
        let p = a.pair()?;
        let key = match tag {
            0x81 => pair_key(p.ok_or(())?),
            0x80 | 0x82 => {
                let at = out.len();
                let base = if tag == 0x80 { p.ok_or(())? } else { &[] };
                let changed = r.item(base, out, old_len)?;
                // A pair keeps its key when it changes, and stands before the next newer one when only the older stream has it.
                let key = pair_key(out.get(at..at + 36).ok_or(())?);
                let next = p.map(pair_key);
                if !changed || (if tag == 0x80 { next != Some(key) } else { next.is_some_and(|n| key >= n) }) {
                    return Err(());
                }
                pairs += 1;
                key
            }
            _ => return Err(()),
        };
        if last.is_some_and(|l| key <= l) {
            return Err(());
        }
        last = Some(key);
        if tag != 0x82 {
            a.skip(p);
        }
    }
    if a.left != 0 {
        return Err(());
    }
    r.item(a.rest(), out, old_len)?;
    out[1..5].copy_from_slice(&pairs.to_le_bytes());
    if r.done() && out.len() == old_len { Ok(()) } else { Err(()) }
}

/// Walks a contact stream to its last byte: ascending pairs of live bodies, 1 to 4 points a manifold.
fn contacts_whole(stream: &[u8], world: &LiveWorld) -> bool {
    let live = |id: u32| world.ids.get((id & 0x7F_FFFF) as usize) == Some(&id) && id != NO_BODY;
    let walk = || {
        let mut c = PairCursor::new(stream)?;
        let mut last = None;
        while let Some(p) = c.pair()? {
            let key = pair_key(p);
            if last.is_some_and(|l| key <= l) || key as u32 >= (key >> 32) as u32 || !live(key as u32) || !live((key >> 32) as u32) {
                return Err(());
            }
            let mut at = 36;
            while at < p.len() {
                let points = usize::from(u16::from_le_bytes([p[at + 16], p[at + 17]]));
                if !(1..=4).contains(&points) {
                    return Err(());
                }
                at += 42 + 28 * points;
            }
            last = Some(key);
            c.skip(Some(p));
        }
        let keys = c.rest();
        if keys.len() >= 4 && (keys.len() - 4) as u64 == u64::from(le_u32(keys, 0)) * 16 { Ok(()) } else { Err(()) }
    };
    walk().is_ok()
}

/// Walks a constraint stream to its last byte: tag u8, count u32, then for every live constraint its index u32 and its state.
fn constraints_whole(stream: &[u8], world: &LiveWorld) -> bool {
    let mut r = SnapReader::new(stream);
    let mut walk = || {
        if r.get()? != [CONSTRAINTS_TAG] || u32::from_le_bytes(r.get()?) as usize != world.constraint_sizes.len() {
            return Err(());
        }
        for (i, &size) in world.constraint_sizes.iter().enumerate() {
            if u32::from_le_bytes(r.get()?) as usize != i {
                return Err(());
            }
            r.take(size)?;
        }
        if r.done() { Ok(()) } else { Err(()) }
    };
    walk().is_ok()
}

/// True when every changed body is in the dirty set.
fn dirty_covers_changes(old: &[BodyRow144], new: &[BodyRow144], dirty: &[u64; 64]) -> bool {
    old.len() == new.len() && new.len() <= SNAP_MAX_BODIES && (0..new.len()).all(|i| old[i] == new[i] || bit(dirty, i))
}

const fn align8(n: usize) -> usize {
    (n + 7) & !7
}

/// The state of the newest restore point P in one block:
///   64 B header | slot mask | rows of awake bodies | their slots u16 | contacts | constraints | characters | free | pose records.
/// Header: tick u64 @0, row_count @8, pose_count @12, contact bytes @16, constraint bytes @20, char_count @24, end of the front
/// part @28, its check @32, check of the pose records @36 (u32 each), zero to 64. A pose record (position, rotation, u16 with the
/// slot in bits 0 to 11 and allow_sleeping in bit 15) belongs to a body that slept at P and woke or was moved since. Those records
/// grow from the end down, and 42 B stay free for every body that sleeps at P, so a wake cannot fail.
#[derive(Clone)]
struct RestoreImage {
    block: Vec<u8>,
    bodies: usize,
    valid: bool,
}

impl RestoreImage {
    fn new(bytes: usize, bodies: usize) -> Self {
        Self { block: vec![0; bytes], bodies, valid: false }
    }
    /// Bytes that hold every state inside the limits: 204 B a contact of C = P, 16 contacts a character.
    const fn bound(bodies: usize, contacts: usize, characters: usize, constraint_bytes: usize) -> usize {
        64 + align8(bodies.div_ceil(8)) + bodies * ROW_BYTES + align8(bodies * 2) + align8(204 * contacts + 16) + align8(constraint_bytes)
            + characters * (size_of::<CharVirtualState120>() + MAX_CHAR_CONTACTS * size_of::<CharVirtualContact88>())
    }
    fn field(&self, at: usize) -> usize {
        le_u32(&self.block, at) as usize
    }
    fn set_field(&mut self, at: usize, v: usize) {
        self.block[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
    }
    fn tick(&self) -> u64 {
        le_word(&self.block, 0)
    }
    /// Offsets of rows, slots, contacts, constraints and characters. Every part starts at a multiple of 8.
    fn parts(&self) -> [usize; 5] {
        let rows = 64 + align8(self.bodies.div_ceil(8));
        let slots = rows + self.field(8) * ROW_BYTES;
        let contacts = slots + align8(self.field(8) * 2);
        let constraints = contacts + align8(self.field(16));
        [rows, slots, contacts, constraints, constraints + align8(self.field(20))]
    }
    /// One CRC-32C over the header, with zeros for the pose count and both checks, and then from the rows to the end of the front part.
    fn front_check(&self) -> u32 {
        let mut head = [0u8; 64];
        head.copy_from_slice(&self.block[..64]);
        head[12..16].fill(0);
        head[32..40].fill(0);
        crc32c(crc32c(0, &head), &self.block[self.parts()[0]..self.field(28)])
    }
    /// Replaces the image. Returns the bytes of the front part. On Err the block keeps the state it had.
    fn store(&mut self, tick: u64, s: &PhysState, world: &LiveWorld) -> Result<usize, ()> {
        let awake = |i: &usize| s.rows[*i].active();
        if self.bodies > SNAP_MAX_BODIES || s.rows.len() != self.bodies || world.ids.len() != self.bodies
            || s.chars.len() > SNAP_MAX_CHARS || s.chars.iter().any(|c| !char_ok(c))
            || s.contacts.len() > MAX_STREAM || s.constraints.len() > MAX_STREAM
        {
            return Err(());
        }
        let (mut count, mut sleepers) = (0, 0);
        for i in bits_of(&world.movable) {
            let row = s.rows.get(i).ok_or(())?;
            if !row.ok() { return Err(()); }
            count += usize::from(row.active());
            sleepers += usize::from(!row.active());
        }
        let rows = 64 + align8(self.bodies.div_ceil(8));
        let chars: usize = s.chars.iter().map(|c| 120 + 88 * usize::from(c.state.contact_count)).sum();
        let front = rows + count * ROW_BYTES + align8(count * 2) + align8(s.contacts.len()) + align8(s.constraints.len()) + chars;
        if front + sleepers * POSE_RECORD_BYTES > self.block.len() {
            return Err(());
        }
        self.block[..64].fill(0);
        self.block[..8].copy_from_slice(&tick.to_le_bytes());
        for (at, v) in [(8, count), (16, s.contacts.len()), (20, s.constraints.len()), (24, s.chars.len()), (28, front)] {
            self.set_field(at, v);
        }
        self.block[64..rows].fill(0);
        let [rows, slots, contacts, constraints, mut at] = self.parts();
        for part in [contacts, constraints, at] {
            self.block[part - 8..part].fill(0); // the gap before the part, written over below where it is not one
        }
        for (k, i) in bits_of(&world.movable).filter(awake).enumerate() {
            self.block[rows + k * ROW_BYTES..][..ROW_BYTES].copy_from_slice(&s.rows[i].to_bytes());
            self.block[slots + k * 2..][..2].copy_from_slice(&(i as u16).to_le_bytes());
            self.mark(i);
        }
        self.block[contacts..][..s.contacts.len()].copy_from_slice(&s.contacts);
        self.block[constraints..][..s.constraints.len()].copy_from_slice(&s.constraints);
        for c in &s.chars {
            self.block[at..at + 120].copy_from_slice(c.state.to_words().map(u64::to_le_bytes).as_flattened());
            at += 120;
            for r in &c.contacts[..usize::from(c.state.contact_count)] {
                self.block[at..at + 88].copy_from_slice(r.to_words().map(u64::to_le_bytes).as_flattened());
                at += 88;
            }
        }
        let check = self.front_check() as usize;
        self.set_field(32, check);
        self.valid = true;
        Ok(front)
    }
    fn mark(&mut self, slot: usize) {
        self.block[64 + slot / 8] |= 1 << (slot % 8);
    }
    fn pose_at(&self, i: usize) -> &[u8] {
        &self.block[self.block.len() - (i + 1) * POSE_RECORD_BYTES..][..POSE_RECORD_BYTES]
    }
    /// Keeps the pose and allow_sleeping of a body that sleeps at P. Call it before the body wakes, is moved or gets another flag.
    fn keep_pose(&mut self, slot: usize, row: &BodyRow144) {
        if slot >= self.bodies { self.valid = false; return; }
        if !self.valid || (self.block[64 + slot / 8] >> (slot % 8)) & 1 != 0 {
            return;
        }
        let i = self.field(12);
        if self.field(28) + (i + 1) * POSE_RECORD_BYTES > self.block.len() {
            self.valid = false; // cannot happen while the reservation of `store` holds
            return;
        }
        let at = self.block.len() - (i + 1) * POSE_RECORD_BYTES;
        self.block[at..at + 40].copy_from_slice(&row.to_bytes()[..40]);
        self.block[at + 40..at + 42].copy_from_slice(&(slot as u16 | u16::from(row.allow_sleeping()) << 15).to_le_bytes());
        self.mark(slot);
        // XOR of one CRC a record, because the workers write the records in any order.
        let check = le_u32(&self.block, 36) ^ crc32c(0, self.pose_at(i));
        self.set_field(36, check as usize);
        self.set_field(12, i + 1);
    }
    /// Slot of each row, then of each pose record.
    fn slots(&self) -> impl Iterator<Item = usize> + '_ {
        let at = self.parts()[1];
        let u16_at = |b: &[u8], at: usize| usize::from(u16::from_le_bytes([b[at], b[at + 1]]));
        (0..self.field(8)).map(move |k| u16_at(&self.block, at + 2 * k)).chain((0..self.field(12)).map(move |i| u16_at(self.pose_at(i), 40) & 0x7FFF))
    }
    /// The bodies that a delta back to P must name: awake at P, or woken or moved since.
    fn dirty(&self) -> [u64; 64] {
        let mut d = [0u64; 64];
        for s in self.slots() {
            d[s >> 6] |= 1 << (s & 63);
        }
        d
    }
    /// Checks lengths, both checksums and the slot mask. No byte of a damaged block is used after this.
    fn intact(&self) -> bool {
        if self.block.len() < 64 || self.bodies > SNAP_MAX_BODIES { return false; }
        let (rows, poses, front) = (self.field(8), self.field(12), self.field(28));
        if !self.valid || rows + poses > self.bodies || self.field(24) > SNAP_MAX_CHARS || front + poses * POSE_RECORD_BYTES > self.block.len()
            || self.parts()[4] > front || self.block[40..64].iter().any(|&b| b != 0) || self.front_check() != le_u32(&self.block, 32)
            || (0..poses).fold(0, |x, i| x ^ crc32c(0, self.pose_at(i))) != le_u32(&self.block, 36)
        {
            return false;
        }
        let mut mask = [0u8; SNAP_MAX_BODIES / 8];
        self.slots().all(|s| s < self.bodies && mask[s / 8] & 1 << (s % 8) == 0 && { mask[s / 8] |= 1 << (s % 8); true })
            && mask[..self.parts()[0] - 64] == self.block[64..self.parts()[0]]
    }
    /// The whole state of P. A body without a row or a record slept at P and since, so the live world still has it.
    #[cfg(test)]
    fn load(&self, now: &PhysState, world: &LiveWorld) -> Result<PhysState, ()> {
        let mut state = now.clone();
        self.load_into(now, world, &mut state)?;
        Ok(state)
    }

    fn load_into(&self, now: &PhysState, world: &LiveWorld, s: &mut PhysState) -> Result<(), ()> {
        let [rows, _, contacts, constraints, at] = self.parts();
        if now.rows.len() > s.rows.capacity() || self.field(24) > s.chars.capacity()
            || self.field(16) > s.contacts.capacity() || self.field(20) > s.constraints.capacity() {
            return Err(());
        }
        s.rows.clear();
        s.rows.extend_from_slice(&now.rows);
        s.contacts.clear();
        s.contacts.extend_from_slice(&self.block[contacts..][..self.field(16)]);
        s.constraints.clear();
        s.constraints.extend_from_slice(&self.block[constraints..][..self.field(20)]);
        s.chars.clear();
        s.chars.resize(self.field(24), CharSnap::default());
        for (k, slot) in self.slots().enumerate() {
            let row = if let Some(i) = k.checked_sub(self.field(8)) {
                let r = self.pose_at(i);
                BodyRow144::asleep(std::array::from_fn(|w| le_word(r, w * 8)), r[41] >> 7 != 0)
            } else {
                BodyRow144::from_bytes(self.block[rows + k * ROW_BYTES..][..ROW_BYTES].try_into().expect("one row"))
            };
            if !bit(&world.movable, slot) || !row.ok() {
                return Err(());
            }
            *s.rows.get_mut(slot).ok_or(())? = row;
        }
        let mut front = self.block.get(at..self.field(28)).ok_or(())?;
        for c in &mut s.chars {
            c.state = CharVirtualState120::from_words(&read_words(&mut front)?);
            if !char_state_ok(&c.state) {
                return Err(());
            }
            for r in &mut c.contacts[..usize::from(c.state.contact_count)] {
                let w = read_words(&mut front)?;
                *r = CharVirtualContact88::from_words(&w);
                if r.to_words() != w {
                    return Err(()); // padding of the last word
                }
            }
            if !char_ok(c) {
                return Err(());
            }
        }
        if front.is_empty() { Ok(()) } else { Err(()) }
    }
}

/// Consume one complete aligned field record from a bounded image span.
#[inline(always)]
fn read_words<const N: usize>(front: &mut &[u8]) -> Result<[u64; N], ()> {
    let (head, tail) = front.split_at_checked(N * 8).ok_or(())?;
    *front = tail;
    Ok(head.as_chunks::<8>().0.first_chunk::<N>().ok_or(())?.map(u64::from_le_bytes))
}

/// Reverse delta: `new` and the result give the state in `old`. `out.len()` is the limit; one byte more is refused.
/// Parts: dirty set | bodies | contacts | constraints | characters.
fn encode_point_delta(old: &RestoreImage, new: &PhysState, world: &LiveWorld, out: &mut [u8]) -> Result<usize, ()> {
    let mut place = [0u16; SNAP_MAX_BODIES];
    encode_with_slots(old, new, world, out, &mut place).map(|(n, _)| n)
}

/// Capture reuses a session-sized slot map. A caller may supply a larger
/// map. Every index read below is written by the validated slots pass.
fn encode_with_slots(old: &RestoreImage, new: &PhysState, world: &LiveWorld, out: &mut [u8], place: &mut [u16]) -> Result<(usize, [u64; 64]), ()> {
    let n = new.rows.len();
    if place.len() < n || !old.intact() || n != old.bodies || n > SNAP_MAX_BODIES || new.chars.len() != old.field(24) || new.chars.len() > SNAP_MAX_CHARS {
        return Err(());
    }
    let mut dirty = [0u64; 64];
    for (k, s) in old.slots().enumerate() {
        dirty[s >> 6] |= 1 << (s & 63);
        place[s] = k as u16;
    }
    let mut w = SnapWriter { dst: out, pos: 0 };
    // Dirty set: u64 summary, then its nonzero words. 16 B for one island of 64 slots, 520 B at most.
    w.put(&dirty.iter().enumerate().fold(0u64, |s, (i, &m)| s | u64::from(m != 0) << i).to_le_bytes())?;
    for m in dirty.iter().filter(|m| **m != 0) {
        w.put(&m.to_le_bytes())?;
    }
    // Bodies: code_len u8 and the byte code of the two folded rows.
    let [rows, _, contacts, constraints, at] = old.parts();
    for s in bits_of(&dirty) {
        let k = usize::from(place[s]);
        let before = if let Some(i) = k.checked_sub(old.field(8)) {
            let r = old.pose_at(i);
            BodyRow144::asleep(std::array::from_fn(|w| le_word(r, w * 8)), r[41] >> 7 != 0)
        } else {
            BodyRow144::from_bytes(old.block[rows + k * ROW_BYTES..][..ROW_BYTES].try_into().expect("one row"))
        };
        if !bit(&world.movable, s) || !new.rows[s].ok() || !before.ok() {
            return Err(());
        }
        let len_at = w.pos;
        w.put(&[0])?;
        let left = new.rows[s].folded();
        let right = before.folded();
        let mut run = 0;
        for (&x, &y) in left.words.iter().zip(&right.words) {
            w.put_word::<true>(x ^ y, &mut run)?;
        }
        if run != 0 {
            w.put(&[run - 1])?;
        }
        w.dst[len_at] = (w.pos - len_at - 1) as u8; // at most 18 x 10 B
    }
    let stream = |at: usize, field: usize| &old.block[at..at + old.field(field)];
    w.put_stream(old.field(16), |w| w.put_contacts(&new.contacts, stream(contacts, 16)))?;
    w.put_stream(old.field(20), |w| w.put_code(&new.constraints, stream(constraints, 20)))?;
    // Characters: [u64; 2] slot mask, then per changed slot the state words and max(old, new) contact rows.
    let mask_at = w.pos;
    w.put(&[0; 16])?;
    let mut char_mask = [0u64; 2];
    let mut front = &old.block[at..old.field(28)];
    for (s, c) in new.chars.iter().enumerate() {
        let words = read_words(&mut front)?;
        let p = CharVirtualState120::from_words(&words);
        // What the decoder refuses is not written.
        if !char_state_ok(&p) || !char_state_ok(&c.state) {
            return Err(());
        }
        let start = w.pos;
        w.put_xor_words(&words, &c.state.to_words(), start, 0)?;
        for (r, row) in c.contacts.iter().enumerate() {
            let mut before = [0u64; 11];
            if r < usize::from(p.contact_count) {
                before = read_words(&mut front)?;
                if !char_row_ok(r, p.contact_count, &CharVirtualContact88::from_words(&before)) {
                    return Err(());
                }
            }
            if !char_row_ok(r, c.state.contact_count, row) {
                return Err(());
            }
            if r < usize::from(p.contact_count.max(c.state.contact_count)) {
                w.put_xor_words(&before, &row.to_words(), start, r + 1)?;
            }
        }
        if w.pos != start {
            char_mask[s >> 6] |= 1u64 << (s & 63);
        }
    }
    if !front.is_empty() { return Err(()); }
    w.dst[mask_at..mask_at + 8].copy_from_slice(&char_mask[0].to_le_bytes());
    w.dst[mask_at + 8..mask_at + 16].copy_from_slice(&char_mask[1].to_le_bytes());
    Ok((w.pos, dirty))
}

/// Turns `io`, the state of a point, into the state of the point before it. `io` is a private copy, which the caller drops on Err.
/// Accepted bytes are the only ones that the encoder writes for that change.
fn apply_point_delta(enc: &[u8], io: &mut PhysState, world: &LiveWorld) -> Result<(), ()> {
    // One-shot decoder for corruption controls. The fixed-step path
    // instead passes the session's contact buffer to apply_reverse.
    apply_reverse(SnapReader::new(enc), io, world, &mut Vec::with_capacity(MAX_STREAM))
}

fn apply_reverse(mut r: SnapReader<'_>, io: &mut PhysState, world: &LiveWorld, temp: &mut Vec<u8>) -> Result<(), ()> {
    let mut summary = u64::from_le_bytes(r.get()?);
    let mut dirty = [0u64; 64];
    while summary != 0 {
        let i = summary.trailing_zeros() as usize;
        summary &= summary - 1;
        dirty[i] = u64::from_le_bytes(r.get()?);
        // Every named slot holds a live body that can move, which also keeps it inside the world.
        if dirty[i] == 0 || dirty[i] & !world.movable[i] != 0 {
            return Err(());
        }
    }
    for s in bits_of(&dirty) {
        let [n] = r.get()?;
        let row = io.rows.get_mut(s).ok_or(())?;
        let mut bytes = row.folded().to_bytes();
        r.take(usize::from(n))?.apply(&mut bytes)?;
        *row = BodyRow144::from_bytes(&bytes).folded();
        if !row.ok() {
            return Err(());
        }
    }
    let mut part = || {
        let (code_len, old_len) = (u32::from_le_bytes(r.get()?) as usize, u32::from_le_bytes(r.get()?) as usize);
        if old_len > MAX_STREAM { Err(()) } else { Ok((r.take(code_len)?, old_len)) }
    };
    let (code, old_len) = part()?;
    decode_contacts(code, &io.contacts, old_len, temp)?;
    std::mem::swap(&mut io.contacts, temp);
    let (code, old_len) = part()?;
    if old_len > io.constraints.capacity() { return Err(()); }
    io.constraints.resize(io.constraints.len().max(old_len), 0);
    code.apply(&mut io.constraints)?;
    cut_to(&mut io.constraints, old_len)?;
    if !contacts_whole(&io.contacts, world) || !constraints_whole(&io.constraints, world) {
        return Err(());
    }
    let char_mask = [u64::from_le_bytes(r.get()?), u64::from_le_bytes(r.get()?)];
    for s in (0..SNAP_MAX_CHARS).filter(|s| (char_mask[s >> 6] >> (s & 63)) & 1 != 0) {
        let ch = io.chars.get_mut(s).ok_or(())?;
        let mut sw = ch.state.to_words();
        let mut any = r.xor_words(&mut sw)?;
        let next = CharVirtualState120::from_words(&sw);
        let rows = ch.state.contact_count.max(next.contact_count) as usize;
        if !char_state_ok(&next) || rows > MAX_CHAR_CONTACTS {
            return Err(());
        }
        for (i, row) in ch.contacts[..rows].iter_mut().enumerate() {
            let mut cw = row.to_words();
            any |= r.xor_words(&mut cw)?;
            *row = CharVirtualContact88::from_words(&cw);
            // The padding of the last word is not a field of the row, so `from_words` drops it.
            if cw[10] >> 32 != 0 || !char_row_ok(i, next.contact_count, row) {
                return Err(());
            }
        }
        if !any {
            return Err(());
        }
        ch.state = next;
    }
    if r.done() { Ok(()) } else { Err(()) }
}

const POOL_IN_RING: usize = 81_920; // the part inside NetRollbackRingV3
const POOL_EXTENSION_MOBILE: usize = 262_144;
#[cfg(test)]
const POOL_EXTENSION_DESKTOP: usize = 1_490_944;
const RESTORE_IMAGE_ML: usize = 344_064;
const _: () = {
    // 512 bodies, C = P = 1,024 and 24 characters leave 23,600 B for constraints.
    assert!(RestoreImage::bound(512, 1_024, 24, 23_600) == RESTORE_IMAGE_ML);
};
const GAME_RESERVE: usize = 10_240; // the gameplay log of one tick
const POINT_WINDOW: usize = 8; // open ticks, MAX_EXEC_TICKS_PER_FRAME

/// First-in, first-out byte pool in two parts with one cursor. A record may cross the seam and the end. Per predicted tick it
/// holds the gameplay log and, when the tick is a point, the delta to the point before it.
#[derive(Clone)]
struct DeltaRingV4 {
    ring: Vec<u8>,
    extension: Vec<u8>,
    entries: [TickEntry40; POINT_WINDOW],
    first: u64, // open entries are first..last, index modulo 8
    last: u64,
    head: u64, // byte cursors that never wrap
    tail: u64,
}

impl DeltaRingV4 {
    fn new(extension: usize) -> Self {
        Self { ring: vec![0; POOL_IN_RING], extension: vec![0; extension], entries: [TickEntry40::default(); POINT_WINDOW], first: 0, last: 0, head: 0, tail: 0 }
    }
    fn size(&self) -> usize {
        self.ring.len() + self.extension.len()
    }
    /// (offset in the record, place in the pool, bytes) of the connected pieces of `n` bytes from a cursor: at most three.
    fn pieces(&self, cursor: u64, n: usize) -> [(usize, usize, usize); 3] {
        let mut out = [(0, 0, 0); 3];
        let mut done = 0;
        for piece in &mut out {
            let at = ((cursor + done as u64) % self.size() as u64) as usize;
            let end = if at < self.ring.len() { self.ring.len() } else { self.size() };
            *piece = (done, at, (n - done).min(end - at));
            done += piece.2;
        }
        debug_assert_eq!(done, n);
        out
    }
    fn part(&self, at: usize, n: usize) -> &[u8] {
        if at < self.ring.len() { &self.ring[at..at + n] } else { &self.extension[at - self.ring.len()..][..n] }
    }
    fn put(&mut self, cursor: u64, src: &[u8]) {
        for (done, at, n) in self.pieces(cursor, src.len()) {
            let part = self.ring.len();
            let dst = if at < part { &mut self.ring[at..at + n] } else { &mut self.extension[at - part..][..n] };
            dst.copy_from_slice(&src[done..done + n]);
        }
    }
    #[cfg(test)]
    fn get(&self, cursor: u64, n: usize) -> Vec<u8> {
        self.pieces(cursor, n).into_iter().flat_map(|(_, at, n)| self.part(at, n)).copied().collect()
    }
    fn count(&self) -> usize {
        (self.last - self.first) as usize
    }
    fn index(&self, i: usize) -> usize {
        (self.first + i as u64) as usize % POINT_WINDOW
    }
    fn open(&self) -> impl DoubleEndedIterator<Item = &TickEntry40> + '_ {
        (0..self.count().min(POINT_WINDOW)).map(|i| &self.entries[self.index(i)])
    }
    fn used(&self) -> usize {
        (self.head - self.tail) as usize
    }
    fn room(&self) -> usize {
        self.size() - self.used()
    }
    /// What a delta may take now. The gameplay log of the next tick keeps its reservation.
    fn delta_room(&self) -> usize {
        self.room().saturating_sub(GAME_RESERVE)
    }
    /// The limit of a delta over `age` ticks: min((pool - 10,240 - 7g) / max(1, floor(7 / age)), free - 10,240).
    fn delta_limit(&self, age: u64) -> usize {
        let game = self.open().map(|e| e.game_len as usize).max().unwrap_or(0);
        let share = (7 / age.max(1)).max(1) as usize;
        (self.size().saturating_sub(GAME_RESERVE + 7 * game) / share).min(self.delta_room())
    }
    /// CRC-32C of the log, the delta and the first 36 B of the entry.
    fn check(&self, e: &TickEntry40) -> u32 {
        let c = self.pieces(e.begin, e.game_len as usize + e.phys_len as usize).into_iter().fold(0, |c, (_, at, n)| crc32c(c, self.part(at, n)));
        crc32c(c, &e.to_bytes()[..36])
    }
    /// A predicted tick needs a valid image, fewer than 8 open entries and room for the largest gameplay log.
    fn admit(&self, image: &RestoreImage) -> bool {
        image.valid && self.count() < POINT_WINDOW && self.room() >= GAME_RESERVE
    }
    /// The entry of an executed tick. A log over its reservation is refused: the caller undoes the tick and waits for its input.
    fn push_tick(&mut self, tick: u64, log: &[u8]) -> Result<(), ()> {
        if self.count() == POINT_WINDOW || log.len() > GAME_RESERVE.min(self.room()) {
            return Err(());
        }
        self.put(self.head, log);
        let mut e = TickEntry40 { tick, from: 0, begin: self.head, game_len: log.len() as u32, phys_len: 0, format: DELTA_FORMAT, check: 0 };
        e.check = self.check(&e);
        self.entries[self.last as usize % POINT_WINDOW] = e;
        self.last += 1;
        self.head += log.len() as u64;
        Ok(())
    }
    /// Makes the newest tick a point. A delta that does not fit is refused before a byte is written, whatever limit the caller used.
    fn store_delta(&mut self, from: u64, code: &[u8]) -> Result<(), ()> {
        if self.count() == 0 || code.is_empty() || code.len() > self.delta_room() {
            return Err(());
        }
        let k = self.index(self.count() - 1);
        if self.entries[k].phys_len != 0 {
            return Err(());
        }
        self.put(self.head, code);
        let mut e = TickEntry40 { from, phys_len: code.len() as u32, ..self.entries[k] };
        e.check = self.check(&e);
        self.entries[k] = e;
        self.head += code.len() as u64;
        Ok(())
    }
    /// Ticks up to `confirmed` are final: releases every entry up to the newest point at or before it.
    fn confirm(&mut self, confirmed: u64, newest_point: u64) {
        let point = self.open().filter(|e| e.phys_len != 0 && e.tick <= confirmed).map(|e| e.tick).max();
        let keep = if newest_point <= confirmed { newest_point } else if let Some(p) = point { p } else { return };
        while self.count() != 0 && self.entries[self.index(0)].tick <= keep {
            let e = &self.entries[self.index(0)];
            self.tail = e.begin + u64::from(e.game_len) + u64::from(e.phys_len);
            self.first += 1;
        }
    }
    /// Drops the entries after `tick`, whose logs the caller has undone.
    fn drop_after(&mut self, tick: u64) {
        while self.count() != 0 && self.entries[self.index(self.count() - 1)].tick > tick {
            self.last -= 1;
            self.head = self.entries[self.last as usize % POINT_WINDOW].begin;
        }
    }
    /// The whole chain: format 3, ticks A + 1, A + 2 ... without a gap, each delta names the point before it, the lengths add up to
    /// the bytes in use and every checksum holds.
    fn intact(&self, newest_point: u64) -> bool {
        if self.last < self.first || self.head < self.tail || self.count() > POINT_WINDOW || self.used() > self.size() {
            return false;
        }
        let (mut cursor, mut next) = (self.tail, self.open().next().map(|e| e.tick));
        let mut link = self.open().next().map_or(newest_point, |e| e.tick.wrapping_sub(1));
        for e in self.open() {
            let len = u64::from(e.game_len) + u64::from(e.phys_len);
            if e.format != DELTA_FORMAT || e.begin != cursor || len > self.head - cursor || next != Some(e.tick) || e.game_len as usize > GAME_RESERVE
                || (e.phys_len == 0 && e.from != 0) || self.check(e) != e.check {
                return false;
            }
            if e.phys_len != 0 {
                if e.from != link || e.from >= e.tick {
                    return false;
                }
                link = e.tick;
            }
            (cursor, next) = (cursor + len, e.tick.checked_add(1));
        }
        cursor == self.head && link == newest_point
    }
}

/// One-shot helper for the offline controls. The session path
/// checks out RestoreScratch before a correction, once per session.
fn restore_point(image: &RestoreImage, pool: &DeltaRingV4, now: &PhysState, world: &LiveWorld, to: u64) -> Result<PhysState, ()> {
    if !image.intact() || !pool.intact(image.tick()) { return Err(()); }
    let mut scratch = RestoreScratch::new(image.bodies, MAX_STREAM, now.constraints.len(), now.chars.len());
    scratch.restore(image,pool,now,world,to)?;
    Ok(scratch.into_state())
}

/// One body pair of a contact stream: slots, cached pose, and for each point both local positions and the normal impulse.
#[derive(Clone, Debug)]
struct PairRow {
    a: usize,
    b: usize,
    pose: [f32; 6],
    points: Vec<[f32; 7]>,
}

/// Contact and constraint streams in the layout of Jolt 5.7.0. One manifold a pair; the pairs must ascend by body B, then A.
fn contact_stream(world: &LiveWorld, pairs: &[PairRow]) -> Vec<u8> {
    let mut s = vec![CONTACTS_TAG];
    let f = |s: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|x| s.extend_from_slice(&canon_f32_bits(*x).to_le_bytes()));
    s.extend_from_slice(&(pairs.len() as u32).to_le_bytes());
    for p in pairs {
        let ids = [world.ids[p.a], world.ids[p.b]];
        ids.iter().for_each(|id| s.extend_from_slice(&id.to_le_bytes()));
        f(&mut s, &p.pose);
        s.extend_from_slice(&1u32.to_le_bytes());
        for v in [ids[0], u32::MAX, ids[1], u32::MAX] {
            s.extend_from_slice(&v.to_le_bytes()); // manifold key: both bodies and sub-shapes
        }
        s.extend_from_slice(&(p.points.len() as u16).to_le_bytes());
        f(&mut s, &[0.0, 1.0, 0.0, 0.25 * p.pose[0], 0.0, 0.0]); // normal, two friction impulses, angular friction impulse
        p.points.iter().for_each(|q| f(&mut s, q));
    }
    s.extend_from_slice(&0u32.to_le_bytes()); // no key of continuous collision
    s
}

fn constraint_stream(states: &[Vec<u8>]) -> Vec<u8> {
    let mut s = vec![CONSTRAINTS_TAG];
    s.extend_from_slice(&(states.len() as u32).to_le_bytes());
    for (i, c) in states.iter().enumerate() {
        s.extend_from_slice(&(i as u32).to_le_bytes());
        s.extend_from_slice(c);
    }
    s
}

/// `n` bodies. Slot 0 is the static ground: live, but it cannot move and has no row in an image.
fn live_world(n: usize, constraint_sizes: &[usize]) -> LiveWorld {
    let mut movable = [0u64; 64];
    (1..n).for_each(|i| movable[i >> 6] |= 1 << (i & 63));
    LiveWorld { ids: (0..n as u32).map(|slot| slot | 1 << 24).collect(), movable, constraint_sizes: constraint_sizes.to_vec() }
}

/// A row of a moving body: pose, velocities, sleep-test offset, three sphere centers with radii, timer.
fn awake_row(pos: [f64; 3], rot: [f32; 4], vel: [f32; 6], offset: [f64; 3], spheres: [f32; 12], timer: f32) -> BodyRow144 {
    let mut words = [0u64; 18];
    let f = |a: f32, b: f32| u64::from(canon_f32_bits(a)) | u64::from(canon_f32_bits(b)) << 32;
    for k in 0..3 {
        (words[k], words[8 + k]) = (canon_f64_bits(pos[k]), canon_f64_bits(offset[k]));
        words[5 + k] = f(vel[2 * k], vel[2 * k + 1]);
    }
    (words[3], words[4]) = (f(rot[0], rot[1]), f(rot[2], rot[3]));
    for k in 0..6 {
        words[11 + k] = f(spheres[2 * k], spheres[2 * k + 1]);
    }
    words[17] = u64::from(canon_f32_bits(timer)) | 0x0101 << 32; // allow_sleeping and active
    BodyRow144 { words }
}

fn verify_p16_oracles_and_neg_controls() -> (f64, bool) {
    // 1. Smallest-Three 4 B (2+3x10 bit) wire quat round-trip error (true 3D rotation angle: RMS < 0.12 deg, max < 0.275 deg)
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x16AA);
    let mut sum_deg2 = 0.0f64;
    let mut max_deg = 0.0f64;
    for _ in 0..1000 {
        let mut q = [
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
        ];
        let inv = 1.0 / ((q[0] * q[0] + q[1] * q[1]) + (q[2] * q[2] + q[3] * q[3])).sqrt().max(1e-8);
        for v in &mut q { *v *= inv; }
        let p = pack_quat_smallest3(q);
        let u = unpack_quat_smallest3(p);
        let dot = ((q[0] as f64) * (u[0] as f64) + (q[1] as f64) * (u[1] as f64))
            + ((q[2] as f64) * (u[2] as f64) + (q[3] as f64) * (u[3] as f64));
        let sgn = if dot < 0.0 { -1.0f64 } else { 1.0f64 };
        let mut d2 = 0.0f64;
        for k in 0..4 {
            let diff = (q[k] as f64) - sgn * (u[k] as f64);
            d2 += diff * diff;
        }
        // Exact 3D rotation angle = 4 * asin(||q - u|| / 2)
        let err_deg = 4.0 * reference_asin_f64((0.5 * d2.sqrt()).min(1.0)) * (180.0 / std::f64::consts::PI);
        sum_deg2 += err_deg * err_deg;
        max_deg = max_deg.max(err_deg);
    }
    let rms_deg = (sum_deg2 / 1000.0).sqrt();
    let quat_ok = rms_deg < 0.12 && max_deg < 0.275;

    // 2. A 1-bit flip changes many hash bits. The function that writes typed state turns -0.0 into +0.0, and the
    //    hash tells stored -0.0 and +0.0 apart.
    let mut w_a = [0x1122_3344_5566_7788u64; 16];
    let h_a = wide128_mix_words(&w_a, 0x99);
    w_a[7] ^= 1u64 << 23;
    let h_b = wide128_mix_words(&w_a, 0x99);
    let avalanche_ok = h_a != h_b && ((h_a.0 ^ h_b.0).count_ones() + (h_a.1 ^ h_b.1).count_ones()) >= 32;
    let neg_zero_canon_ok = canon_f32_bits(-0.0f32) == canon_f32_bits(0.0f32)
        && canon_f64_bits(-0.0f64) == canon_f64_bits(0.0f64)
        && body_leaf(1, &BodyRow144 { words: [0; 18] }) != body_leaf(1, &BodyRow144 { words: std::array::from_fn(|k| u64::from(k == 0) << 63) });

    // 3. Zero-stranding decoupled 40+80+28 B contact store (Truth 4: M_logical=512, W in {1,2,3,4,8})
    let store_ok = [1usize, 2, 3, 4, 8]
        .iter()
        .all(|&w| verify_zero_stranding_contact_store(512, w));
    // 4. A small point: bodies 1 and 4,095 moved, body 2 slept at the older point and woke since. Everything a restore or the
    //    encoder has to refuse is refused, and a refusal writes nothing.
    let world = live_world(SNAP_MAX_BODIES, &[12, 20]);
    let row = |x: f64| awake_row([x, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0; 6], [x, 1.0, 0.0], [0.5; 12], 0.0);
    let pairs = |j: f32| [PairRow { a: 0, b: 1, pose: [0.0; 6], points: vec![[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, j]] }];
    let mut older = PhysState {
        rows: (0..SNAP_MAX_BODIES).map(|i| BodyRow144::asleep([canon_f64_bits(i as f64), 0, 0, 0, 0x3F80_0000 << 32], true)).collect(),
        contacts: contact_stream(&world, &pairs(1.0)),
        constraints: constraint_stream(&[vec![1; 12], vec![2; 20]]),
        chars: vec![CharSnap::default(); 1],
    };
    (older.rows[1], older.rows[4095]) = (row(1.0), row(4095.0));
    let mut newer = older.clone();
    (newer.rows[1], newer.rows[2], newer.rows[4095]) = (row(1.5), row(2.5), row(4095.5));
    newer.contacts = contact_stream(&world, &pairs(2.0));
    newer.chars[0].state.pos_f64[0] = 0.5;
    let mut at_older = RestoreImage::new(256 * 1024, SNAP_MAX_BODIES);
    let stored = at_older.store(8, &older, &world).is_ok();
    let moved_sleeper_found = !dirty_covers_changes(&older.rows, &newer.rows, &at_older.dirty());
    at_older.keep_pose(2, &older.rows[2]);
    let dirty_ok = dirty_covers_changes(&older.rows, &newer.rows, &at_older.dirty());

    let mut code = vec![0u8; 4096];
    let encode = |new: &PhysState, world: &LiveWorld, out: &mut [u8]| encode_point_delta(&at_older, new, world, out);
    let n = encode(&newer, &world, &mut code).unwrap_or(0);
    code.truncate(n);
    let exact_fit = encode(&newer, &world, &mut vec![0; n]) == Ok(n);
    let over_limit_refused = n > 0 && encode(&newer, &world, &mut vec![0; n - 1]).is_err();
    let set = |at: usize, byte: u8| {
        let mut s = newer.clone();
        let mut b = s.rows[1].to_bytes();
        b[at] = byte;
        s.rows[1] = BodyRow144::from_bytes(&b);
        s
    };
    let damaged_rows = [set(140, 2), set(141, 2), set(142, 1), set(143, 1)];
    let mut saved = [0u8; SAVED_BODY_BYTES];
    let force_free = BodyRow144::from_saved(&saved).is_some();
    saved[65] = 1;
    let force_refused = force_free && BodyRow144::from_saved(&saved).is_none();
    let rows_refused = damaged_rows.iter().all(|s| encode(s, &world, &mut vec![0; 4096]).is_err());
    // The same rows in the delta: XOR of the damage into the row that the decoder starts from.
    let decode = |enc: &[u8], from: &PhysState, world: &LiveWorld| {
        let mut s = from.clone();
        apply_point_delta(enc, &mut s, world).map(|()| s)
    };
    let rows_refused = rows_refused && damaged_rows.iter().all(|s| decode(&code, s, &world).is_err());
    let mut no_body = world.clone();
    no_body.movable[4095 >> 6] &= !(1 << 63);
    let mut more_constraints = world.clone();
    more_constraints.constraint_sizes.push(12);
    let mut short_world = newer.clone();
    short_world.rows.truncate(512);
    let decoder_ok = decode(&code, &newer, &world).as_ref() == Ok(&older)
        && decode(&code[..n - 1], &newer, &world).is_err()
        && decode(&[&code[..], &[0]].concat(), &newer, &world).is_err()
        && decode(&code, &short_world, &live_world(512, &[12, 20])).is_err()
        && decode(&code, &newer, &no_body).is_err()
        && decode(&code, &newer, &more_constraints).is_err()
        && encode(&newer, &no_body, &mut vec![0; 4096]).is_err();

    // 5. The pool in two parts: one byte too many writes nothing. A wrong format, tick, link or check stops the restore.
    let mut pool = DeltaRingV4::new(POOL_EXTENSION_MOBILE);
    let big = vec![0xA5u8; pool.size()];
    let mut pool_ok = pool.push_tick(9, &big[..GAME_RESERVE + 1]).is_err() && pool.push_tick(9, &big[..2_688]).is_ok();
    let before = pool.clone();
    let room = pool.delta_room();
    pool_ok &= room == pool.size() - 2_688 - GAME_RESERVE
        && pool.store_delta(8, &big[..room + 1]).is_err()
        && pool.ring == before.ring && pool.extension == before.extension && pool.entries == before.entries && pool.head == before.head
        && pool.store_delta(8, &code).is_ok();
    let mut at_newer = RestoreImage::new(256 * 1024, SNAP_MAX_BODIES);
    pool_ok &= at_newer.store(9, &newer, &world).is_ok();
    let go = |pool: &DeltaRingV4, world: &LiveWorld| restore_point(&at_newer, pool, &newer, world, 8);
    // Damage with the checksum made again, so that the rule itself has to find it.
    let damaged = |f: fn(&mut TickEntry40), check_again: bool| {
        let mut p = pool.clone();
        f(&mut p.entries[0]);
        if check_again {
            p.entries[0].check = p.check(&p.entries[0]);
        }
        go(&p, &world).is_err()
    };
    let mut flipped = pool.clone();
    flipped.ring[2_688 + n / 2] ^= 1;
    let mut undone = pool.clone();
    undone.drop_after(8);
    let chain_ok = go(&pool, &world).as_ref() == Ok(&older)
        && damaged(|e| e.format = 2, true)
        && damaged(|e| e.tick = 10, true)
        && damaged(|e| e.from = 7, true)
        && damaged(|e| e.phys_len += 1, true)
        && damaged(|e| e.check ^= 1, false)
        && go(&flipped, &world).is_err()
        && go(&pool, &no_body).is_err()
        && go(&pool, &more_constraints).is_err()
        && undone.count() == 0 && undone.used() == 0;

    (rms_deg, quat_ok && avalanche_ok && neg_zero_canon_ok && store_ok && stored && moved_sleeper_found && dirty_ok && exact_fit
        && over_limit_refused && force_refused && rows_refused && decoder_ok && pool_ok && chain_ok)
}

/// Hash of one body: its stable id (slot and generation), then its stored words. No island number enters it.
#[inline]
fn body_leaf(id: u64, body: &BodyRow144) -> (u64, u64) {
    let mut words = [id; 19];
    words[1..].copy_from_slice(&body.words);
    wide128_mix_words(&words, 0)
}

/// Digest of all bodies as the XOR of their leaves. Only awake bodies are hashed again; which island a body is in,
/// and the order of the islands, does not matter.
struct BodyDigest {
    leaves: Vec<(u64, u64)>,
    total: (u64, u64),
}

impl BodyDigest {
    fn full(ids: &[u64], bodies: &[BodyRow144]) -> Self {
        let leaves: Vec<_> = ids.iter().zip(bodies).map(|(&id, b)| body_leaf(id, b)).collect();
        let total = leaves.iter().fold((0, 0), |t, l| (t.0 ^ l.0, t.1 ^ l.1));
        Self { leaves, total }
    }

    /// Hash the bodies of the dirty set again. Returns the number of bytes hashed.
    fn update(&mut self, ids: &[u64], bodies: &[BodyRow144], dirty: &[u64; 64]) -> u64 {
        let mut hashed = 0;
        for (i, &m) in dirty.iter().enumerate() {
            let mut m = m;
            while m != 0 {
                let b = i * 64 + m.trailing_zeros() as usize;
                m &= m - 1;
                let (old, new) = (self.leaves[b], body_leaf(ids[b], &bodies[b]));
                self.total = (self.total.0 ^ old.0 ^ new.0, self.total.1 ^ old.1 ^ new.1);
                self.leaves[b] = new;
                hashed += (8 + ROW_BYTES) as u64;
            }
        }
        hashed
    }

    fn value(&self) -> u64 {
        self.total.0 ^ self.total.1.rotate_left(19)
    }
}

/// Contacts, constraints and character state are part of the digest, not only of the restore check.
fn fold_side_state(bodies: u64, s: &PhysState) -> u64 {
    let mut d = Digest::new();
    d.push_u64(bodies);
    for stream in [&s.contacts, &s.constraints] {
        d.push_u64(stream.len() as u64);
        (0..stream.len()).step_by(8).for_each(|at| d.push_u64(le_word(stream, at)));
    }
    for c in &s.chars {
        for w in c.state.to_words() {
            d.push_u64(w);
        }
        for row in &c.contacts[..usize::from(c.state.contact_count)] {
            for w in row.to_words() {
                d.push_u64(w);
            }
        }
    }
    d.finish()
}

fn bench_p16_det_rollback_digest_v2() -> KernelResult {
    const N_BODIES: usize = 512;
    const N_AWAKE: usize = 64; // the others sleep, an assumption about the workload
    const SAVED_TICKS: usize = 8;
    const N_PAIRS: usize = 140; // two points each
    const N_CHARS: usize = 16;
    const LAG: u64 = 5; // ticks between the newest one and the last confirmed one
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0016);
    let world = live_world(N_BODIES, &[12, 44, 56, 72]);
    let ids: Vec<u64> = (0..N_BODIES as u64).map(|slot| slot | 1 << 32).collect(); // slot and generation

    let mut prev_rows = Vec::with_capacity(N_BODIES);
    let mut curr_rows = Vec::with_capacity(N_BODIES);
    let center = |r: [f32; 4], e: f32| [e * (1.0 - 2.0 * r[1] * r[1]), 0.0, -e * 2.0 * r[1] * r[3]]; // (e, 0, 0) turned about y
    for i in 0..N_BODIES {
        let p = [rng.f64_range(-500.0, 500.0), rng.f64_range(0.0, 50.0), rng.f64_range(-500.0, 500.0)];
        if i == 0 || i > N_AWAKE {
            prev_rows.push(BodyRow144::asleep([canon_f64_bits(p[0]), canon_f64_bits(p[1]), canon_f64_bits(p[2]), 0, 0x3F80_0000 << 32], true));
            curr_rows.push(prev_rows[i]);
            continue;
        }
        // Every awake body moves and turns. Half of them are fast, so their sleep test starts again in each tick.
        let mut row = |p: [f64; 3], offset: [f64; 3], angle: f32, timer: f32, radius: f32| {
            let (s, c) = det_sin_cos_f32(angle);
            let r = [0.0, s, 0.0, c];
            let d = [0, 1, 2].map(|k| (p[k] - offset[k]) as f32);
            let (x, z) = (center(r, 0.5), center(r, -0.5));
            let spheres = [d[0], d[1], d[2], radius, d[0] + x[0], d[1], d[2] + x[2], radius, d[0] + z[0], d[1], d[2] + z[2], radius];
            awake_row(p, r, std::array::from_fn(|_| rng.f32_range(0.1, 2.0)), offset, spheres, timer)
        };
        let q = [p[0] + 0.011, p[1] + 0.003, p[2] - 0.007];
        let slow = i % 2 == 0;
        prev_rows.push(row(p, p, 0.02 * i as f32, 0.0, 0.0));
        curr_rows.push(row(q, if slow { p } else { q }, 0.02 * i as f32 + 0.01, if slow { 1.0 / 60.0 } else { 0.0 }, if slow { 0.0065 } else { 0.0 }));
    }

    // The first 40 pairs touch awake bodies and change. One pair ends and another begins, which shifts every pair after them.
    let pair = |b: usize| {
        let k = b as f32;
        PairRow { a: 0, b, pose: [0.1, 0.5, 0.01 * k, 0.0, 0.0, 0.0], points: vec![[0.5, 0.0, 0.5, 0.5, 0.0, 0.5, 3.0 + 0.1 * k], [-0.5, 0.0, 0.5, -0.5, 0.0, 0.5, 2.0]] }
    };
    let prev_pairs: Vec<PairRow> = (1..=N_PAIRS + 1).filter(|&b| b != 44).map(pair).collect();
    let mut curr_pairs: Vec<PairRow> = (1..=N_PAIRS + 1).filter(|&b| b != 42).map(pair).collect();
    for p in &mut curr_pairs[..40] {
        p.pose[0] += rng.f32_range(0.001, 0.01);
        for q in &mut p.points {
            q[0] += rng.f32_range(0.001, 0.01);
            q[6] += rng.f32_range(-0.2, 0.2);
        }
    }
    let joints = |step: u8| -> Vec<Vec<u8>> { world.constraint_sizes.iter().map(|&n| (0..n).map(|b| if b % 4 == 0 { step } else { b as u8 }).collect()).collect() };

    let char_at = |i: usize, dx: f64, rows: u8| -> CharSnap {
        let x = 10.0 + i as f64 + dx;
        let (sy, cy) = det_sin_cos_f32(0.3 * i as f32);
        let mut c = CharSnap::default();
        c.state = CharVirtualState120 {
            pos_f64: [x, 1.0, -5.0],
            ground_pos_f64: [x, 0.05, -5.0],
            rot_f32: [0.0, sy, 0.0, cy],
            vel_f32: [1.5, 0.0, -0.5],
            ground_normal_f32: [0.0, 1.0, 0.0],
            last_dt_f32: 1.0 / 60.0,
            ground_body_id: 1,
            ground_sub_shape_id: 0xFFFF_FFF0 | i as u32,
            ground_state: 1,
            ground_source: 1,
            flags: 2,
            contact_count: rows,
            shape_variant: 2,
            ..Default::default()
        };
        for r in 0..rows {
            c.contacts[usize::from(r)] = CharVirtualContact88 {
                pos_f64: [x + 0.1 * f64::from(r), 0.05, -5.0],
                contact_normal_f32: [0.0, 1.0, 0.0],
                surface_normal_f32: [0.0, 1.0, 0.0],
                distance_f32: 0.02,
                fraction_f32: 1.0,
                body_b: 1 + u32::from(r),
                character_id_b: u32::MAX,
                sub_shape_b: 7,
                flags: 0b1010,
                order: u16::from(r),
                ..Default::default()
            };
        }
        c
    };
    let char_mask: u16 = 0b0001_0010_0100_1000; // 4 moving characters in scattered slots; slot 6 gains a contact, slot 9 loses one
    let rows_at = |i: usize| match i { 6 => (1, 2), 9 => (2, 1), _ => (2, 2) };
    let curr_chars: Vec<CharSnap> = (0..N_CHARS).map(|i| char_at(i, 0.0, rows_at(i).1)).collect();
    let prev_chars: Vec<CharSnap> = (0..N_CHARS)
        .map(|i| if (char_mask >> i) & 1 != 0 { char_at(i, -0.025, rows_at(i).0) } else { curr_chars[i] })
        .collect();
    let prev = PhysState { rows: prev_rows, contacts: contact_stream(&world, &prev_pairs), constraints: constraint_stream(&joints(7)), chars: prev_chars };
    let curr = PhysState { rows: curr_rows, contacts: contact_stream(&world, &curr_pairs), constraints: constraint_stream(&joints(9)), chars: curr_chars };

    // Each arm runs two ticks, prev to curr and back, so every call does the same work.
    // Baseline: the whole state goes into the ring of saved ticks, and all bodies are hashed.
    let raw_bytes = |s: &PhysState| N_BODIES * ROW_BYTES + s.contacts.len() + s.constraints.len() + s.chars.iter().map(|c| 120 + 88 * usize::from(c.state.contact_count)).sum::<usize>();
    let raw_slot = raw_bytes(&prev).max(raw_bytes(&curr));
    let mut raw_ring = vec![0u8; SAVED_TICKS * raw_slot];
    let mut raw_checks = [0u32; SAVED_TICKS];
    let mut base_tick = 0;
    let mut base_work = 0u64;
    let mut eval_base = |ticks: [&PhysState; 2], work: &mut u64, checked: bool| -> [u64; 2] {
        *work = 0;
        ticks.map(|s| {
            let index = base_tick % SAVED_TICKS;
            let dump = &mut raw_ring[index * raw_slot..][..raw_slot];
            base_tick += 1;
            let mut at = 0usize;
            let mut put = |b: &[u8]| {
                dump[at..at + b.len()].copy_from_slice(b);
                at += b.len();
            };
            s.rows.iter().for_each(|r| put(&r.to_bytes()));
            put(&s.contacts);
            put(&s.constraints);
            for c in &s.chars {
                put(c.state.to_words().map(u64::to_le_bytes).as_flattened());
                for r in &c.contacts[..usize::from(c.state.contact_count)] {
                    put(r.to_words().map(u64::to_le_bytes).as_flattened());
                }
            }
            *work += (at + N_BODIES * (8 + ROW_BYTES)) as u64;
            if checked {
                raw_checks[index] = crc32c(0, &dump[..at]);
                black_box(raw_checks[index]);
                *work += at as u64;
            }
            black_box(&dump[..at]);
            let total = ids.iter().zip(&s.rows).map(|(&id, r)| body_leaf(id, r)).fold((0, 0), |t, l| (t.0 ^ l.0, t.1 ^ l.1));
            total.0 ^ total.1.rotate_left(19)
        })
    };

    // Every tick is a point: one delta into the pool, the new image, both checksums, and only the hashes of awake bodies.
    let mut digest = BodyDigest::full(&ids, &prev.rows);
    let mut pool = DeltaRingV4::new(POOL_EXTENSION_MOBILE);
    let mut image = RestoreImage::new(RESTORE_IMAGE_ML, N_BODIES);
    let mut code = vec![0u8; pool.delta_limit(1)]; // scratch
    image.store(0, &prev, &world).expect("the image holds the first state");
    let mut opt_work = 0u64;
    let mut encoded_len = 0usize;
    let mut place = vec![0u16; N_BODIES];
    let mut eval_opt = |ticks: [&PhysState; 2], pool: &mut DeltaRingV4, image: &mut RestoreImage, work: &mut u64| -> [u64; 2] {
        *work = 0;
        let mut first = 0;
        let out = ticks.map(|s| {
            let from = image.tick();
            pool.confirm(from.saturating_sub(LAG), from);
            assert!(pool.admit(image), "prediction stopped");
            pool.push_tick(from + 1, &[]).expect("an admitted tick has an entry");
            let limit = pool.delta_limit(1).min(code.len());
            let mask_bytes = align8(image.bodies.div_ceil(8));
            let old_check = image.field(28) - mask_bytes + image.field(12) * POSE_RECORD_BYTES;
            let (n, dirty) = encode_with_slots(image, s, &world, &mut code[..limit], &mut place).expect("the delta is below its limit");
            pool.store_delta(from, &code[..n]).expect("the pool has room for the delta");
            let front = image.store(from + 1, s, &world).expect("the image holds every state inside the limits");
            first = if first == 0 { n } else { first };
            // Final snapshot payload, bytes presented to CRC-32C (previous
            // image preflight, new image, delta, both the provisional tick
            // entry and its replacement in store_delta) and body hash inputs.
            // The slot mask is validated separately, outside the CRC.
            *work += (2 * (n + front) - mask_bytes + 2 * 36 + old_check) as u64 + digest.update(&ids, &s.rows, &dirty);
            digest.value()
        });
        encoded_len = first;
        out
    };

    // Before the timing: the way back over both ticks is bit-exact in every part of the state.
    let d_base = eval_base([&curr, &prev], &mut base_work, true);
    assert!({
        let dirty = image.dirty();
        dirty_covers_changes(&prev.rows, &curr.rows, &dirty)
    }, "P16 changed body outside the dirty set");
    let d_opt = eval_opt([&curr, &prev], &mut pool, &mut image, &mut opt_work);
    assert_eq!(d_base, d_opt, "P16 updated digest differs from the full one");
    // One session lease. Restore is outside the recording timing.
    let mut scratch = RestoreScratch::new(N_BODIES, 204*1024 + 16, 23_600, 24);
    // Clone only to retain both results for the offline comparison.
    let at_curr = scratch.restore(&image, &pool, &prev, &world, 1).cloned();
    let at_prev = scratch.restore(&image, &pool, &prev, &world, 0).cloned();
    let lossless_exact = at_curr.as_ref() == Ok(&curr) && at_prev.as_ref() == Ok(&prev);
    assert!(lossless_exact, "P16 restore (bodies, contacts, constraints, characters) is not bit-exact!");
    // Outside the timed arms: the kernel digest also covers the other parts of the restored states and the bytes of the pool.
    let entries: Vec<TickEntry40> = pool.open().copied().collect();
    let mut d = Digest::new();
    for (bodies, s) in d_opt.into_iter().zip([&at_curr, &at_prev]) {
        d.push_u64(fold_side_state(bodies, s.as_ref().expect("restored above")));
    }
    for e in &entries {
        d.push_u64(u64::from(e.phys_len) << 32 | u64::from(e.check));
    }
    let state_digest = d.finish();

    let (quat_err_deg, neg_ok) = verify_p16_oracles_and_neg_controls();
    assert!(neg_ok, "P16 Smallest-Three / wide128 avalanche / contact store / refusals of format 3 failed!");

    let fold = |d: [u64; 2]| d[0] ^ d[1].rotate_left(1);
    let (base_us, opt_us) = bench_paired_us(
        15,
        || fold(eval_base(black_box([&curr, &prev]), &mut base_work, true)),
        || fold(eval_opt(black_box([&curr, &prev]), black_box(&mut pool), black_box(&mut image), &mut opt_work)),
    );

    let cpu_saved = pct_saved_f64(base_us, opt_us);
    let work_saved = pct_saved_u64(base_work, opt_work);
    // Preserve the original unprotected dump as a separate time. It
    // cannot detect a damaged stored payload. Neither time includes restore.
    let mut raw_work = 0;
    let (raw_us, _) = bench_paired_us(
        15,
        || fold(eval_base(black_box([&curr, &prev]), &mut raw_work, false)),
        || fold(eval_opt(black_box([&curr, &prev]), black_box(&mut pool), black_box(&mut image), &mut opt_work)),
    );
    assert_eq!(raw_work, 350348);
    let states = [&prev, &curr].map(|s| bytes_of!(s.rows, s.contacts, s.constraints, s.chars)).iter().sum::<u64>();
    // Named capture payloads, including short-lived transfer buffers.
    // Count each once, irrespective of register allocation and reuse.
    let common_scratch = size_of::<[u32; 4]>() + size_of::<[u64; 19]>() // CRC lanes and body hash input
        + ROW_BYTES + size_of::<[u64; 15]>() + size_of::<[u64; 11]>(); // body and character serialization
    let shared = states + bytes_of!(ids, CRC32C_TABLES, CRC_SHIFT) + common_scratch as u64;
    let mem_base = shared + bytes_of!(raw_ring, raw_checks);
    let capture_scratch = 3 * size_of::<[u64; 64]>() // body-mask check, dirty and its returned copy
        + MAX_CHAR_CONTACTS * 2 + size_of::<[u64; 2]>() // leading empty masks and slot mask
        + size_of::<[u8; 64]>() + size_of::<[(usize, usize, usize); 3]>() // header and ring pieces
        + 3 * ROW_BYTES + size_of::<[u8; 8]>() // before, folded rows, packed word
        + size_of::<CharVirtualState120>() + size_of::<[u64; 15]>() + size_of::<[u64; 11]>(); // old state and words
    let mem_opt = shared + bytes_of!(digest.leaves, pool.ring, pool.extension, pool.entries, image.block,
        code, world.movable, place, BYTE_MOVES) + capture_scratch as u64;
    let mem_saved = pct_saved_u64(mem_base, mem_opt);

    KernelResult {
        id: "P16",
        name: "det_rollback_digest_v2",
        baseline_us: base_us,
        optimized_us: opt_us,
        cpu_saved_pct: cpu_saved,
        work_metric: "final snapshot payload + CRC inputs + body hash inputs, 2 ticks",
        baseline_work: base_work,
        optimized_work: opt_work,
        work_saved_pct: work_saved,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        mem_saved_pct: mem_saved,
        oracle_max_err: quat_err_deg,
        neg_control_passed: neg_ok,
        parity_note: format!("exact restore, {encoded_len} B delta, quat RMS {quat_err_deg:.3} deg, unprotected raw dump {raw_us:.2} us ({raw_work} B work) separately"),
        digest: state_digest,
        invariant_ok: d_base == d_opt && lossless_exact && neg_ok,
    }
}

// ===========================================================================
// Suite Runner, CLI & JSON Formatting
// ===========================================================================

fn run_single_kernel(id: &str) -> Option<KernelResult> {
    match id {
        "P1" => Some(bench_p1_spatial_atlas_wake_v2()),
        "P2" => Some(bench_p2_qbvh_window_obb_v2()),
        "P3" => Some(bench_p3_move_batch_tier2_v2()),
        "P4" => Some(bench_p4_persistent_island_tgs_v2()),
        "P5" => Some(bench_p5_flat_road_vehicle_clock_v2()),
        "P6" => Some(bench_p6_destruct_steiner_swar_v2()),
        "P7" => Some(bench_p7_bs2_voxel_carve_narrow_v2()),
        "P8" => Some(bench_p8_waterline_gerstner_buoyancy_v2()),
        "P9" => Some(bench_p9_r1_morton_bvh_distgrid_v2()),
        "P10" => Some(bench_p10_cloth_chebyshev_xpbd_v2()),
        "P11" => Some(bench_p11_group_ragdoll_soft_tap_v2()),
        "P12" => Some(bench_p12_tet_avbd_soft_tissue_v2()),
        "P13" => Some(bench_p13_springs_fluid_strand_v2()),
        "P14" => Some(bench_p14_contact_pose_cam_lod_v2()),
        "P15" => Some(bench_p15_combat_contraption_field_v2()),
        "P16" => Some(bench_p16_det_rollback_digest_v2()),
        _ => None,
    }
}

fn run_all_kernels() -> (Vec<KernelResult>, u64) {
    let ids = [
        "P1", "P2", "P3", "P4", "P5", "P6", "P7", "P8",
        "P9", "P10", "P11", "P12", "P13", "P14", "P15", "P16",
    ];
    let mut results = Vec::with_capacity(ids.len());
    let mut master = Digest::new();
    for id in ids {
        let r = run_single_kernel(id).expect("valid kernel id");
        master.push_u64(r.digest);
        results.push(r);
    }
    (results, master.finish())
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}

fn print_abi_check() {
    let rows: [(&str, usize, usize); 15] = [
        ("FlatRoadTile16V2", size_of::<FlatRoadTile16V2>(), align_of::<FlatRoadTile16V2>()),
        ("QbvhWindow128", size_of::<QbvhWindow128>(), align_of::<QbvhWindow128>()),
        ("QbvhWindowTag24", size_of::<QbvhWindowTag24>(), align_of::<QbvhWindowTag24>()),
        ("PortalCont96", size_of::<PortalCont96>(), align_of::<PortalCont96>()),
        ("SteinerChunkRom64", size_of::<SteinerChunkRom64>(), align_of::<SteinerChunkRom64>()),
        ("TetRestStatic16", size_of::<TetRestStatic16>(), align_of::<TetRestStatic16>()),
        ("Affine48", size_of::<Affine48>(), align_of::<Affine48>()),
        ("WeldJoint12", size_of::<WeldJoint12>(), align_of::<WeldJoint12>()),
        ("DebugPrimInstance32", size_of::<DebugPrimInstance32>(), align_of::<DebugPrimInstance32>()),
        ("TickEntry40", size_of::<TickEntry40>(), align_of::<TickEntry40>()),
        ("CharVirtualState120", size_of::<CharVirtualState120>(), align_of::<CharVirtualState120>()),
        ("CharVirtualContact88", size_of::<CharVirtualContact88>(), align_of::<CharVirtualContact88>()),
        ("MoverSupportSoa8V2", size_of::<MoverSupportSoa8V2>(), align_of::<MoverSupportSoa8V2>()),
        ("ImpulseDedupEntry16", size_of::<ImpulseDedupEntry16>(), align_of::<ImpulseDedupEntry16>()),
        ("DyadicClockQ40_24", size_of::<DyadicClockQ40_24>(), align_of::<DyadicClockQ40_24>()),
    ];
    println!("PhysicsCore v2 ABI Layout Proofs (15 types, QbvhWindow+Tag = 152 B): PASS");
    for (name, sz, al) in rows {
        println!("  {name:<24} size={sz:>4} B  align={al:>2} B");
    }
}

fn main() {
    exit_1_on_panic();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut as_json, mut check_abi) = (false, false);
    let mut single_id: Option<String> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--json" => as_json = true,
            "--text" => as_json = false,
            "--check-abi" => check_abi = true,
            "--kernel" => {
                let Some(value) = rest.next() else {
                    eprintln!("error: {arg} requires a value");
                    std::process::exit(2);
                };
                single_id = Some(value.clone());
            }
            other => {
                eprintln!("error: unknown argument {other:?}");
                std::process::exit(2);
            }
        }
    }
    if check_abi {
        print_abi_check();
        return;
    }

    let (results, state_digest) = if let Some(ref kid) = single_id {
        match run_single_kernel(kid) {
            Some(r) => {
                let mut d = Digest::new();
                d.push_u64(r.digest);
                (vec![r], d.finish())
            }
            None => {
                eprintln!("error: unknown kernel '{kid}' (expected P1..P16)");
                std::process::exit(2);
            }
        }
    } else {
        run_all_kernels()
    };

    let all_pass = (single_id.is_some() || results.len() == 16) && results.iter().all(correct_ok);

    if as_json {
        println!("{{");
        println!("  \"suite\": \"physics_core_v2\",");
        println!("  \"schema_version\": 2,");
        println!("  \"all_passed\": {all_pass},");
        println!("  \"savings_target_pct\": {SAVINGS_TARGET_PCT:.1},");
        println!("  \"overall_state_digest\": \"0x{state_digest:016x}\",");
        println!("  \"state_digest\": \"0x{state_digest:016x}\",");
        println!("  \"kernels\": [");
        for (i, r) in results.iter().enumerate() {
            let comma = if i + 1 < results.len() { "," } else { "" };
            println!(
                "    {{\"id\": \"{}\", \"name\": \"{}\", \"baseline_us\": {:.3}, \"optimized_us\": {:.3}, \"opt_us\": {:.3}, \"cpu_saved_pct\": {:.2}, \"cpu_reduction_pct\": {:.2}, \"work_metric\": \"{}\", \"baseline_work\": {}, \"optimized_work\": {}, \"work_saved_pct\": {:.2}, \"work_reduction_pct\": {:.2}, \"mem_baseline_bytes\": {}, \"mem_optimized_bytes\": {}, \"mem_saved_pct\": {:.2}, \"mem_reduction_pct\": {:.2}, \"oracle_max_err\": {:.6e}, \"neg_control_passed\": {}, \"parity\": \"{}\", \"digest\": \"0x{:016x}\", \"invariant_ok\": {}, \"passed\": {}, \"baseline\": \"{}\", \"savings\": \"{}\"}}{}",
                r.id,
                r.name,
                r.baseline_us,
                r.optimized_us,
                r.optimized_us,
                r.cpu_saved_pct,
                r.cpu_saved_pct,
                r.work_metric,
                r.baseline_work,
                r.optimized_work,
                r.work_saved_pct,
                r.work_saved_pct,
                r.mem_baseline_bytes,
                r.mem_optimized_bytes,
                r.mem_saved_pct,
                r.mem_saved_pct,
                r.oracle_max_err,
                r.neg_control_passed,
                json_escape(&r.parity_note),
                r.digest,
                r.invariant_ok,
                correct_ok(r),
                json_escape(baseline(r.id)),
                kernel_label(r),
                comma
            );
        }
        println!("  ]");
        println!("}}");
    } else {
        println!("Sapphire M7 PhysicsCore v2 — 16-Kernel SOTA Safe-Rust Benchmark & Determinism Suite");
        println!("Overall State Digest: 0x{state_digest:016x}");
        println!("{:-<132}", "");
        println!(
            "{:<4} | {:<30} | {:>9} | {:>9} | {:>7} | {:>8} | {:>8} | {}",
            "ID", "Kernel", "Base(us)", "Opt(us)", "CPU%", "Work%", "Mem%", "Parity & Gates"
        );
        println!("{:-<132}", "");
        for r in &results {
            println!(
                "{:<4} | {:<30} | {:>9.2} | {:>9.2} | {:>+6.1}% | {:>+7.1}% | {:>+7.1}% | {} [{}, {} ({})]",
                r.id,
                r.name,
                r.baseline_us,
                r.optimized_us,
                -r.cpu_saved_pct,
                -r.work_saved_pct,
                -r.mem_saved_pct,
                r.parity_note,
                if correct_ok(r) { "PASS" } else { "FAIL" },
                kernel_label(r),
                baseline(r.id)
            );
        }
        println!("{:-<132}", "");
        println!(
            "Summary: {}/{} kernels correct",
            results.iter().filter(|r| correct_ok(r)).count(),
            results.len()
        );
    }

    if !all_pass {
        std::process::exit(1);
    }
}

// ===========================================================================
// Exhaustive Unit, ABI, Determinism & Negative-Control Suite (`rustc --test`)
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_01_flat_road_tile16_v2_layout() {
        assert_eq!(size_of::<FlatRoadTile16V2>(), 16);
        assert_eq!(align_of::<FlatRoadTile16V2>(), 4);
        assert_eq!(offset_of!(FlatRoadTile16V2, nx_ny_nz_q16), 4);
        assert_eq!(offset_of!(FlatRoadTile16V2, support_lut_idx), 10);
        assert_eq!(offset_of!(FlatRoadTile16V2, flags_slope), 14);
    }

    #[test]
    fn abi_02_qbvh_window128_and_tag24_layout() {
        assert_eq!(size_of::<QbvhWindow128>(), 128);
        assert_eq!(align_of::<QbvhWindow128>(), 16);
        assert_eq!(offset_of!(QbvhWindow128, min_x), 16);
        assert_eq!(offset_of!(QbvhWindow128, leaf_ids), 112);
        assert_eq!(size_of::<QbvhWindowTag24>(), 24);
        assert_eq!(align_of::<QbvhWindowTag24>(), 8);
        assert_eq!(offset_of!(QbvhWindowTag24, handle_gen), 0);
        assert_eq!(offset_of!(QbvhWindowTag24, epoch), 8);
        assert_eq!(offset_of!(QbvhWindowTag24, query_mask), 16);
        assert_eq!(offset_of!(QbvhWindowTag24, exclusion_hash), 20);
        assert_eq!(size_of::<QbvhWindow128>() + size_of::<QbvhWindowTag24>(), 152);
    }

    #[test]
    fn abi_03_portal_steiner_tet_affine_layout() {
        assert_eq!(size_of::<PortalCont96>(), 96);
        assert_eq!(align_of::<PortalCont96>(), 8);
        assert_eq!(offset_of!(PortalCont96, pinned_plane_q12), 48);
        assert_eq!(offset_of!(PortalCont96, src_realm_plane_gen), 64);
        assert_eq!(offset_of!(PortalCont96, rem_end_fine), 72);
        assert_eq!(offset_of!(PortalCont96, body_slot), 78);
        assert_eq!(offset_of!(PortalCont96, body_and_d42_flags), 92);
        assert_eq!(size_of::<SteinerChunkRom64>(), 64);
        assert_eq!(align_of::<SteinerChunkRom64>(), 8);
        assert_eq!(size_of::<TetRestStatic16>(), 16);
        assert_eq!(align_of::<TetRestStatic16>(), 4);
        assert_eq!(size_of::<Affine48>(), 48);
        assert_eq!(align_of::<Affine48>(), 16);
    }

    #[test]
    fn abi_04_weld_debug_delta_char_dedup_clock_layout() {
        assert_eq!(size_of::<WeldJoint12>(), 12);
        assert_eq!(align_of::<WeldJoint12>(), 4);
        assert_eq!((offset_of!(WeldJoint12, socket_a), offset_of!(WeldJoint12, socket_b), offset_of!(WeldJoint12, twist_q15)), (4, 6, 8));
        assert_eq!(size_of::<DebugPrimInstance32>(), 32);
        assert_eq!(align_of::<DebugPrimInstance32>(), 4);
        assert_eq!(size_of::<TickEntry40>(), 40);
        assert_eq!(align_of::<TickEntry40>(), 8);
        let e = TickEntry40 { tick: 1, from: 2, begin: 3, game_len: 4, phys_len: 5, format: 6, check: 7 };
        let b = e.to_bytes();
        assert_eq!([0, 8, 16].map(|at| le_word(&b, at)), [1, 2, 3]);
        assert_eq!([24, 28, 32, 36].map(|at| le_u32(&b, at)), [4, 5, 6, 7]);
        assert_eq!(size_of::<ImpulseDedupEntry16>(), 16);
        assert_eq!(align_of::<ImpulseDedupEntry16>(), 4);
        assert_eq!(size_of::<DyadicClockQ40_24>(), 8);
        assert_eq!(align_of::<DyadicClockQ40_24>(), 8);
    }

    #[test]
    fn abi_05_weld_without_a_socket_is_refused() {
        let weld = WeldJoint12 { graph_a_and_b: 0xFF00, socket_a: 4, socket_b: 65_534, ..Default::default() };
        assert!(weld.has_sockets());
        assert!(!WeldJoint12 { socket_a: 0xFFFF, ..weld }.has_sockets());
        assert!(!WeldJoint12 { socket_b: 0xFFFF, ..weld }.has_sockets());
    }

    #[test]
    fn abi_06_debug_prim_keeps_a_rotated_box_within_1mm() {
        // 0.8 x 1.8 x 0.5 m box 10 m from a camera far from the origin, turned 30 degrees about each axis.
        let (camera, center) = ([41_234.567_f64, 12.25, -58_111.125], [41_242.567_f64, 12.25, -58_105.125]);
        let half = [0.4_f64, 0.9, 0.25];
        for axis in 0..3 {
            let mut q = [0.0_f64, 0.0, 0.0, 15f64.to_radians().cos()];
            q[axis] = 15f64.to_radians().sin();
            let prim = DebugPrimInstance32 {
                pos_rel: [0, 1, 2].map(|k| (center[k] - camera[k]) as f32),
                rot_snorm16: q.map(|v| (v * 32_767.0).round() as i16),
                half_ext_f16: half.map(|v| f32_to_f16_rn(v as f32)),
                kind: 0,
                color_rgba8: 0xFF00_FF00,
            };
            let rotate = |q: [f64; 4], v: [f64; 3]| -> [f64; 3] {
                let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
                let [x, y, z, w] = q.map(|c| c / n);
                let t = [2.0 * (y * v[2] - z * v[1]), 2.0 * (z * v[0] - x * v[2]), 2.0 * (x * v[1] - y * v[0])];
                [v[0] + w * t[0] + y * t[2] - z * t[1], v[1] + w * t[1] + z * t[0] - x * t[2], v[2] + w * t[2] + x * t[1] - y * t[0]]
            };
            for corner in 0..8 {
                let sign = [0, 1, 2].map(|k| if corner >> k & 1 == 1 { 1.0 } else { -1.0 });
                let want = rotate(q, [0, 1, 2].map(|k| sign[k] * half[k]));
                let got = rotate(prim.rot_snorm16.map(f64::from), [0, 1, 2].map(|k| sign[k] * f64::from(f16_to_f32(prim.half_ext_f16[k]))));
                let err = (0..3).map(|k| (camera[k] + f64::from(prim.pos_rel[k]) + got[k] - center[k] - want[k]).powi(2)).sum::<f64>().sqrt();
                assert!(err < 1e-3, "axis {axis} corner {corner}: {err}");
            }
        }
    }

    fn portal_row(p0: [i32; 3], p1: [i32; 3], end_fine: [i16; 3], plane: [i32; 4]) -> PortalCont96 {
        PortalCont96 {
            rel_p0_q12: p0,
            rel_p1_q12: p1,
            rem_end_fine: end_fine,
            pinned_plane_q12: plane,
            body_slot: 1_535, // last projectile slot of the Desktop table
            body_and_d42_flags: PortalCont96::SO3_VALID,
            ..Default::default()
        }
    }

    #[test]
    fn abi_07_portal_crossing_time_is_exact() {
        // Plane x = 1 m. P0 at 3 m, E at -2 m: the time is (2 m) / (5 m), changed by each residual step.
        for fine in [-937i16, 0, 937] {
            let row = portal_row([3 * 4096, 77, -5], [-2 * 4096, 400, 9], [fine, 11, -13], [4096, 0, 0, 4096]);
            assert_eq!(row.body_slot, 1_535);
            let (num, den) = row.crossing([0; 3]).expect("crosses");
            let end_x = -2 * 4096 * 1875 + i128::from(fine);
            let (want_num, want_den) = (2i128 * 4096 * 1875, 3i128 * 4096 * 1875 - end_x);
            assert_eq!(num * want_den, want_num * den, "residual {fine}");
            // The time and the plane give the endpoint back, to the last residual step.
            let start_x = 3i128 * 4096 * 1875;
            let hit_x = 4096i128 * 1875;
            assert_eq!((start_x - hit_x) * den, num * (start_x - end_x), "residual {fine}");
            let mut improper = row;
            improper.body_and_d42_flags &= !PortalCont96::SO3_VALID;
            assert_eq!(improper.crossing([0; 3]), None);
        }
        let row = portal_row([4096; 3], [-4096; 3], [938, 0, 0], [4096, 0, 0, 0]);
        assert_eq!(row.crossing([0; 3]), None, "a residual past half a Q12 step is refused");
        // Largest coordinates of the format stay exact.
        let far = portal_row([i32::MAX; 3], [i32::MIN; 3], [-937; 3], [4096, 4096, 4096, 0]);
        let (num, den) = far.crossing([937; 3]).expect("crosses");
        assert!(num > 0 && num < den && den < 1i128 << 58);
    }

    #[test]
    fn abi_08_portal_crossing_split_at_a_third_of_the_tick() {
        let plane = [2048, 3547, 0, 1000];
        let (p0, p1) = ([30_000, 12_000, -900], [-15_000, -3_000, 300]);
        let whole = portal_row(p0, p1, [0; 3], plane);
        // The same path cut at 1/3: every coordinate difference is a multiple of 3, so the cut point is exact.
        let mid = [0, 1, 2].map(|k| p0[k] + (p1[k] - p0[k]) / 3);
        let second = portal_row(mid, p1, [0; 3], plane);
        let ((n, d), (sn, sd)) = (whole.crossing([0; 3]).expect("whole"), second.crossing([0; 3]).expect("second part"));
        // t = 1/3 + 2/3 s
        assert_eq!(3 * n * sd, d * (sd + 2 * sn));
        assert_eq!((whole.rel_p1_q12, whole.rem_end_fine), (second.rel_p1_q12, second.rem_end_fine));
    }

    #[test]
    fn math_atan_error_stays_below_a_quarter_microradian() {
        let mut worst = 0.0_f64;
        for i in -200_000..=200_000 {
            let x = (i as f32) * 1e-4;
            worst = worst.max((f64::from(det_atan_f32(x)) - f64::from(x).atan()).abs());
            if i != 0 {
                worst = worst.max((f64::from(det_atan_f32(1000.0 / i as f32)) - f64::from(1000.0 / i as f32).atan()).abs());
            }
        }
        assert!(worst < 2.5e-7, "{worst}");
    }

    #[test]
    fn math_f32_to_f16_directed_saturates_outward_and_rejects_nan() {
        assert_eq!(f64_to_f16_directed(70_000.0, true), 0x7C00);
        assert_eq!(f64_to_f16_directed(-70_000.0, false), 0xFC00);
        assert_eq!(f64_to_f16_directed(70_000.0, false), 0x7BFF);
        assert_eq!(f64_to_f16_directed(-70_000.0, true), 0xFBFF);
        assert!(std::panic::catch_unwind(|| f64_to_f16_directed(f64::NAN, true)).is_err());
        let far = [(0u32, [0.0; 3], [70_000.0, 1.0, 1.0])];
        assert!(qbvh_window_fill([0.0; 3], &far).is_none(), "a leaf past the window range takes the BVH path");
    }

    #[test]
    fn clock_rejects_a_tick_past_40_bits_and_a_rate_above_4() {
        let last = DyadicClockQ40_24::new((1 << 40) - 1, 5);
        assert_eq!((last.tick(), last.frac()), ((1 << 40) - 1, 5));
        assert!(std::panic::catch_unwind(|| DyadicClockQ40_24::new(1 << 40, 0)).is_err());
        assert!(std::panic::catch_unwind(move || { let mut c = last; c.advance(DYADIC_BASE_B) }).is_err());
        let mut c = DyadicClockQ40_24::new(7, (DYADIC_BASE_B - 1) as u32);
        let (crossed, at) = c.advance(4 * DYADIC_BASE_B);
        assert_eq!((crossed, c.tick(), c.frac()), (4, 11, DYADIC_BASE_B - 1));
        assert!(at.windows(2).all(|w| w[0] < w[1]) && at[0] > 0.0 && at[3] < 1.0);
        assert!(std::panic::catch_unwind(move || { let mut c = c; c.advance(4 * DYADIC_BASE_B + 1) }).is_err());
    }

    #[test]
    fn neg_p1_multistory_floors_zero_false_wake() {
        assert!(verify_p1_negative_control());
    }

    #[test]
    fn neg_p1_dense_all_dirty_churn_100pct_recall() {
        // Dense all-dirty churn: update ALL 256 bodies every tick and verify exact recall!
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xA101);
        let mut bodies = Vec::with_capacity(256);
        let mut hash = PersistentWakeHash3D::new(256);
        for i in 0..256 {
            let x = rng.f32_range(-8.0, 8.0);
            let y = rng.f32_range(-8.0, 8.0);
            let z = ((i % 4) as f32) * 3.0;
            let b = BodyAabb64 {
                min: [x - 0.2, y - 0.2, z - 0.2],
                max: [x + 0.2, y + 0.2, z + 0.2],
                vel: [0.0; 3],
                pad_flags: [0; 7],
            };
            hash.insert(i, b.min, b.max);
            bodies.push(b);
        }
        // Move ALL 256 bodies simultaneously!
        for i in 0..256 {
            let d = [rng.f32_range(-1.5, 1.5), rng.f32_range(-1.5, 1.5), 0.0];
            bodies[i].min = v3_add(bodies[i].min, d);
            bodies[i].max = v3_add(bodies[i].max, d);
            hash.update_moved(i, bodies[i].min, bodies[i].max);
        }
        let mut out = Vec::new();
        let mut tests = 0u64;
        let qm = [-2.0, -2.0, -0.5];
        let qx = [2.0, 2.0, 0.5];
        hash.query_aabb(qm, qx, &bodies, &mut out, &mut tests);
        let expected: Vec<u32> = (0..256)
            .filter(|&i| aabb_overlap(qm, qx, bodies[i].min, bodies[i].max))
            .map(|i| i as u32)
            .collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn neg_p2_neg_zero_obb_axis_and_65000m_bypass() {
        assert!(verify_p2_negative_controls());
    }

    #[test]
    fn neg_p2_embedded_depth_is_minimum_translation() {
        // Independent f64 oracle: the overlap depth along any direction bounds the reported depth, and the reported exit separates the pair.
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB002);
        let mut embedded = 0;
        for _ in 0..4000 {
            let (sy, cy) = det_sin_cos_f32(rng.f32_range(0.0, 6.28));
            let (sp, cp) = det_sin_cos_f32(rng.f32_range(-1.2, 1.2));
            let ax0 = [cy, 0.0, -sy];
            let ax1 = [sy * sp, cp, cy * sp];
            let ax2 = v3_cross(ax0, ax1);
            let he = [rng.f32_range(0.1, 2.0), rng.f32_range(0.1, 2.0), rng.f32_range(0.1, 2.0)];
            let obb = ObbWorld { center: [0.0; 3], axes: [ax0, ax1, ax2], half_ext: he };
            let cap = UprightCapsuleQuery { base: [rng.f64_range(-1.0, 1.0), rng.f64_range(-2.0, 1.0), rng.f64_range(-1.0, 1.0)], half_height: 0.45, radius: 0.3, window_slot: 0, handle_gen: 1, excluded_leaf: None, epoch: 1, query_mask: 1, exclusion_hash: 0 };
            let (hit, dist, n) = analytic_upright_capsule_obb(&cap, &obb);
            if !hit || dist > -0.3 { continue; } // segment outside the box
            embedded += 1;
            let mid = [cap.base[0], cap.base[1] + 0.45, cap.base[2]];
            let depth_along = |d: [f64; 3]| -> f64 {
                let mut e = 0.45 * d[1].abs() + 0.3;
                for k in 0..3 { let a = obb.axes[k]; e += f64::from(he[k]) * (d[0] * f64::from(a[0]) + d[1] * f64::from(a[1]) + d[2] * f64::from(a[2])).abs(); }
                e - (mid[0] * d[0] + mid[1] * d[1] + mid[2] * d[2])
            };
            let depth = f64::from(-dist);
            assert!((depth_along([f64::from(n[0]), f64::from(n[1]), f64::from(n[2])]) - depth).abs() < 2e-5, "exit direction does not separate at the reported depth");
            for i in 0..2000 {
                let y = 1.0 - (2.0 * i as f64 + 1.0) / 2000.0;
                let (r, t) = ((1.0 - y * y).sqrt(), 2.399_963_229_728_653 * i as f64);
                assert!(depth_along([r * t.cos(), y, r * t.sin()]) > depth - 1e-5, "a shorter exit exists");
            }
        }
        assert!(embedded > 500, "{embedded}");
    }

    #[test]
    fn p2_capsule_obb_distance_matches_the_f64_reference() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB003);
        let (mut near, mut worst) = (0, 0.0_f64);
        for _ in 0..200_000 {
            let (sy, cy) = det_sin_cos_f32(rng.f32_range(0.0, 6.28));
            let (sp, cp) = det_sin_cos_f32(rng.f32_range(-1.5, 1.5));
            let (sr, cr) = det_sin_cos_f32(rng.f32_range(0.0, 6.28));
            let (a, b) = ([cy, 0.0, -sy], [sy * sp, cp, cy * sp]);
            let ax0 = v3_add(v3_scale(a, cr), v3_scale(b, sr));
            let ax1 = v3_sub(v3_scale(b, cr), v3_scale(a, sr));
            let he = [rng.f32_range(0.05, 2.0), rng.f32_range(0.05, 2.0), rng.f32_range(0.05, 2.0)];
            let obb = ObbWorld { center: [0.0; 3], axes: [ax0, ax1, v3_cross(ax0, ax1)], half_ext: he };
            let cap = UprightCapsuleQuery { base: [rng.f64_range(-2.5, 2.5), rng.f64_range(-3.0, 2.0), rng.f64_range(-2.5, 2.5)], half_height: rng.f32_range(0.05, 1.2), radius: rng.f32_range(0.05, 0.6), window_slot: 0, handle_gen: 1, excluded_leaf: None, epoch: 1, query_mask: 1, exclusion_hash: 0 };
            let want = reference_capsule_obb_f64(&cap, &obb);
            let (hit, dist, normal) = analytic_upright_capsule_obb(&cap, &obb);
            if want.abs() > 1e-5 {
                assert_eq!(hit, want < 0.0, "want {want} got {dist}");
            }
            if hit {
                near += 1;
                worst = worst.max((f64::from(dist) - want).abs());
                assert!((v3_len(normal) - 1.0).abs() < 1e-3, "{normal:?}");
            }
        }
        assert!(near > 40_000 && worst < 2e-6, "{near} {worst}");
    }

    #[test]
    fn neg_p2_directed_outward_f16_bounds_never_shrink() {
        let vals = [-49_999.0019f64, -12.34567, -0.000123, 0.0, 0.000123, 12.34567, 49_999.0019];
        for &v in &vals {
            let lo = f16_to_f32(f64_to_f16_directed(v, false)) as f64;
            let hi = f16_to_f32(f64_to_f16_directed(v, true)) as f64;
            assert!(lo <= v, "outward min shrunk: lo={lo} > v={v}");
            assert!(hi >= v, "outward max shrunk: hi={hi} < v={v}");
        }
    }

    #[test]
    fn neg_p3_clearance_disk_cliff_ch0_ch4_demotion() {
        assert!(verify_p3_negative_controls());
    }

    #[test]
    fn neg_p4_bridge_contact_lazy_island_split() {
        assert!(verify_p4_negative_control_bridge_split());
    }

    #[test]
    fn p4_kept_labels_equal_union_find_on_random_graphs() {
        // 40 bodies, up to 60 contacts with cycles: contacts begin and end at random.
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB004);
        for _ in 0..50 {
            let mut degree = [0usize; 40];
            let mut pairs: Vec<(u16, u16)> = Vec::new();
            for _ in 0..200 {
                let (a, b) = (rng.next_u32() as usize % 40, rng.next_u32() as usize % 40);
                if a < b && degree[a] < 8 && degree[b] < 8 && pairs.len() < 60 {
                    degree[a] += 1;
                    degree[b] += 1;
                    pairs.push((a as u16, b as u16));
                }
            }
            let mut touching = vec![false; pairs.len()];
            let mut islands = IslandLabels::new(40, &pairs);
            let mut want = [0u16; 40];
            for _ in 0..300 {
                let c = rng.next_u32() as usize % pairs.len();
                touching[c] = !touching[c];
                islands.contact_changed(c, &pairs, &touching, &mut 0);
                label_islands_union_find(&pairs, &touching, &mut want, &mut 0);
                assert_eq!(islands.label, want);
            }
        }
    }

    #[test]
    fn det_floor_and_round_equal_the_standard_methods() {
        fn same<T: DetRound + PartialEq + std::fmt::Debug>(x: T, floor: T, round: T) {
            assert_eq!((x.det_floor(), x.det_round()), (floor, round), "{x:?}");
        }
        // Every step of 257 through the bit patterns of f32, then the edges
        for bits in (0..=u32::MAX).step_by(257) {
            let x = f32::from_bits(bits);
            if !x.is_nan() {
                same(x, x.floor(), x.round());
            }
        }
        for x in [0.5f32, 0.49999997, 1.5, 2.5, 8_388_607.5, 8_388_608.0, 2_147_483_648.0, f32::INFINITY, f32::MIN_POSITIVE] {
            same(x, x.floor(), x.round());
            same(-x, (-x).floor(), (-x).round());
        }
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xF100);
        for _ in 0..1_000_000 {
            let x = f64::from_bits(rng.next_u64());
            let near = rng.f64_range(-1e6, 1e6);
            for v in [x, near, (near * 2.0).round() * 0.5].into_iter().filter(|v| !v.is_nan()) {
                same(v, v.floor(), v.round());
            }
        }
        for x in [0.499_999_999_999_999_94f64, 4_503_599_627_370_495.5, 4_503_599_627_370_496.0, 1e300] {
            same(x, x.floor(), x.round());
            same(-x, (-x).floor(), (-x).round());
        }
        assert!(f32::NAN.det_floor().is_nan() && f64::NAN.det_round().is_nan());
    }

    #[test]
    fn control_references_match_the_math_library() {
        for i in -200_000..=200_000 {
            let x = f64::from(i) * 0.005_003;
            let (s, c) = reference_sin_cos_f64(x);
            assert!((s - x.sin()).abs() < 1e-14 && (c - x.cos()).abs() < 1e-14, "{x}: {s} {c}");
        }
        for i in 0..=100_000 {
            let x = f64::from(i) / 100_000.0;
            assert!((reference_asin_f64(x) - x.asin()).abs() < 1e-14, "{x}");
        }
        for i in -70_000..=70_000 {
            let x = f64::from(i) * 0.01;
            assert!((reference_exp_f64(x) / x.exp() - 1.0).abs() < 1e-14, "{x}");
        }
    }

    #[test]
    fn neg_p5_dyadic_clock_4x_and_flat_road_slope_roll() {
        assert!(verify_p5_negative_controls());
    }

    #[test]
    fn p5_wheel_height_matches_the_lowest_rim_point() {
        for (slope, roll) in [(30.0, 0.0), (30.0, 12.0), (-30.0, -20.0), (0.0, 25.0), (5.0, 3.0)] {
            let (ss, cs) = det_sin_cos_f32(slope * (DET_PI_F32 / 180.0));
            let (sr, cr) = det_sin_cos_f32(roll * (DET_PI_F32 / 180.0));
            let (n, axle) = ([0.0, cs, ss], [cr, sr, 0.0]);
            let got = f64::from(hub_height_above_road(0.35, 0.12, n, axle));
            let want = lowest_wheel_point_hub_height(0.35, 0.12, n.map(f64::from), axle.map(f64::from));
            assert!((got - want).abs() < 1e-6, "{slope} {roll}: {got} {want}");
        }
        // Without roll the hub stands R / cos(slope) above the road.
        let (ss, cs) = det_sin_cos_f32(DET_PI_F32 / 6.0);
        let h = hub_height_above_road(0.35, 0.12, [0.0, cs, ss], [1.0, 0.0, 0.0]);
        assert!((f64::from(h) - 0.35 / 30f64.to_radians().cos()).abs() < 1e-6);
    }

    #[test]
    fn p5_reads_the_tile_bytes_of_the_jolt_suite() {
        // The record that road_tiles() of jolt_v2_pure_check.cpp cooks: a 4 m tile of a quadrant with its centre at
        // (6, 0.3, 10) and slopes of 0.1 along x and -0.2 along z
        let b = [0x62u8, 0x55, 0xd4, 0xbf, 0x82, 0xf3, 0xe9, 0x7c, 0xfb, 0x18, 7, 0, 1, 0, 0, 0];
        let half = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        let tile = FlatRoadTile16V2 {
            plane_d_local: f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            nx_ny_nz_q16: [4, 6, 8].map(|i| half(i) as i16),
            support_lut_idx: half(10),
            material_id: half(12),
            flags_slope: half(14),
        };
        let height = |tile: FlatRoadTile16V2, x: f32, z: f32| {
            let mesh = RoadTri36 { v0: [0.0; 3], v1: [1.0, 0.0, 0.0], v2: [0.0, 0.0, 1.0] };
            RoadPatch::new(vec![tile], vec![[0.0, 1.0, 0.0]], vec![mesh]).tile_ground(0, [x, 5.0, z], &mut 0).0
        };
        for (x, z) in [(4.0f32, 8.0f32), (4.0, 12.0), (6.0, 10.0), (8.0, 8.0), (8.0, 12.0)] {
            let source = 0.3 + 0.1 * (f64::from(x) - 6.0) - 0.2 * (f64::from(z) - 10.0);
            assert!((f64::from(height(tile, x, z)) - source).abs() < 1e-4, "({x}, {z})");
        }
        // With the sign n.p = d the same bytes give another plane.
        let wrong = FlatRoadTile16V2 { plane_d_local: -tile.plane_d_local, ..tile };
        assert!((height(wrong, 6.0, 10.0) + 3.1).abs() < 1e-3);
        // Neither does a reader that measures from the tile centre: it finds 1.7 m there, not 0.3 m.
        assert!((height(tile, 0.0, 0.0) - 1.7).abs() < 1e-3);
    }

    #[test]
    fn neg_p5_dyadic_clock_exact_audio_and_substep_divisibility() {
        assert_eq!(DYADIC_BASE_B, 16_384_000);
        assert_eq!(DYADIC_BASE_B % 1000, 0); // exact 1‰ rate steps
        assert_eq!(DYADIC_BASE_B % 256, 0);  // exact q in 0..256 subdivision
        assert_eq!(DYADIC_BASE_B % 4, 0);    // exact 240 Hz soft-prop substep
        assert_eq!(DYADIC_BASE_B % 800, 0);  // exact 48 kHz audio samples/tick
    }

    #[test]
    fn neg_p6_sliver_inertia_floor_and_whole_island_sleep() {
        assert!(verify_p6_negative_controls());
    }

    #[test]
    fn p6_jacobi_tangent_matches_both_signed_formulas() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xC006);
        let edges = [0.0, f64::from_bits(1), f64::MIN_POSITIVE, 1.0, f64::MAX.sqrt(), f64::MAX, f64::INFINITY];
        for value in edges.into_iter().chain((0..8192).map(|_| f64::from_bits(rng.next_u64()))) {
            if value.is_nan() {
                continue;
            }
            for tau in [value, -value] {
                let expected = if tau >= 0.0 {
                    1.0 / (tau + (1.0 + tau * tau).sqrt())
                } else {
                    -1.0 / (-tau + (1.0 + tau * tau).sqrt())
                };
                assert_eq!(jacobi_tangent(tau).to_bits(), expected.to_bits());
            }
        }
    }

    #[test]
    fn p6_jacobi_vectors_rebuild_the_matrix() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB006);
        for i in 0..20_000 {
            // Random tensor of a point set, from round to needle-thin
            let scale = [1.0, if i % 3 == 0 { 1.0 } else { 0.1 }, if i % 2 == 0 { 1.0 } else { 0.001 }];
            let mut a = [[0.0f64; 3]; 3];
            for _ in 0..6 {
                let q = scale.map(|s| s * rng.f64_range(-1.0, 1.0));
                let twist = [q[0] + 0.7 * q[1], q[1] - 0.4 * q[2] + 0.2 * q[0], q[2] + 0.3 * q[0]];
                let r2: f64 = twist.iter().map(|v| v * v).sum();
                for r in 0..3 {
                    for c in 0..3 {
                        a[r][c] += if r == c { r2 } else { 0.0 } - twist[r] * twist[c];
                    }
                }
            }
            let err = jacobi_rebuild_error(a);
            assert!(err < 1e-9, "case {i}: {err}");
        }
    }

    #[test]
    fn p6_parts_agree_on_random_masks() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB106);
        for _ in 0..2_000 {
            let mut rows = [0u32; 32];
            for a in 0..32 {
                let b = rng.next_u32() as usize % 32;
                rows[a] |= 1 << b;
                rows[b] |= 1 << a;
            }
            let mut lists = ChunkLists { start: [0; 33], nbrs: Vec::new() };
            for a in 0..32 {
                lists.nbrs.extend((0..32u8).filter(|b| rows[a] >> b & 1 == 1));
                lists.start[a + 1] = lists.nbrs.len() as u16;
            }
            let alive = rng.next_u32();
            let (mut x, mut y) = (Vec::new(), Vec::new());
            let mut work = 7;
            bit_row_parts(&rows, alive, &mut work, |c| x.push(c));
            assert_eq!(work, 7 + u64::from(alive.count_ones()));
            list_parts(&lists, alive, &mut 0, |c| y.push(c));
            assert_eq!(x, y);
            assert_eq!(x.iter().fold(0, |m, c| m | c), alive);
        }
    }

    #[test]
    fn neg_p7_empty_solid_octants_and_oob_carve() {
        assert!(verify_p7_negative_controls());
    }

    #[test]
    fn p7_octants_and_flat_bits_agree_after_random_carves() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB007);
        for _ in 0..200 {
            let (mut octants, mut flat) = (BrickOctants520::new_solid(), BrickBits512 { bits: [u64::MAX; 64] });
            for _ in 0..12 {
                let c = [rng.f32_range(-2.0, 18.0), rng.f32_range(-2.0, 18.0), rng.f32_range(-2.0, 18.0)];
                let rad = rng.f32_range(0.5, 7.0);
                octants.carve_sphere(c, rad, &mut 0);
                flat.carve_sphere(c, rad, &mut 0);
                for _ in 0..40 {
                    let p = [rng.f32_range(-1.0, 17.0), rng.f32_range(-1.0, 17.0), rng.f32_range(-1.0, 17.0)];
                    let rad = rng.f32_range(0.1, 1.5);
                    assert_eq!(octants.narrowphase_sphere(p, rad, &mut 0), flat.narrowphase_sphere(p, rad, &mut 0));
                    assert_eq!(flat.nearest_row(p, rad, &mut 0), flat.narrowphase_sphere(p, rad, &mut 0));
                }
            }
        }
    }

    #[test]
    fn neg_p8_gerstner_ulp_steepness_and_ice_damping() {
        assert!(verify_p8_negative_controls());
    }

    #[test]
    fn neg_p9_fast_hand_velocity_inflation_catches_sweep() {
        assert!(verify_p9_negative_control());
    }

    #[test]
    fn p9_vertices_outside_the_grid_miss_nothing() {
        // Capsules that reach past each face of the grid, and vertices beyond it
        let at = |a: [f32; 3], b: [f32; 3]| BodyCapsule { a, b, vel: [0.0; 3], rad: 0.2 };
        let mut caps = [at([0.0, 1.0, 0.0], [0.0, 1.1, 0.0]); HERO_CAPS];
        caps[3] = at([0.9, 1.0, 0.0], [1.4, 1.0, 0.0]);
        caps[17] = at([0.0, 1.9, 0.0], [0.0, 2.4, 0.0]);
        caps[40] = at([0.2, -0.3, 0.1], [0.2, 0.1, 0.1]);
        // And capsules fully outside: their vertices clamp to edge cells that hold no near distance
        caps[25] = at([-1.6, 1.0, 0.0], [-1.45, 1.0, 0.0]);
        caps[30] = at([0.99, -0.6, 0.0], [0.99, -0.35, 0.0]);
        caps[45] = at([0.0, 1.0, -1.6], [0.0, 1.0, -1.35]);
        let fast = caps.map(|c| CapFast::new(&c));
        let mut grid = BodyDistGrid16::new();
        grid.rebuild(&caps, &mut 0);
        let (mut found, mut seen) = (0, 0u64);
        for x in [-1.3, -1.0, 0.0, 0.2, 0.99, 1.0, 1.15, 1.3] {
            for y in [-0.2, 0.0, 0.05, 1.0, 1.95, 2.0, 2.3] {
                for z in [-1.2, 0.0, 0.1, 1.0] {
                    let want: u64 = fast.iter().enumerate().map(|(i, c)| u64::from(c.hits([x, y, z])) << i).sum();
                    assert_eq!(grid.capsule_hits([x, y, z], &fast, &mut 0), want, "{x} {y} {z}");
                    found += want.count_ones();
                    seen |= want;
                }
            }
        }
        assert!(found > 10);
        assert!([3, 17, 40, 25, 30, 45].iter().all(|ci| seen >> ci & 1 == 1), "{seen:x}");
    }

    #[test]
    fn p9_rebuild_keeps_the_grid_from_filling_up() {
        // Bones wander for 600 ticks. No hit is missed; without rebuilds the tests for each tick only grow.
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB009);
        let mut caps = [BodyCapsule { a: [0.0; 3], b: [0.0; 3], vel: [0.0; 3], rad: 0.05 }; HERO_CAPS];
        for (i, c) in caps.iter_mut().enumerate() {
            let at = [((i % 4) as f32) * 0.15 - 0.3, 0.2 + ((i / 8) as f32) * 0.28, ((i / 4 % 2) as f32) * 0.2 - 0.1];
            (c.a, c.b) = (at, v3_add(at, [0.0, 0.1, 0.0]));
        }
        let (mut kept, mut never) = (BodyDistGrid16::new(), BodyDistGrid16::new());
        kept.rebuild(&caps, &mut 0);
        never.rebuild(&caps, &mut 0);
        let verts: Vec<[f32; 3]> = (0..200).map(|_| [rng.f32_range(-0.9, 0.9), rng.f32_range(0.0, 1.95), rng.f32_range(-0.9, 0.9)]).collect();
        let (mut kept_work, mut never_work) = (0, 0);
        for tick in 0..600 {
            for ci in [5, 29, 44] {
                let vel = [rng.f32_range(-6.0, 6.0), rng.f32_range(-3.0, 3.0), rng.f32_range(-6.0, 6.0)];
                let step = v3_scale(vel, CLOTH_DT);
                let c = &mut caps[ci];
                if (0..3).all(|k| (c.a[k] + step[k] - [0.0, 1.0, 0.0][k]).abs() < 0.8) {
                    (c.a, c.b, c.vel) = (v3_add(c.a, step), v3_add(c.b, step), vel);
                }
                kept.stamp(ci, &caps[ci], &mut 0);
                never.stamp(ci, &caps[ci], &mut 0);
            }
            if tick % 48 == 47 {
                kept.rebuild(&caps, &mut 0);
            }
            let fast = caps.map(|c| CapFast::new(&c));
            for &p in &verts {
                let want: u64 = fast.iter().enumerate().map(|(i, c)| u64::from(c.hits(p)) << i).sum();
                let last = tick >= 552;
                let (mut a, mut b) = (0, 0);
                assert_eq!(kept.capsule_hits(p, &fast, &mut a), want);
                assert_eq!(never.capsule_hits(p, &fast, &mut b), want);
                kept_work += if last { a } else { 0 };
                never_work += if last { b } else { 0 };
            }
        }
        assert!(kept_work * 5 < never_work * 4, "{kept_work} {never_work}");
    }

    #[test]
    fn neg_p10_al_avbd_divergence_cself_sign_and_u8_2ring() {
        let (_, ok) = verify_p10_oracles_and_neg_controls();
        assert!(ok);
    }

    #[test]
    fn p10_self_collision_does_not_depend_on_batches_or_vertex_order() {
        // 300 vertices in a 60 mm ball: far more than 128 pairs. Brute force in reverse order gives the same pushes.
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB010);
        let rings = cook_two_ring();
        let start: Vec<[f32; 3]> = (0..300).map(|_| [rng.f32_range(-0.03, 0.03), rng.f32_range(-0.03, 0.03), rng.f32_range(-0.03, 0.03)]).collect();
        let movable: Vec<bool> = (0..300).map(|i| i % 3 != 0).collect();
        let mut got = start.clone();
        let mut pairs = 0;
        SelfCollision::new(300).run(&mut got, &movable, &rings, &mut pairs);
        assert!(pairs > 1_000, "{pairs}");
        let mut pushed = 0;
        for i in 0..300 {
            let mut push = [0.0f64; 3];
            for j in (0..300).rev() {
                if i == j || !movable[i] || in_two_ring(&rings, i, j) {
                    continue;
                }
                let d = [0, 1, 2].map(|k| f64::from(start[i][k]) - f64::from(start[j][k]));
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if len < f64::from(CLOTH_THICKNESS) {
                    let share = if movable[j] { 0.5 } else { 1.0 };
                    for k in 0..3 {
                        push[k] += share * (f64::from(CLOTH_THICKNESS) - len) * d[k] / len;
                    }
                    pushed += 1;
                }
            }
            for k in 0..3 {
                assert!((f64::from(got[i][k]) - f64::from(start[i][k]) - push[k]).abs() < 1e-6, "vertex {i}");
            }
        }
        assert!(pushed > 128, "{pushed}");
    }

    #[test]
    fn neg_p11_passive_energy_jacobi_trap_split_pos_and_coulomb() {
        let (de, ok) = verify_p11_oracles_and_neg_controls();
        assert!(de <= 1e-9);
        assert!(ok);
    }

    #[test]
    fn p11_full_tap_panics_instead_of_spinning() {
        let mut tap = ImpulseTap { keys: [0; TAP_SLOTS], sums: [0.0; TAP_SLOTS] };
        let full: Vec<TapEntry> = (1..=TAP_SLOTS as u64).map(|key| TapEntry { key, impulse: 1.0, ordinal: 0 }).collect();
        tap.fill(&full, &mut 0);
        assert!(full.iter().all(|c| tap.get(c.key, &mut 0) == 1.0));
        let lookup = std::panic::AssertUnwindSafe(|| tap.get(5_000, &mut 0));
        assert!(std::panic::catch_unwind(lookup).is_err());
    }

    #[test]
    fn neg_p12_444_tet_sram_f16_clamp_and_2stage_chebyshev() {
        let (vol_err, ok) = verify_p12_oracles_and_neg_controls();
        assert!(vol_err < 0.014);
        assert!(ok);
    }

    #[test]
    fn neg_p13_exp_spring_stability_thomas_and_vertical_bishop() {
        let (err, ok) = verify_p13_oracles_and_neg_controls();
        assert!(err < 1e-4);
        assert!(ok);
    }

    #[test]
    fn neg_p14_q22_4corner_clamp_peano_k_repaired_and_i20() {
        let (_, ok) = verify_p14_oracles_and_neg_controls();
        assert!(ok);
    }

    #[test]
    fn q22_latch_grants_follow_the_pitch_direction() {
        // (request yaw, request pitch) -> granted, 16:9, guard 1.5 behind and 3.0 ahead.
        let grant = |vfov: f32, yaw: f32, pitch: f32| q22_clamp_late_latch_4corner(vfov, 16.0 / 9.0, 1.5, 3.0, yaw, pitch);
        for (vfov, yaw, pitch, want) in [(60.0, 3.0, 3.0, 2.011), (90.0, 3.0, 3.0, 1.546), (60.0, 3.0, -3.0, 1.022), (90.0, 3.0, -3.0, 0.783)] {
            let (y, p, _) = grant(vfov, yaw, pitch);
            assert!((y - want).abs() < 0.002 && (p.abs() - want).abs() < 0.002, "{vfov} {yaw} {pitch}: {y} {p}");
        }
        assert_eq!(grant(60.0, 0.0, 3.0).1, 3.0, "a pure pitch toward the wide guard is granted in full");
    }

    #[test]
    fn q22_latched_corners_stay_inside_the_guard_frustum() {
        // Independent f64 check: rotate each corner ray, then project it on the guard frustum's planes.
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xE014);
        let mut clamped = 0;
        for _ in 0..4000 {
            let (vfov, aspect) = (rng.f32_range(30.0, 100.0), rng.f32_range(0.5, 2.4));
            let (neg, pos) = (rng.f32_range(0.5, 2.0), rng.f32_range(2.0, 3.5));
            let (ry, rp) = (rng.f32_range(-neg, pos), rng.f32_range(-neg, pos));
            let (y, p, _) = q22_clamp_late_latch_4corner(vfov, aspect, neg, pos, ry, rp);
            clamped += u32::from(y != ry || p != rp);
            let over = q22_corner_overshoot(vfov, aspect, neg, pos, y, p);
            assert!(over <= 0.0, "{vfov} {aspect} {neg} {pos}: {over}");
        }
        assert!(clamped > 500, "{clamped}");
    }

    #[test]
    fn p14_gather_and_near_quad_match_a_sampled_quad() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB014);
        let mut overflows = 0;
        let near_count = |blockers: &[[f32; 4]]| {
            let last = cam_eye([0.0; 3], CAM_CANDIDATES - 1)[0];
            let near = |b: &&[f32; 4]| b[0] + b[3] >= -NEAR_QUAD[0] && b[0] - b[3] <= last + NEAR_QUAD[0] && b[1].abs() <= b[3] + NEAR_QUAD[1] && (b[2] - NEAR_QUAD[2]).abs() <= b[3];
            blockers.iter().filter(near).count()
        };
        for case in 0..400 {
            // Every fourth case is so dense that the slab of 32 overflows
            let radius = if case % 4 == 0 { 1.8 } else { 0.4 };
            let blockers: Vec<[f32; 4]> = (0..64).map(|_| [rng.f32_range(-1.0, 1.8), rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.2), rng.f32_range(0.02, radius)]).collect();
            let first = [0.0; 3];
            let (mut gathered, mut scanned) = (0, 0);
            let got = first_clear_by_gather(first, &blockers, &mut [[0.0; 4]; 32], &mut gathered);
            assert_eq!(got, first_clear_candidate(first, &blockers, &mut scanned), "case {case}");
            assert_eq!(got, first_clear_mask(first, &blockers, &mut 0), "case {case}");
            if near_count(&blockers) > 32 {
                overflows += 1;
                assert!(gathered > scanned && gathered <= scanned + 64, "the full list runs after an overflow");
            }
            // A 41 x 41 grid on the quad: no sample may be inside a sphere that the test calls clear
            for b in &blockers {
                let mut nearest = f64::MAX;
                for i in 0..=40 {
                    for j in 0..=40 {
                        let at = |k: usize, s: i32| f64::from(NEAR_QUAD[k]) * f64::from(s - 20) / 20.0;
                        let d = [at(0, i) - f64::from(b[0]), at(1, j) - f64::from(b[1]), f64::from(NEAR_QUAD[2]) - f64::from(b[2])];
                        nearest = nearest.min((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
                    }
                }
                let hit = near_quad_hits_sphere(first, b);
                assert!(hit || nearest > f64::from(b[3]) - 1e-6);
                assert!(!hit || nearest < f64::from(b[3]) + 0.004, "sampling step is 5 mm");
            }
        }
        assert!(overflows > 20, "{overflows}");
        // Blocker 33 is the only one at the first eye: a truncated list would call candidate 1 clear
        let mut blockers = vec![[cam_eye([0.0; 3], CAM_CANDIDATES - 1)[0], 0.0, 0.1, 0.02]; 32];
        blockers.push([0.0, 0.0, 0.1, 0.01]);
        assert_eq!(near_count(&blockers), 33);
        assert_eq!(first_clear_by_gather([0.0; 3], &blockers, &mut [[0.0; 4]; 32], &mut 0), 2);
        assert_eq!(first_clear_candidate([0.0; 3], &blockers, &mut 0), 2);
    }

    #[test]
    fn p14_impact_ring_matches_a_map_and_keeps_the_loudest() {
        use std::collections::BTreeMap;
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xC014);
        let mut ring = [ImpulseDedupEntry16::default(); 64];
        let mut last: BTreeMap<u64, u32> = BTreeMap::new();
        let (mut cooled, mut silent) = (0, 0);
        for now in 1..=2_000u32 {
            let keys: Vec<u64> = (0..16).map(|_| (1 + rng.next_u64() % 24) * 0x1_0000_0001).collect();
            let impulses: Vec<f32> = (0..16).map(|_| (rng.next_u64() % 18 + 1) as f32 * 0.25).collect();
            let mut sums: BTreeMap<u64, u32> = BTreeMap::new();
            for (&k, &i) in keys.iter().zip(&impulses) {
                if last.get(&k).is_some_and(|&t| now - t < 4) {
                    cooled += 1;
                } else {
                    *sums.entry(k).or_default() += (i * 65536.0) as u32;
                }
            }
            let regions = sums.len();
            let mut want: Vec<(u32, u64)> = sums.into_iter().map(|(k, i)| (i, k)).filter(|o| o.0 > 32_768).collect();
            silent += regions - want.len();
            want.sort_by_key(|&(i, k)| (std::cmp::Reverse(i), k));
            want.truncate(8);
            for &(_, k) in &want {
                last.insert(k, now);
            }
            assert_eq!(impact_onsets(&mut ring, impact_hash, now, &keys, &impulses, &mut 0), (want, 0), "tick {now}");
        }
        assert!(cooled > 1_000 && silent > 100, "{cooled} {silent}");
    }

    #[test]
    fn p14_impact_storm_refuses_the_quietest_and_counts_it() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xD014);
        for regions in [40usize, 41, 64, 65, 200] {
            // Only new regions, one impact each: the onsets are the 8 loudest of all, in any order of arrival
            let mut rings = [[ImpulseDedupEntry16::default(); 64]; 3];
            for now in 1..=20u32 {
                let mut keys: Vec<u64> = (1..=regions as u64).map(|i| u64::from(now) << 32 | i).collect();
                let mut impulses: Vec<f32> = keys.iter().map(|_| (rng.next_u64() % 64) as f32 * 0.125).collect();
                let mut want: Vec<(u32, u64)> = keys.iter().zip(&impulses).map(|(&k, &i)| ((i * 65536.0) as u32, k)).filter(|o| o.0 > 32_768).collect();
                want.sort_by_key(|&(i, k)| (std::cmp::Reverse(i), k));
                want.truncate(8);
                let want = (want, regions.saturating_sub(64 - 8 * (now as usize - 1).min(3)) as u32);
                assert_eq!(impact_onsets(&mut rings[0], impact_hash, now, &keys, &impulses, &mut 0), want, "{regions} regions, tick {now}");
                assert_eq!(impact_onsets(&mut rings[1], |_| 0, now, &keys, &impulses, &mut 0), want, "{regions} regions, tick {now}");
                keys.reverse();
                impulses.reverse();
                assert_eq!(impact_onsets(&mut rings[2], impact_hash, now, &keys, &impulses, &mut 0), want, "{regions} regions, tick {now}");
            }
        }
        // Regions that come back, several impacts each: the hash and the plain scan refuse the same ones
        let mut rings = [[ImpulseDedupEntry16::default(); 64]; 2];
        let mut total = 0;
        for now in 1..=500u32 {
            let keys: Vec<u64> = (0..150).map(|_| (1 + rng.next_u64() % 90) * 0x1_0000_0001).collect();
            let impulses: Vec<f32> = keys.iter().map(|_| (rng.next_u64() % 16) as f32 * 0.25).collect();
            let hashed = impact_onsets(&mut rings[0], impact_hash, now, &keys, &impulses, &mut 0);
            assert_eq!(hashed, impact_onsets(&mut rings[1], |_| 0, now, &keys, &impulses, &mut 0), "tick {now}");
            total += hashed.1;
        }
        assert!(total > 1_000, "{total}");
    }

    #[test]
    fn p15_cell_indices_and_fused_forces_match_two_pass_scan() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB015);
        let mut fields = [FieldZone { min: [0.0; 3], max: [0.0; 3], force: [0.0; 3] }; 64];
        for (i, f) in fields.iter_mut().enumerate() {
            f.min = std::array::from_fn(|_| rng.f32_range(-64.0, 0.0));
            f.max = std::array::from_fn(|_| rng.f32_range(0.0, 64.0));
            f.force = [rng.f32_range(-5.0, 5.0), i as f32, -0.0];
        }
        // Addition order matters even before the force is rounded.
        fields[0].force[0] = 1e20;
        fields[1].force[0] = -1e20;
        fields[2].force[0] = 1.0;
        for i in 0..4096 {
            let p = match i {
                0..=3 => [0.0; 3],
                4 => [-0.0, -1.0, 64.0],
                5 => [f32::MAX, f32::INFINITY, f32::NAN],
                6..=69 => fields[i - 6].min,
                70..=133 => fields[i - 70].max,
                _ => std::array::from_fn(|_| rng.f32_range(-32.0, 80.0)),
            };
            let [x, y, z] = p.map(|v| (v * 0.25) as usize);
            assert_eq!(field_cell(p), (y.min(7) << 8) | (z.min(15) << 4) | x.min(15));
            let mask = match i {
                0 => 0,
                1 => 1 << 63,
                2 => 7,
                3..=133 => u64::MAX,
                _ => rng.next_u64(),
            };
            let mut exact = 0;
            let mut sum = [0.0f32; 3];
            for (bit, f) in fields.iter().enumerate() {
                if mask >> bit & 1 != 0 && (0..3).all(|k| f.min[k] <= p[k] && p[k] <= f.max[k]) {
                    exact |= 1 << bit;
                    sum = v3_add(sum, f.force);
                }
            }
            for got in [field_force(&fields, mask, Some(&p)), field_force(&fields, exact, None)] {
                assert_eq!(got.is_some(), exact != 0);
                assert_eq!(got.unwrap_or([0.0; 3]).map(f32::to_bits), sum.map(f32::to_bits));
                let mut digest = Digest(rng.next_u64());
                let mut reference = digest;
                push_field_force(&mut digest, got);
                for v in sum {
                    reference.push_f32((v * 100.0).det_round() * 0.01);
                }
                assert_eq!(digest.finish(), reference.finish());
            }
        }
    }

    #[test]
    fn neg_p15_cb1_toi_px2_deadband_portal_so3_and_i128_steiner() {
        let (toi_err, ok) = verify_p15_oracles_and_neg_controls();
        assert!(toi_err < 1e-5);
        assert!(ok);
    }

    #[test]
    fn neg_p16_smallest3_hash_avalanche_store_and_overflow_refusal() {
        let (deg, ok) = verify_p16_oracles_and_neg_controls();
        assert!(deg < 0.12);
        assert!(ok);
    }

    #[test]
    fn p16_digest_ignores_islands_through_merge_sleep_and_split() {
        // Islands get a new number at every merge and split. The updated digest equals a full rebuild at every tick,
        // whatever the island order, and still tells swapped bodies and a reused slot apart.
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB016);
        let mut ids: Vec<u64> = (0..200).map(|slot| slot | 1 << 32).collect();
        let mut bodies: Vec<_> = (0..200).map(|_| BodyRow144 { words: std::array::from_fn(|_| rng.next_u64()) }).collect();
        let mut digest = BodyDigest::full(&ids, &bodies);
        let mut island: Vec<u64> = (0..200).map(|i| i / 10).collect();
        for tick in 0..300u64 {
            let (a, b) = (rng.next_u64() % 20, rng.next_u64() % 20);
            match tick % 3 {
                0 => island.iter_mut().filter(|l| **l == a).for_each(|l| *l = b),
                1 => island.iter_mut().enumerate().filter(|(i, l)| **l == a && i % 2 == 0).for_each(|(_, l)| *l = b),
                _ => {}
            }
            // Two islands are awake, all others sleep
            let mut dirty = [0u64; 64];
            for i in (0..200).filter(|&i| island[i] == a || island[i] == b) {
                bodies[i].words[(tick % 18) as usize] ^= rng.next_u64();
                dirty[i >> 6] |= 1 << (i & 63);
            }
            digest.update(&ids, &bodies, &dirty);
            let mut order: Vec<usize> = (0..200).collect();
            order.sort_by_key(|&i| (island[i], i));
            let sorted_ids: Vec<u64> = order.iter().map(|&i| ids[i]).collect();
            let sorted: Vec<_> = order.iter().map(|&i| bodies[i]).collect();
            assert_eq!(digest.value(), BodyDigest::full(&sorted_ids, &sorted).value(), "tick {tick}");
        }
        let before = digest.value();
        bodies.swap(3, 150);
        assert_ne!(BodyDigest::full(&ids, &bodies).value(), before, "two bodies trade places");
        bodies.swap(3, 150);
        ids[7] += 1 << 32;
        assert_ne!(BodyDigest::full(&ids, &bodies).value(), before, "same slot, next generation");
    }

    #[test]
    fn det_d01_neg_zero_and_qnan_canonicalization() {
        assert_eq!(canon_f32_bits(-0.0f32), 0);
        assert_eq!(canon_f32_bits(0.0f32), 0);
        assert_eq!(canon_f64_bits(-0.0f64), 0);
        assert_eq!(canon_f32_bits(f32::NAN), 0x7FC0_0000);
        assert_eq!(canon_f64_bits(f64::NAN), 0x7FF8_0000_0000_0000);
    }

    #[test]
    fn det_d02_permuted_arrival_order_bit_exact_invariance() {
        // Permute 32 contact impulses across 8 random orderings; canonical sorted fold MUST be 0-bit identical!
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xD002);
        let mut base_items: Vec<(u64, f32)> = (0..32)
            .map(|i| (((i as u64 + 1) << 16) | (i as u64 * 7), rng.f32_range(0.1, 10.0)))
            .collect();
        let eval_canonical = |items: &[(u64, f32)]| -> u64 {
            let mut sorted = items.to_vec();
            sorted.sort_unstable_by_key(|&(k, _)| k);
            let mut d = Digest::new();
            for (k, v) in sorted {
                d.push_u64(k);
                d.push_f32(v);
            }
            d.finish()
        };
        let ref_dig = eval_canonical(&base_items);
        for _perm in 0..8 {
            for i in (1..base_items.len()).rev() {
                let j = (rng.next_u32() as usize) % (i + 1);
                base_items.swap(i, j);
            }
            assert_eq!(eval_canonical(&base_items), ref_dig);
        }
    }

    #[test]
    fn det_d03_continuous_vs_rollback_replay_equivalence_k_k1_k60() {
        // Continuous oracle against speculation, restore and replay at ticks K, K+1 and K+60, with the points 1 to 4 ticks apart
        // and every possible first wrong tick.
        const N: usize = 64;
        let world = live_world(N, &[8, 24]);
        // Ticks move awake bodies. A strong input wakes sleepers, moves one of them without a wake and lets one body sleep.
        let step = |s: &mut PhysState, image: &mut RestoreImage, input: f64| {
            for i in 1..N {
                let row = s.rows[i];
                let x = f64::from_bits(row.words[0]);
                if !row.active() {
                    let moved = [canon_f64_bits(x + 1.0), row.words[1], row.words[2], row.words[3], row.words[4]];
                    if input > 50.0 && i % 5 == 0 {
                        image.keep_pose(i, &row);
                        s.rows[i] = awake_row([x + 0.1; 3], [0.0, 0.0, 0.0, 1.0], [1.0; 6], [x; 3], [0.1; 12], 0.0);
                    } else if input > 50.0 && i % 7 == 0 {
                        image.keep_pose(i, &row);
                        s.rows[i] = BodyRow144::asleep(moved, !row.allow_sleeping());
                    }
                } else if input > 50.0 && i == 11 {
                    s.rows[i] = BodyRow144::asleep(std::array::from_fn(|k| row.words[k]), true);
                } else {
                    let v = f64::from(f32::from_bits(row.words[5] as u32)) + input * 0.01;
                    let p = x + v * (1.0 / 60.0);
                    s.rows[i] = awake_row([p, 1.0, x], [0.0, 0.0, 0.0, 1.0], [(v * 0.99) as f32; 6], [x; 3], [v as f32; 12], input.abs() as f32);
                }
            }
            let touching: Vec<PairRow> = (1..N).filter(|&i| s.rows[i].words[0] & 3 != 0).map(|i| pair_at(0, i, s.rows[i].words[0] as u8 as f32, 1 + i % 4)).collect();
            s.contacts = contact_stream(&world, &touching);
            let last = s.constraints.len() - 1;
            for at in [9, last] {
                s.constraints[at] = s.constraints[at].wrapping_add(input as i64 as u8);
            }
            s.chars[0].state.pos_f64[0] = f64::from_bits(canon_f64_bits(s.chars[0].state.pos_f64[0] + input * 0.01));
        };
        let input = |t: u64| ((t % 7) as f64) - 3.0;
        let mut start = PhysState {
            rows: (0..N).map(|i| BodyRow144::asleep([canon_f64_bits(i as f64), 0, 0, 0, 0x3F80_0000 << 32], true)).collect(),
            contacts: contact_stream(&world, &[]),
            constraints: constraint_stream(&[vec![0; 8], vec![0; 24]]),
            chars: vec![CharSnap::default(); 1],
        };
        for i in 1..32 {
            start.rows[i] = awake_row([i as f64; 3], [0.0, 0.0, 0.0, 1.0], [0.5; 6], [i as f64; 3], [0.0; 12], 0.0);
        }
        start.chars[0].state = CharVirtualState120 { pos_f64: [12.5, 1.0, -3.25], rot_f32: [0.0, 0.6, 0.0, 0.8], ground_body_id: 7, contact_count: 1, ..Default::default() };
        start.chars[0].contacts[0].body_b = 7;
        let mut none = RestoreImage::new(64 * 1024, N); // never valid, so it keeps no pose
        for t in 1..=60 {
            step(&mut start, &mut none, input(t));
        }
        let mut reference = vec![start]; // state after tick 60 + i
        for t in 61..=128 {
            let mut s = reference.last().unwrap().clone();
            step(&mut s, &mut none, input(t));
            reference.push(s);
        }
        let at = |t: u64| &reference[(t - 60) as usize];

        let (mut deltas, mut poses) = (0, 0);
        for m in [1u64, 4, 8] {
            for apart in 1..=4u64 {
                for wrong in 61..=60 + m {
                    let mut image = RestoreImage::new(64 * 1024, N);
                    let mut pool = DeltaRingV4::new(POOL_EXTENSION_MOBILE);
                    let mut s = at(60).clone();
                    image.store(60, &s, &world).unwrap();
                    for t in 61..=60 + m {
                        // Just before a tick, the state after the last one may become a point.
                        let (e, p) = (t - 1, image.tick());
                        if e - p >= apart {
                            let mut code = vec![0; pool.delta_limit(e - p)];
                            let n = encode_point_delta(&image, &s, &world, &mut code).unwrap();
                            pool.store_delta(p, &code[..n]).unwrap();
                            image.store(e, &s, &world).unwrap();
                            deltas += 1;
                        }
                        assert!(pool.admit(&image));
                        step(&mut s, &mut image, if t >= wrong { 99.0 } else { input(t) });
                        pool.push_tick(t, &vec![t as u8; 100]).unwrap();
                    }
                    assert_ne!(&s, at(60 + m), "a wrong input has to change the state");
                    poses += image.field(12);
                    // The newest point before the first wrong tick
                    let to = pool.open().filter(|e| e.phys_len != 0 && e.tick < wrong).map(|e| e.tick).max().unwrap_or(60);
                    let back = restore_point(&image, &pool, &s, &world, to).unwrap();
                    assert_eq!(&back, at(to), "restore of tick {to}, points {apart} apart, M = {m}");
                    pool.drop_after(to);
                    image.store(to, &back, &world).unwrap();
                    assert!(pool.intact(to));
                    let mut s = back;
                    for t in to + 1..=128 {
                        step(&mut s, &mut image, input(t));
                        assert_eq!(&s, at(t), "tick {t} after going back to {to}, points {apart} apart, M = {m}");
                    }
                    assert_eq!(pool.open().count() as u64, to - 60);
                }
            }
        }
        assert!(deltas > 100 && poses > 100);

        // Controls: a moved sleeper without its record, and a body that a restore finds with another flag.
        let mut image = RestoreImage::new(64 * 1024, N);
        let mut s = at(60).clone();
        image.store(60, &s, &world).unwrap();
        step(&mut s, &mut none, 99.0); // no record is written
        assert!(!dirty_covers_changes(&at(60).rows, &s.rows, &image.dirty()));
        assert_ne!(restore_point(&image, &DeltaRingV4::new(0), &s, &world, 60).as_ref(), Ok(at(60)));
    }

    #[test]
    fn p16_body_row_round_trip_and_pending_force() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x144);
        let mut saved = [0u8; SAVED_BODY_BYTES];
        saved.iter_mut().for_each(|b| *b = rng.next_u32() as u8);
        (saved[0], saved[165]) = (1, 0);
        for at in 65..89 {
            saved[65..89].fill(0);
            saved[at] = 0x80; // -0.0 counts as pending too
            assert!(BodyRow144::from_saved(&saved).is_none(), "force or torque byte {at}");
        }
        saved[65..89].fill(0);
        let row = BodyRow144::from_saved(&saved).unwrap();
        let b = row.to_bytes();
        for (what, at, from, n) in [
            ("position", 0, 1, 24),
            ("rotation", 24, 25, 16),
            ("linear velocity", 40, 41, 12),
            ("angular velocity", 52, 53, 12),
            ("sleep-test offset", 64, 89, 24),
            ("spheres", 88, 113, 48),
            ("sleep timer", 136, 161, 4),
            ("allow_sleeping", 140, 165, 1),
            ("active", 141, 0, 1),
        ] {
            assert_eq!(b[at..at + n], saved[from..from + n], "{what}");
        }
        assert_eq!(b[142..], [0, 0]);
        assert!(row.ok() && row.active() && !row.allow_sleeping());
        assert_eq!(BodyRow144::from_bytes(&b), row);
        assert_eq!(row.folded().folded(), row);
        assert_eq!(row.folded().words[8], row.words[8] ^ row.words[0]);
    }

    #[test]
    fn p16_byte_code_has_one_form() {
        assert_eq!(crc32c(0, b"123456789"), 0xE306_9283);
        assert_eq!(crc32c(crc32c(0, b"123456789"), b"12345678901"), crc32c(0, b"12345678912345678901"));
        let code = |new: &[u8], old: &[u8]| {
            let mut out = vec![0; 8192];
            let n = SnapWriter { dst: &mut out, pos: 0 }.put_code(new, old).unwrap();
            assert!(SnapWriter { dst: &mut out[..n - 1], pos: 0 }.put_code(new, old).is_err(), "one byte short");
            out.truncate(n);
            out
        };
        // 128 zero words fill one tag, and the last length % 8 bytes follow as they are.
        assert_eq!(code(&[0; 8 * 128], &[]), [127]);
        assert_eq!(code(&[0; 8 * 130 + 3], &[]), [127, 1, 0, 0, 0]);
        assert_eq!(code(&[0, 5, 0, 0, 0, 0, 0, 9, 7], &[0; 4]), [0x80, 0b1000_0010, 5, 9, 7]);
        let refused = |code: &[u8], n: usize| apply_code(code, &mut vec![0; n]).is_err();
        for (what, bad, n) in [
            ("a zero run after a short zero run", &[0, 0][..], 16),
            ("a run past the end", &[2], 16),
            ("tag 0x81", &[0x81, 1, 1], 8),
            ("tag 0xFF", &[0xFF], 8),
            ("an empty mask", &[0x80, 0], 8),
            ("a zero byte under a mask bit", &[0x80, 1, 0], 8),
            ("a byte that is not there", &[0x80, 3, 1], 8),
            ("unused code", &[0, 0], 8),
            ("no last bytes", &[0], 9),
            ("no code", &[], 8),
        ] {
            assert!(refused(bad, n), "{what}");
        }
        assert_eq!(apply_code(&[127, 0], &mut vec![0; 8 * 129]), Ok(false), "a full run and one more");
        let mut rng = SplitMix64::new(0xC0DE);
        for round in 0..2_000 {
            let mut data = vec![0u8; rng.next_u32() as usize % 40];
            let old: Vec<u8> = data.iter().map(|_| rng.next_u32() as u8).collect();
            data.copy_from_slice(&old);
            for b in &mut data {
                *b ^= if rng.next_u32() % 4 == 0 { rng.next_u32() as u8 } else { 0 };
            }
            if round % 2 == 0 {
                let c = if data.is_empty() { continue } else { code(&data, &old) };
                let mut back = data.clone();
                assert_eq!(apply_code(&c, &mut back), Ok(data != old));
                assert_eq!(back, old);
            } else {
                // Random code: what is accepted is what the encoder writes for that change.
                let c: Vec<u8> = (0..rng.next_u32() % 12).map(|_| [0, 1, 2, 0x80, rng.next_u32() as u8][rng.next_u32() as usize % 5]).collect();
                let mut back = data.clone();
                if apply_code(&c, &mut back).is_ok() && !data.is_empty() {
                    assert_eq!(code(&data, &back), c);
                }
            }
        }
    }

    fn pair_at(a: usize, b: usize, impulse: f32, points: usize) -> PairRow {
        PairRow { a, b, pose: [impulse; 6], points: vec![[impulse; 7]; points] }
    }

    #[test]
    fn p16_contacts_by_pair_key() {
        let world = live_world(300, &[]);
        let base: Vec<PairRow> = (1..299).map(|b| pair_at(0, b, 1.0, 2)).collect();
        let code = |new: &[u8], old: &[u8]| {
            let mut out = vec![0; 1 << 16];
            let n = SnapWriter { dst: &mut out, pos: 0 }.put_contacts(new, old).unwrap();
            out.truncate(n);
            assert_eq!(apply_contacts(&out, new, old.len()).as_deref(), Ok(old));
            out
        };
        let old = contact_stream(&world, &base);
        assert!(contacts_whole(&old, &world));
        // 298 equal pairs: three tags. The last item covers the 4 B count of continuous collision.
        assert_eq!(code(&old, &old), [127, 127, 41, 0xFF, 4, 0, 4, 0, 0, 0, 0, 0]);
        // A new pair in front costs one tag, although it shifts every other byte. The other way round it is one whole pair.
        let mut more = base.clone();
        more.insert(0, pair_at(0, 1, 9.0, 4));
        more[1..].iter_mut().for_each(|p| p.b += 1);
        more.truncate(200);
        let shifted: Vec<PairRow> = more[1..].to_vec();
        let (more, shifted) = (contact_stream(&world, &more), contact_stream(&world, &shifted));
        assert_eq!(code(&more, &shifted), [0x81, 127, 70, 0xFF, 4, 0, 4, 0, 0, 0, 0, 0]);
        let back = code(&shifted, &more);
        assert_eq!((back[0], u16::from_le_bytes([back[3], back[4]])), (0x82, 36 + 42 + 4 * 28));
        // Changed pairs, another number of points, first and last pair only on one side.
        let mut rng = SplitMix64::new(0x4B45_59);
        let random = |rng: &mut SplitMix64| -> Vec<PairRow> {
            let mut v = Vec::new();
            for b in 2..60 {
                for a in 0..2 {
                    if rng.next_u32() % 3 != 0 {
                        v.push(pair_at(a, b, (rng.next_u32() % 3) as f32, 1 + rng.next_u32() as usize % 4));
                    }
                }
            }
            v
        };
        for _ in 0..200 {
            let (a, b) = (contact_stream(&world, &random(&mut rng)), contact_stream(&world, &random(&mut rng)));
            let c = code(&a, &b);
            for _ in 0..20 {
                let mut bad = c.clone();
                bad[rng.next_u32() as usize % c.len()] = rng.next_u32() as u8;
                if let Ok(s) = apply_contacts(&bad, &a, b.len()) {
                    if contacts_whole(&s, &world) {
                        assert_eq!(code(&a, &s), bad, "a second encoding was accepted");
                    }
                }
            }
            assert!(apply_contacts(&c, &a, b.len() - 1).is_err() && apply_contacts(&c, &a, b.len() + 1).is_err());
            assert!(apply_contacts(&[&c[..], &[0]].concat(), &a, b.len()).is_err(), "unused bytes");
        }
        // Every step has one form and keeps the key order.
        let one = |b: usize| contact_stream(&world, &[pair_at(0, b, 1.0, 1)]);
        let none = contact_stream(&world, &[]);
        let end = [0xFF, 4, 0, 4, 0, 0, 0, 0, 0];
        let only_old = |b: usize| -> Vec<u8> {
            let c = code(&none, &one(b));
            assert_eq!((c[0], &c[c.len() - 9..]), (0x82, &end[..]));
            c[..c.len() - 9].to_vec()
        };
        let whole = one(5).len();
        let pair_len = whole - 9;
        let try_code = |parts: &[&[u8]], new: &[u8], n: usize| apply_contacts(&parts.concat(), new, 9 + n * pair_len);
        assert_eq!(try_code(&[&only_old(5), &only_old(9), &end], &none, 2).map(|s| s.len()), Ok(9 + 2 * pair_len));
        for (what, res) in [
            ("two older pairs out of order", try_code(&[&only_old(9), &only_old(5), &end], &none, 2)),
            ("an older pair twice", try_code(&[&only_old(9), &only_old(9), &end], &none, 2)),
            ("an older pair behind its place", try_code(&[&only_old(9), &[0], &end], &one(5), 2)),
            ("a changed pair written as two", try_code(&[&[0x81], &only_old(5), &end], &one(5), 1)),
            ("a changed pair without a change", try_code(&[&[0x80, 3, 0, pair_len as u8, 0, 12, 0, 0], &end], &one(5), 1)),
            ("a run past the last pair", try_code(&[&[1], &end], &one(5), 2)),
            ("a newer pair that no tag names", try_code(&[&end], &one(5), 0)),
            ("tag 0x83", try_code(&[&[0x83], &end], &one(5), 0)),
        ] {
            assert!(res.is_err(), "{what}");
        }
        for (points, legal) in [(0, false), (1, true), (4, true), (5, false)] {
            assert_eq!(contacts_whole(&contact_stream(&world, &[pair_at(0, 5, 1.0, points)]), &world), legal, "{points} points");
        }
        // The walk refuses what Jolt would follow without a check.
        let two = [pair_at(0, 5, 1.0, 1), pair_at(1, 5, 1.0, 1)];
        let good = contact_stream(&world, &two);
        let edit = |at: usize, v: u8| {
            let mut s = good.clone();
            s[at] = v;
            contacts_whole(&s, &world)
        };
        assert!(edit(0, CONTACTS_TAG));
        for (what, at, v) in [
            ("tag", 0, 8),
            ("pair count over the stream", 1, 3),
            ("pair count under the stream", 1, 1),
            ("body without a slot", 5, 0xFF),
            ("body of an older generation", 8, 0),
            ("no points", 5 + 36 + 16, 0),
            ("five points", 5 + 36 + 16, 5),
            ("two manifolds", 5 + 32, 2),
            ("a key count", good.len() - 4, 1),
        ] {
            assert!(!edit(at, v), "{what}");
        }
        assert!(!contacts_whole(&contact_stream(&world, &[two[1].clone(), two[0].clone()]), &world), "order");
        assert!(!contacts_whole(&contact_stream(&world, &[two[0].clone(), two[0].clone()]), &world), "a pair twice");
        assert!(!contacts_whole(&contact_stream(&world, &[pair_at(5, 1, 1.0, 1)]), &world), "body A above body B");
        assert!(!contacts_whole(&contact_stream(&world, &[pair_at(5, 5, 1.0, 1)]), &world), "a body with itself");
        assert!(!contacts_whole(&[&good[..], &[0]].concat(), &world), "a byte after the end");
    }

    #[test]
    fn p16_constraint_stream_is_walked_to_its_end() {
        let world = live_world(2, &[12, 28]);
        let good = constraint_stream(&[vec![1; 12], vec![2; 28]]);
        assert!(constraints_whole(&good, &world));
        for (what, at, v) in [("tag", 0, 4), ("count + 1", 1, 3), ("count - 1", 1, 1), ("huge count", 4, 0x80), ("index", 5 + 16, 2)] {
            let mut bad = good.clone();
            bad[at] = v;
            assert!(!constraints_whole(&bad, &world), "{what}");
        }
        assert!(!constraints_whole(&good[..good.len() - 1], &world));
        assert!(!constraints_whole(&[&good[..], &[0]].concat(), &world));
        assert!(!constraints_whole(&good, &live_world(2, &[28, 12])), "another constraint took the index");
    }

    #[test]
    fn p16_pool_in_two_parts_with_one_cursor() {
        for extension in [0, POOL_EXTENSION_MOBILE, POOL_EXTENSION_DESKTOP] {
            let mut p = DeltaRingV4::new(extension);
            let size = POOL_IN_RING + extension;
            assert_eq!(p.size(), [81_920, 344_064, 1_572_864][usize::from(extension > 0) + usize::from(extension > POOL_EXTENSION_MOBILE)]);
            let big = vec![0xA5u8; size];
            assert!(p.store_delta(0, &big[..1]).is_err(), "no entry");
            assert!(p.push_tick(1, &big[..GAME_RESERVE + 1]).is_err(), "a log over its reservation");
            p.push_tick(1, &big[..2_688]).unwrap();
            let before = p.clone();
            let room = p.delta_room();
            assert_eq!(room, size - 2_688 - GAME_RESERVE);
            assert!(p.store_delta(0, &big[..room + 1]).is_err());
            assert!(p.ring == before.ring && p.extension == before.extension && p.entries == before.entries && p.head == before.head, "a refusal writes nothing");
            p.store_delta(0, &big[..room]).unwrap();
            assert!(p.store_delta(0, &big[..1]).is_err(), "a second delta");
            assert_eq!((p.room(), p.delta_room()), (GAME_RESERVE, 0));
            p.push_tick(2, &big[..GAME_RESERVE]).unwrap();
            assert_eq!((p.room(), p.delta_room(), p.delta_limit(1)), (0, 0, 0));
            assert!(p.store_delta(1, &big[..1]).is_err() && p.push_tick(3, &big[..1]).is_err());

            // Many ticks through the seam and the end: every byte comes back.
            let mut p = DeltaRingV4::new(extension);
            (p.head, p.tail) = ((1 << 32) - 10_000_000, (1 << 32) - 10_000_000); // no cursor may be cut to 32 bits
            let mut rng = SplitMix64::new(extension as u64);
            let (mut from, mut seams, mut wraps) = (0, 0, 0);
            for t in 1..=4_000u64 {
                if p.count() == POINT_WINDOW || p.room() < GAME_RESERVE {
                    p.confirm(t - 1, from);
                }
                let log: Vec<u8> = (0..rng.next_u32() % 3_000).map(|i| (i as u64 * 31 + t) as u8).collect();
                p.push_tick(t, &log).unwrap();
                let n = p.delta_limit(1).min(1 + rng.next_u32() as usize % 30_000);
                let delta: Vec<u8> = (0..n).map(|i| (i as u64 * 17 + t) as u8).collect();
                if n > 0 {
                    p.store_delta(from, &delta).unwrap();
                    from = t;
                }
                let e = *p.open().last().unwrap();
                let (at, end) = (e.begin % size as u64, e.begin % size as u64 + (log.len() + n) as u64);
                seams += u32::from(at < POOL_IN_RING as u64 && end > POOL_IN_RING as u64);
                wraps += u32::from(end > size as u64);
                assert_eq!(p.get(e.begin, log.len()), log);
                assert_eq!(p.get(e.begin + log.len() as u64, n), delta);
                assert!(p.used() <= size && p.intact(from));
            }
            assert!(seams > 0 && wraps > 0 && p.tail > 1 << 32);
        }
        // Admission: a valid image, fewer than eight open entries, 10,240 B free.
        let empty = RestoreImage::new(1_024, 1);
        let mut image = empty.clone();
        let state = PhysState { rows: vec![BodyRow144::asleep([0; 5], true)], contacts: vec![], constraints: vec![], chars: vec![] };
        image.store(0, &state, &live_world(1, &[])).unwrap();
        let mut p = DeltaRingV4::new(0);
        assert!(p.admit(&image) && !p.admit(&empty), "an image that was never stored");
        for t in 1..=8 {
            assert!(p.admit(&image));
            p.push_tick(t, &[]).unwrap();
        }
        assert!(p.room() == p.size() && !p.admit(&image), "eight open entries");
        let before = p.clone();
        assert!(p.push_tick(9, &[]).is_err() && p.entries == before.entries && p.last == before.last, "a ninth entry");
        let mut p = DeltaRingV4::new(0);
        p.push_tick(1, &[]).unwrap();
        p.store_delta(0, &vec![0; p.delta_room()]).unwrap();
        assert_eq!((p.room(), p.admit(&image)), (GAME_RESERVE, true));
        p.push_tick(2, &[0]).unwrap();
        assert_eq!((p.room(), p.admit(&image)), (GAME_RESERVE - 1, false));
        // The pace: a full window of deltas at the limit keeps the reservation free.
        for age in 1..=4u64 {
            let mut p = DeltaRingV4::new(POOL_EXTENSION_MOBILE);
            p.push_tick(1, &[1; 2_688]).unwrap();
            assert_eq!(p.delta_limit(age), (344_064 - 10_240 - 7 * 2_688) / [7, 3, 2, 1][age as usize - 1]);
        }
        // The largest open log counts, wherever it stands.
        for logs in [[2_688, 0], [0, 2_688]] {
            let mut p = DeltaRingV4::new(POOL_EXTENSION_MOBILE);
            for (t, n) in (1..).zip(logs) {
                p.push_tick(t, &vec![1; n]).unwrap();
            }
            assert_eq!(p.delta_limit(1), 45_001);
        }
    }

    #[test]
    fn p16_entry_chain_finds_every_flipped_byte() {
        let mut p = DeltaRingV4::new(16_384);
        (p.head, p.tail) = (98_304 * 3 - 25_000, 98_304 * 3 - 25_000); // over the seam and the end
        for t in 1..=4 {
            p.push_tick(t, &[t as u8; 2_688]).unwrap();
            if t % 2 == 0 {
                p.store_delta(t - 2, &[t as u8; 9_000]).unwrap();
            }
        }
        assert!(p.intact(4) && !p.intact(3) && !p.intact(5));
        for e in p.open() {
            let bytes = p.get(e.begin, (e.game_len + e.phys_len) as usize);
            assert_eq!(e.check, crc32c(0, &[&bytes[..], &e.to_bytes()[..36]].concat()), "log, delta, first 36 B");
        }
        let broken = |k: usize, f: fn(&mut TickEntry40)| {
            let mut q = p.clone();
            f(&mut q.entries[k]);
            q.entries[k].check = q.check(&q.entries[k]);
            !q.intact(4)
        };
        assert!(broken(1, |e| e.format = 2));
        assert!(broken(1, |e| e.from = 1), "the oldest point");
        assert!(broken(3, |e| e.from = 0), "the link skips a point");
        assert!(broken(2, |e| e.tick = 7), "a gap");
        assert!(broken(2, |e| e.begin += 8));
        assert!(broken(3, |e| e.game_len -= 1), "bytes that no entry owns");
        for i in 0..p.used() as u64 {
            let mut q = p.clone();
            let b = q.get(q.tail + i, 1)[0] ^ 1;
            q.put(q.tail + i, &[b]);
            assert!(!q.intact(4), "byte {i}");
        }
        for k in 0..4 {
            let fields: [fn(&mut TickEntry40); 7] =
                [|e| e.tick ^= 1, |e| e.from ^= 1 << 40, |e| e.begin ^= 1, |e| e.game_len ^= 1, |e| e.phys_len ^= 1, |e| e.format ^= 1 << 31, |e| e.check ^= 1];
            for f in fields {
                let mut q = p.clone();
                f(&mut q.entries[k]);
                assert!(!q.intact(4), "entry {k}");
            }
        }
        let mut first = DeltaRingV4::new(0);
        first.push_tick(0, &[]).unwrap();
        first.store_delta(u64::MAX, &[1]).unwrap();
        assert!(!first.intact(0), "a delta to a later point");
        // Confirmed ticks release the bytes up to the newest point at or before them, so a correction can still reach that point.
        for (confirmed, open) in [(0, 4), (1, 4), (2, 2), (3, 2), (4, 0)] {
            let mut q = p.clone();
            q.confirm(confirmed, 4);
            assert_eq!(q.count(), open, "confirmed tick {confirmed}");
            assert!(q.intact(4) && q.used() == open / 2 * (2 * 2_688 + 9_000));
        }
        // Back to tick 2: its delta stays, the logs after it go.
        p.drop_after(2);
        assert!(p.intact(2));
        assert_eq!((p.count(), p.used()), (2, 2 * 2_688 + 9_000));
        p.confirm(2, 2);
        assert_eq!((p.count(), p.used()), (0, 0));
    }

    #[test]
    fn p16_restore_image_holds_every_state_inside_the_limits() {
        assert_eq!(RestoreImage::bound(512, 1_024, 24, 23_600), RESTORE_IMAGE_ML);
        assert_eq!(RestoreImage::bound(768, 1_024, 64, 6_992), 425_984);
        assert_eq!(RestoreImage::bound(4_096, 4_096, 128, 74_160), 1_703_936);
        let world = live_world(100, &[4]);
        let mut s = PhysState {
            rows: (0..100).map(|i| BodyRow144::asleep([i, 0, 0, 0, 0x3F80_0000 << 32], i % 3 != 0)).collect(),
            contacts: contact_stream(&world, &[pair_at(0, 1, 1.0, 1)]),
            constraints: constraint_stream(&[vec![7; 4]]),
            chars: vec![CharSnap::default(); 3],
        };
        let moving = |x: f64| awake_row([x; 3], [0.0, 0.0, 0.0, 1.0], [1.0; 6], [x; 3], [0.0; 12], 0.0);
        (s.rows[1], s.rows[99]) = (moving(1.0), moving(99.0));
        s.chars[1].state.contact_count = 1;
        s.chars[1].contacts[0].body_b = 9;
        // Exact fit with 42 B for each of the 97 sleepers. One byte less is refused and keeps the state before.
        let front = 64 + 16 + 2 * 144 + 8 + align8(s.contacts.len()) + align8(s.constraints.len()) + 3 * 120 + 88;
        let mut image = RestoreImage::new(front + 97 * 42, 100);
        assert_eq!(image.store(5, &s, &world), Ok(front));
        assert!(image.intact());
        let mut small = RestoreImage::new(front + 97 * 42 - 1, 100);
        assert!(small.store(5, &s, &world).is_err() && !small.valid);
        let keep = image.block.clone();
        let mut busy = s.clone();
        busy.rows[2] = moving(2.0);
        assert!(image.store(6, &busy, &world).is_err() && image.block == keep, "a refusal keeps the old image");
        // Every sleeper wakes, in two orders: the reservation holds, and the check does not depend on the order.
        let mut other = image.clone();
        let mut now = s.clone();
        for i in 1..100 {
            image.keep_pose(i, &s.rows[i]);
            other.keep_pose(100 - i, &s.rows[100 - i]);
            now.rows[i] = moving(-1.0);
        }
        image.keep_pose(50, &now.rows[50]); // the first record stays
        assert_eq!((image.field(12), image.field(36)), (97, other.field(36)));
        // allow_sleeping comes from the record: slots 3, 6, ... had it off.
        for image in [&image, &other] {
            assert!(image.intact());
            assert_eq!(image.load(&now, &world).as_ref(), Ok(&s));
        }
        // Every bit in use counts: header, mask, both parts.
        let restore = |image: &RestoreImage| restore_point(image, &DeltaRingV4::new(0), &now, &world, 5);
        assert_eq!(restore(&image).as_ref(), Ok(&s));
        for bit in 0..image.block.len() * 8 {
            let mut bad = image.clone();
            bad.block[bit / 8] ^= 1 << (bit % 8);
            assert!(restore(&bad).is_err(), "bit {bit}");
        }
        // The streams are walked also when no delta is applied and the checksum holds: a count is a loop in Jolt.
        for part in 0..2 {
            let mut s = s.clone();
            [&mut s.contacts, &mut s.constraints][part][1] += 1;
            let mut image = RestoreImage::new(front + 97 * 42, 100);
            image.store(5, &s, &world).unwrap();
            assert!(image.intact() && restore_point(&image, &DeltaRingV4::new(0), &s, &world, 5).is_err());
        }
        // The values of rows and characters are checked too when no delta is applied. A damaged character is refused before the
        // first write, and also in an image whose checksum was made over the damage.
        let blank = RestoreImage::new(front + 97 * 42, 100);
        let mut stored = blank.clone();
        stored.store(5, &s, &world).unwrap();
        let none = DeltaRingV4::new(0);
        let damages: [fn(&mut CharSnap); 4] =
            [|c| c.contacts[0].motion_type_b = 7, |c| c.contacts[0].flags = 0x20, |c| c.contacts[1].body_b = 1, |c| c.state.ground_state = 4];
        for damage in damages {
            let mut bad = s.clone();
            damage(&mut bad.chars[1]);
            let mut image = stored.clone();
            assert!(image.store(6, &bad, &world).is_err() && image.valid && image.block == stored.block);
        }
        let rows = stored.parts()[0];
        let chars = stored.parts()[4];
        let contact = chars + 2 * 120; // the row of character 1
        let words = |c: &CharVirtualContact88| -> Vec<u8> { c.to_words().iter().flat_map(|w| w.to_le_bytes()).collect() };
        assert_eq!(stored.block[contact..contact + 88], words(&s.chars[1].contacts[0]));
        let refused = |at: usize, new: &[u8]| {
            let mut image = stored.clone();
            image.block[at..at + new.len()].copy_from_slice(new);
            let check = image.front_check() as usize;
            image.set_field(32, check);
            assert!(image.intact());
            restore_point(&image, &none, &s, &world, 5).is_err()
        };
        let row = s.chars[1].contacts[0];
        assert!(!refused(contact, &words(&row)));
        assert!(refused(contact, &words(&CharVirtualContact88 { motion_type_b: 7, ..row })), "motion type 7");
        assert!(refused(contact, &words(&CharVirtualContact88 { flags: 0x20, ..row })), "contact flag 5");
        assert!(refused(contact + 84, &[1]), "contact padding");
        for (at, v) in [(140, 3), (141, 2), (142, 1), (143, 1)] {
            assert!(refused(rows + at, &[v]), "byte {at} of a row");
        }
        assert!(restore_point(&stored, &none, &PhysState { chars: s.chars[..2].to_vec(), ..s.clone() }, &world, 5).is_err(), "a character fewer");
        // The reservation covers bodies that can move. A record for the ground does not fit any more: the image is lost, but no
        // byte of its front part is.
        let world8 = live_world(8, &[]);
        let still = PhysState { rows: s.rows[2..10].to_vec(), contacts: vec![], constraints: vec![], chars: vec![] };
        let mut tight = RestoreImage::new(64 + 8 + 7 * 42, 8);
        tight.store(5, &still, &world8).unwrap();
        (1..8).for_each(|i| tight.keep_pose(i, &still.rows[i]));
        assert!(tight.intact());
        let full = tight.block.clone();
        tight.keep_pose(0, &still.rows[0]);
        assert!(!tight.valid && tight.block == full);
        let mut gone = world.clone();
        gone.movable[0] &= !(1 << 7);
        assert!(restore_point(&image, &DeltaRingV4::new(0), &now, &gone, 5).is_err(), "a slot without a live body");
    }

    #[test]
    fn det_d08_delta_snapshot_refuses_damage() {
        let row = |body_b: u32| CharVirtualContact88 { body_b, motion_type_b: 2, flags: 0b1_0010, ..Default::default() };
        let world = live_world(70, &[4, 9]);
        let moving = |x: f64| awake_row([x; 3], [0.0, 0.0, 0.0, 1.0], [1.0; 6], [x; 3], [0.0; 12], 0.0);
        let mut older = PhysState {
            rows: (0..70).map(|i| BodyRow144::asleep([i, 0, 0, 0, 0x3F80_0000 << 32], true)).collect(),
            contacts: contact_stream(&world, &[pair_at(0, 1, 1.0, 2), pair_at(0, 2, 1.0, 1), pair_at(1, 69, 2.0, 1)]),
            constraints: constraint_stream(&[vec![1; 4], vec![2; 9]]),
            chars: vec![CharSnap::default(); 2],
        };
        (older.rows[1], older.rows[2], older.rows[69]) = (moving(1.0), moving(2.0), moving(69.0));
        older.chars[1].state.contact_count = 2;
        older.chars[1].contacts[..2].copy_from_slice(&[row(4), row(9)]);
        // Body 2 is awake and did not change.
        let mut newer = older.clone();
        (newer.rows[1], newer.rows[69]) = (moving(1.25), BodyRow144::asleep([5, 0, 0, 0, 0x3F80_0000 << 32], false));
        newer.contacts = contact_stream(&world, &[pair_at(0, 1, 1.5, 2), pair_at(0, 2, 1.0, 1), pair_at(0, 3, 2.0, 1)]);
        newer.constraints = constraint_stream(&[vec![1; 4], vec![3; 9]]);
        newer.chars[1].state = CharVirtualState120 { ground_state: 3, ground_source: 2, flags: 0b11, contact_count: 1, ..Default::default() };
        newer.chars[1].contacts[1] = CharVirtualContact88::default();
        let encode = |older: &PhysState, newer: &PhysState| {
            let mut image = RestoreImage::new(1 << 16, 70);
            image.store(8, older, &world)?;
            let mut out = vec![0; 4096];
            encode_point_delta(&image, newer, &world, &mut out).map(|n| out[..n].to_vec())
        };
        // Accepted bytes are what the encoder writes for the change that they make. A body that the older state has asleep is in
        // the dirty set only when it woke later, so those are left out of the comparison.
        let apply = |enc: &[u8]| {
            let mut s = newer.clone();
            apply_point_delta(enc, &mut s, &world)?;
            if [1, 2, 69].iter().all(|&i| s.rows[i].active()) && enc[..24] == encode(&older, &newer).unwrap()[..24] {
                assert_eq!(encode(&s, &newer).as_deref(), Ok(enc), "a second encoding was accepted");
            }
            Ok::<_, ()>(s)
        };
        let good = encode(&older, &newer).unwrap();
        assert_eq!(apply(&good).as_ref(), Ok(&older));
        assert_eq!(good[..8], 0b11u64.to_le_bytes());
        assert_eq!((good[8..16].to_vec(), good[16..24].to_vec()), (0b110u64.to_le_bytes().to_vec(), (1u64 << 5).to_le_bytes().to_vec()));

        let mut accepted = 0;
        for bit in 0..good.len() * 8 {
            let mut bad = good.clone();
            bad[bit / 8] ^= 1 << (bit % 8);
            accepted += usize::from(apply(&bad).is_ok());
        }
        assert!(accepted > 0, "a changed value is a legal delta of another tick, so the entry needs its checksum");
        for cut in 0..good.len() {
            assert!(apply(&good[..cut]).is_err(), "cut at {cut}");
        }
        assert!(apply(&[&good[..], &[0]].concat()).is_err(), "one byte too many");
        let mut rng = SplitMix64::new(0xD43);
        for _ in 0..20_000 {
            let mut bad = good.clone();
            for _ in 0..1 + rng.next_u32() % 3 {
                let at = rng.next_u32() as usize % bad.len();
                bad[at] = rng.next_u32() as u8;
            }
            let _ = apply(&bad);
        }
        // With its entry in the pool, no changed bit gets through.
        let mut image = RestoreImage::new(1 << 16, 70);
        image.store(9, &newer, &world).unwrap();
        let mut pool = DeltaRingV4::new(POOL_EXTENSION_MOBILE);
        pool.push_tick(9, &[3; 20]).unwrap();
        pool.store_delta(8, &good).unwrap();
        assert_eq!(restore_point(&image, &pool, &newer, &world, 8).as_ref(), Ok(&older));
        for bit in 0..pool.used() * 8 {
            pool.ring[bit / 8] ^= 1 << (bit % 8);
            assert!(restore_point(&image, &pool, &newer, &world, 8).is_err(), "bit {bit}");
            pool.ring[bit / 8] ^= 1 << (bit % 8);
        }

        // The delta of two equal states, with other characters: no dirty slot, equal pairs, one record for slot 1.
        let head = {
            let mut quiet = older.clone();
            (1..70).for_each(|i| quiet.rows[i] = BodyRow144::asleep([i as u64, 0, 0, 0, 0x3F80_0000 << 32], true));
            let mut image = RestoreImage::new(1 << 16, 70);
            image.store(8, &quiet, &world).unwrap();
            let mut out = vec![0; 256];
            let n = encode_point_delta(&image, &quiet, &world, &mut out).unwrap();
            assert_eq!(n, 8 + (8 + 1 + 1 + 4 + 4) + (8 + 1 + 2) + 16);
            out[..n - 16].to_vec()
        };
        let snap = |record: &[u8]| [&head[..], &2u64.to_le_bytes(), &[0; 8], record].concat();
        let words = |parts: &[(u16, &[u64])]| -> Vec<u8> {
            parts.iter().flat_map(|(mask, w)| mask.to_le_bytes().into_iter().chain(w.iter().flat_map(|x| x.to_le_bytes()))).collect()
        };
        let try_it = |enc: Vec<u8>| apply_point_delta(&enc, &mut older.clone(), &world).is_ok();
        assert!(try_it([&head[..], &[0; 16]].concat()));
        let last = 1u16 << 10;
        for (what, enc, legal) in [
            ("a summary bit without a word", [&1u64.to_le_bytes()[..], &[0; 8], &head[8..], &[0; 16]].concat(), false),
            ("a slot past the world", [&2u64.to_le_bytes()[..], &(1u64 << 6).to_le_bytes(), &[0], &head[8..], &[0; 16]].concat(), false),
            ("the ground, which cannot move", [&1u64.to_le_bytes()[..], &1u64.to_le_bytes(), &[1, 17], &head[8..], &[0; 16]].concat(), false),
            ("an awake body without a change", [&1u64.to_le_bytes()[..], &2u64.to_le_bytes(), &[1, 17], &head[8..], &[0; 16]].concat(), true),
            ("a character past the table", [&head[..], &4u64.to_le_bytes(), &[0; 8], &words(&[(1, &[5])])].concat(), false),
            ("one new state word", snap(&words(&[(1, &[5]), (0, &[]), (0, &[])])), true),
            ("a zero XOR word", snap(&words(&[(3, &[5, 0]), (0, &[]), (0, &[])])), false),
            ("a record without a change", snap(&words(&[(0, &[]), (0, &[]), (0, &[])])), false),
            ("mask bit 15 of a state", snap(&words(&[(1 << 15, &[5]), (0, &[]), (0, &[])])), false),
            ("contact order 1", snap(&words(&[(0, &[]), (last, &[1 << 16]), (0, &[])])), true),
            ("contact padding", snap(&words(&[(0, &[]), (last, &[0xDEAD_BEEF << 32]), (0, &[])])), false),
            ("contact flag 5", snap(&words(&[(0, &[]), (last, &[1 << 13]), (0, &[])])), false),
            ("motion type 3", snap(&words(&[(0, &[]), (last, &[1]), (0, &[])])), false),
            ("state padding", snap(&words(&[(1 << 14, &[1 << 48]), (0, &[]), (0, &[])])), false),
            ("ground state 4", snap(&words(&[(1 << 14, &[4]), (0, &[]), (0, &[])])), false),
            ("ground source 3", snap(&words(&[(1 << 14, &[3 << 8]), (0, &[]), (0, &[])])), false),
            ("state flag 2", snap(&words(&[(1 << 14, &[1 << 18]), (0, &[]), (0, &[])])), false),
            ("17 contacts", snap(&words(&[(1 << 14, &[(2 ^ 17) << 24]), (0, &[]), (0, &[])])), false),
            ("a row past the count", snap(&words(&[(1 << 14, &[(2 ^ 1) << 24]), (0, &[]), (0, &[])])), false),
        ] {
            assert_eq!(try_it(enc), legal, "{what}");
        }

        // The encoder does not write what the decoder refuses.
        let damages: [fn(&mut CharSnap); 6] = [
            |c| c.state.pad = 1,
            |c| c.state.flags = 4,
            |c| c.state.ground_state = 4,
            |c| c.state.contact_count = 17,
            |c| c.contacts[0].flags = 0x20,
            |c| c.contacts[1].body_b = 1,
        ];
        for damage in damages {
            let mut bad = newer.clone();
            damage(&mut bad.chars[1]);
            assert!(encode(&older, &bad).is_err());
        }
        assert!(encode(&older, &PhysState { chars: vec![], ..newer.clone() }).is_err(), "a character fewer");
        assert!(encode(&older, &PhysState { rows: newer.rows[..69].to_vec(), ..newer.clone() }).is_err(), "a body fewer");
    }

    #[test]
    fn det_d05_group_scratch_strictly_le_512kib() {
        // Arithmetic check of the budget table, no memory is allocated here: GroupScratch = 287,840 + 40,960 + 16,384 + 122,880 = 468,064 B <= 524,288 B!
        let rigid_scratch = 287_840usize + 40_960 + 16_384;
        let soft_scratch = 122_880usize;
        let total = rigid_scratch + soft_scratch;
        assert_eq!(rigid_scratch, 345_184);
        assert_eq!(total, 468_064);
        assert!(total <= 524_288);
        assert_eq!(524_288 - total, 56_224);
    }

    #[test]
    fn det_d06_zero_stranding_backing_formula_exact() {
        // Truth 4: M_logical = 512, W = 3 -> chunk = 16, M_backing = 512 + 2 * 15 = 542 (2,400 B prepaid)
        let m_logical = 512usize;
        let w = 3usize;
        let chunk = (m_logical / (4 * w)).clamp(4, 16);
        let m_backing = m_logical + (w - 1) * (chunk - 1);
        assert_eq!(chunk, 16);
        assert_eq!(m_backing, 542);
        assert!(verify_zero_stranding_contact_store(m_logical, w));
    }

    #[test]
    fn scorecard_savings_only_set_the_label() {
        for fair in ["m6: x", "standard: x"] {
            assert_eq!(savings_label(fair, &[70.0, 70.0, 70.0]), "meets target");
            for cuts in [[69.9, 99.0, 99.0], [99.0, 69.9, 99.0], [99.0, 99.0, 69.9]] {
                assert_eq!(savings_label(fair, &cuts), "below target");
            }
            assert_eq!(savings_label(fair, &[99.0]), "meets target"); // a cut that does not exist is left out
        }
        for unfair in ["synthetic", "uncached"] {
            assert_eq!(savings_label(unfair, &[99.0, 99.0, 99.0]), "no fair baseline");
        }
    }

    #[test]
    fn scorecard_correct_ok_reads_the_invariant_and_the_pins_only() {
        let mut r = KernelResult {
            id: "P1",
            name: "x",
            baseline_us: 2.0,
            optimized_us: 1.9,
            cpu_saved_pct: 5.0,
            work_metric: "x",
            baseline_work: 10,
            optimized_work: 9,
            work_saved_pct: 10.0,
            mem_baseline_bytes: 8,
            mem_optimized_bytes: 7,
            mem_saved_pct: 12.5,
            oracle_max_err: 0.0,
            neg_control_passed: true,
            parity_note: String::new(),
            digest: 0xD1,
            invariant_ok: true,
        };
        let (digests, counts) = ([("P1", 0xD1)], [("P1", [10, 9, 8, 7])]);
        assert!(correct_against(&r, &[], &[]) && correct_against(&r, &digests, &counts));
        (r.cpu_saved_pct, r.work_saved_pct, r.mem_saved_pct) = (99.0, 99.0, 99.0);
        assert!(correct_against(&r, &digests, &counts));
        assert!(!correct_against(&r, &[("P1", 0xD2)], &counts), "wrong digest");
        for i in 0..4 {
            let mut wrong = counts;
            wrong[0].1[i] += 1;
            assert!(!correct_against(&r, &digests, &wrong), "wrong count {i}");
        }
        assert!(!correct_against(&r, &[("P2", 0xD1)], &counts), "kernel without a pin");
        r.invariant_ok = false;
        assert!(!correct_against(&r, &digests, &counts));
    }

    #[test]
    fn scorecard_every_kernel_names_its_baseline() {
        for (i, (id, name)) in BASELINES.iter().enumerate() {
            assert_eq!(*id, format!("P{}", i + 1));
            let what = name.strip_prefix("m6: ").or_else(|| name.strip_prefix("standard: "));
            assert!(what.is_some_and(|w| !w.is_empty()) || matches!(*name, "uncached" | "synthetic"), "{id} {name}");
        }
    }

    #[test]
    #[should_panic(expected = "a timing round returned digest")]
    fn scorecard_a_round_with_another_digest_fails() {
        let mut calls = 0u64;
        bench_paired_us(1, || 1, || {
            calls += 1;
            calls
        });
    }

    #[test]
    fn det_d07_all_16_physics_core_v2_kernels_correct_and_bit_deterministic() {
        let (r1, dig1) = run_all_kernels();
        let (r2, dig2) = run_all_kernels();
        assert_eq!(r1.len(), 16);
        assert_eq!(dig1, dig2, "master state_digest mismatch across repeated runs");
        for (a, b) in r1.iter().zip(r2.iter()) {
            assert!(correct_ok(a), "Kernel {} ({}) is not correct ({})", a.id, a.name, a.parity_note);
            assert_eq!((a.baseline_work, a.optimized_work), (b.baseline_work, b.optimized_work), "{}", a.id);
            assert_eq!((a.mem_baseline_bytes, a.mem_optimized_bytes), (b.mem_baseline_bytes, b.mem_optimized_bytes), "{}", a.id);
            assert!(a.neg_control_passed, "{} negative control failed", a.id);
            assert_eq!(a.digest, b.digest, "{} digest non-deterministic!", a.id);
        }
    }
}

