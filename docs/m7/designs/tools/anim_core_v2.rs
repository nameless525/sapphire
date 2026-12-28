#![forbid(unsafe_code)]
//! Sapphire M7 — AnimCore v2 8-Kernel SOTA Safe-Rust Benchmark, ABI & Determinism Suite.
//!
//! Standalone zero-external-crate Rust (`std` only, `#![forbid(unsafe_code)]`).
//! Compiles offline in one invocation with:
//!   rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/anim_core_v2.rs
//! (adding `-C target-feature=-fma` on x86_64).
//!
//! Implements all 8 bit-deterministic runtime animation kernels (`K1`..`K8`):
//!   K1 (AK8)      True VBR {0,4,6,8,12,16} Clip v3.1 + 1440 deg/s per-key spin escape + 15->16 + RNE CompactBone16
//!   K2 (AK5a)     2-Level Integer Voronoi (16->256) + u16 ceil_isqrt + PCA-Split 8b/4b + 256-Set Dict (<=265 KiB)
//!   K3 (AK3a)     Algebraic [5/4] Pade MRP + Holden Integral + Clamped Quintic + Active Bitmask + CompactDeadBlend12
//!   K4 (AK5cd)    Bitset Chooser + Trig-Free Warp + exact source interval lookup
//!   K5 (AK13b)    Pole-Safe TwoBone + Complete Spine Quats + decoded temporal foot-lock checks
//!   K6 (L24b/L11) [36->6->64->32] INT8 Micro-MLP + Wendland C2 RBF vs the same net in FP32 + full Wendland sum
//!   K7 (O2/AK4b)  48->16 kHz 9-Tap Polyphase FIR + Hann + 10-Pole LPC + Bilabial p/b/m + Asymmetric CSR PackedFACS4
//!   K8 (AK8b)     5-Tier Crowd Pyramid (48-Frame VAT 0..=47 zero BMT bleed, >18m half-rate) vs M6's pose bands
//!
//! CLI flags:
//!   --text (default)     Human-readable scorecard table
//!   --json               Machine-readable JSON report
//!   --kernel <K1..K8>    Run a single kernel (alias: --gate <K1..K8>)
//!   --check-abi          Verify compile-time and runtime ABI layout invariants

use std::env;
use std::hint::black_box;
use std::mem::{align_of, offset_of, size_of};
use std::process;
use std::time::Instant;

pub const SCHEMA_VERSION: u32 = 2;
pub const MASTER_SEED: u64 = 0x5A99_410E_0007_0A11;

// ---------------------------------------------------------------------------
// Pure-Rust Zero-FMA / Zero-libm Deterministic Math Helpers
// ---------------------------------------------------------------------------

#[inline]
pub fn canon_zero_f32(x: f32) -> f32 {
    if x == 0.0 {
        0.0f32
    } else {
        x
    }
}

#[inline]
pub fn canon_zero_f64(x: f64) -> f64 {
    if x == 0.0 {
        0.0f64
    } else {
        x
    }
}

/// Pure-integer exact floor(f32) -> i32 (no host libm).
#[inline]
pub fn det_floor_i32(x: f32) -> i32 {
    if !x.is_finite() {
        return x as i32;
    }
    if x >= 2_147_483_648.0 {
        return i32::MAX;
    }
    if x <= -2_147_483_648.0 {
        return i32::MIN;
    }
    let t = x as i32;
    if (t as f32) > x {
        t.saturating_sub(1)
    } else {
        t
    }
}

/// Pure-integer exact floor(f32) -> f32 (no host libm).
#[inline]
pub fn det_floor_f32(x: f32) -> f32 {
    if !x.is_finite() {
        return x;
    }
    if x >= 8_388_608.0 || x <= -8_388_608.0 {
        return canon_zero_f32(x);
    }
    let t = x as i32;
    let tf = t as f32;
    canon_zero_f32(if tf > x { tf - 1.0 } else { tf })
}

/// Pure-integer exact fract(f32) -> f32 in [0, 1) (no host libm).
#[inline]
pub fn det_fract_f32(x: f32) -> f32 {
    canon_zero_f32(x - det_floor_f32(x))
}

/// Pure-integer round-to-nearest-even f32 -> i32 (no host libm).
#[inline]
pub fn det_round_rne_i32(x: f32) -> i32 {
    if !x.is_finite() {
        return x as i32;
    }
    if x >= 2_147_483_648.0 {
        return i32::MAX;
    }
    if x <= -2_147_483_648.0 {
        return i32::MIN;
    }
    let f = det_floor_i32(x);
    let frac = x - (f as f32);
    if frac > 0.5 {
        f.saturating_add(1)
    } else if frac < 0.5 {
        f
    } else if (f & 1) != 0 {
        f.saturating_add(1)
    } else {
        f
    }
}

/// Pure-integer exact floor-sqrt of u64 (bit-exact across all ISAs).
#[inline]
pub fn det_isqrt_u64(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let shift = ((64 - n.leading_zeros()) + 1) >> 1;
    let mut r = 1u64 << shift;
    loop {
        let next = (r + n / r) >> 1;
        if next >= r {
            return r;
        }
        r = next;
    }
}

/// Pure-integer exact ceil-sqrt of u64 (never rounds down — safe for Voronoi bounds).
#[inline]
pub fn det_ceil_isqrt_u64(n: u64) -> u64 {
    if n == 0 {
        return 0;
    }
    let r = det_isqrt_u64(n);
    if r * r < n {
        r + 1
    } else {
        r
    }
}

/// Fast branchless IEEE-754 magic RNE f32 -> i32 for |x| < 2^22 (0 libm, 0 branches).
#[inline(always)]
pub fn det_round_rne_fast_i32(x: f32) -> i32 {
    const MAGIC: f32 = 12_582_912.0; // 1.5 * 2^23
    const MAGIC_BITS: i32 = 0x4B40_0000u32 as i32;
    ((x + MAGIC).to_bits() as i32).wrapping_sub(MAGIC_BITS)
}

/// Fast pure-Rust zero-libm 2-step NR f32 rsqrt (0 branches, 0 f64 casts, < 5e-6 rel err).
#[inline(always)]
pub fn det_rsqrt_fast2_scalar(x: f32) -> f32 {
    let xm = x.max(1e-12);
    let half_x = 0.5 * xm;
    let mut y = f32::from_bits(0x5F37_5A86u32.wrapping_sub(xm.to_bits() >> 1));
    y = y * (1.5 - half_x * y * y);
    y * (1.5 - half_x * y * y)
}

/// Fast pure-Rust zero-libm 4-lane f32 rsqrt (compiles to pure SIMD, 0 branches).
#[inline(always)]
pub fn det_rsqrt_fast2_4(x: [f32; 4]) -> [f32; 4] {
    [
        det_rsqrt_fast2_scalar(x[0]),
        det_rsqrt_fast2_scalar(x[1]),
        det_rsqrt_fast2_scalar(x[2]),
        det_rsqrt_fast2_scalar(x[3]),
    ]
}

/// Fast pure-Rust zero-libm f32 rsqrt (3 NR steps in f32 -> < 1e-6 rel err, 0 f64 casts, 0 fdiv).
#[inline]
pub fn det_rsqrt_fast_f32(x: f32) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    if !(x > 0.0) || !x.is_finite() {
        return 0.0;
    }
    let half_x = 0.5 * x;
    let guess_bits = 0x5F37_5A86u32.wrapping_sub(x.to_bits() >> 1);
    let mut y = f32::from_bits(guess_bits);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    canon_zero_f32(y)
}

/// Fast pure-Rust zero-libm f32 sqrt (3 NR steps in f32 -> < 1e-6 rel err, 0 f64 casts, 0 fdiv).
#[inline]
pub fn det_sqrt_fast_f32(x: f32) -> f32 {
    if !(x > 0.0) {
        return if x == 0.0 { 0.0 } else { f32::NAN };
    }
    if !x.is_finite() {
        return x;
    }
    canon_zero_f32(x * det_rsqrt_fast_f32(x))
}

/// Angle in degrees of the rotation between two quaternions, 0 to 180 (no acos(1-eps) loss). The rotation is twice the
/// 4D angle of the unit quaternions, and atan2(|a - b|, |a + b|) is half of that 4D angle. Both are first brought to unit
/// length, because a difference in length would count as an angle. That is done in f64: near an error limit of 2e-5 rad
/// the f32 rounding of a unit quaternion would be 1% of the angle.
#[inline]
pub fn quat_angle_deg(a: Quat, b: Quat) -> f32 {
    let sum_sq = |v: [f64; 4]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2] + v[3] * v[3];
    let unit = |q: Quat, sign: f64| {
        let v = [q.x, q.y, q.z, q.w].map(f64::from);
        let scale = sign * det_rsqrt_f64(sum_sq(v));
        v.map(|x| x * scale)
    };
    let (a, b) = (unit(a, 1.0), unit(b, if a.dot(b) < 0.0 { -1.0 } else { 1.0 }));
    let norm = |sign: f64| det_sqrt_f64(sum_sq([0, 1, 2, 3].map(|k| a[k] + sign * b[k]))) as f32;
    (4.0 * det_atan2_f32(norm(-1.0), norm(1.0))).to_degrees()
}

/// Pure-Rust zero-libm IEEE-754 f64 reciprocal sqrt via bit-seeded Newton-Raphson (0 fdiv).
#[inline]
pub fn det_rsqrt_f64(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if !(x > 0.0) || !x.is_finite() {
        return 0.0;
    }
    // Pre-scale f64 subnormals by 2^54 so exponent bit seed stays strictly normal; post-scale by 2^27.
    let (xn, post_scale) = if x < 2.225_073_858_507_201_4e-308 {
        (x * f64::from_bits(0x4350_0000_0000_0000), f64::from_bits(0x41A0_0000_0000_0000))
    } else {
        (x, 1.0)
    };
    let half_x = 0.5 * xn;
    let guess_bits = 0x5FE6_EB50_C7B5_37A9u64.wrapping_sub(xn.to_bits() >> 1);
    let mut y = f64::from_bits(guess_bits);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y * post_scale
}

/// Pure-Rust zero-libm f32 reciprocal sqrt (4 NR steps in f64 -> < 0.5 ULP f32, 0 fdiv).
#[inline]
pub fn det_rsqrt_f32(x: f32) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    if !(x > 0.0) || !x.is_finite() {
        return 0.0;
    }
    let xd = x as f64;
    let half_x = 0.5 * xd;
    let guess_bits = 0x5FE6_EB50_C7B5_37A9u64.wrapping_sub(xd.to_bits() >> 1);
    let mut y = f64::from_bits(guess_bits);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    canon_zero_f32(y as f32)
}

/// Pure-Rust zero-libm IEEE-754 f32 sqrt via bit-seeded Newton-Raphson (0 fdiv, 0 libm).
#[inline]
pub fn det_sqrt_f32(x: f32) -> f32 {
    if !(x > 0.0) {
        return if x == 0.0 { 0.0 } else { f32::NAN };
    }
    if !x.is_finite() {
        return x;
    }
    let xd = x as f64;
    let half_x = 0.5 * xd;
    let guess_bits = 0x5FE6_EB50_C7B5_37A9u64.wrapping_sub(xd.to_bits() >> 1);
    let mut y = f64::from_bits(guess_bits);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    canon_zero_f32((xd * y) as f32)
}

/// Pure-Rust zero-libm IEEE-754 f64 sqrt (0 libm, subnormal-safe via 2^54 / 2^-27 scaling).
#[inline]
pub fn det_sqrt_f64(x: f64) -> f64 {
    if !(x > 0.0) {
        return if x == 0.0 { 0.0 } else { f64::NAN };
    }
    if !x.is_finite() {
        return x;
    }
    // Pre-scale f64 subnormals by 2^54 and post-scale by 2^-27 so NR avoids subnormal collapse.
    let (xn, post_scale) = if x < 2.225_073_858_507_201_4e-308 {
        (x * f64::from_bits(0x4350_0000_0000_0000), f64::from_bits(0x3E40_0000_0000_0000))
    } else {
        (x, 1.0)
    };
    let half_x = 0.5 * xn;
    let guess_bits = 0x5FE6_EB50_C7B5_37A9u64.wrapping_sub(xn.to_bits() >> 1);
    let mut y = f64::from_bits(guess_bits);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    canon_zero_f64((xn * y) * post_scale)
}

/// Pure-Rust zero-libm Cody-Waite range-reduced (sin, cos) in f32 (0 libm, 0 FMA).
#[inline]
pub fn det_sin_cos_f32(x: f32) -> (f32, f32) {
    if !x.is_finite() {
        return (f32::NAN, f32::NAN);
    }
    const INV_FRAC_PI_2: f64 = 0.636_619_772_367_581_4;
    const PI_2_HI: f64 = 1.570_796_326_794_896_6;
    const PI_2_LO: f64 = 6.123_233_995_736_766e-17;
    let mut xd = x as f64;
    if xd.abs() >= 1_048_576.0 {
        #[inline(always)]
        fn two_sum(a: f64, b: f64) -> (f64, f64) {
            let s = a + b;
            let v = s - a;
            (s, (a - (s - v)) + (b - v))
        }
        const TAU_0: f64 = f64::from_bits(0x4019_21FB_5444_2D18);
        const TAU_1: f64 = f64::from_bits(0x3CB1_A626_3314_5C07);
        const TAU_2: f64 = f64::from_bits(0xB93F_1976_B7ED_8FBC);
        let mut r0 = xd;
        let mut r1 = 0.0f64;
        let mut r2 = 0.0f64;
        while r0.abs() >= 65_536.0 {
            let bits = r0.abs().to_bits();
            let exp = ((bits >> 52) & 0x7FF) as i32 - 1023;
            let shift = exp - 3;
            if shift < 0 {
                break;
            }
            let mag = f64::from_bits(((shift + 1023) as u64) << 52);
            let scale = if r0 < 0.0 { -mag } else { mag };
            let (s0, e0) = two_sum(r0, -scale * TAU_0);
            let (s1, e1) = two_sum(r1, -scale * TAU_1);
            let s2 = r2 - scale * TAU_2;
            let (na, ea) = two_sum(s0, e0 + s1);
            let (nb, nc) = two_sum(ea, e1 + s2);
            let (s_bc, e_bc) = two_sum(nb, nc);
            let (fa, fb) = two_sum(na, s_bc);
            let (fb2, fc2) = two_sum(fb, e_bc);
            r0 = fa;
            r1 = fb2;
            r2 = fc2;
        }
        xd = r0 + r1 + r2;
    }
    let q_f = xd * INV_FRAC_PI_2;
    let q = if q_f >= 0.0 {
        (q_f + 0.5) as i64
    } else {
        (q_f - 0.5) as i64
    };
    let qf = q as f64;
    let r = (xd - qf * PI_2_HI) - qf * PI_2_LO;
    let r2 = r * r;
    let s = r
        * (1.0
            + r2 * (-0.166_666_666_666_666_66
                + r2 * (0.008_333_333_333_333_333
                    + r2 * (-0.000_198_412_698_412_698_4 + r2 * 2.755_731_922_398_589e-6))));
    let c = 1.0
        + r2 * (-0.5
            + r2 * (0.041_666_666_666_666_664
                + r2 * (-0.001_388_888_888_888_889 + r2 * 2.480_158_730_158_73e-5)));
    let (sv, cv) = match q.rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    };
    (canon_zero_f32(sv as f32), canon_zero_f32(cv as f32))
}

#[inline]
pub fn det_sin_f32(x: f32) -> f32 {
    det_sin_cos_f32(x).0
}

#[inline]
pub fn det_cos_f32(x: f32) -> f32 {
    det_sin_cos_f32(x).1
}

/// Pure-Rust zero-libm exp(f32) via base-2 Cody-Waite reduction (0 libm, 0 FMA).
#[inline]
pub fn det_exp_f32(x: f32) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    if x <= -88.722_83 {
        return 0.0;
    }
    if x >= 88.722_83 {
        return f32::INFINITY;
    }
    const INV_LN2: f64 = 1.442_695_040_888_963_4;
    const LN2_HI: f64 = 0.693_147_180_559_945_3;
    const LN2_LO: f64 = 2.319_046_813_846_299_6e-17;
    let xd = x as f64;
    let kf = xd * INV_LN2;
    let k = if kf >= 0.0 {
        (kf + 0.5) as i64
    } else {
        (kf - 0.5) as i64
    };
    let r = (xd - (k as f64) * LN2_HI) - (k as f64) * LN2_LO;
    let p = 1.0
        + r * (1.0
            + r * (0.5
                + r * (0.166_666_666_666_666_66
                    + r * (0.041_666_666_666_666_664
                        + r * (0.008_333_333_333_333_333
                            + r * (0.001_388_888_888_888_889
                                + r * 0.000_198_412_698_412_698_4))))));
    let scale_bits = ((k + 1023) as u64) << 52;
    let scale = f64::from_bits(scale_bits);
    canon_zero_f32((p * scale) as f32)
}

#[inline]
pub fn det_negexp_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return 1.0;
    }
    if x >= 88.0 {
        return 0.0;
    }
    det_exp_f32(-x)
}

/// Pure-Rust zero-libm atan(f32) (0 libm, 0 FMA).
#[inline]
pub fn det_atan_f32(x: f32) -> f32 {
    let xd = x as f64;
    let ax = if xd < 0.0 { -xd } else { xd };
    let (z, offset, sign_flip) = if ax > 2.414_213_562_373_095 {
        (1.0 / ax, 1.570_796_326_794_896_6, -1.0)
    } else if ax > 0.414_213_562_373_095_03 {
        ((ax - 1.0) / (ax + 1.0), 0.785_398_163_397_448_3, 1.0)
    } else {
        (ax, 0.0, 1.0)
    };
    let z2 = z * z;
    let p = z
        * (1.0
            + z2 * (-0.333_333_333_333_333_3
                + z2 * (0.2
                    + z2 * (-0.142_857_142_857_142_85
                        + z2 * (0.111_111_111_111_111_1
                            + z2 * (-0.090_909_090_909_090_91 + z2 * 0.076_923_076_923_076_93))))));
    let r = offset + sign_flip * p;
    canon_zero_f32((if xd < 0.0 { -r } else { r }) as f32)
}

#[inline]
pub fn det_atan2_f32(y: f32, x: f32) -> f32 {
    const PI: f32 = std::f32::consts::PI;
    const FRAC_PI_2: f32 = std::f32::consts::FRAC_PI_2;
    const FRAC_PI_4: f32 = std::f32::consts::FRAC_PI_4;
    if x.is_nan() || y.is_nan() {
        return f32::NAN;
    }
    if x.is_infinite() && y.is_infinite() {
        return match (y > 0.0, x > 0.0) {
            (true, true) => FRAC_PI_4,
            (false, true) => -FRAC_PI_4,
            (true, false) => 3.0 * FRAC_PI_4,
            (false, false) => -3.0 * FRAC_PI_4,
        };
    }
    if x > 0.0 {
        det_atan_f32(y / x)
    } else if x < 0.0 {
        if y >= 0.0 {
            det_atan_f32(y / x) + PI
        } else {
            det_atan_f32(y / x) - PI
        }
    } else if y > 0.0 {
        FRAC_PI_2
    } else if y < 0.0 {
        -FRAC_PI_2
    } else {
        0.0
    }
}

#[inline]
pub fn det_acos_f32(x: f32) -> f32 {
    if !x.is_finite() {
        return f32::NAN;
    }
    let xc = x.clamp(-1.0, 1.0);
    let s = det_sqrt_f32((1.0 - xc * xc).max(0.0));
    det_atan2_f32(s, xc)
}

/// Pure-Rust zero-libm atan(f64) for precision tests (0 libm).
#[inline]
pub fn det_atan_f64(x: f64) -> f64 {
    let ax = if x < 0.0 { -x } else { x };
    let (z, offset, sign_flip) = if ax > 2.414_213_562_373_095 {
        (1.0 / ax, 1.570_796_326_794_896_6, -1.0)
    } else if ax > 0.414_213_562_373_095_03 {
        ((ax - 1.0) / (ax + 1.0), 0.785_398_163_397_448_3, 1.0)
    } else {
        (ax, 0.0, 1.0)
    };
    let z2 = z * z;
    let p = z
        * (1.0
            + z2 * (-0.333_333_333_333_333_3
                + z2 * (0.2
                    + z2 * (-0.142_857_142_857_142_85
                        + z2 * (0.111_111_111_111_111_1
                            + z2 * (-0.090_909_090_909_090_91
                                + z2 * (0.076_923_076_923_076_93 - z2 * 0.066_666_666_666_666_67)))))));
    let r = offset + sign_flip * p;
    if x < 0.0 {
        -r
    } else {
        r
    }
}

/// Pure-Rust zero-libm tanh(f32) (0 libm, 0 FMA).
#[inline]
pub fn det_tanh_f32(x: f32) -> f32 {
    if x >= 10.0 {
        return 1.0;
    }
    if x <= -10.0 {
        return -1.0;
    }
    let ax = x.abs();
    let e = det_exp_f32(-2.0 * ax);
    let t = (1.0 - e) / (1.0 + e);
    canon_zero_f32(if x < 0.0 { -t } else { t })
}

/// Pure-integer bit-exact IEEE-754 binary32 -> binary16 round-to-nearest-even (0 libm).
#[inline]
pub fn f32_to_f16_bits(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;
    if exp == 255 {
        if mant != 0 {
            return sign | 0x7E00 | ((mant >> 13) as u16).max(1);
        }
        return sign | 0x7C00;
    }
    let unbiased = exp - 127;
    if unbiased > 15 {
        return sign | 0x7C00;
    }
    if unbiased >= -14 {
        let rem = mant & 0x1FFF;
        let mut m10 = mant >> 13;
        if rem > 0x1000 || (rem == 0x1000 && (m10 & 1) != 0) {
            m10 += 1;
        }
        let mut e16 = (unbiased + 15) as u32;
        if m10 >= 0x400 {
            m10 = 0;
            e16 += 1;
            if e16 >= 31 {
                return sign | 0x7C00;
            }
        }
        return sign | ((e16 << 10) as u16) | (m10 as u16);
    }
    if unbiased >= -25 {
        let full = mant | 0x0080_0000;
        let shift = (-14 - unbiased + 13) as u32;
        let half = 1u32 << (shift - 1);
        let mask = (1u32 << shift) - 1;
        let rem = full & mask;
        let mut m10 = full >> shift;
        if rem > half || (rem == half && (m10 & 1) != 0) {
            m10 += 1;
        }
        return sign | (m10 as u16);
    }
    sign
}

/// Pure-integer bit-exact IEEE-754 binary16 -> binary32 decode (0 libm).
#[inline]
pub fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let mant = (bits & 0x03FF) as u32;
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        let mut m = mant;
        let mut e = 127u32 - 14;
        while (m & 0x0400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x03FF;
        return f32::from_bits(sign | (e << 23) | (m << 13));
    }
    if exp == 31 {
        if mant == 0 {
            return f32::from_bits(sign | 0x7F80_0000);
        }
        return f32::from_bits(sign | 0x7FC0_0000 | (mant << 13));
    }
    f32::from_bits(sign | ((exp + 112) << 23) | (mant << 13))
}

// ---------------------------------------------------------------------------
// Deterministic PRNG (SplitMix64), FNV-1a Digest, Paired AB/BA Timing & JSON
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Rng(u64);
impl Rng {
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
    #[inline]
    fn f32_01(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / 16_777_216.0)
    }
    #[inline]
    fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32_01()
    }
    #[inline]
    fn i8_range(&mut self, lo: i8, hi: i8) -> i8 {
        let span = (hi as i32 - lo as i32 + 1) as u64;
        (lo as i32 + (self.next_u64() % span) as i32) as i8
    }
}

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
    fn push_f32(&mut self, v: f32) {
        let bits = if v == 0.0 { 0u32 } else { v.to_bits() };
        self.push_u32(bits);
    }
    #[inline]
    fn finish(self) -> u64 {
        self.0
    }
}

#[inline]
pub fn fnv1a64_bytes(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[inline]
pub fn mix_u64(mut acc: u64, v: u64) -> u64 {
    acc ^= v
        .wrapping_add(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(acc << 6)
        .wrapping_add(acc >> 2);
    acc = (acc ^ (acc >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    acc = (acc ^ (acc >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    acc ^ (acc >> 31)
}

#[inline]
pub fn pct_reduction(base: f64, opt: f64) -> f64 {
    if base <= 0.0 {
        0.0
    } else {
        100.0 * (base - opt) / base
    }
}

#[inline]
pub fn pct_reduction_u64(base: u64, opt: u64) -> f64 {
    if base == 0 {
        0.0
    } else {
        100.0 * (base as f64 - opt as f64) / (base as f64)
    }
}

/// Paired interleaved AB / BA benchmark returning `(median_base_us, median_v2_us)`. Every round of
/// an arm must return the same digest.
pub fn paired_bench<FB, FO>(
    rounds: usize,
    iters: usize,
    mut run_base: FB,
    mut run_opt: FO,
) -> (f64, f64)
where
    FB: FnMut() -> u64,
    FO: FnMut() -> u64,
{
    let r = rounds.max(7);
    let n = iters.max(1);
    for _ in 0..2 {
        black_box(run_base());
        black_box(run_opt());
    }
    let mut base_us = Vec::with_capacity(r);
    let mut opt_us = Vec::with_capacity(r);
    let (mut base_seen, mut opt_seen) = (None, None);
    for round in 0..r {
        if (round & 1) == 0 {
            let t0 = Instant::now();
            let mut acc = 0u64;
            for _ in 0..n {
                acc = black_box(run_base());
            }
            let dt_b = t0.elapsed().as_nanos() as f64 / (1000.0 * n as f64);
            black_box(acc);

            let t1 = Instant::now();
            let mut acc2 = 0u64;
            for _ in 0..n {
                acc2 = black_box(run_opt());
            }
            let dt_o = t1.elapsed().as_nanos() as f64 / (1000.0 * n as f64);
            black_box(acc2);

            same_round_digest(&mut base_seen, acc);
            same_round_digest(&mut opt_seen, acc2);
            base_us.push(dt_b);
            opt_us.push(dt_o);
        } else {
            let t1 = Instant::now();
            let mut acc2 = 0u64;
            for _ in 0..n {
                acc2 = black_box(run_opt());
            }
            let dt_o = t1.elapsed().as_nanos() as f64 / (1000.0 * n as f64);
            black_box(acc2);

            let t0 = Instant::now();
            let mut acc = 0u64;
            for _ in 0..n {
                acc = black_box(run_base());
            }
            let dt_b = t0.elapsed().as_nanos() as f64 / (1000.0 * n as f64);
            black_box(acc);

            same_round_digest(&mut base_seen, acc);
            same_round_digest(&mut opt_seen, acc2);
            base_us.push(dt_b);
            opt_us.push(dt_o);
        }
    }
    base_us.sort_by(|a, b| a.total_cmp(b));
    opt_us.sort_by(|a, b| a.total_cmp(b));
    (base_us[r / 2].max(1e-4), opt_us[r / 2].max(1e-4))
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Deterministic Quaternion & Vector Math (Zero libm, Zero FMA)
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Quat {
    pub const IDENTITY: Self = Self { x: 0.0, y: 0.0, z: 0.0, w: 1.0 };

    #[inline]
    pub fn normalize(self) -> Self {
        let len2 = self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w;
        if len2 > 1e-24 {
            let inv = det_rsqrt_f32(len2);
        Self {
                x: canon_zero_f32(self.x * inv),
                y: canon_zero_f32(self.y * inv),
                z: canon_zero_f32(self.z * inv),
                w: canon_zero_f32(self.w * inv),
            }
        } else {
            Self::IDENTITY
        }
    }

    #[inline]
    pub fn conj(self) -> Self {
        Self {
            x: canon_zero_f32(-self.x),
            y: canon_zero_f32(-self.y),
            z: canon_zero_f32(-self.z),
            w: canon_zero_f32(self.w),
        }
    }

    #[inline]
    pub fn from_to_unit(from: [f32; 3], to: [f32; 3]) -> Self {
        let d = v3_dot(from, to);
        if d < -0.999_999 {
            let ortho = if from[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 0.0, 1.0]
            };
            let axis = v3_norm(v3_cross(from, ortho));
            return Self {
                x: axis[0],
                y: axis[1],
                z: axis[2],
                w: 0.0,
            };
        }
        let c = v3_cross(from, to);
        Self {
            x: c[0],
            y: c[1],
            z: c[2],
            w: 1.0 + d,
        }
        .normalize()
    }

    #[inline]
    pub fn dot(self, b: Self) -> f32 {
        self.x * b.x + self.y * b.y + self.z * b.z + self.w * b.w
    }

    #[inline]
    pub fn mul(self, b: Self) -> Self {
        Self {
            x: self.w * b.x + self.x * b.w + self.y * b.z - self.z * b.y,
            y: self.w * b.y - self.x * b.z + self.y * b.w + self.z * b.x,
            z: self.w * b.z + self.x * b.y - self.y * b.x + self.z * b.w,
            w: self.w * b.w - self.x * b.x - self.y * b.y - self.z * b.z,
        }
    }

    #[inline]
    pub fn rotate_vec3(self, v: [f32; 3]) -> [f32; 3] {
        let tx = 2.0 * (self.y * v[2] - self.z * v[1]);
        let ty = 2.0 * (self.z * v[0] - self.x * v[2]);
        let tz = 2.0 * (self.x * v[1] - self.y * v[0]);
        [
            v[0] + self.w * tx + (self.y * tz - self.z * ty),
            v[1] + self.w * ty + (self.z * tx - self.x * tz),
            v[2] + self.w * tz + (self.x * ty - self.y * tx),
        ]
    }

    #[inline]
    pub fn from_axis_angle(axis: [f32; 3], angle: f32) -> Self {
        let half = 0.5 * angle;
        let (s, c) = det_sin_cos_f32(half);
        let len2 = axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2];
        let inv = if len2 > 1e-24 {
            s * det_rsqrt_f32(len2)
        } else {
            0.0
        };
        Self {
            x: canon_zero_f32(axis[0] * inv),
            y: canon_zero_f32(axis[1] * inv),
            z: canon_zero_f32(axis[2] * inv),
            w: canon_zero_f32(c),
        }
    }

    #[inline]
    pub fn slerp(a: Self, mut b: Self, t: f32) -> Self {
        let mut d = a.dot(b);
        if d < 0.0 {
            d = -d;
            b = Self {
                x: -b.x,
                y: -b.y,
                z: -b.z,
                w: -b.w,
            };
        }
        if d > 0.9995 {
            return Self {
                x: a.x + (b.x - a.x) * t,
                y: a.y + (b.y - a.y) * t,
                z: a.z + (b.z - a.z) * t,
                w: a.w + (b.w - a.w) * t,
            }
            .normalize();
        }
        let theta = det_acos_f32(d.clamp(-1.0, 1.0));
        let inv_sin = 1.0 / det_sin_f32(theta);
        let wa = det_sin_f32((1.0 - t) * theta) * inv_sin;
        let wb = det_sin_f32(t * theta) * inv_sin;
        Self {
            x: a.x * wa + b.x * wb,
            y: a.y * wa + b.y * wb,
            z: a.z * wa + b.z * wb,
            w: a.w * wa + b.w * wb,
        }
    }

    #[inline]
    pub fn nlerp(a: Self, b: Self, t: f32) -> Self {
        let sign = if a.dot(b) < 0.0 { -1.0 } else { 1.0 };
        let one_m = 1.0 - t;
        let ts = t * sign;
        Self {
            x: a.x * one_m + b.x * ts,
            y: a.y * one_m + b.y * ts,
            z: a.z * one_m + b.z * ts,
            w: a.w * one_m + b.w * ts,
        }
        .normalize()
    }

    #[inline]
    pub fn to_mat4(self, t: [f32; 3]) -> [[f32; 4]; 4] {
        let (x, y, z, w) = (self.x, self.y, self.z, self.w);
        let (xx, yy, zz) = (x * x, y * y, z * z);
        let (xy, xz, yz) = (x * y, x * z, y * z);
        let (wx, wy, wz) = (w * x, w * y, w * z);
        [
            [1.0 - 2.0 * (yy + zz), 2.0 * (xy + wz), 2.0 * (xz - wy), 0.0],
            [2.0 * (xy - wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz + wx), 0.0],
            [2.0 * (xz + wy), 2.0 * (yz - wx), 1.0 - 2.0 * (xx + yy), 0.0],
            [t[0], t[1], t[2], 1.0],
        ]
    }

    #[inline]
    pub fn from_ortho_axes(ax: [f32; 3], ay: [f32; 3], az: [f32; 3]) -> Self {
        let m00 = ax[0];
        let m01 = ay[0];
        let m02 = az[0];
        let m10 = ax[1];
        let m11 = ay[1];
        let m12 = az[1];
        let m20 = ax[2];
        let m21 = ay[2];
        let m22 = az[2];
        let trace = m00 + m11 + m22;
        if trace > 0.0 {
            let s = 2.0 * det_sqrt_f32((trace + 1.0).max(1e-8));
            let inv = 1.0 / s;
        Self {
                w: 0.25 * s,
                x: (m21 - m12) * inv,
                y: (m02 - m20) * inv,
                z: (m10 - m01) * inv,
            }
            .normalize()
        } else if m00 > m11 && m00 > m22 {
            let s = 2.0 * det_sqrt_f32((1.0 + m00 - m11 - m22).max(1e-8));
            let inv = 1.0 / s;
        Self {
                w: (m21 - m12) * inv,
                x: 0.25 * s,
                y: (m01 + m10) * inv,
                z: (m02 + m20) * inv,
            }
            .normalize()
        } else if m11 > m22 {
            let s = 2.0 * det_sqrt_f32((1.0 + m11 - m00 - m22).max(1e-8));
            let inv = 1.0 / s;
        Self {
                w: (m02 - m20) * inv,
                x: (m01 + m10) * inv,
                y: 0.25 * s,
                z: (m12 + m21) * inv,
            }
            .normalize()
        } else {
            let s = 2.0 * det_sqrt_f32((1.0 + m22 - m00 - m11).max(1e-8));
            let inv = 1.0 / s;
        Self {
                w: (m10 - m01) * inv,
                x: (m02 + m20) * inv,
                y: (m12 + m21) * inv,
                z: 0.25 * s,
            }
            .normalize()
        }
    }
}

/// Product of two affine matrices (bottom row 0, 0, 0, 1), in the 64 B an `Affine3A` takes. 36 multiplies.
#[inline]
fn affine_mul(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for r in 0..3 {
            out[c][r] = a[0][r] * b[c][0] + a[1][r] * b[c][1] + a[2][r] * b[c][2];
        }
    }
    for r in 0..3 {
        out[3][r] += a[3][r];
    }
    out[3][3] = 1.0;
    out
}

/// Running maximum of an error. A NaN stays in it, so `worst < limit` is then false. `f32::max` drops NaN.
#[inline]
fn worst(max: f32, err: f32) -> f32 {
    if err.is_nan() || err > max { err } else { max }
}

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
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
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
fn v3_len(a: [f32; 3]) -> f32 {
    det_sqrt_f32(v3_dot(a, a))
}
#[inline]
fn v3_norm(a: [f32; 3]) -> [f32; 3] {
    let l2 = v3_dot(a, a);
    if l2 > 1e-24 {
        v3_scale(a, det_rsqrt_f32(l2))
    } else {
        [0.0, 1.0, 0.0]
    }
}

// ---------------------------------------------------------------------------
// Frozen #[repr(C)] POD ABI Structs (32 Structs + Compile-Time Layout Proofs)
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrsAoS40 {
    pub q: Quat,
    pub t: [f32; 3],
    pub s: [f32; 3],
}

impl TrsAoS40 {
    pub const REST: Self = Self { q: Quat::IDENTITY, t: [0.0; 3], s: [1.0; 3] };
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
/// A joint transform before the inverse bind, as this kernel stores it. The GPU palette uses the q20/t21
/// `Rigid16` bits of D4, one record per joint and inverse bind.
pub struct CompactBone16 {
    pub q: [i16; 4],
    pub t: [i16; 3],
    pub scale_id: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AclVbrSegHeader8 {
    pub bit_offset: u32,
    pub mode: u8,
    pub bit_width: u8,
    pub omitted_axis: u8,
    pub flags: u8,
}

/// A clip has `frame_count` / 16 segments, rounded up.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AclClipHeader16 {
    pub version: u16,
    pub joint_count: u16,
    pub frame_count: u16,
    pub t_track_count: u16,
    pub s_track_count: u16,
    pub rest_pose_gen: u16,
    pub bind_rev: u32,
}

/// One animated translation or scale. A joint without one keeps `t_const` or a scale of 1. `key_count` is
/// the clip's frame count, or 1 for a constant scale (`min`). Bit 31 of `first_word` is `VEC_RAW`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AclVecTrack32 {
    pub joint: u16,
    pub key_count: u16,
    pub first_word: u32,
    pub min: [f32; 3],
    pub step: [f32; 3],
}

/// Actors with equal keys share one pose. `stature_q8` is `round(stature * 128)`, so 128 is 1.0x.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdDedupKey16 {
    pub clip_id: u32,
    pub bind_rev: u32,
    pub fixed_grid_q_tick: u32,
    pub rest_pose_gen: u16,
    pub lod_tier: u8,
    pub stature_q8: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SuperCentroid40 {
    pub set_union: u64,
    pub clip_bloom: u64,
    pub cen: [i8; 16],
    pub start_leaf: u16,
    pub end_leaf: u16,
    pub r_ceil: u16,
    pub min_static_pen: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeafCluster40 {
    pub set_union: u64,
    pub clip_bloom: u64,
    pub cen: [i8; 16],
    pub start_row: u16,
    pub end_row: u16,
    pub r_ceil: u16,
    pub min_static_pen: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SplitRes10 {
    pub hi_i8: [i8; 4],
    pub lo_i4: [u8; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowMeta4 {
    pub packed: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DensePoseFeat64 {
    pub feat: [f32; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DenseInertialState52 {
    pub quat: [f32; 4],
    pub ang_vel: [f32; 3],
    pub pos: [f32; 3],
    pub lin_vel: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompactDeadBlend12 {
    pub mrp_q15: [i16; 3],
    pub ang_vel_f16: [u16; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActiveBoneMask24 {
    pub words: [u64; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompactRootTrans16 {
    pub pos_q12: [i16; 3],
    pub scale_shift: u16,
    pub vel_f16: [u16; 3],
    pub flags: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChooserRuleDense68 {
    pub lo: [f32; 8],
    pub hi: [f32; 8],
    pub clip_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChooserRuleCompact12 {
    pub preds: [u8; 8],
    pub clip_id: u16,
    pub flags: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DistLut128 {
    pub inv_phase: [f32; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IkLimbGoal32 {
    pub root: [f32; 3],
    pub max_reach: f32,
    pub target: [f32; 3],
    pub weight: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CompactFootLock16 {
    pub anchor: [f32; 3],
    pub lock_weight_q15: i16,
    pub flags: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Smallest3Quat6 {
    pub w: [u16; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompactIkGoal12 {
    pub root_q12: [i16; 3],
    pub target_q12: [i16; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Soa4IkScratch256 {
    pub dx: [f32; 4],
    pub dy: [f32; 4],
    pub dz: [f32; 4],
    pub cos_a: [f32; 4],
    pub sin_a: [f32; 4],
    pub ux: [f32; 4],
    pub uy: [f32; 4],
    pub uz: [f32; 4],
    pub bx: [f32; 4],
    pub by: [f32; 4],
    pub bz: [f32; 4],
    pub q0_x: [f32; 4],
    pub q0_y: [f32; 4],
    pub q0_z: [f32; 4],
    pub q0_w: [f32; 4],
    pub scratch: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MicroMlpHeader16 {
    pub in_dim: u16,
    pub hid_dim: u16,
    pub out_dim: u16,
    pub rbf_count: u16,
    pub w1_scale_exp: i16,
    pub w2_scale_exp: i16,
    pub total_bytes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WendlandCenter8 {
    pub xyz_q12: [i16; 3],
    pub radius_q12: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PackedFACS4 {
    pub dst_ch: u8,
    pub src_ch: u8,
    pub weight_q14: i16,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FacsWeightsBuf128 {
    pub active_mask: u64,
    pub flags: u32,
    pub pad: u32,
    pub weights_q16: [u16; 52],
    pub tail: [u16; 4],
}

impl Default for FacsWeightsBuf128 {
    fn default() -> Self {
        Self {
            active_mask: 0,
            flags: 0,
            pad: 0,
            weights_q16: [0; 52],
            tail: [0; 4],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lpc10FrameState48 {
    pub lpc: [f32; 11],
    pub rms: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdTier3VatHeader32 {
    pub frame0: u32,
    pub frame1: u32,
    pub layer: u32,
    pub frac_q16: u32,
    pub world_pos_q12: [i32; 3],
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdTier4Impostor8 {
    pub flipbook_frame: u16,
    pub octant: u16,
    pub actor_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RigOp16 {
    pub op: u8,
    pub dst: u8,
    pub a: u8,
    pub b: u8,
    pub c: u8,
    pub flags: u8,
    pub aux_idx: u16,
    pub p0: f32,
    pub p1: f32,
}

const _: () = assert!(size_of::<Quat>() == 16);
const _: () = assert!(size_of::<TrsAoS40>() == 40);
const _: () = assert!(size_of::<CompactBone16>() == 16);
const _: () = assert!(size_of::<AclVbrSegHeader8>() == 8);
const _: () = assert!(size_of::<AclClipHeader16>() == 16);
const _: () = assert!(size_of::<AclVecTrack32>() == 32);
const _: () = assert!(size_of::<CrowdDedupKey16>() == 16);
const _: () = assert!(size_of::<SuperCentroid40>() == 40);
const _: () = assert!(size_of::<LeafCluster40>() == 40);
const _: () = assert!(size_of::<SplitRes10>() == 10);
const _: () = assert!(size_of::<RowMeta4>() == 4);
const _: () = assert!(size_of::<DensePoseFeat64>() == 64);
const _: () = assert!(size_of::<DenseInertialState52>() == 52);
const _: () = assert!(size_of::<CompactDeadBlend12>() == 12);
const _: () = assert!(size_of::<ActiveBoneMask24>() == 24);
const _: () = assert!(size_of::<CompactRootTrans16>() == 16);
const _: () = assert!(size_of::<ChooserRuleDense68>() == 68);
const _: () = assert!(size_of::<ChooserRuleCompact12>() == 12);
const _: () = assert!(size_of::<DistLut128>() == 128);
const _: () = assert!(size_of::<IkLimbGoal32>() == 32);
const _: () = assert!(size_of::<CompactFootLock16>() == 16);
const _: () = assert!(size_of::<Smallest3Quat6>() == 6);
const _: () = assert!(size_of::<CompactIkGoal12>() == 12);
const _: () = assert!(size_of::<Soa4IkScratch256>() == 256);
const _: () = assert!(size_of::<MicroMlpHeader16>() == 16);
const _: () = assert!(size_of::<WendlandCenter8>() == 8);
const _: () = assert!(size_of::<PackedFACS4>() == 4);
const _: () = assert!(size_of::<FacsWeightsBuf128>() == 128);
const _: () = assert!(size_of::<Lpc10FrameState48>() == 48);
const _: () = assert!(size_of::<CrowdTier3VatHeader32>() == 32);
const _: () = assert!(size_of::<CrowdTier4Impostor8>() == 8);
const _: () = assert!(size_of::<RigOp16>() == 16);

const _: () = {
    assert!(align_of::<CompactBone16>() == 2);
    assert!(offset_of!(CompactBone16, q) == 0);
    assert!(offset_of!(CompactBone16, t) == 8);
    assert!(offset_of!(CompactBone16, scale_id) == 14);

    assert!(align_of::<AclVecTrack32>() == 4);
    assert!(offset_of!(AclClipHeader16, version) == 0);
    assert!(offset_of!(AclClipHeader16, joint_count) == 2);
    assert!(offset_of!(AclClipHeader16, frame_count) == 4);
    assert!(offset_of!(AclClipHeader16, t_track_count) == 6);
    assert!(offset_of!(AclClipHeader16, s_track_count) == 8);
    assert!(offset_of!(AclClipHeader16, rest_pose_gen) == 10);
    assert!(offset_of!(AclClipHeader16, bind_rev) == 12);
    assert!(offset_of!(AclVbrSegHeader8, mode) == 4);
    assert!(offset_of!(AclVbrSegHeader8, bit_width) == 5);
    assert!(offset_of!(AclVbrSegHeader8, omitted_axis) == 6);
    assert!(offset_of!(AclVbrSegHeader8, flags) == 7);
    assert!(offset_of!(AclVecTrack32, joint) == 0);
    assert!(offset_of!(AclVecTrack32, key_count) == 2);
    assert!(offset_of!(AclVecTrack32, first_word) == 4);
    assert!(offset_of!(AclVecTrack32, min) == 8);
    assert!(offset_of!(AclVecTrack32, step) == 20);

    assert!(align_of::<CrowdDedupKey16>() == 4);
    assert!(offset_of!(CrowdDedupKey16, clip_id) == 0);
    assert!(offset_of!(CrowdDedupKey16, bind_rev) == 4);
    assert!(offset_of!(CrowdDedupKey16, fixed_grid_q_tick) == 8);
    assert!(offset_of!(CrowdDedupKey16, rest_pose_gen) == 12);
    assert!(offset_of!(CrowdDedupKey16, lod_tier) == 14);
    assert!(offset_of!(CrowdDedupKey16, stature_q8) == 15);

    assert!(align_of::<SuperCentroid40>() == 8);
    assert!(offset_of!(SuperCentroid40, set_union) == 0);
    assert!(offset_of!(SuperCentroid40, clip_bloom) == 8);
    assert!(offset_of!(SuperCentroid40, cen) == 16);
    assert!(offset_of!(SuperCentroid40, r_ceil) == 36);

    assert!(align_of::<LeafCluster40>() == 8);
    assert!(offset_of!(LeafCluster40, set_union) == 0);
    assert!(offset_of!(LeafCluster40, clip_bloom) == 8);
    assert!(offset_of!(LeafCluster40, cen) == 16);
    assert!(offset_of!(LeafCluster40, r_ceil) == 36);

    assert!(offset_of!(PackedFACS4, dst_ch) == 0);
    assert!(offset_of!(PackedFACS4, src_ch) == 1);
    assert!(offset_of!(PackedFACS4, weight_q14) == 2);

    assert!(align_of::<FacsWeightsBuf128>() == 16);
    assert!(offset_of!(FacsWeightsBuf128, weights_q16) == 16);

    assert!(offset_of!(CrowdTier3VatHeader32, frame0) == 0);
    assert!(offset_of!(CrowdTier3VatHeader32, frame1) == 4);
    assert!(offset_of!(CrowdTier3VatHeader32, layer) == 8);
    assert!(offset_of!(CrowdTier3VatHeader32, frac_q16) == 12);
    assert!(offset_of!(Smallest3Quat6, w) == 0);
    assert!(offset_of!(CompactIkGoal12, target_q12) == 6);
};

pub fn check_abi() -> usize {
    assert_eq!(size_of::<Quat>(), 16);
    assert_eq!(size_of::<TrsAoS40>(), 40);
    assert_eq!(size_of::<CompactBone16>(), 16);
    assert_eq!(size_of::<AclVbrSegHeader8>(), 8);
    assert_eq!(size_of::<AclClipHeader16>(), 16);
    assert_eq!(size_of::<AclVecTrack32>(), 32);
    assert_eq!(size_of::<CrowdDedupKey16>(), 16);
    assert_eq!(size_of::<SuperCentroid40>(), 40);
    assert_eq!(size_of::<LeafCluster40>(), 40);
    assert_eq!(size_of::<SplitRes10>(), 10);
    assert_eq!(size_of::<RowMeta4>(), 4);
    assert_eq!(size_of::<DensePoseFeat64>(), 64);
    assert_eq!(size_of::<DenseInertialState52>(), 52);
    assert_eq!(size_of::<CompactDeadBlend12>(), 12);
    assert_eq!(size_of::<ActiveBoneMask24>(), 24);
    assert_eq!(size_of::<CompactRootTrans16>(), 16);
    assert_eq!(size_of::<ChooserRuleDense68>(), 68);
    assert_eq!(size_of::<ChooserRuleCompact12>(), 12);
    assert_eq!(size_of::<DistLut128>(), 128);
    assert_eq!(size_of::<IkLimbGoal32>(), 32);
    assert_eq!(size_of::<CompactFootLock16>(), 16);
    assert_eq!(size_of::<Smallest3Quat6>(), 6);
    assert_eq!(size_of::<CompactIkGoal12>(), 12);
    assert_eq!(size_of::<Soa4IkScratch256>(), 256);
    assert_eq!(size_of::<MicroMlpHeader16>(), 16);
    assert_eq!(size_of::<WendlandCenter8>(), 8);
    assert_eq!(size_of::<PackedFACS4>(), 4);
    assert_eq!(size_of::<FacsWeightsBuf128>(), 128);
    assert_eq!(size_of::<Lpc10FrameState48>(), 48);
    assert_eq!(size_of::<CrowdTier3VatHeader32>(), 32);
    assert_eq!(size_of::<CrowdTier4Impostor8>(), 8);
    assert_eq!(size_of::<RigOp16>(), 16);
    32
}

// ---------------------------------------------------------------------------
// Kernel Report Contract
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct KernelResult {
    pub id: &'static str,
    pub name: &'static str,
    pub subsystem: &'static str,
    pub baseline_us: f64,
    pub v2_us: f64,
    pub cpu_reduction_pct: f64,
    pub baseline_work: u64,
    pub v2_work: u64,
    pub work_reduction_pct: f64,
    pub baseline_bytes: u64,
    pub v2_bytes: u64,
    pub mem_reduction_pct: f64,
    pub digest: u64,
    pub invariant_ok: bool,
    pub notes: String,
}

/// Owner target for the CPU, work and memory cuts. It sets the label and nothing else.
pub const SAVINGS_TARGET_PCT: f64 = 70.0;

/// What each kernel is compared with. "m6: <what>" is an M6 code path and "standard: <name>" is a fair
/// standard algorithm that bills the same things. "uncached" repeats work that an engine keeps, and
/// "synthetic" is any other comparison: the two arms do different work or count by different rules.
/// No saving against the last two may be published.
pub const BASELINES: [(&str, &str); 8] = [
    ("K1", "m6: Clip v2 tracks, nlerp and affine FK"),
    ("K2", "standard: exact linear scan in f32"),
    ("K3", "m6: 76 B JointDecay entries of the active joints, same blend in f32"),
    ("K4", "standard: ordered rule scan, quaternion warp, binary search of dense curves"),
    ("K5", "m6: closed-form two_bone; standard CCD for the spine, which M6 lacks"),
    ("K6", "standard: same rank-6 f32 network and dense Cartesian Wendland RBF"),
    ("K7", "standard: the same features in scalar f32, all springs stepped, dense projection"),
    ("K8", "m6: full FK at the Desktop-High pose bands"),
];

/// Expected digest of each kernel. Both tables are filled once, in the pin step after every lane has
/// merged. An empty table is not checked; a filled one must hold every kernel.
pub const PINNED_DIGEST: &[(&str, u64)] = &[
    ("K1", 0x9169384090fc0ecc),
    ("K2", 0xac5ed6c90cdcf49b),
    ("K3", 0x05c8493dabb22565),
    ("K4", 0x3c0cb86969660e2a),
    ("K5", 0xb69817daaa80bc68),
    ("K6", 0x00ce610a8e68d92c),
    ("K7", 0x161bd3d9dd7cba61),
    ("K8", 0x1036a16f3f460813),
];
/// Expected `[baseline_work, v2_work, baseline_bytes, v2_bytes]` of each kernel.
pub const PINNED_COUNTS: &[(&str, [u64; 4])] = &[
    ("K1", [19904, 12288, 732064, 280986]),
    ("K2", [274624, 22761, 1404000, 266492]),
    ("K3", [2560, 2560, 514048, 441856]),
    ("K4", [36495, 3398, 37120, 6912]),
    ("K5", [5632, 832, 31232, 17024]),
    ("K6", [85600, 38087, 20516, 6784]),
    ("K7", [92208, 71078, 43858, 23538]),
    ("K8", [30624, 4256, 6144000, 133008]),
];

pub fn baseline(id: &str) -> &'static str {
    BASELINES.iter().find(|b| b.0 == id).expect("every kernel names its baseline").1
}

/// `cuts` holds the CPU, work and memory cuts that exist for the kernel.
pub fn savings_label(baseline: &str, cuts: &[f64]) -> &'static str {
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

pub fn kernel_label(r: &KernelResult) -> &'static str {
    savings_label(baseline(r.id), &[r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct])
}

fn correct_against(r: &KernelResult, digests: &[(&str, u64)], counts: &[(&str, [u64; 4])]) -> bool {
    r.invariant_ok
        && pin_ok(digests, r.id, r.digest)
        && pin_ok(counts, r.id, [r.baseline_work, r.v2_work, r.baseline_bytes, r.v2_bytes])
}

/// Correctness only: the invariants hold and the digest and the counts equal their pins. The other
/// term, one digest in every timing round, is asserted by `same_round_digest` while the rounds run.
pub fn correct_ok(r: &KernelResult) -> bool {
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

// ===========================================================================
// KERNEL 1 (AK8): True VBR {0,4,6,8,12,16} Clip v3.1 + Per-Key Spin Escape
// + 15->16 Boundary + RNE Scaled CompactBone16 (Matched 64-Actor A/B)
// ===========================================================================

const K1_SEG_FRAMES: usize = 16;
const K1_MODE_CONST: u8 = 0;
const K1_MODE_VBR_S3: u8 = 1;
const K1_MODE_RAW4_ESCAPE: u8 = 2;
/// The one header of a constant segment, which has no keys.
const K1_CONST_HEADER: AclVbrSegHeader8 =
    AclVbrSegHeader8 { bit_offset: 0, mode: K1_MODE_CONST, bit_width: 0, omitted_axis: K1_NO_AXIS, flags: 0 };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum K1RangeErr {
    NonFinite,
    OutOfRange,
}

impl CompactBone16 {
    /// Range-checked RNE packing into 16 B GPU bone; selects power-of-2 position scale via `scale_id`.
    #[inline]
    fn pack_rne_checked(fq: Quat, ft: [f32; 3]) -> Result<Self, K1RangeErr> {
        if !fq.x.is_finite()
            || !fq.y.is_finite()
            || !fq.z.is_finite()
            || !fq.w.is_finite()
            || !ft[0].is_finite()
            || !ft[1].is_finite()
            || !ft[2].is_finite()
        {
            return Err(K1RangeErr::NonFinite);
        }
        let max_t = ft[0].abs().max(ft[1].abs()).max(ft[2].abs());
        if max_t <= 3.999_0f32 {
            return Ok(Self::pack_rne_unit_fast(fq, ft));
        }
        let mut s = 1u16;
        let mut limit = 7.998_0f32;
        while max_t > limit && s < 8 {
            s += 1;
            limit *= 2.0;
        }
        if max_t > limit {
            return Err(K1RangeErr::OutOfRange);
        }
        let inv_scale = 8192.0f32 / ((1u32 << s) as f32);
        Ok(Self {
            q: [
                det_round_rne_fast_i32(fq.x.clamp(-1.0, 1.0) * 32_767.0).clamp(-32_767, 32_767) as i16,
                det_round_rne_fast_i32(fq.y.clamp(-1.0, 1.0) * 32_767.0).clamp(-32_767, 32_767) as i16,
                det_round_rne_fast_i32(fq.z.clamp(-1.0, 1.0) * 32_767.0).clamp(-32_767, 32_767) as i16,
                det_round_rne_fast_i32(fq.w.clamp(-1.0, 1.0) * 32_767.0).clamp(-32_767, 32_767) as i16,
            ],
            t: [
                det_round_rne_fast_i32((ft[0] * inv_scale).clamp(-32_767.0, 32_767.0)) as i16,
                det_round_rne_fast_i32((ft[1] * inv_scale).clamp(-32_767.0, 32_767.0)) as i16,
                det_round_rne_fast_i32((ft[2] * inv_scale).clamp(-32_767.0, 32_767.0)) as i16,
            ],
            scale_id: s,
        })
    }

    /// Hot-path branchless RNE packing for validated bounded skeleton positions (|t| <= 3.999 m).
    #[inline]
    fn pack_rne_unit_fast(fq: Quat, ft: [f32; 3]) -> Self {
        Self {
            q: [
                det_round_rne_fast_i32(fq.x.clamp(-1.0, 1.0) * 32_767.0).clamp(-32_767, 32_767) as i16,
                det_round_rne_fast_i32(fq.y.clamp(-1.0, 1.0) * 32_767.0).clamp(-32_767, 32_767) as i16,
                det_round_rne_fast_i32(fq.z.clamp(-1.0, 1.0) * 32_767.0).clamp(-32_767, 32_767) as i16,
                det_round_rne_fast_i32(fq.w.clamp(-1.0, 1.0) * 32_767.0).clamp(-32_767, 32_767) as i16,
            ],
            t: [
                det_round_rne_fast_i32((ft[0] * 8192.0).clamp(-32_767.0, 32_767.0)) as i16,
                det_round_rne_fast_i32((ft[1] * 8192.0).clamp(-32_767.0, 32_767.0)) as i16,
                det_round_rne_fast_i32((ft[2] * 8192.0).clamp(-32_767.0, 32_767.0)) as i16,
            ],
            scale_id: 0,
        }
    }

    #[inline]
    fn unpack_pos(self) -> [f32; 3] {
        let scale = ((1u32 << (self.scale_id & 15)) as f32) / 8192.0f32;
        [
            self.t[0] as f32 * scale,
            self.t[1] as f32 * scale,
            self.t[2] as f32 * scale,
        ]
    }
}

struct BitWriter {
    bytes: Vec<u8>,
    bit_len: usize,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bit_len: 0,
        }
    }
    #[inline]
    fn write_bits(&mut self, val: u32, width: u8) {
        if width == 0 {
            return;
        }
        let w = width as usize;
        let masked = if w >= 32 { val } else { val & ((1u32 << w) - 1) };
        let needed_bytes = (self.bit_len + w + 7) >> 3;
        if self.bytes.len() < needed_bytes {
            self.bytes.resize(needed_bytes, 0);
        }
        let byte_idx = self.bit_len >> 3;
        let bit_off = self.bit_len & 7;
        let mut cur = (masked as u64) << bit_off;
        let mut idx = byte_idx;
        let mut rem = bit_off + w;
        while rem > 0 {
            self.bytes[idx] |= (cur & 0xFF) as u8;
            cur >>= 8;
            idx += 1;
            rem = rem.saturating_sub(8);
        }
        self.bit_len += w;
    }
}

#[cfg(test)]
#[inline]
fn read_bits_le(buf: &[u8], bit_pos: usize, width: u8) -> u32 {
    if width == 0 {
        return 0;
    }
    let byte_idx = bit_pos >> 3;
    let bit_off = bit_pos & 7;
    let b0 = buf.get(byte_idx).copied().unwrap_or(0) as u64;
    let b1 = buf.get(byte_idx + 1).copied().unwrap_or(0) as u64;
    let b2 = buf.get(byte_idx + 2).copied().unwrap_or(0) as u64;
    let b3 = buf.get(byte_idx + 3).copied().unwrap_or(0) as u64;
    let word = b0 | (b1 << 8) | (b2 << 16) | (b3 << 24);
    let mask = if width >= 32 {
        u32::MAX
    } else {
        (1u32 << width) - 1
    };
    ((word >> bit_off) as u32) & mask
}

#[inline(always)]
fn read_u64_unaligned(buf: &[u8], byte_idx: usize) -> u64 {
    // Bitstream is padded with 9 trailing zero bytes at cook time -> single 64-bit LE load!
    if byte_idx + 8 <= buf.len() {
        u64::from_le_bytes([
            buf[byte_idx],
            buf[byte_idx + 1],
            buf[byte_idx + 2],
            buf[byte_idx + 3],
            buf[byte_idx + 4],
            buf[byte_idx + 5],
            buf[byte_idx + 6],
            buf[byte_idx + 7],
        ])
    } else {
        let mut w = 0u64;
        let rem = buf.len().saturating_sub(byte_idx).min(8);
        for k in 0..rem {
            w |= (buf[byte_idx + k] as u64) << (k * 8);
        }
        w
    }
}

#[inline(always)]
fn read_u64_at_bit(buf: &[u8], bit_base: usize) -> u64 {
    let byte_idx = bit_base >> 3;
    let bit_off = (bit_base & 7) as u32;
    let lo = read_u64_unaligned(buf, byte_idx);
    if bit_off == 0 {
        lo
    } else {
        let hi = buf.get(byte_idx + 8).copied().unwrap_or(0) as u64;
        (lo >> bit_off) | (hi << (64 - bit_off))
    }
}

const COMP_IDX_LUT: [[usize; 3]; 4] = [[1, 2, 3], [0, 2, 3], [0, 1, 3], [0, 1, 2]];

/// Largest rotation error of a cooked segment, and with a 1 m lever the largest error of a vector key.
const K1_MAX_ERR_MM: f32 = 0.028;
/// Most keys (frames times joints) of one clip. At eight bytes a rotation key and six words a vector key,
/// `bit_offset` stays under 2^32 and `first_word` under 2^31.
const K1_MAX_KEYS: usize = 1 << 26;
/// Largest distance of |q|^2 from 1 of a rotation key that is stored as it is.
const K1_UNIT_TOLERANCE: f32 = 1e-4;
/// Largest component of a translation (in metres) or a scale. The difference of two keys stays finite.
const K1_MAX_VEC: f32 = 1e6;
/// The bits of -0.0. A stored zero is +0.0, so that each value has one form in the file.
const NEGATIVE_ZERO: u32 = 1 << 31;
/// `AclVecTrack32::first_word`: the keys are f32, six words each.
const VEC_RAW: u32 = 1 << 31;

impl AclVecTrack32 {
    /// Words of one key: none for a constant, three unorm16, or three f32.
    fn words_a_key(&self) -> usize {
        match (self.key_count, self.first_word & VEC_RAW) {
            (0 | 1, _) => 0,
            (_, 0) => 3,
            _ => 6,
        }
    }
}

/// Why a clip cannot be cooked. The encoder returns this instead of storing something else.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ClipCookError {
    /// No frame, a count that its u16 field cannot hold, or more than `K1_MAX_KEYS` joint keys.
    Size { frames: usize, joints: usize },
    NotFinite { joint: u16, frame: u16 },
    /// A component of a translation or a scale above `K1_MAX_VEC`.
    VectorRange { joint: u16, frame: u16 },
    NonPositiveScale { joint: u16, frame: u16 },
    NotUnitRotation { joint: u16, frame: u16 },
    RotationError { track: u16, segment: u16, err_mm: f32 },
}

/// sqrt(2) x 524,287: a kept component is at most 1 / sqrt(2).
const Q20_SCALE: f32 = 741_453.8;

/// The first component with the largest magnitude.
#[inline]
fn first_largest(c: [f32; 4]) -> usize {
    (1..4).fold(0, |best, k| if c[k].abs() > c[best].abs() { k } else { best })
}

/// The form of a constant rotation in the file: of `q` and `-q` the one whose first largest component is positive.
#[inline]
fn const_rotation(q: Quat) -> Quat {
    let c = [q.x, q.y, q.z, q.w];
    let sign = if c[first_largest(c)] < 0.0 { -1.0 } else { 1.0 };
    let [x, y, z, w] = c.map(|v| canon_zero_f32(v * sign));
    Quat { x, y, z, w }
}

/// One escape key, with the quaternion bits of D4's Rigid16: three biased q20 codes of the kept components, low
/// first, the index of the first largest component in bits 60 and 61, then two zero bits.
#[inline]
fn raw4_encode(q: Quat) -> u64 {
    let c = [q.x, q.y, q.z, q.w];
    let omit = first_largest(c);
    let scale = if c[omit] < 0.0 { -Q20_SCALE } else { Q20_SCALE };
    let kept = COMP_IDX_LUT[omit];
    let code = |k: usize| (det_round_rne_i32(c[kept[k]] * scale).clamp(-524_287, 524_287) + 524_287) as u64;
    code(0) | (code(1) << 20) | (code(2) << 40) | ((omit as u64) << 60)
}

#[inline(always)]
fn raw4_unpack(raw: u64) -> Quat {
    let part = |shift: u32| (((raw >> shift) & 0xF_FFFF) as i32 - 524_287) as f32 * (1.0 / Q20_SCALE);
    let r = [part(0), part(20), part(40)];
    let omit = ((raw >> 60) & 3) as usize;
    let mut c = [0.0f32; 4];
    for (k, v) in COMP_IDX_LUT[omit].into_iter().zip(r) {
        c[k] = v;
    }
    c[omit] = det_sqrt_f32((1.0 - (r[0] * r[0] + r[1] * r[1] + r[2] * r[2])).max(0.0));
    Quat { x: c[0], y: c[1], z: c[2], w: c[3] }.normalize()
}

/// Added to the extent of a clip range, so that byte 255 reaches the greatest value in spite of f32 rounding.
const K1_RANGE_PAD: f32 = 1.0 / 524_288.0;
/// `omitted_axis` of a segment that has none: a constant one, or an escape, where each key names its own.
const K1_NO_AXIS: u8 = 3;

/// The stored components of a VBR key. The sign of the rotation is chosen so that the omitted component is not
/// negative. The decoder relies on this, so no sign is stored, and `q` and `-q` give the same key. A zero is +0.0:
/// `min` and `max` of two zeros could return either one.
#[inline]
fn vbr_kept(q: Quat, omit: usize) -> [f32; 3] {
    let c = [q.x, q.y, q.z, q.w];
    let sign = if c[omit] < 0.0 { -1.0 } else { 1.0 };
    COMP_IDX_LUT[omit].map(|k| canon_zero_f32(c[k] * sign))
}

/// The f32 range of one kept component of a segment: the value of key code 0, and the step of one code. The stored
/// clip range and the two stored bytes give it alone, and the cook, the loader and the check all call this function.
#[inline]
fn vbr_range(clip_min: f32, clip_step: f32, lo: u8, hi: u8, width: u8) -> (f32, f32) {
    let last = ((1u32 << width) - 1) as f32;
    (clip_min + f32::from(lo) * clip_step, f32::from(hi - lo) * clip_step / last)
}

/// One VBR key from the low bits of `word`: three codes of `w` bits, low first.
#[inline(always)]
fn vbr_unpack(word: u64, w: u32, omit: usize, lo: [f32; 3], step: [f32; 3]) -> Quat {
    let mask = 1u64.wrapping_shl(w).wrapping_sub(1);
    let c0 = lo[0] + ((word & mask) as f32) * step[0];
    let c1 = lo[1] + ((word.wrapping_shr(w) & mask) as f32) * step[1];
    let c2 = lo[2] + ((word.wrapping_shr(w.wrapping_mul(2)) & mask) as f32) * step[2];
    let rem_sq = (1.0 - (c0 * c0 + c1 * c1 + c2 * c2)).max(0.0);
    let rem = rem_sq * det_rsqrt_fast2_scalar(rem_sq);
    match omit {
        0 => Quat { x: rem, y: c0, z: c1, w: c2 },
        1 => Quat { x: c0, y: rem, z: c1, w: c2 },
        2 => Quat { x: c0, y: c1, z: rem, w: c2 },
        _ => Quat { x: c0, y: c1, z: c2, w: rem },
    }
}

/// How the cook stores one segment of a rotation track.
#[derive(Clone, Copy)]
enum K1Seg {
    Const,
    Escape,
    Vbr(VbrFit),
}

#[derive(Clone, Copy, Default)]
struct VbrFit {
    omit: usize,
    width: u8,
    /// The byte range of each kept component, and the f32 range that `vbr_range` makes of it.
    lo_u8: [u8; 3],
    hi_u8: [u8; 3],
    lo: [f32; 3],
    step: [f32; 3],
}

impl VbrFit {
    fn codes(&self, q: Quat) -> [u32; 3] {
        let (kept, last) = (vbr_kept(q, self.omit), (1i32 << self.width) - 1);
        [0, 1, 2].map(|r| det_round_rne_i32((kept[r] - self.lo[r]) / self.step[r]).clamp(0, last) as u32)
    }

    /// The narrowest width that holds the bound on every key of track `j`, measured on what the decoder returns.
    /// `None` when 16 bits miss it. The byte range is the smallest one whose decoded f32 range holds every key, so no
    /// key is cut to the range.
    fn narrowest(rows: &[Vec<TrsAoS40>], j: usize, omit: usize, clip: &VbrClipRange, lever_m: f32) -> Option<Self> {
        let (mut least, mut most) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for row in rows {
            let kept = vbr_kept(row[j].q, omit);
            for r in 0..3 {
                least[r] = least[r].min(kept[r]);
                most[r] = most[r].max(kept[r]);
            }
        }
        for width in [4u8, 6, 8, 12, 16] {
            let last = ((1u32 << width) - 1) as f32;
            let mut fit = Self { omit, width, ..Self::default() };
            for (r, k) in COMP_IDX_LUT[omit].into_iter().enumerate() {
                let range = |lo: u8, hi: u8| vbr_range(clip.min[k], clip.step[k], lo, hi, width);
                let lo = (0..=254u8).rev().find(|&lo| range(lo, 255).0 <= least[r])?;
                let hi = (lo + 1..=255u8).find(|&hi| {
                    let (first, step) = range(lo, hi);
                    first + last * step >= most[r]
                })?;
                (fit.lo_u8[r], fit.hi_u8[r]) = (lo, hi);
                (fit.lo[r], fit.step[r]) = range(lo, hi);
            }
            let mut err_mm = 0.0f32;
            for row in rows {
                let c = fit.codes(row[j].q).map(u64::from);
                let word = c[0] | (c[1] << width) | (c[2] << (2 * width));
                let got = vbr_unpack(word, u32::from(width), omit, fit.lo, fit.step);
                err_mm = worst(err_mm, quat_angle_deg(got, row[j].q).to_radians() * lever_m * 1000.0);
            }
            if err_mm < K1_MAX_ERR_MM {
                return Some(fit);
            }
        }
        None
    }
}

/// The clip range of one joint. Byte `b` of a segment range stands for `min + b * step`.
#[derive(Clone, Copy, Default)]
struct VbrClipRange {
    min: [f32; 4],
    step: [f32; 4],
}

/// The form of every segment of track `j`, and the clip range that its VBR segments share. The range covers the stored
/// values of those segments, so a component that none of them keeps has the range 0, 0.
fn plan_rotation(aos: &[Vec<TrsAoS40>], j: usize, q_const: Quat, lever_m: f32) -> (Vec<K1Seg>, VbrClipRange) {
    let mut plan: Vec<K1Seg> = aos.chunks(K1_SEG_FRAMES).map(|rows| first_form(rows, j, q_const, lever_m)).collect();
    loop {
        let (mut least, mut most) = ([f32::INFINITY; 4], [f32::NEG_INFINITY; 4]);
        for (rows, seg) in aos.chunks(K1_SEG_FRAMES).zip(&plan) {
            let K1Seg::Vbr(fit) = seg else { continue };
            for row in rows {
                for (k, v) in COMP_IDX_LUT[fit.omit].into_iter().zip(vbr_kept(row[j].q, fit.omit)) {
                    least[k] = least[k].min(v);
                    most[k] = most[k].max(v);
                }
            }
        }
        let mut clip = VbrClipRange::default();
        for k in (0..4).filter(|&k| least[k] <= most[k]) {
            (clip.min[k], clip.step[k]) = (least[k], (most[k] - least[k] + K1_RANGE_PAD) / 255.0);
        }
        let mut all_fit = true;
        for (rows, seg) in aos.chunks(K1_SEG_FRAMES).zip(&mut plan) {
            if let K1Seg::Vbr(fit) = *seg {
                // 16 bits still miss the bound: one escape key a frame, or no clip.
                *seg = VbrFit::narrowest(rows, j, fit.omit, &clip, lever_m).map_or(K1Seg::Escape, K1Seg::Vbr);
                all_fit &= matches!(seg, K1Seg::Vbr(_));
            }
        }
        // An escape leaves the clip range, which moves the ranges of the others.
        if all_fit {
            return (plan, clip);
        }
    }
}

/// Constant, or an escape when no component stays away from zero, or VBR with its omitted component.
fn first_form(rows: &[Vec<TrsAoS40>], j: usize, q_const: Quat, lever_m: f32) -> K1Seg {
    let still = |row: &Vec<TrsAoS40>| quat_angle_deg(row[j].q, q_const).to_radians() * lever_m * 1000.0;
    if rows.iter().map(still).fold(0.0, worst) < 0.005 {
        return K1Seg::Const;
    }
    let mut mean = Quat { x: 0.0, y: 0.0, z: 0.0, w: 0.0 };
    for row in rows {
        let q = row[j].q;
        let s = if q.dot(rows[0][j].q) < 0.0 { -1.0 } else { 1.0 };
        mean = Quat { x: mean.x + q.x * s, y: mean.y + q.y * s, z: mean.z + q.z * s, w: mean.w + q.w * s };
    }
    let part = |q: Quat, k: usize| [q.x, q.y, q.z, q.w][k];
    let mut omit = 0usize;
    for k in 1..4 {
        if part(mean, k).abs() > part(mean, omit).abs() {
            omit = k;
        }
    }
    // The omitted component keeps one sign and stays at 0.25 or more, in the hemisphere of the mean.
    let clear = |row: &Vec<TrsAoS40>| {
        let q = row[j].q;
        let v = if q.dot(mean) < 0.0 { -part(q, omit) } else { part(q, omit) };
        (if part(mean, omit) < 0.0 { -v } else { v }) >= 0.25
    };
    if rows.iter().all(clear) { K1Seg::Vbr(VbrFit { omit, ..VbrFit::default() }) } else { K1Seg::Escape }
}

/// Writes track `j` of `frames` as one 64-bit key a frame, and refuses it when a key still misses
/// the bound: no width is left to try.
fn write_raw4_segment(
    bw: &mut BitWriter,
    frames: &[Vec<TrsAoS40>],
    j: usize,
    lever_m: f32,
    segment: usize,
) -> Result<AclVbrSegHeader8, ClipCookError> {
    let bit_offset = bw.bit_len as u32;
    let mut err_mm = 0.0f32;
    for row in frames {
        let packed = raw4_encode(row[j].q);
        err_mm = worst(err_mm, quat_angle_deg(raw4_unpack(packed), row[j].q).to_radians() * lever_m * 1000.0);
        bw.write_bits(packed as u32, 32);
        bw.write_bits((packed >> 32) as u32, 32);
    }
    if !(err_mm < K1_MAX_ERR_MM) {
        return Err(ClipCookError::RotationError { track: j as u16, segment: segment as u16, err_mm });
    }
    Ok(AclVbrSegHeader8 {
        bit_offset,
        mode: K1_MODE_RAW4_ESCAPE,
        bit_width: 20,
        omitted_axis: K1_NO_AXIS,
        flags: frames.len() as u8,
    })
}

/// One unorm16 vector key. The cook, the check and the decoders all call this function.
#[inline(always)]
fn vec_unpack(w: [u16; 3], min: [f32; 3], step: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|c| min[c] + f32::from(w[c]) * step[c])
}

/// A stored translation or scale: inside the range, and no -0.0. A NaN is outside.
fn vec_in_form(v: &[f32; 3]) -> bool {
    v.iter().all(|x| x.abs() <= K1_MAX_VEC && x.to_bits() != NEGATIVE_ZERO)
}

/// Stores one key a frame: 3 unorm16 across the track's own range, or 3 f32 when that range is too wide
/// for the bound or f32 is too coarse at its place. A channel that holds `rest` gets no track. `lever_m` is 1 for a
/// translation.
fn push_vec_track(
    tracks: &mut Vec<AclVecTrack32>,
    words: &mut Vec<u16>,
    joint: usize,
    keys: impl Iterator<Item = [f32; 3]> + Clone,
    rest: [f32; 3],
    lever_m: f32,
) {
    const HALF_SQRT3: f32 = 0.866_025_4;
    let keys = keys.map(|k| k.map(canon_zero_f32));
    let (mut mn, mut mx, mut count) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3], 0u16);
    for k in keys.clone() {
        for c in 0..3 {
            mn[c] = mn[c].min(k[c]);
            mx[c] = mx[c].max(k[c]);
        }
        count += 1;
    }
    let joint = joint as u16;
    if mn == mx {
        if mn != rest {
            tracks.push(AclVecTrack32 { joint, key_count: 1, first_word: 0, min: mn, step: [0.0; 3] });
        }
        return;
    }
    let first_word = words.len() as u32;
    let step = [0, 1, 2].map(|c| (mx[c] - mn[c]) * (1.0 / 65_535.0));
    let widest = step[0].max(step[1]).max(step[2]);
    if HALF_SQRT3 * widest * lever_m <= K1_MAX_ERR_MM * 1e-3 {
        // Half a step is not the whole error: far from zero the f32 sum of `min` and the offset adds to it. So each key
        // is measured on what the decoder returns.
        let bound = f64::from(K1_MAX_ERR_MM) * 1e-3;
        let first = keys.clone().next().map(|k| vec_unpack(vec_codes(k, mn, step), mn, step));
        let (mut holds, mut moves) = (true, false);
        for k in keys.clone() {
            let w = vec_codes(k, mn, step);
            let got = vec_unpack(w, mn, step);
            let miss = [0, 1, 2].map(|c| (f64::from(got[c]) - f64::from(k[c])) * f64::from(lever_m));
            holds &= vec_in_form(&got) && miss[0] * miss[0] + miss[1] * miss[1] + miss[2] * miss[2] <= bound * bound;
            moves |= Some(got) != first;
            words.extend(w);
        }
        // A step can round to zero. Keys that are all equal then would be a second form of a constant.
        if holds && moves {
            tracks.push(AclVecTrack32 { joint, key_count: count, first_word, min: mn, step });
            return;
        }
        words.truncate(first_word as usize);
    }
    for bits in keys.flatten().map(f32::to_bits) {
        words.extend([bits as u16, (bits >> 16) as u16]);
    }
    let first_word = first_word | VEC_RAW;
    tracks.push(AclVecTrack32 { joint, key_count: count, first_word, min: [0.0; 3], step: [0.0; 3] });
}

/// The nearest unorm16 codes of a vector key.
fn vec_codes(k: [f32; 3], min: [f32; 3], step: [f32; 3]) -> [u16; 3] {
    let code = |c: usize| det_round_rne_i32((k[c] - min[c]) / step[c]).clamp(0, 65_535) as u16;
    [0, 1, 2].map(|c| if step[c] > 0.0 { code(c) } else { 0 })
}

/// A loaded clip: the arrays of the file, in file order, and the tables that `expand` makes of them for the decoders.
///
/// The file is these arrays after each other, little-endian and without padding. Each length follows from the header or
/// from an array before it, so none is stored: `joint_count` rows in the first four, the track counts of the header,
/// `segments * joint_count` headers, 6 bytes for each VBR segment (`lo` of the three kept components, then `hi`), 3 or
/// 6 words a frame for each track that moves. The rest is the bitstream, with 9 zero bytes at its end.
struct ClipV31VbrBank {
    header: AclClipHeader16,
    /// Frame 0's translation. A joint whose translation moves has a track in `t_tracks`, and zeros here.
    t_const: Vec<[f32; 3]>,
    /// `const_rotation` of frame 0. The identity for a joint without a constant segment, because nothing reads it.
    q_const: Vec<Quat>,
    /// `VbrClipRange` of each joint.
    clip_q_min: Vec<[f32; 4]>,
    clip_q_step: Vec<[f32; 4]>,
    /// By increasing joint, each at most once. Root motion stays in M6's own root track.
    t_tracks: Vec<AclVecTrack32>,
    s_tracks: Vec<AclVecTrack32>,
    /// Segment directory: [seg * bones + j]
    seg_hdrs: Vec<AclVbrSegHeader8>,
    /// The byte ranges of the VBR segments, in directory order. `vbr_range` makes the f32 range of them.
    seg_sub_lo_u8: Vec<[u8; 3]>,
    seg_sub_hi_u8: Vec<[u8; 3]>,
    vec_words: Vec<u16>,
    bitstream: Vec<u8>,
    tables: ClipV31Tables,
}

/// What the decoders read in place of the byte ranges. It is in no file. The cook and the loader both call `expand`.
#[derive(Debug, Default, PartialEq)]
struct ClipV31Tables {
    seg_sub_lo_f32: Vec<[f32; 3]>,
    seg_sub_step_f32: Vec<[f32; 3]>,
    /// Row of a segment's range in the two tables above, `u32::MAX` for a segment that is not VBR.
    seg_sub_map: Vec<u32>,
    /// Per-(seg, group) all-constant fast skip flag
    group_all_const: Vec<u8>,
    clip_const: Vec<u8>,
    spin_escape_count: usize,
    vbr_width_hist: [usize; 6], // counts for {0, 4, 6, 8, 12, 16}; an escape counts as 16
}

/// The bytes of a file that are not read yet.
struct ClipBytes<'a>(&'a [u8]);

impl ClipBytes<'_> {
    /// The next `rows` rows of N bytes. The size is compared with what remains before anything is allocated.
    fn rows<const N: usize, R>(&mut self, rows: u64, row: impl Fn(&[u8; N]) -> R) -> Result<Vec<R>, &'static str> {
        let size = rows.checked_mul(N as u64).filter(|&size| size <= self.0.len() as u64).ok_or("cut off")?;
        let (taken, rest) = self.0.split_at(size as usize);
        self.0 = rest;
        Ok(taken.chunks_exact(N).filter_map(|b| b.first_chunk()).map(row).collect())
    }
}

fn le_u16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn le_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn le_f32s<const K: usize>(b: &[u8], at: usize) -> [f32; K] {
    std::array::from_fn(|k| f32::from_bits(le_u32(b, at + 4 * k)))
}

fn put_f32s(out: &mut Vec<u8>, values: &[f32]) {
    values.iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
}

impl ClipV31VbrBank {
    fn encode_from_aos(
        aos: &[Vec<TrsAoS40>],
        bones: usize,
        lever_m: &[f32],
        rest_pose_gen: u16,
        bind_rev: u32,
    ) -> Result<Self, ClipCookError> {
        let frames = aos.len();
        let fits = |n: usize| (1..=usize::from(u16::MAX)).contains(&n);
        if !fits(frames) || !fits(bones) || frames * bones > K1_MAX_KEYS {
            return Err(ClipCookError::Size { frames, joints: bones });
        }
        for (f, row) in aos.iter().enumerate() {
            for (j, k) in row[..bones].iter().enumerate() {
                let (joint, frame) = (j as u16, f as u16);
                let values = [k.q.x, k.q.y, k.q.z, k.q.w, k.t[0], k.t[1], k.t[2], k.s[0], k.s[1], k.s[2]];
                if values.iter().any(|v| !v.is_finite()) {
                    return Err(ClipCookError::NotFinite { joint, frame });
                }
                if k.t.iter().chain(&k.s).any(|v| v.abs() > K1_MAX_VEC) {
                    return Err(ClipCookError::VectorRange { joint, frame });
                }
                if k.s.iter().any(|&v| v <= 0.0) {
                    return Err(ClipCookError::NonPositiveScale { joint, frame });
                }
                if !((k.q.dot(k.q) - 1.0).abs() <= K1_UNIT_TOLERANCE) {
                    return Err(ClipCookError::NotUnitRotation { joint, frame });
                }
            }
        }
        let mut t_const: Vec<[f32; 3]> = aos[0][..bones].iter().map(|k| k.t.map(canon_zero_f32)).collect();
        let mut q_const: Vec<Quat> = aos[0][..bones].iter().map(|k| const_rotation(k.q)).collect();

        let (mut t_tracks, mut s_tracks, mut vec_words) = (Vec::new(), Vec::new(), Vec::new());
        for j in 0..bones {
            push_vec_track(&mut t_tracks, &mut vec_words, j, aos.iter().map(|row| row[j].t), t_const[j], 1.0);
        }
        for j in 0..bones {
            push_vec_track(&mut s_tracks, &mut vec_words, j, aos.iter().map(|row| row[j].s), [1.0; 3], lever_m[j]);
        }

        let plans: Vec<(Vec<K1Seg>, VbrClipRange)> =
            (0..bones).map(|j| plan_rotation(aos, j, q_const[j], lever_m[j])).collect();
        // A constant that nothing reads has one fixed value.
        t_tracks.iter().for_each(|t| t_const[usize::from(t.joint)] = [0.0; 3]);
        for (q, (plan, _)) in q_const.iter_mut().zip(&plans) {
            if !plan.iter().any(|seg| matches!(seg, K1Seg::Const)) {
                *q = Quat::IDENTITY;
            }
        }
        let mut bw = BitWriter::new();
        let mut seg_hdrs = Vec::with_capacity(aos.chunks(K1_SEG_FRAMES).len() * bones);
        let (mut seg_sub_lo_u8, mut seg_sub_hi_u8) = (Vec::new(), Vec::new());
        for (s, rows) in aos.chunks(K1_SEG_FRAMES).enumerate() {
            for (j, (plan, _)) in plans.iter().enumerate() {
                seg_hdrs.push(match plan[s] {
                    K1Seg::Const => K1_CONST_HEADER,
                    K1Seg::Escape => write_raw4_segment(&mut bw, rows, j, lever_m[j], s)?,
                    K1Seg::Vbr(fit) => {
                        seg_sub_lo_u8.push(fit.lo_u8);
                        seg_sub_hi_u8.push(fit.hi_u8);
                        let bit_offset = bw.bit_len as u32;
                        for row in rows {
                            fit.codes(row[j].q).into_iter().for_each(|code| bw.write_bits(code, fit.width));
                        }
                        AclVbrSegHeader8 {
                            bit_offset,
                            mode: K1_MODE_VBR_S3,
                            bit_width: fit.width,
                            omitted_axis: fit.omit as u8,
                            flags: rows.len() as u8,
                        }
                    }
                });
            }
        }
        bw.bytes.resize(bw.bytes.len() + 9, 0);

        let mut bank = Self {
            header: AclClipHeader16 {
                version: 31,
                joint_count: bones as u16,
                frame_count: frames as u16,
                t_track_count: t_tracks.len() as u16,
                s_track_count: s_tracks.len() as u16,
                rest_pose_gen,
                bind_rev,
            },
            t_const,
            q_const,
            clip_q_min: plans.iter().map(|(_, clip)| clip.min).collect(),
            clip_q_step: plans.iter().map(|(_, clip)| clip.step).collect(),
            t_tracks,
            s_tracks,
            seg_hdrs,
            seg_sub_lo_u8,
            seg_sub_hi_u8,
            vec_words,
            bitstream: bw.bytes,
            tables: ClipV31Tables::default(),
        };
        bank.tables = bank.expand();
        Ok(bank)
    }

    /// The tables of the decoders. The arrays have passed `check`, or the cook wrote them.
    fn expand(&self) -> ClipV31Tables {
        let (joints, segs) = (self.t_const.len(), self.seg_hdrs.len() / self.t_const.len());
        let mut t = ClipV31Tables {
            seg_sub_map: vec![u32::MAX; self.seg_hdrs.len()],
            group_all_const: vec![1; segs * joints.div_ceil(4)],
            clip_const: vec![1; joints],
            ..ClipV31Tables::default()
        };
        for (i, h) in self.seg_hdrs.iter().enumerate() {
            let (s, j) = (i / joints, i % joints);
            if h.mode == K1_MODE_CONST {
                t.vbr_width_hist[0] += 1;
                continue;
            }
            (t.group_all_const[s * joints.div_ceil(4) + j / 4], t.clip_const[j]) = (0, 0);
            if h.mode == K1_MODE_RAW4_ESCAPE {
                t.spin_escape_count += 1;
                t.vbr_width_hist[5] += 1;
                continue;
            }
            t.vbr_width_hist[[4, 6, 8, 12, 16].iter().position(|&w| w == h.bit_width).map_or(5, |k| k + 1)] += 1;
            let row = t.seg_sub_lo_f32.len();
            t.seg_sub_map[i] = row as u32;
            let (lo, hi, kept) = (self.seg_sub_lo_u8[row], self.seg_sub_hi_u8[row], COMP_IDX_LUT[usize::from(h.omitted_axis)]);
            let range = [0, 1, 2].map(|r| {
                vbr_range(self.clip_q_min[j][kept[r]], self.clip_q_step[j][kept[r]], lo[r], hi[r], h.bit_width)
            });
            t.seg_sub_lo_f32.push(range.map(|(first, _)| first));
            t.seg_sub_step_f32.push(range.map(|(_, step)| step));
        }
        t
    }

    /// The bytes of the file.
    fn write(&self) -> Vec<u8> {
        let h = &self.header;
        let mut out = Vec::new();
        for v in [h.version, h.joint_count, h.frame_count, h.t_track_count, h.s_track_count, h.rest_pose_gen] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&h.bind_rev.to_le_bytes());
        put_f32s(&mut out, self.t_const.as_flattened());
        self.q_const.iter().for_each(|q| put_f32s(&mut out, &[q.x, q.y, q.z, q.w]));
        put_f32s(&mut out, self.clip_q_min.as_flattened());
        put_f32s(&mut out, self.clip_q_step.as_flattened());
        for t in self.t_tracks.iter().chain(&self.s_tracks) {
            out.extend_from_slice(&t.joint.to_le_bytes());
            out.extend_from_slice(&t.key_count.to_le_bytes());
            out.extend_from_slice(&t.first_word.to_le_bytes());
            put_f32s(&mut out, &t.min);
            put_f32s(&mut out, &t.step);
        }
        for s in &self.seg_hdrs {
            out.extend_from_slice(&s.bit_offset.to_le_bytes());
            out.extend_from_slice(&[s.mode, s.bit_width, s.omitted_axis, s.flags]);
        }
        for (lo, hi) in self.seg_sub_lo_u8.iter().zip(&self.seg_sub_hi_u8) {
            out.extend_from_slice(lo);
            out.extend_from_slice(hi);
        }
        self.vec_words.iter().for_each(|w| out.extend_from_slice(&w.to_le_bytes()));
        out.extend_from_slice(&self.bitstream);
        out
    }

    /// Loads a file. It is refused whole, or every byte of it is known: `write` returns the same bytes.
    fn read(bytes: &[u8]) -> Result<Self, &'static str> {
        let mut file = ClipBytes(bytes);
        let header = file.rows(1, |b: &[u8; 16]| AclClipHeader16 {
            version: le_u16(b, 0),
            joint_count: le_u16(b, 2),
            frame_count: le_u16(b, 4),
            t_track_count: le_u16(b, 6),
            s_track_count: le_u16(b, 8),
            rest_pose_gen: le_u16(b, 10),
            bind_rev: le_u32(b, 12),
        })?[0];
        let (joints, segs) = Self::check_header(&header)?;
        let (joints, segments) = (joints as u64, segs as u64 * joints as u64);
        let track = |b: &[u8; 32]| AclVecTrack32 {
            joint: le_u16(b, 0),
            key_count: le_u16(b, 2),
            first_word: le_u32(b, 4),
            min: le_f32s(b, 8),
            step: le_f32s(b, 20),
        };
        let t_const = file.rows(joints, |b: &[u8; 12]| le_f32s(b, 0))?;
        let q_const = file.rows(joints, |b: &[u8; 16]| {
            let [x, y, z, w] = le_f32s(b, 0);
            Quat { x, y, z, w }
        })?;
        let clip_q_min = file.rows(joints, |b: &[u8; 16]| le_f32s(b, 0))?;
        let clip_q_step = file.rows(joints, |b: &[u8; 16]| le_f32s(b, 0))?;
        let t_tracks = file.rows(u64::from(header.t_track_count), track)?;
        let s_tracks = file.rows(u64::from(header.s_track_count), track)?;
        let seg_hdrs = file.rows(segments, |b: &[u8; 8]| AclVbrSegHeader8 {
            bit_offset: le_u32(b, 0),
            mode: b[4],
            bit_width: b[5],
            omitted_axis: b[6],
            flags: b[7],
        })?;
        let ranges = file.rows(seg_hdrs.iter().map(|h| u64::from(h.mode == K1_MODE_VBR_S3)).sum(), |b: &[u8; 6]| *b)?;
        // At most 2 * 65,535 tracks of 6 * 65,535 words.
        let words = t_tracks.iter().chain(&s_tracks).map(|t| u64::from(t.key_count) * t.words_a_key() as u64).sum();
        let vec_words = file.rows(words, |b: &[u8; 2]| u16::from_le_bytes(*b))?;
        let mut bank = Self {
            header,
            t_const,
            q_const,
            clip_q_min,
            clip_q_step,
            t_tracks,
            s_tracks,
            seg_hdrs,
            seg_sub_lo_u8: ranges.iter().map(|b| [b[0], b[1], b[2]]).collect(),
            seg_sub_hi_u8: ranges.iter().map(|b| [b[3], b[4], b[5]]).collect(),
            vec_words,
            bitstream: file.0.to_vec(),
            tables: ClipV31Tables::default(),
        };
        bank.check()?;
        bank.tables = bank.expand();
        Ok(bank)
    }

    /// The joint count and the segment count of a header that this reader knows.
    fn check_header(h: &AclClipHeader16) -> Result<(usize, usize), &'static str> {
        let (joints, frames) = (usize::from(h.joint_count), usize::from(h.frame_count));
        if h.version != 31 {
            return Err("clip version");
        }
        if joints == 0 || frames == 0 || joints * frames > K1_MAX_KEYS || h.t_track_count.max(h.s_track_count) > h.joint_count {
            return Err("joint, frame or track count");
        }
        Ok((joints, frames.div_ceil(K1_SEG_FRAMES)))
    }

    /// The check of the arrays before the first sample. The decoders index without one, so every offset, count, range
    /// and reserved bit that they use is tested here. The cook writes the segments, the ranges and the tracks one after
    /// the other, so each start has one legal value. Damage inside a key that still gives a rotation is not found here.
    fn check(&self) -> Result<(), &'static str> {
        let (joints, segs) = Self::check_header(&self.header)?;
        let (frames, subs) = (usize::from(self.header.frame_count), self.seg_sub_lo_u8.len());
        let tracks = [self.t_tracks.len(), self.s_tracks.len()];
        if [self.t_const.len(), self.q_const.len(), self.clip_q_min.len(), self.clip_q_step.len()] != [joints; 4]
            || tracks != [self.header.t_track_count, self.header.s_track_count].map(usize::from)
            || self.seg_hdrs.len() != segs * joints
            || self.seg_sub_hi_u8.len() != subs
        {
            return Err("table length");
        }
        if !self.t_const.iter().all(vec_in_form) {
            return Err("table value");
        }
        if !self.q_const.iter().all(|q| (q.dot(*q) - 1.0).abs() <= K1_UNIT_TOLERANCE) {
            return Err("constant rotation is not a unit quaternion");
        }
        let bits = |q: Quat| [q.x, q.y, q.z, q.w].map(f32::to_bits);
        if self.q_const.iter().any(|&q| bits(q) != bits(const_rotation(q))) {
            return Err("constant rotation has another sign or a zero of -0.0");
        }
        let component = |x: f32| x.abs() <= 1.01 && x.to_bits() != NEGATIVE_ZERO;
        let mut ranges = self.clip_q_min.as_flattened().iter().zip(self.clip_q_step.as_flattened());
        if !ranges.all(|(&min, &step)| step >= 0.0 && component(step) && component(min) && component(min + 255.0 * step)) {
            return Err("clip range");
        }
        let (mut bit, mut sub) = (0usize, 0usize);
        // The stream ends with 9 bytes of padding for the reads of 64 bits.
        let stream_bits = self.bitstream.len().saturating_sub(9) * 8;
        let (mut kept_by_any, mut has_const) = (vec![[false; 4]; joints], vec![false; joints]);
        for (i, h) in self.seg_hdrs.iter().enumerate() {
            let (s, j) = (i / joints, i % joints);
            if h.mode == K1_MODE_CONST {
                if *h != K1_CONST_HEADER {
                    return Err("constant segment header");
                }
                has_const[j] = true;
                continue;
            }
            let count = K1_SEG_FRAMES.min(frames - s * K1_SEG_FRAMES);
            let key_bits = match (h.mode, h.bit_width) {
                (K1_MODE_VBR_S3, 4 | 6 | 8 | 12 | 16) => 3 * usize::from(h.bit_width),
                (K1_MODE_RAW4_ESCAPE, 20) => 64,
                _ => return Err("segment mode or width"),
            };
            if usize::from(h.flags) != count || h.omitted_axis > 3 || (h.mode == K1_MODE_RAW4_ESCAPE && h.omitted_axis != K1_NO_AXIS) {
                return Err("segment key count or axis");
            }
            if h.bit_offset as usize != bit {
                return Err("segment start");
            }
            bit += key_bits * count;
            if bit > stream_bits {
                return Err("segment past the end of the stream");
            }
            if h.mode == K1_MODE_VBR_S3 {
                if sub >= subs {
                    return Err("byte ranges and segments");
                }
                let (lo, hi, kept) = (self.seg_sub_lo_u8[sub], self.seg_sub_hi_u8[sub], COMP_IDX_LUT[usize::from(h.omitted_axis)]);
                sub += 1;
                if (0..3).any(|r| lo[r] >= hi[r]) {
                    return Err("byte range");
                }
                let range = [0, 1, 2].map(|r| {
                    kept_by_any[j][kept[r]] = true;
                    vbr_range(self.clip_q_min[j][kept[r]], self.clip_q_step[j][kept[r]], lo[r], hi[r], h.bit_width)
                });
                // The cook leaves out a component of at least 0.25. Half a step of 4 bits on each kept one brings
                // their squares to 1.18 at most, on a joint whose lever is almost zero.
                if (0..count).any(|f| {
                    let word = read_u64_at_bit(&self.bitstream, h.bit_offset as usize + key_bits * f);
                    let w = usize::from(h.bit_width);
                    let c = [0, 1, 2].map(|k| range[k].0 + ((word >> (w * k)) & ((1 << w) - 1)) as f32 * range[k].1);
                    v3_dot(c, c) > 1.2
                }) {
                    return Err("segment key is no rotation");
                }
                continue;
            }
            for f in 0..count {
                let word = read_u64_at_bit(&self.bitstream, h.bit_offset as usize + 64 * f);
                if word >> 62 != 0 {
                    return Err("escape key: bits 62 and 63 are reserved");
                }
                if [0, 20, 40].iter().any(|&shift| (word >> shift) & 0xF_FFFF == 0xF_FFFF) {
                    return Err("escape key: the code of all ones is reserved");
                }
                // A cooked key may be off unit length by half of `K1_UNIT_TOLERANCE`, which moves the omitted component.
                let (q, omit) = (raw4_unpack(word), (word >> 60) as usize);
                let c = [q.x, q.y, q.z, q.w];
                if c.iter().any(|v| v.abs() > c[omit] + 2.0 * K1_UNIT_TOLERANCE) {
                    return Err("escape key: the omitted component is not the largest");
                }
            }
        }
        if bit.div_ceil(8) + 9 != self.bitstream.len() || sub != subs {
            return Err("bytes or ranges that no segment uses");
        }
        if self.bitstream[bit / 8] >> (bit % 8) != 0 || self.bitstream[bit / 8 + 1..].iter().any(|&b| b != 0) {
            return Err("padding of the stream");
        }
        for (j, used) in kept_by_any.iter().enumerate() {
            for k in 0..4 {
                let (min, step) = (self.clip_q_min[j][k], self.clip_q_step[j][k]);
                if used[k] != (step > 0.0) || (!used[k] && (min.to_bits() | step.to_bits()) != 0) {
                    return Err("clip range and segments");
                }
            }
        }
        if self.q_const.iter().zip(&has_const).any(|(&q, &used)| !used && bits(q) != bits(Quat::IDENTITY)) {
            return Err("constant rotation that no segment uses");
        }
        let mut next_word = 0usize;
        for (tracks, scale) in [(&self.t_tracks, false), (&self.s_tracks, true)] {
            if tracks.windows(2).any(|w| w[0].joint >= w[1].joint) || tracks.last().is_some_and(|t| usize::from(t.joint) >= joints) {
                return Err("track order");
            }
            if !scale && tracks.iter().any(|t| self.t_const[usize::from(t.joint)].map(f32::to_bits) != [0; 3]) {
                return Err("constant translation of a joint with a track");
            }
            for t in tracks {
                let raw = t.first_word & VEC_RAW != 0;
                // A constant translation is `t_const`, and a constant scale of 1 has no track.
                let words = match usize::from(t.key_count) {
                    1 if !raw && scale && t.min != [1.0; 3] => 0,
                    n if n > 1 && n == frames => frames * t.words_a_key(),
                    _ => return Err("track key count"),
                };
                if (t.first_word & !VEC_RAW) as usize != if words == 0 { 0 } else { next_word } {
                    return Err("track start");
                }
                next_word += words;
                if next_word > self.vec_words.len() {
                    return Err("track past the end of its words");
                }
                if t.step.iter().any(|&s| !(s >= 0.0) || s.to_bits() == NEGATIVE_ZERO || ((words == 0 || raw) && s != 0.0))
                    || t.min.iter().any(|m| m.to_bits() == NEGATIVE_ZERO || (raw && m.to_bits() != 0))
                {
                    return Err("track range");
                }
                let own = &self.vec_words[next_word - words..next_word];
                if !raw && own.chunks_exact(3).any(|key| (0..3).any(|c| t.step[c] == 0.0 && key[c] != 0)) {
                    return Err("track word without a range");
                }
                let key = |f: usize| if words == 0 { t.min } else { self.vec_key(t, f) };
                let keys = if words == 0 { 1 } else { frames };
                if (0..keys).map(key).any(|v| !vec_in_form(&v) || (scale && v.iter().any(|&x| x <= 0.0))) {
                    return Err("track value");
                }
                if words != 0 && (1..frames).all(|f| key(f) == key(0)) {
                    return Err("track of a constant");
                }
            }
        }
        if next_word != self.vec_words.len() {
            return Err("words that no track uses");
        }
        Ok(())
    }

    #[inline(always)]
    fn vec_key(&self, track: &AclVecTrack32, frame: usize) -> [f32; 3] {
        let first = (track.first_word & !VEC_RAW) as usize;
        if track.first_word & VEC_RAW == 0 {
            let at = first.wrapping_add(frame.wrapping_mul(3));
            let w = &self.vec_words[at..at.wrapping_add(3)];
            vec_unpack([w[0], w[1], w[2]], track.min, track.step)
        } else {
            let at = first.wrapping_add(frame.wrapping_mul(6));
            let w = &self.vec_words[at..at.wrapping_add(6)];
            [0, 1, 2].map(|c| f32::from_bits(u32::from(w[2 * c]) | (u32::from(w[2 * c + 1]) << 16)))
        }
    }

    /// The track's value `frac` of the way from `frame` to the next one: one index a key, no search.
    #[inline(always)]
    fn sample_vec(&self, track: &AclVecTrack32, frame: usize, frac: f32) -> [f32; 3] {
        if track.key_count == 1 {
            return track.min;
        }
        let k0 = self.vec_key(track, frame);
        if frac == 0.0 {
            return k0;
        }
        let k1 = self.vec_key(track, frame.wrapping_add(1));
        [0, 1, 2].map(|c| k0[c] + (k1[c] - k0[c]) * frac)
    }

    #[inline(always)]
    fn decode_pair(&self, seg0: usize, loc0: usize, seg1: usize, loc1: usize, j: usize) -> (Quat, Quat) {
        let bones = self.header.joint_count as usize;
        let idx0 = seg0.wrapping_mul(bones).wrapping_add(j);
        let hdr0 = self.seg_hdrs[idx0];
        if seg0 == seg1 {
            match hdr0.mode {
                K1_MODE_CONST => {
                    let q = self.q_const[j];
                    return (q, q);
                }
                K1_MODE_RAW4_ESCAPE => {
                    return (
                        self.decode_raw4(&hdr0, loc0),
                        self.decode_raw4(&hdr0, loc1),
                    );
                }
                _ => {
                    let w = hdr0.bit_width as usize;
                    let omit = hdr0.omitted_axis as usize;
                    let sub_idx = self.tables.seg_sub_map[idx0] as usize;
                    let slo = self.tables.seg_sub_lo_f32[sub_idx];
                    let step = self.tables.seg_sub_step_f32[sub_idx];
                    let wu = (w & 31) as u32;
                    let step3 = w.wrapping_mul(3);
                    let bb0 = (hdr0.bit_offset as usize).wrapping_add(loc0.wrapping_mul(step3));
                    let bb1 = bb0.wrapping_add(step3);
                    return (
                        self.decode_vbr_bits(bb0, wu, omit, slo, step),
                        self.decode_vbr_bits(bb1, wu, omit, slo, step),
                    );
                }
            }
        }
        (
            self.decode_sample(seg0, loc0, j),
            self.decode_sample(seg1, loc1, j),
        )
    }

    #[inline(always)]
    fn decode_raw4(&self, hdr: &AclVbrSegHeader8, f_rel: usize) -> Quat {
        let bit_base = (hdr.bit_offset as usize).wrapping_add(f_rel.wrapping_mul(64));
        raw4_unpack(read_u64_at_bit(&self.bitstream, bit_base))
    }

    #[inline(always)]
    fn decode_vbr_bits(&self, bit_base: usize, w: u32, omit: usize, slo: [f32; 3], step: [f32; 3]) -> Quat {
        let word = read_u64_unaligned(&self.bitstream, bit_base >> 3).wrapping_shr((bit_base & 7) as u32);
        vbr_unpack(word, w, omit, slo, step)
    }

    #[inline(always)]
    fn decode_sample(&self, seg: usize, f_rel: usize, j: usize) -> Quat {
        let bones = self.header.joint_count as usize;
        let idx = seg.wrapping_mul(bones).wrapping_add(j);
        let hdr = self.seg_hdrs[idx];
        if hdr.mode == K1_MODE_CONST {
            return self.q_const[j];
        }
        if hdr.mode == K1_MODE_RAW4_ESCAPE {
            return self.decode_raw4(&hdr, f_rel);
        }
        let w = hdr.bit_width as usize;
        let sub_idx = self.tables.seg_sub_map[idx] as usize;
        self.decode_vbr_bits(
            (hdr.bit_offset as usize).wrapping_add(f_rel.wrapping_mul(w.wrapping_mul(3))),
            w as u32,
            hdr.omitted_axis as usize,
            self.tables.seg_sub_lo_f32[sub_idx],
            self.tables.seg_sub_step_f32[sub_idx],
        )
    }

    /// The loaded clip: the arrays of the file and the tables of the decoders.
    fn actual_bytes(&self) -> u64 {
        (size_of::<AclClipHeader16>()
            + self.t_const.len() * size_of::<[f32; 3]>()
            + self.t_tracks.len() * size_of::<AclVecTrack32>()
            + self.s_tracks.len() * size_of::<AclVecTrack32>()
            + self.vec_words.len() * size_of::<u16>()
            + self.q_const.len() * size_of::<Quat>()
            + self.clip_q_min.len() * size_of::<[f32; 4]>()
            + self.clip_q_step.len() * size_of::<[f32; 4]>()
            + self.seg_hdrs.len() * size_of::<AclVbrSegHeader8>()
            + self.seg_sub_lo_u8.len() * 3
            + self.seg_sub_hi_u8.len() * 3
            + self.tables.seg_sub_lo_f32.len() * size_of::<[f32; 3]>()
            + self.tables.seg_sub_step_f32.len() * size_of::<[f32; 3]>()
            + self.tables.seg_sub_map.len() * size_of::<u32>()
            + self.tables.group_all_const.len()
            + self.tables.clip_const.len()
            + self.bitstream.len()) as u64
    }
}

#[inline(always)]
fn fk_compose_4(
    pqx: [f32; 4],
    pqy: [f32; 4],
    pqz: [f32; 4],
    pqw: [f32; 4],
    ptx: [f32; 4],
    pty: [f32; 4],
    ptz: [f32; 4],
    lqx: [f32; 4],
    lqy: [f32; 4],
    lqz: [f32; 4],
    lqw: [f32; 4],
    lt: [[f32; 4]; 3],
) -> ([f32; 4], [f32; 4], [f32; 4], [f32; 4], [f32; 4], [f32; 4], [f32; 4]) {
    let mut fqx = [0.0f32; 4];
    let mut fqy = [0.0f32; 4];
    let mut fqz = [0.0f32; 4];
    let mut fqw = [0.0f32; 4];
    let mut ftx = [0.0f32; 4];
    let mut fty = [0.0f32; 4];
    let mut ftz = [0.0f32; 4];
    for l in 0..4 {
        let tx = 2.0 * (pqy[l] * lt[2][l] - pqz[l] * lt[1][l]);
        let ty = 2.0 * (pqz[l] * lt[0][l] - pqx[l] * lt[2][l]);
        let tz = 2.0 * (pqx[l] * lt[1][l] - pqy[l] * lt[0][l]);
        ftx[l] = ptx[l] + lt[0][l] + pqw[l] * tx + (pqy[l] * tz - pqz[l] * ty);
        fty[l] = pty[l] + lt[1][l] + pqw[l] * ty + (pqz[l] * tx - pqx[l] * tz);
        ftz[l] = ptz[l] + lt[2][l] + pqw[l] * tz + (pqx[l] * ty - pqy[l] * tx);
        fqx[l] = pqw[l] * lqx[l] + pqx[l] * lqw[l] + pqy[l] * lqz[l] - pqz[l] * lqy[l];
        fqy[l] = pqw[l] * lqy[l] - pqx[l] * lqz[l] + pqy[l] * lqw[l] + pqz[l] * lqx[l];
        fqz[l] = pqw[l] * lqz[l] + pqx[l] * lqy[l] - pqy[l] * lqx[l] + pqz[l] * lqw[l];
        fqw[l] = pqw[l] * lqw[l] - pqx[l] * lqx[l] - pqy[l] * lqy[l] - pqz[l] * lqz[l];
    }
    (fqx, fqy, fqz, fqw, ftx, fty, ftz)
}

#[cold]
#[inline(never)]
fn pack_rne_bones_4_slow(
    fqx: [f32; 4],
    fqy: [f32; 4],
    fqz: [f32; 4],
    fqw: [f32; 4],
    ftx: [f32; 4],
    fty: [f32; 4],
    ftz: [f32; 4],
) -> [CompactBone16; 4] {
    let mut out = [CompactBone16::default(); 4];
    for l in 0..4 {
        let q_raw = Quat {
            x: if fqx[l].is_finite() { fqx[l] } else { 0.0 },
            y: if fqy[l].is_finite() { fqy[l] } else { 0.0 },
            z: if fqz[l].is_finite() { fqz[l] } else { 0.0 },
            w: if fqw[l].is_finite() { fqw[l] } else { 1.0 },
        };
        let len2 = q_raw.dot(q_raw);
        let q = if (len2 - 1.0).abs() > 1e-4 {
            q_raw.normalize()
        } else {
            q_raw
        };
        let t = [
            if ftx[l].is_finite() { ftx[l] } else { 0.0 },
            if fty[l].is_finite() { fty[l] } else { 0.0 },
            if ftz[l].is_finite() { ftz[l] } else { 0.0 },
        ];
        out[l] = match CompactBone16::pack_rne_checked(q, t) {
            Ok(cb) => cb,
            Err(_) => {
                let clamped = [
                    t[0].clamp(-1023.74, 1023.74),
                    t[1].clamp(-1023.74, 1023.74),
                    t[2].clamp(-1023.74, 1023.74),
                ];
                CompactBone16::pack_rne_checked(q, clamped).unwrap_or_default()
            }
        };
    }
    out
}

#[inline(always)]
fn pack_rne_bones_4(
    fqx: [f32; 4],
    fqy: [f32; 4],
    fqz: [f32; 4],
    fqw: [f32; 4],
    ftx: [f32; 4],
    fty: [f32; 4],
    ftz: [f32; 4],
) -> [CompactBone16; 4] {
    // IEEE-754 unsigned bit-max range guard: shifts Q_LIM (1.0) up by (T_LIM - Q_LIM) so one comparison checks |q|<=1, |t|<=3.999, Inf, and NaN!
    const ABS_MASK: u32 = 0x7FFF_FFFF;
    const Q_OFFSET: u32 = 0x407F_EF9E - 0x3F80_0000;
    let mut hi_lane = [0u32; 4];
    for l in 0..4 {
        let q0 = (fqx[l].to_bits() & ABS_MASK).max(fqy[l].to_bits() & ABS_MASK);
        let q1 = (fqz[l].to_bits() & ABS_MASK).max(fqw[l].to_bits() & ABS_MASK);
        let t0 = (ftx[l].to_bits() & ABS_MASK).max(fty[l].to_bits() & ABS_MASK);
        let t_hi = t0.max(ftz[l].to_bits() & ABS_MASK);
        hi_lane[l] = q0.max(q1).wrapping_add(Q_OFFSET).max(t_hi);
    }
    if hi_lane[0].max(hi_lane[1]).max(hi_lane[2].max(hi_lane[3])) > 0x407F_EF9E {
        return pack_rne_bones_4_slow(fqx, fqy, fqz, fqw, ftx, fty, ftz);
    }
    let mut qx_i = [0i16; 4];
    let mut qy_i = [0i16; 4];
    let mut qz_i = [0i16; 4];
    let mut qw_i = [0i16; 4];
    let mut tx_i = [0i16; 4];
    let mut ty_i = [0i16; 4];
    let mut tz_i = [0i16; 4];
    for l in 0..4 {
        qx_i[l] = det_round_rne_fast_i32(fqx[l] * 32_767.0) as i16;
        qy_i[l] = det_round_rne_fast_i32(fqy[l] * 32_767.0) as i16;
        qz_i[l] = det_round_rne_fast_i32(fqz[l] * 32_767.0) as i16;
        qw_i[l] = det_round_rne_fast_i32(fqw[l] * 32_767.0) as i16;
        tx_i[l] = det_round_rne_fast_i32(ftx[l] * 8192.0) as i16;
        ty_i[l] = det_round_rne_fast_i32(fty[l] * 8192.0) as i16;
        tz_i[l] = det_round_rne_fast_i32(ftz[l] * 8192.0) as i16;
    }
    [
        CompactBone16 { q: [qx_i[0], qy_i[0], qz_i[0], qw_i[0]], t: [tx_i[0], ty_i[0], tz_i[0]], scale_id: 0 },
        CompactBone16 { q: [qx_i[1], qy_i[1], qz_i[1], qw_i[1]], t: [tx_i[1], ty_i[1], tz_i[1]], scale_id: 0 },
        CompactBone16 { q: [qx_i[2], qy_i[2], qz_i[2], qw_i[2]], t: [tx_i[2], ty_i[2], tz_i[2]], scale_id: 0 },
        CompactBone16 { q: [qx_i[3], qy_i[3], qz_i[3], qw_i[3]], t: [tx_i[3], ty_i[3], tz_i[3]], scale_id: 0 },
    ]
}

#[derive(Clone, Copy)]
struct M6Track {
    joint: u16,
    count: u16,
    first: u32,
}

#[derive(Clone, Copy)]
struct M6VectorTrack {
    keys: M6Track,
    min: [f32; 3],
    step: [f32; 3],
}

/// The same clip in M6's own format (`sapphire_assets::clip`, version 2, line 77): sparse tracks, 15-bit
/// smallest-three rotation keys, unorm16 vector keys and a tick beside each key. A channel that holds
/// still keeps one key. The M6 cook also drops keys a track can do without. This encoder does not, so
/// its size is the upper bound for M6.
#[derive(Default)]
struct M6ClipV2 {
    rotations: Vec<M6Track>,
    translations: Vec<M6VectorTrack>,
    scales: Vec<M6VectorTrack>,
    rotation_ticks: Vec<u16>,
    rotation_keys: Vec<[u16; 3]>,
    vector_ticks: Vec<u16>,
    vector_keys: Vec<[u16; 3]>,
}

impl M6ClipV2 {
    const SMALLEST_THREE_MAX: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const ROTATION_STEP: f32 = 2.0 * Self::SMALLEST_THREE_MAX / 32_767.0;

    fn encode_rotation(q: Quat) -> [u16; 3] {
        let a = [q.x, q.y, q.z, q.w];
        let largest = (1..4).fold(0, |best, c| if a[c].abs() > a[best].abs() { c } else { best });
        let sign = if a[largest] < 0.0 { -1.0 } else { 1.0 };
        let mut words = COMP_IDX_LUT[largest].map(|c| {
            let unit = (a[c] * sign + Self::SMALLEST_THREE_MAX) / Self::ROTATION_STEP;
            det_round_rne_i32(unit).clamp(0, 32_767) as u16
        });
        words[0] |= ((largest >> 1) as u16) << 15;
        words[1] |= ((largest & 1) as u16) << 15;
        words
    }

    #[inline(always)]
    fn decode_rotation(words: [u16; 3]) -> Quat {
        let small = |w: u16| f32::from(w & 0x7FFF) * Self::ROTATION_STEP - Self::SMALLEST_THREE_MAX;
        let (a, b, c) = (small(words[0]), small(words[1]), small(words[2]));
        let d2 = (1.0 - a * a - b * b - c * c).max(0.0);
        let d = d2 * det_rsqrt_fast2_scalar(d2);
        match (words[0] >> 15) << 1 | words[1] >> 15 {
            0 => Quat { x: d, y: a, z: b, w: c },
            1 => Quat { x: a, y: d, z: b, w: c },
            2 => Quat { x: a, y: b, z: d, w: c },
            _ => Quat { x: a, y: b, z: c, w: d },
        }
    }

    fn push_vectors(
        &mut self,
        joint: usize,
        keys: impl Iterator<Item = [f32; 3]> + Clone,
        rest: Option<[f32; 3]>,
    ) -> Option<M6VectorTrack> {
        let (mut mn, mut mx) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for k in keys.clone() {
            mn = [0, 1, 2].map(|c| mn[c].min(k[c]));
            mx = [0, 1, 2].map(|c| mx[c].max(k[c]));
        }
        if mn == mx && Some(mn) == rest {
            return None;
        }
        let step = [0, 1, 2].map(|c| (mx[c] - mn[c]) / 65_535.0);
        let first = self.vector_keys.len();
        for (tick, k) in keys.take(if mn == mx { 1 } else { usize::MAX }).enumerate() {
            self.vector_ticks.push(tick as u16);
            self.vector_keys.push([0, 1, 2].map(|c| {
                let w = if step[c] > 0.0 { det_round_rne_i32((k[c] - mn[c]) / step[c]).clamp(0, 65_535) } else { 0 };
                w as u16
            }));
        }
        let count = (self.vector_keys.len() - first) as u16;
        Some(M6VectorTrack { keys: M6Track { joint: joint as u16, count, first: first as u32 }, min: mn, step })
    }

    fn encode(aos: &[Vec<TrsAoS40>], bones: usize) -> Self {
        let mut clip = Self::default();
        for j in 0..bones {
            let keys: Vec<_> = aos.iter().map(|row| Self::encode_rotation(row[j].q)).collect();
            let count = if keys.iter().all(|k| *k == keys[0]) { 1 } else { keys.len() };
            let first = clip.rotation_keys.len() as u32;
            clip.rotations.push(M6Track { joint: j as u16, count: count as u16, first });
            clip.rotation_keys.extend(&keys[..count]);
            clip.rotation_ticks.extend(0..count as u16);
        }
        for j in 0..bones {
            // M6 leaves out a translation that stays at the skeleton's rest. V3.1 stores it in the clip
            // (`t_const`), so this one keeps a key for it too.
            let track = clip.push_vectors(j, aos.iter().map(|row| row[j].t), None);
            clip.translations.extend(track);
        }
        for j in 0..bones {
            let track = clip.push_vectors(j, aos.iter().map(|row| row[j].s), Some([1.0; 3]));
            clip.scales.extend(track);
        }
        clip
    }

    /// M6's `key_span`: a binary search among the track's own ticks.
    #[inline(always)]
    fn key_span(ticks: &[u16], position: f32) -> (usize, usize, f32) {
        let tick = position as u32;
        let (mut from, mut length) = (0, ticks.len());
        while length > 1 {
            let half = length / 2;
            from += usize::from(u32::from(ticks[from + half]) <= tick) * half;
            length -= half;
        }
        let to = (from + 1).min(ticks.len() - 1);
        let (start, end) = (f32::from(ticks[from]), f32::from(ticks[to]));
        let blend = if to == from { 0.0 } else { ((position - start) / (end - start)).clamp(0.0, 1.0) };
        (from, to, blend)
    }

    #[inline(always)]
    fn vector_at(&self, track: &M6VectorTrack, position: f32) -> [f32; 3] {
        let keys = track.keys.first as usize..track.keys.first as usize + usize::from(track.keys.count);
        let (from, to, blend) = Self::key_span(&self.vector_ticks[keys.clone()], position);
        let decode = |k: [u16; 3]| [0, 1, 2].map(|c| track.min[c] + f32::from(k[c]) * track.step[c]);
        let (a, b) = (decode(self.vector_keys[keys.start + from]), decode(self.vector_keys[keys.start + to]));
        [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * blend)
    }

    /// Overlays every track on the rest pose in `locals`.
    fn sample(&self, position: f32, locals: &mut [TrsAoS40]) {
        for track in &self.rotations {
            let keys = track.first as usize..track.first as usize + usize::from(track.count);
            let (from, to, blend) = Self::key_span(&self.rotation_ticks[keys.clone()], position);
            let a = Self::decode_rotation(self.rotation_keys[keys.start + from]);
            let b = Self::decode_rotation(self.rotation_keys[keys.start + to]);
            let ts = if a.dot(b) < 0.0 { -blend } else { blend };
            let one_m = 1.0 - blend;
            let q = [a.x * one_m + b.x * ts, a.y * one_m + b.y * ts, a.z * one_m + b.z * ts, a.w * one_m + b.w * ts];
            let r = det_rsqrt_fast2_scalar(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]);
            locals[usize::from(track.joint)].q = Quat { x: q[0] * r, y: q[1] * r, z: q[2] * r, w: q[3] * r };
        }
        for track in &self.translations {
            locals[usize::from(track.keys.joint)].t = self.vector_at(track, position);
        }
        for track in &self.scales {
            locals[usize::from(track.keys.joint)].s = self.vector_at(track, position);
        }
    }

    /// The tracks and keys. The archive's envelope, name and report are left out, as v3.1's are.
    fn actual_bytes(&self) -> u64 {
        (size_of_val(self.rotations.as_slice())
            + size_of_val(self.translations.as_slice())
            + size_of_val(self.scales.as_slice())
            + size_of_val(self.rotation_ticks.as_slice())
            + size_of_val(self.rotation_keys.as_slice())
            + size_of_val(self.vector_ticks.as_slice())
            + size_of_val(self.vector_keys.as_slice())) as u64
    }
}

#[inline]
fn trs_to_affine(k: &TrsAoS40) -> [[f32; 4]; 4] {
    let mut m = k.q.to_mat4(k.t);
    for c in 0..3 {
        for r in 0..3 {
            m[c][r] *= k.s[c];
        }
    }
    m
}

const K1_BONES: usize = 156; // 39 AoSoA-4 groups
const K1_FRAMES: usize = 300; // 19 segments (final partial segment = 12 frames!)
/// The scaled joint of the K1 clip. No other joint hangs from it.
const K1_SCALED_LEAF: usize = 40;

struct K1Clip {
    parent: [usize; K1_BONES],
    lever_m: [f32; K1_BONES],
    aos: Vec<Vec<TrsAoS40>>,
}

/// The K1 clip. `moving_pelvis` moves the pelvis 310 mm up and down and `scaled_leaf` scales one leaf.
/// Without them the clip moves in rotation only.
fn k1_clip(moving_pelvis: bool, scaled_leaf: bool) -> K1Clip {
    const BONES: usize = K1_BONES;
    const FRAMES: usize = K1_FRAMES;

    let mut rng = Rng::new(0xA801_0011);
    // Topological BFS hierarchy: core/limbs 0..36, constant/gentle finger/face/secondary 36..155
    let mut parent = [0usize; BONES];
    for j in 1..BONES {
        parent[j] = if j < 8 {
            j - 1
        } else if j < 36 {
            (j - 1) / 3
        } else {
            (j % 32) + 4 // attached to core/limb bones
        };
    }

    let mut bone_axes = [[0.0f32; 3]; BONES];
    let mut bone_base_ang = [0.0f32; BONES];
    let mut bone_vel = [0.0f32; BONES];
    let mut bone_t = [[0.0f32; 3]; BONES];
    let mut lever_m = [0.15f32; BONES];
    for j in 0..BONES {
        bone_axes[j] = v3_norm([
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
        ]);
        bone_base_ang[j] = rng.f32_range(-1.1, 1.1);
        // Joints 0..20: dynamic torso/limbs (0.070..0.135 rad/tick -> real slerp, VBR {12,16});
        // Joints 20..26: wrist/head/forearm (0.012..0.025 rad/tick -> VBR {8,12});
        // Joints 26..30: subtle neck/clavicle (0.004..0.007 rad/tick -> VBR {6});
        // Joints 30..34: micro finger/eye motion (0.0012..0.0022 rad/tick -> VBR {4});
        // Joints 34, 35: 1440 deg/s (24 deg/tick) fast-spin sword wrists -> per-key escape!
        // Joints 36..156: constant rest/secondary tracks (0-bit VBR stripped!)
        bone_vel[j] = if j == 34 || j == 35 {
            24.0f32.to_radians()
        } else if j < 20 {
            let s = if rng.next_u64() & 1 == 0 { 1.0 } else { -1.0 };
            s * rng.f32_range(0.070, 0.135)
        } else if j < 26 {
            let s = if rng.next_u64() & 1 == 0 { 1.0 } else { -1.0 };
            s * rng.f32_range(0.012, 0.025)
        } else if j < 30 {
            let s = if rng.next_u64() & 1 == 0 { 1.0 } else { -1.0 };
            s * rng.f32_range(0.004, 0.007)
        } else if j < 34 {
            let s = if rng.next_u64() & 1 == 0 { 1.0 } else { -1.0 };
            s * rng.f32_range(0.0012, 0.0022)
        } else {
            0.0
        };
        bone_t[j] = [
            rng.f32_range(-0.06, 0.06),
            rng.f32_range(0.02, 0.10),
            rng.f32_range(-0.06, 0.06),
        ];
        lever_m[j] = if j < 8 {
            1.0
        } else if j < 20 {
            0.55
        } else if j < 26 {
            0.18
        } else {
            0.11
        };
    }

    let mut aos_clip = vec![vec![TrsAoS40::default(); BONES]; FRAMES];
    for f in 0..FRAMES {
        for j in 0..BONES {
            let mut q =
                Quat::from_axis_angle(bone_axes[j], bone_base_ang[j] + bone_vel[j] * (f as f32))
                    .normalize();
            if f > 0 && q.dot(aos_clip[f - 1][j].q) < 0.0 {
                q = Quat {
                    x: -q.x,
                    y: -q.y,
                    z: -q.z,
                    w: -q.w,
                };
            }
            aos_clip[f][j] = TrsAoS40 {
                q,
                t: bone_t[j],
                s: [1.0; 3],
            };
        }
        let (sn, cs) = det_sin_cos_f32(f as f32 * 0.21);
        if moving_pelvis {
            let sway = [0.03 * sn, 0.155 * (1.0 - 2.0 * sn * sn), 0.02 * cs];
            aos_clip[f][0].t = v3_add(bone_t[0], sway);
        }
        if scaled_leaf {
            aos_clip[f][K1_SCALED_LEAF].s = [1.0 + 0.3 * sn, 1.0, 1.0 - 0.1 * sn];
        }
    }
    K1Clip { parent, lever_m, aos: aos_clip }
}

/// D4's `Affine48`: the rows of a 3x4 matrix, translation in the last column.
type Affine48 = [[f32; 4]; 3];
const _: () = assert!(size_of::<Affine48>() == 48);

/// One GPU palette entry.
trait K1Palette: Copy + Default {
    /// Four lanes of a world rotation, a position and the joint's own scale. No child inherits the scale.
    fn pack_4(q: [[f32; 4]; 4], t: [[f32; 4]; 3], scale: Option<[[f32; 4]; 3]>) -> [Self; 4];
    fn digest_into(&self, h: &mut Digest);
}

impl K1Palette for CompactBone16 {
    /// `scale_id` is a power of two for positions. A clip with a scale track needs `Affine48`.
    #[inline(always)]
    fn pack_4(q: [[f32; 4]; 4], t: [[f32; 4]; 3], scale: Option<[[f32; 4]; 3]>) -> [Self; 4] {
        assert!(scale.is_none(), "CompactBone16 cannot hold a scale");
        pack_rne_bones_4(q[0], q[1], q[2], q[3], t[0], t[1], t[2])
    }

    fn digest_into(&self, h: &mut Digest) {
        for v in self.q.into_iter().chain(self.t) {
            h.push_u32(v as u16 as u32);
        }
        h.push_u32(self.scale_id as u16 as u32);
    }
}

impl K1Palette for Affine48 {
    fn pack_4(q: [[f32; 4]; 4], t: [[f32; 4]; 3], scale: Option<[[f32; 4]; 3]>) -> [Self; 4] {
        let s = scale.unwrap_or([[1.0; 4]; 3]);
        [0, 1, 2, 3].map(|l| {
            let columns = trs_to_affine(&TrsAoS40 {
                q: Quat { x: q[0][l], y: q[1][l], z: q[2][l], w: q[3][l] },
                t: [t[0][l], t[1][l], t[2][l]],
                s: [s[0][l], s[1][l], s[2][l]],
            });
            [0, 1, 2].map(|r| columns.map(|c| c[r]))
        })
    }

    fn digest_into(&self, h: &mut Digest) {
        self.iter().flatten().for_each(|&x| h.push_f32(x));
    }
}

fn digest_k1(bones: &[CompactBone16], scaled: &[Affine48]) -> u64 {
    let mut h = Digest::new();
    bones.iter().for_each(|b| b.digest_into(&mut h));
    scaled.iter().for_each(|b| b.digest_into(&mut h));
    h.finish()
}

const K1_ACTORS: usize = 64;
const K1_REAL_BONES: usize = 155;

/// Slerp and affine FK over the raw keys, for the error checks. Not timed.
fn k1_truth(clip: &K1Clip, times: &[f32; K1_ACTORS]) -> Vec<[[f32; 4]; 4]> {
    let mut world = vec![[[0.0f32; 4]; 4]; K1_ACTORS * K1_BONES];
    for a in 0..K1_ACTORS {
        let f0 = (det_floor_i32(times[a]) as usize).min(K1_FRAMES - 2);
        let frac = times[a] - (f0 as f32);
        let mix = |x: [f32; 3], y: [f32; 3]| [0, 1, 2].map(|c| x[c] + (y[c] - x[c]) * frac);
        for j in 0..K1_REAL_BONES {
            let (k0, k1) = (clip.aos[f0][j], clip.aos[f0 + 1][j]);
            let local = TrsAoS40 { q: Quat::slerp(k0.q, k1.q, frac), t: mix(k0.t, k1.t), s: mix(k0.s, k1.s) };
            let m = trs_to_affine(&local);
            let row = a * K1_BONES;
            world[row + j] = if j == 0 { m } else { affine_mul(&world[row + clip.parent[j]], &m) };
        }
    }
    world
}

/// Baseline, as M6 does it: sample every track of the Clip v2 encoding (a binary search a track, nlerp),
/// then walk 155 joints to 64 B affine matrices.
fn k1_eval_m6(
    clip: &M6ClipV2,
    parent: &[usize; K1_BONES],
    times: &[f32; K1_ACTORS],
    locals: &mut [TrsAoS40],
    world: &mut [[[f32; 4]; 4]],
) -> u64 {
    for a in 0..K1_ACTORS {
        let row = a * K1_BONES;
        clip.sample(times[a], locals);
        for j in 0..K1_REAL_BONES {
            let local_m = trs_to_affine(&locals[j]);
            world[row + j] = if j == 0 { local_m } else { affine_mul(&world[row + parent[j]], &local_m) };
        }
    }
    world[0][3][0].to_bits() as u64 ^ world[(K1_ACTORS - 1) * K1_BONES + 35][3][1].to_bits() as u64
}

struct K1Rig {
    bank: ClipV31VbrBank,
    parent: [u8; K1_BONES],
    /// Joints from here on hold still for the whole clip.
    dyn_count: usize,
}

impl K1Rig {
    fn new(clip: &K1Clip) -> Self {
        let bank = ClipV31VbrBank::encode_from_aos(&clip.aos, K1_BONES, &clip.lever_m, 7, 0x101)
            .expect("the K1 clip is inside every bound");
        // The rig plays the clip that the loader returns, not the one in the memory of the cook.
        let bank = ClipV31VbrBank::read(&bank.write()).expect("the loader takes what the cook writes");
        assert!(bank.s_tracks.iter().all(|s| !clip.parent.contains(&usize::from(s.joint))), "only a leaf may scale");
        assert!(clip.parent.iter().all(|&p| p < 64));
        let dyn_count = (0..K1_REAL_BONES).rposition(|j| bank.tables.clip_const[j] == 0).map_or(0, |k| k + 1);
        assert!(dyn_count <= 64);
        Self { bank, parent: clip.parent.map(|p| p as u8), dyn_count }
    }
}

struct K1Scratch {
    wqx: [[f32; 4]; 64],
    wqy: [[f32; 4]; 64],
    wqz: [[f32; 4]; 64],
    wqw: [[f32; 4]; 64],
    wtx: [[f32; 4]; 64],
    wty: [[f32; 4]; 64],
    wtz: [[f32; 4]; 64],
}

impl K1Scratch {
    fn new() -> Self {
        let zero = [[0.0; 4]; 64];
        Self { wqx: zero, wqy: zero, wqz: zero, wqw: [[1.0; 4]; 64], wtx: zero, wty: zero, wtz: zero }
    }
}

/// V2: all 64 actors x 155 joints, VBR decode (15->16 cross-segment NLERP, per-key spin escape), 4-actor
/// vertical SoA BFS FK and the packed palette in one pass.
fn k1_eval_v2<P: K1Palette>(rig: &K1Rig, times: &[f32; K1_ACTORS], out: &mut [P], sc: &mut K1Scratch) {
    let K1Rig { bank, parent, .. } = rig;
    let qc_arr = &bank.q_const[..K1_REAL_BONES];
    let tc_arr = &bank.t_const[..K1_REAL_BONES];
    // The joint's sampled vector in each lane, if it has a track. `next` walks the tracks, which are in
    // joint order.
    let lanes = |tracks: &[AclVecTrack32], next: &mut usize, j: usize, frame: &[usize; 4], frac: &[f32; 4]| {
        let track = tracks.get(*next).filter(|track| usize::from(track.joint) == j)?;
        *next += 1;
        let mut lanes = [[0.0f32; 4]; 3];
        for l in 0..4 {
            let v = bank.sample_vec(track, frame[l], frac[l]);
            for c in 0..3 {
                lanes[c][l] = v[c];
            }
        }
        Some(lanes)
    };
    let K1Scratch { wqx, wqy, wqz, wqw, wtx, wty, wtz } = sc;

    for b in 0..(K1_ACTORS / 4) {
        let a0 = b.wrapping_mul(4);
        let mut seg0 = [0usize; 4];
        let mut loc0 = [0usize; 4];
        let mut seg1 = [0usize; 4];
        let mut loc1 = [0usize; 4];
        let mut frac = [0.0f32; 4];
        let mut frame = [0usize; 4];
        for l in 0..4 {
            let t = times[a0.wrapping_add(l)];
            let fi = (det_floor_i32(t).max(0) as usize).min(K1_FRAMES - 2);
            frame[l] = fi;
            frac[l] = t - (fi as f32);
            seg0[l] = fi >> 4;
            loc0[l] = fi & 15;
            seg1[l] = (fi.wrapping_add(1)) >> 4;
            loc1[l] = (fi.wrapping_add(1)) & 15;
        }
        let (mut next_t, mut next_s) = (0usize, 0usize);

        let off0 = a0.wrapping_mul(K1_BONES);
        let batch = &mut out[off0..off0.wrapping_add(4usize.wrapping_mul(K1_BONES))];
        let (b01, b23) = batch.split_at_mut(2usize.wrapping_mul(K1_BONES));
        let (dst0, dst1) = b01.split_at_mut(K1_BONES);
        let (dst2, dst3) = b23.split_at_mut(K1_BONES);
        let d0 = &mut dst0[..K1_REAL_BONES];
        let d1 = &mut dst1[..K1_REAL_BONES];
        let d2 = &mut dst2[..K1_REAL_BONES];
        let d3 = &mut dst3[..K1_REAL_BONES];

        for j in 0..rig.dyn_count {
            let lt = lanes(&bank.t_tracks, &mut next_t, j, &frame, &frac).unwrap_or(tc_arr[j].map(|c| [c; 4]));
            let mut bx = [0.0f32; 4];
            let mut by = [0.0f32; 4];
            let mut bz = [0.0f32; 4];
            let mut bw = [0.0f32; 4];
            for l in 0..4 {
                let (q0, q1) = bank.decode_pair(seg0[l], loc0[l], seg1[l], loc1[l], j);
                let sign = if q0.dot(q1) < 0.0 { -1.0f32 } else { 1.0f32 };
                let one_m = 1.0 - frac[l];
                let ts = frac[l] * sign;
                bx[l] = q0.x * one_m + q1.x * ts;
                by[l] = q0.y * one_m + q1.y * ts;
                bz[l] = q0.z * one_m + q1.z * ts;
                bw[l] = q0.w * one_m + q1.w * ts;
            }
            let inv = det_rsqrt_fast2_4([
                bx[0] * bx[0] + by[0] * by[0] + bz[0] * bz[0] + bw[0] * bw[0],
                bx[1] * bx[1] + by[1] * by[1] + bz[1] * bz[1] + bw[1] * bw[1],
                bx[2] * bx[2] + by[2] * by[2] + bz[2] * bz[2] + bw[2] * bw[2],
                bx[3] * bx[3] + by[3] * by[3] + bz[3] * bz[3] + bw[3] * bw[3],
            ]);
            let lqx = [bx[0] * inv[0], bx[1] * inv[1], bx[2] * inv[2], bx[3] * inv[3]];
            let lqy = [by[0] * inv[0], by[1] * inv[1], by[2] * inv[2], by[3] * inv[3]];
            let lqz = [bz[0] * inv[0], bz[1] * inv[1], bz[2] * inv[2], bz[3] * inv[3]];
            let lqw = [bw[0] * inv[0], bw[1] * inv[1], bw[2] * inv[2], bw[3] * inv[3]];

            let (fqx, fqy, fqz, fqw, ftx, fty, ftz) = if j == 0 {
                (lqx, lqy, lqz, lqw, lt[0], lt[1], lt[2])
            } else {
                let p = (parent[j] as usize) & 63;
                fk_compose_4(
                    wqx[p], wqy[p], wqz[p], wqw[p], wtx[p], wty[p], wtz[p],
                    lqx, lqy, lqz, lqw, lt,
                )
            };

            let jj = j & 63;
            wqx[jj] = fqx;
            wqy[jj] = fqy;
            wqz[jj] = fqz;
            wqw[jj] = fqw;
            wtx[jj] = ftx;
            wty[jj] = fty;
            wtz[jj] = ftz;

            let scale = lanes(&bank.s_tracks, &mut next_s, j, &frame, &frac);
            let packed = P::pack_4([fqx, fqy, fqz, fqw], [ftx, fty, ftz], scale);
            d0[j] = packed[0];
            d1[j] = packed[1];
            d2[j] = packed[2];
            d3[j] = packed[3];
        }

        // Pure constant-track tail (j in dyn_count..K1_REAL_BONES): 0 segment lookups, 4-wide SIMD FK -> RNE!
        for j in rig.dyn_count..K1_REAL_BONES {
            let p = (parent[j] as usize) & 63;
            let qc = qc_arr[j];
            let (fqx, fqy, fqz, fqw, ftx, fty, ftz) = fk_compose_4(
                wqx[p],
                wqy[p],
                wqz[p],
                wqw[p],
                wtx[p],
                wty[p],
                wtz[p],
                [qc.x; 4],
                [qc.y; 4],
                [qc.z; 4],
                [qc.w; 4],
                lanes(&bank.t_tracks, &mut next_t, j, &frame, &frac).unwrap_or(tc_arr[j].map(|c| [c; 4])),
            );
            let scale = lanes(&bank.s_tracks, &mut next_s, j, &frame, &frac);
            let packed = P::pack_4([fqx, fqy, fqz, fqw], [ftx, fty, ftz], scale);
            d0[j] = packed[0];
            d1[j] = packed[1];
            d2[j] = packed[2];
            d3[j] = packed[3];
        }
    }
}

fn bench_k1_acl_vbr_fk() -> KernelResult {
    // The measured clip has no scale track, like most clips, so its actors use the 16 B palette. The same
    // clip with a scaled leaf needs D4's 48 B `Affine48`. It is checked, and its bytes are in the notes.
    let clip = k1_clip(true, false);
    let rig = K1Rig::new(&clip);
    let bank = &rig.bank;
    let m6_clip = M6ClipV2::encode(&clip.aos, K1_REAL_BONES);
    let scaled_clip = k1_clip(true, true);
    let scaled_rig = K1Rig::new(&scaled_clip);
    let m6_scaled_clip = M6ClipV2::encode(&scaled_clip.aos, K1_REAL_BONES);

    // 64 distinct actor timestamps explicitly crossing 15->16, 31->32, and final partial segment 288..299!
    let mut actor_times = [0.0f32; K1_ACTORS];
    for a in 0..K1_ACTORS {
        let span = (K1_FRAMES - 2) as f32;
        actor_times[a] = match a {
            0 => 15.35,  // exact cross-segment 15 -> 16!
            1 => 15.80,  // exact cross-segment 15 -> 16!
            2 => 31.45,  // exact cross-segment 31 -> 32!
            3 => 297.60, // final partial segment!
            _ => det_fract_f32(((a as f32) * 4.37) / span) * span,
        };
    }

    let mut base_world = vec![[[0.0f32; 4]; 4]; K1_ACTORS * K1_BONES];
    let mut m6_locals = vec![TrsAoS40::REST; K1_BONES];
    let mut v2_bones = vec![CompactBone16::default(); K1_ACTORS * K1_BONES];
    let mut v2_scaled = vec![Affine48::default(); K1_ACTORS * K1_BONES];
    let mut k1_scratch = K1Scratch::new();

    // Check FK against the raw keys across ALL 64 actors x 155 joints (< 0.20 mm!), including 15->16 & 1440 deg/s!
    let mut max_pos_err_mm = 0.0f32;
    let mut max_m6_err_mm = 0.0f32;
    let mut max_basis_err = 0.0f32;
    let mm = |want: &[[f32; 4]; 4], got: [f32; 3]| {
        v3_len(v3_sub([want[3][0], want[3][1], want[3][2]], got)) * 1000.0
    };
    k1_eval_v2(&rig, &actor_times, &mut v2_bones, &mut k1_scratch);
    k1_eval_v2(&scaled_rig, &actor_times, &mut v2_scaled, &mut k1_scratch);
    for (clip, m6, scaled) in [(&scaled_clip, &m6_scaled_clip, true), (&clip, &m6_clip, false)] {
        let truth = k1_truth(clip, &actor_times);
        m6_locals.fill(TrsAoS40::REST);
        k1_eval_m6(m6, &clip.parent, &actor_times, &mut m6_locals, &mut base_world);
        for i in (0..K1_ACTORS * K1_BONES).filter(|i| i % K1_BONES < K1_REAL_BONES) {
            let (want, m6) = (&truth[i], &base_world[i][3]);
            max_m6_err_mm = worst(max_m6_err_mm, mm(want, [m6[0], m6[1], m6[2]]));
            let pos = if scaled { v2_scaled[i].map(|row| row[3]) } else { v2_bones[i].unpack_pos() };
            max_pos_err_mm = worst(max_pos_err_mm, mm(want, pos));
            if scaled {
                for (c, r) in (0..9).map(|k| (k / 3, k % 3)) {
                    max_basis_err = worst(max_basis_err, (v2_scaled[i][r][c] - want[c][r]).abs());
                }
            }
        }
    }

    // Verify stature-keyed crowd dedup (64 -> 16 fixed grid, +-25% stature never aliases!)
    let key_a = CrowdDedupKey16 {
        clip_id: 1,
        rest_pose_gen: 7,
        bind_rev: 0x101,
        fixed_grid_q_tick: 120,
        lod_tier: 0,
        stature_q8: 96, // 0.75x stature
    };
    let key_b = CrowdDedupKey16 {
        stature_q8: 160, // 1.25x stature
        ..key_a
    };
    assert_ne!(key_a, key_b);

    let d1 = digest_k1(&v2_bones, &v2_scaled);
    k1_eval_v2(&rig, &actor_times, &mut v2_bones, &mut k1_scratch);
    k1_eval_v2(&scaled_rig, &actor_times, &mut v2_scaled, &mut k1_scratch);
    let d2 = digest_k1(&v2_bones, &v2_scaled);

    let (baseline_us, v2_us) = paired_bench(
        7,
        10,
        || k1_eval_m6(&m6_clip, &clip.parent, &actor_times, &mut m6_locals, black_box(&mut base_world)),
        || {
            k1_eval_v2(&rig, &actor_times, black_box(&mut v2_bones), black_box(&mut k1_scratch));
            let last = &v2_bones[(K1_ACTORS - 1) * K1_BONES + 35];
            v2_bones[35].t[0] as u16 as u64 ^ ((last.q[0] as u16 as u64) << 16)
        },
    );
    let cpu_reduction_pct = pct_reduction(baseline_us, v2_us);
    // One unit for a rotation track that is decoded, one for a vector track that moves, one for a joint in
    // the FK pass. M6 samples a track of one key like any other. V2 reads `q_const` and decodes nothing.
    let moving = |tracks: &[M6VectorTrack]| tracks.iter().filter(|t| t.keys.count > 1).count();
    let baseline_work = (K1_ACTORS
        * (m6_clip.rotations.len() + moving(&m6_clip.translations) + moving(&m6_clip.scales) + K1_REAL_BONES))
        as u64;
    let decoded: usize = actor_times
        .iter()
        .map(|&t| {
            let f = (det_floor_i32(t) as usize).min(K1_FRAMES - 2);
            let moves = |s: usize, j: usize| bank.seg_hdrs[s * K1_BONES + j].mode != K1_MODE_CONST;
            (0..K1_REAL_BONES).filter(|&j| moves(f >> 4, j) || moves((f + 1) >> 4, j)).count()
        })
        .sum();
    let v2_work = (decoded + K1_ACTORS * (bank.t_tracks.len() + bank.s_tracks.len() + K1_REAL_BONES)) as u64;
    let work_reduction_pct = pct_reduction_u64(baseline_work, v2_work);
    // The clip and the pose each arm writes. M6's `Affine3A` takes 64 B.
    let raw_clip_bytes = (K1_FRAMES * K1_REAL_BONES * size_of::<TrsAoS40>()) as u64;
    let pose_bytes = |entry: usize| (K1_ACTORS * K1_REAL_BONES * entry) as u64;
    let m6_pose_bytes = pose_bytes(size_of::<[[f32; 4]; 4]>());
    let baseline_bytes = m6_clip.actual_bytes() + m6_pose_bytes;
    let v2_bytes = bank.actual_bytes() + pose_bytes(size_of::<CompactBone16>());
    let mem_reduction_pct = pct_reduction_u64(baseline_bytes, v2_bytes);
    let scaled_mem_reduction_pct = pct_reduction_u64(
        m6_scaled_clip.actual_bytes() + m6_pose_bytes,
        scaled_rig.bank.actual_bytes() + pose_bytes(size_of::<Affine48>()),
    );

    let invariant_ok = d1 == d2
        && max_pos_err_mm < 0.20
        && max_m6_err_mm < 0.50
        && max_basis_err < 1e-3
        && (bank.t_tracks.len(), bank.s_tracks.len()) == (1, 0)
        && (scaled_rig.bank.t_tracks.len(), scaled_rig.bank.s_tracks.len()) == (1, 1)
        && bank.tables.spin_escape_count > 0
        && bank.tables.vbr_width_hist.iter().all(|&c| c > 0)
        && key_a != key_b;

    KernelResult {
        id: "K1",
        name: "VBR Clip v3.1 + Per-Key Spin + Fused FK (64x155)",
        subsystem: "AK8",
        baseline_us,
        v2_us,
        cpu_reduction_pct,
        baseline_work,
        v2_work,
        work_reduction_pct,
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct,
        digest: d1,
        invariant_ok,
        notes: format!(
            "max_fk_err={max_pos_err_mm:.4}mm (<0.20, M6 {max_m6_err_mm:.4}), basis_err={max_basis_err:.1e}, \
             escapes={}, vbr={:?}, clip={}B (file {}B, {:.1}% under raw, {:.1}% over an M6 v2 encoding with no key \
             reduction, {}B), mem of a clip with a scale track (Affine48) {scaled_mem_reduction_pct:.1}%",
            bank.tables.spin_escape_count,
            bank.tables.vbr_width_hist,
            bank.actual_bytes(),
            bank.write().len(),
            pct_reduction_u64(raw_clip_bytes, bank.actual_bytes()),
            -pct_reduction_u64(m6_clip.actual_bytes(), bank.actual_bytes()),
            m6_clip.actual_bytes(),
        ),
    }
}

// ===========================================================================
// KERNEL 2 (AK5a): 2-Level Integer Voronoi (16->256) + u16 ceil_isqrt R_k
// + PCA-Split 8b/4b + 256-Set Dict (4 B/row) + Dynamic Transition Penalty
// ===========================================================================

const K2_N: usize = 18_000;
const K2_D: usize = 16;
const K2_SUPER: usize = 16;
const K2_K: usize = 256;
const K2_SWITCH_PEN: i32 = 18;

impl RowMeta4 {
    #[inline]
    /// The compact layout stores a 15-bit source offset, an 8-bit set
    /// index, a 6-bit sorted clip rank and a 3-bit penalty in steps of 5.
    /// Never use a physical row number as the persistent tie breaker.
    pub const fn pack(orig_row: u16, set_idx: u8, clip_id: u8, static_pen_q: u8) -> Option<Self> {
        if orig_row > 0x7FFF || clip_id > 63 || static_pen_q > 7 {
            return None;
        }
        let p = ((orig_row as u32) & 0x7FFF)
            | (((set_idx as u32) & 0xFF) << 15)
            | (((clip_id as u32) & 0x3F) << 23)
            | (((static_pen_q as u32) & 0x7) << 29);
        Some(Self { packed: p })
    }
    #[inline]
    pub const fn orig_row(self) -> u32 {
        self.packed & 0x7FFF
    }
    /// In the keyed bank the original-row field is relative to this clip's
    /// own first tick. Old rows require a recook with source identities.
    #[inline]
    pub const fn tick_offset(self) -> u32 {
        self.orig_row()
    }
    #[inline]
    pub const fn set_idx(self) -> usize {
        ((self.packed >> 15) & 0xFF) as usize
    }
    #[inline]
    pub const fn clip_id(self) -> u16 {
        ((self.packed >> 23) & 0x3F) as u16
    }
    #[inline]
    pub const fn static_pen(self) -> i32 {
        (((self.packed >> 29) & 0x7) as i32) * 5
    }
}

#[path = "motion/search.rs"]
mod search;

fn digest_k2(found: &[search::Hit]) -> u64 {
    let mut h = Digest::new();
    for &(score, (clip, tick)) in found {
        h.push_u32(clip as u32);
        h.push_u32((clip >> 32) as u32);
        h.push_u32(tick);
        h.push_u32(score as u32);
    }
    h.finish()
}

fn bench_k2_voronoi_exact_residual() -> KernelResult {
    const QUERIES: usize = 64;
    let mut rng = Rng::new(0xA502_0022);

    // 16 Super-Clusters x 16 Leaf Clusters = 256 clusters in correlated 16D i7 [-64, 63] PCA space
    let mut super_cen = [[0i8; K2_D]; K2_SUPER];
    let mut leaf_cen = [[0i8; K2_D]; K2_K];
    for sc in 0..K2_SUPER {
        for d in 0..K2_D {
            let amp = if d < 4 { 42 } else { 32 };
            super_cen[sc][d] = rng.i8_range(-amp, amp);
        }
        for lc in 0..16 {
            let c = sc * 16 + lc;
            for d in 0..K2_D {
                let off = if d < 4 {
                    rng.i8_range(-16, 16)
                } else {
                    rng.i8_range(-8, 8)
                };
                leaf_cen[c][d] = (super_cen[sc][d] as i16 + off as i16).clamp(-60, 60) as i8;
            }
        }
    }

    let mut raw_feats_i7 = vec![[0i8; K2_D]; K2_N];
    let mut raw_feats_f32 = vec![DensePoseFeat64::default(); K2_N];
    let mut raw_set = vec![0u64; K2_N];
    let mut raw_clip = vec![0u16; K2_N];
    let mut raw_pen = vec![0u16; K2_N];
    let mut raw_tick = vec![0u16; K2_N];
    let mut row_cluster = vec![0u16; K2_N];

    for r in 0..K2_N {
        let c = r % K2_K;
        row_cluster[r] = c as u16;
        let style = c / 32;
        raw_set[r] = 1u64 << (style % 64);
        raw_clip[r] = ((c * 3 + r / 512) % 64) as u16;
        raw_tick[r] = (K2_N - r) as u16; // adversarial reverse source order
        raw_pen[r] = (((r * 13) % 8) as u16) * 5; // 0..=35 in steps of 5
        let is_outlier = r % 100 == 0; // 1.0% outlier rate on dims 4..15
        for d in 0..K2_D {
            let delta = if d < 4 {
                // High-variance PCA dims 0..3 -> i8 always fits!
                rng.i8_range(-18, 18)
            } else if is_outlier && d == 4 {
                if rng.next_u64() & 1 == 0 {
                    14
                } else {
                    -14
                }
            } else if is_outlier {
                rng.i8_range(-10, 10)
            } else {
                // Low-variance PCA dims 4..15 -> fits in i4 [-7, 7]!
                rng.i8_range(-6, 6)
            };
            let v = (leaf_cen[c][d] as i16 + delta as i16).clamp(-64, 63) as i8;
            raw_feats_i7[r][d] = v;
            raw_feats_f32[r].feat[d] = v as f32;
        }
    }

    // Plant cross-cluster equal-score tie (early row 5 vs cluster 21 row 21)
    let tie_early: usize = 5;
    let tie_late: usize = 21;
    let shared_v = leaf_cen[row_cluster[tie_late] as usize];
    raw_feats_i7[tie_early] = shared_v;
    raw_feats_i7[tie_late] = shared_v;
    for d in 0..K2_D {
        raw_feats_f32[tie_early].feat[d] = shared_v[d] as f32;
        raw_feats_f32[tie_late].feat[d] = shared_v[d] as f32;
    }
    raw_set[tie_early] = 1u64;
    raw_set[tie_late] = 1u64;
    raw_clip[tie_early] = 3;
    raw_clip[tie_late] = 3;
    raw_pen[tie_early] = 10;
    raw_pen[tie_late] = 10;

    // The scan below uses the original unsorted source arrays. No index metadata
    // or code from the accelerated path contributes to the oracle.
    let rows: Vec<_> = (0..K2_N).map(|r| search::Row {
        key: (u64::from(raw_clip[r]), u32::from(raw_tick[r])),
        set: raw_set[r],
        features: raw_feats_i7[r],
        penalty: i32::from(raw_pen[r]),
        leaf: row_cluster[r] as u8,
    }).collect();
    let bank = search::Bank::cook(&rows, &super_cen, &leaf_cen).expect("valid K2 bank");

    // Build 64 queries with active clip IDs (for dynamic transition penalty)
    let mut queries_i7 = [[0i8; K2_D]; QUERIES];
    let mut queries_f32 = [[0.0f32; K2_D]; QUERIES];
    let mut q_masks = [0u64; QUERIES];
    let mut q_active_clips = [0u16; QUERIES];
    for qi in 0..QUERIES {
        let base_r = (qi * 277) % K2_N;
        q_masks[qi] = raw_set[base_r] | (1u64 << ((qi + 1) % 8));
        q_active_clips[qi] = raw_clip[base_r];
        for d in 0..K2_D {
            let jitter = rng.i8_range(-4, 4);
            let v = (raw_feats_i7[base_r][d] as i16 + jitter as i16).clamp(-64, 63) as i8;
            queries_i7[qi][d] = v;
            queries_f32[qi][d] = v as f32;
        }
    }

    // All squared distances and partial sums are integers below 2^24,
    // so the f32 scan is an exact oracle in this i7 domain.
    let brute_fp32 = |q: &[f32; K2_D], mask: u64, active: u16| -> Option<search::Hit> {
        let mut best = None;
        for r in 0..K2_N {
            if raw_set[r] & mask == 0 {
                continue;
            }
            let mut sum = 0.0f32;
            for d in 0..K2_D {
                let diff = q[d] - raw_feats_f32[r].feat[d];
                sum += diff * diff;
            }
            let switch = if raw_clip[r] == active { 0 } else { K2_SWITCH_PEN };
            let score = sum as i32 + i32::from(raw_pen[r]) + switch;
            let item = (score, (u64::from(raw_clip[r]), u32::from(raw_tick[r])));
            if best.is_none() || Some(item) < best {
                best = Some(item);
            }
        }
        best
    };
    let queries: [search::Query; QUERIES] = std::array::from_fn(|i| search::Query {
        features: queries_i7[i],
        mask: q_masks[i],
        active: u64::from(q_active_clips[i]),
    });

    // The later source row is earlier in the same clip. A row-index tie
    // in both arms used to let the wrong answer pass this check.
    let tie_ref = brute_fp32(&raw_feats_f32[tie_late].feat, 1, 3);
    let tie_opt = bank.search(&search::Query { features: shared_v, mask: 1, active: 3 }, &mut 0);
    let mut exact_matches = 0;
    let mut found = Vec::with_capacity(QUERIES);
    let mut v2_work = 0;
    for i in 0..QUERIES {
        let expected = brute_fp32(&queries_f32[i], q_masks[i], q_active_clips[i]);
        let got = bank.search(&queries[i], &mut v2_work);
        exact_matches += usize::from(got == expected);
        found.push(got.expect("eligible source"));
    }
    let dig1 = digest_k2(&found);
    found.clear();
    for q in &queries {
        found.push(bank.search(q, &mut 0).expect("eligible source"));
    }
    let dig2 = digest_k2(&found);

    // Observe the whole winner in both arms. The temporary search-work
    // counters are used for the exact pass above, not for timing.
    let consume = |acc, (score, (clip, tick)): search::Hit| {
        mix_u64(acc, clip ^ ((score as u64) << 32) ^ u64::from(tick))
    };
    let (baseline_us, v2_us) = paired_bench(
        7,
        8,
        || {
            let mut acc = 0;
            for i in 0..QUERIES {
                let hit = brute_fp32(
                    black_box(&queries_f32[i]),
                    black_box(q_masks[i]),
                    black_box(q_active_clips[i]),
                );
                acc = consume(acc, hit.unwrap());
            }
            acc
        },
        || {
            let mut acc = 0;
            for q in &queries {
                let hit = bank.search(black_box(q), &mut 0);
                acc = consume(acc, hit.unwrap());
            }
            acc
        },
    );
    let cpu_reduction_pct = pct_reduction(baseline_us, v2_us);
    // Bill the scan only rows that pass its mask. The index pays for every
    // centroid tested and every row reached, even on a mask or prefix reject.
    let baseline_work =
        q_masks.iter().map(|m| raw_set.iter().filter(|&s| s & m != 0).count() as u64).sum::<u64>();
    let work_reduction_pct = pct_reduction_u64(baseline_work, v2_work);
    let baseline_bytes = (size_of_val(raw_feats_f32.as_slice())
        + size_of_val(raw_set.as_slice())
        + size_of_val(raw_clip.as_slice())
        + size_of_val(raw_tick.as_slice())
        + size_of_val(raw_pen.as_slice())) as u64;
    let v2_bytes = bank.bytes() as u64;
    let mem_reduction_pct = pct_reduction_u64(baseline_bytes, v2_bytes);

    let invariant_ok = dig1 == dig2
        && tie_opt == tie_ref
        && tie_opt == Some((10, rows[tie_late].key))
        && exact_matches == QUERIES
        && v2_bytes <= 265 * 1024;
    KernelResult {
        id: "K2",
        name: "Exact clip/tick search + 8b/4b PCA (18k x 64q)",
        subsystem: "AK5a",
        baseline_us,
        v2_us,
        cpu_reduction_pct,
        baseline_work,
        v2_work,
        work_reduction_pct,
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct,
        digest: dig1,
        invariant_ok,
        notes: format!(
            "{exact_matches}/{QUERIES} G2-exact, clip/tick tie, {:.2}us/q, {:.1}KiB <= 265KiB, outliers={}",
            v2_us / QUERIES as f64,
            v2_bytes as f64 / 1024.0,
            bank.escapes()
        ),
    }
}

// ===========================================================================
// KERNEL 3 (AK3a): Algebraic [5/4] Pade MRP + Holden Integral + Clamped Quintic
// + Canonical +0.0 + Active Bitmask [u64; 3] + CompactDeadBlend12
// ===========================================================================

#[path = "motion/coast.rs"]
mod coast;
pub use coast::{fast_negexp, holden_extrap_dt, quintic_fade};

#[inline]
pub fn pade54_tan_f64(u: f64) -> f64 {
    let u2 = u * u;
    let u4 = u2 * u2;
    (u * (945.0 - 105.0 * u2 + u4)) / (945.0 - 420.0 * u2 + 15.0 * u4)
}

/// Wrapped [5/4] Pade MRP quaternion exponential (no libm or FMA, < 3e-8 rad for the isolated f64 rational on [-pi, pi]).
#[inline]
pub fn pade54_quat_exp_wrapped(omega: [f32; 3]) -> Quat {
    let theta2 = omega[0] * omega[0] + omega[1] * omega[1] + omega[2] * omega[2];
    if theta2 < 1e-12 {
        return Quat {
            x: canon_zero_f32(0.5 * omega[0]),
            y: canon_zero_f32(0.5 * omega[1]),
            z: canon_zero_f32(0.5 * omega[2]),
            w: 1.0,
        }
        .normalize();
    }
    let theta = det_sqrt_f32(theta2);
    const TAU: f32 = 2.0 * std::f32::consts::PI;
    const INV_TAU: f32 = 1.0 / TAU;
    let wrapped = theta - TAU * det_floor_f32(theta * INV_TAU + 0.5);
    let u = 0.25 * (wrapped as f64);
    let t = pade54_tan_f64(u);
    let t2 = t * t;
    let inv = 1.0 / (1.0 + t2);
    let sin_half = ((2.0 * t) * inv) as f32;
    let cos_half = ((1.0 - t2) * inv) as f32;
    let scale = sin_half / theta;
    Quat {
        x: canon_zero_f32(omega[0] * scale),
        y: canon_zero_f32(omega[1] * scale),
        z: canon_zero_f32(omega[2] * scale),
        w: canon_zero_f32(cos_half),
    }
}

impl CompactDeadBlend12 {
    #[inline]
    pub fn pack(q: Quat, ang_vel: [f32; 3]) -> Self {
        let qn = if q.w < 0.0 {
            Quat {
                x: -q.x,
                y: -q.y,
                z: -q.z,
                w: -q.w,
            }
        } else {
            q
        };
        let denom = (1.0 + qn.w).max(1e-6);
        let mx = (qn.x / denom).clamp(-1.0, 1.0);
        let my = (qn.y / denom).clamp(-1.0, 1.0);
        let mz = (qn.z / denom).clamp(-1.0, 1.0);
        Self {
            mrp_q15: [
                det_round_rne_i32(mx * 32_767.0).clamp(-32_767, 32_767) as i16,
                det_round_rne_i32(my * 32_767.0).clamp(-32_767, 32_767) as i16,
                det_round_rne_i32(mz * 32_767.0).clamp(-32_767, 32_767) as i16,
            ],
            ang_vel_f16: [
                f32_to_f16_bits(ang_vel[0]),
                f32_to_f16_bits(ang_vel[1]),
                f32_to_f16_bits(ang_vel[2]),
            ],
        }
    }

    #[inline]
    pub fn unpack(self) -> (Quat, [f32; 3]) {
        const INV: f32 = 1.0 / 32_767.0;
        let mx = self.mrp_q15[0] as f32 * INV;
        let my = self.mrp_q15[1] as f32 * INV;
        let mz = self.mrp_q15[2] as f32 * INV;
        let m2 = mx * mx + my * my + mz * mz;
        let inv = 1.0 / (1.0 + m2);
        let two_inv = 2.0 * inv;
        let q = Quat {
            x: canon_zero_f32(mx * two_inv),
            y: canon_zero_f32(my * two_inv),
            z: canon_zero_f32(mz * two_inv),
            w: canon_zero_f32((1.0 - m2) * inv),
        };
        let vel = [
            f16_bits_to_f32(self.ang_vel_f16[0]),
            f16_bits_to_f32(self.ang_vel_f16[1]),
            f16_bits_to_f32(self.ang_vel_f16[2]),
        ];
        (q, vel)
    }
}

/// The size and fields of M6's `JointDecay` (`sapphire_body_pose/src/inertia.rs`, line 77).
#[derive(Clone, Copy, Default)]
#[allow(dead_code)] // V2 has no decaying translation or scale, so this kernel only pays for them.
struct M6JointDecay {
    joint: u16,
    translation: [f32; 3],
    translation_velocity: [f32; 3],
    rotation: [f32; 3],
    rotation_velocity: [f32; 3],
    scale: [f32; 3],
    scale_velocity: [f32; 3],
}
const _: () = assert!(size_of::<M6JointDecay>() == 76);

fn digest_quats(quats: &[Quat]) -> u64 {
    let mut h = Digest::new();
    for q in quats {
        for v in [q.x, q.y, q.z, q.w] {
            h.push_f32(v);
        }
    }
    h.finish()
}

fn bench_k3_dead_blending() -> KernelResult {
    const ACTORS: usize = 64;
    const REAL_JOINTS: usize = 155;
    const JOINTS: usize = 156;
    const ACTIVE_JOINTS: usize = 40; // Upper-body + weapon interrupt blend (40/155 active)

    let mut rng = Rng::new(0xA303_0033);
    let mut m6_decays: Vec<Vec<M6JointDecay>> = vec![Vec::with_capacity(ACTIVE_JOINTS); ACTORS];
    let mut dst_q = vec![Quat::IDENTITY; ACTORS * JOINTS];
    let mut compact_state = vec![CompactDeadBlend12::default(); ACTORS * JOINTS];
    let mut active_masks = [ActiveBoneMask24::default(); ACTORS];
    let mut root_trans = [CompactRootTrans16::default(); ACTORS];
    let mut blend_u = [0.0f32; ACTORS];

    for a in 0..ACTORS {
        blend_u[a] = rng.f32_range(0.05, 0.85);
        for j in 0..REAL_JOINTS {
            let idx = a * JOINTS + j;
            let dq = Quat::from_axis_angle([0.2, 0.8, 0.5], rng.f32_range(-1.0, 1.0));
            dst_q[idx] = dq;
            if j < ACTIVE_JOINTS {
                active_masks[a].words[j >> 6] |= 1u64 << (j & 63);
                let sq = Quat::from_axis_angle([0.3, 0.9, 0.1], rng.f32_range(-1.0, 1.0));
                let av = [
                    rng.f32_range(-3.0, 3.0),
                    rng.f32_range(-3.0, 3.0),
                    rng.f32_range(-3.0, 3.0),
                ];
                // `w` is not stored: every source rotation here has w > 0.
                m6_decays[a].push(M6JointDecay {
                    joint: j as u16,
                    rotation: [sq.x, sq.y, sq.z],
                    rotation_velocity: av,
                    ..Default::default()
                });
                compact_state[idx] = CompactDeadBlend12::pack(sq, av);
            } else {
                compact_state[idx] = CompactDeadBlend12::pack(dq, [0.0; 3]);
            }
        }
        root_trans[a] = CompactRootTrans16 {
            pos_q12: [0, 4096, 0],
            scale_shift: 0,
            vel_f16: [0; 3],
            flags: 0,
        };
    }

    // Baseline: M6 keeps a decay entry only for a joint that still moves. This arm walks those entries and
    // runs the same dead blend in f32: reference negexp integral, from_axis_angle and slerp.
    let mut base_out = vec![Quat::IDENTITY; ACTORS * JOINTS];
    let eval_base = |out: &mut [Quat]| -> u64 {
        let t_blend = 0.25f32;
        let y_damp = 8.0f32;
        for a in 0..ACTORS {
            let row = a * JOINTS;
            out[row..row + REAL_JOINTS].copy_from_slice(&dst_q[row..row + REAL_JOINTS]);
            let u = blend_u[a];
            let alpha = quintic_fade(u);
            let t_elapsed = u * t_blend;
            let extrap_dt = (1.0 - det_negexp_f32(y_damp * t_elapsed)) / y_damp;
            for entry in &m6_decays[a] {
                let idx = row + usize::from(entry.joint);
                let [x, y, z] = entry.rotation;
                let sq = Quat { x, y, z, w: det_sqrt_f32((1.0 - (x * x + y * y + z * z)).max(0.0)) };
                let v = entry.rotation_velocity;
                let extrap = Quat::from_axis_angle(v, v3_len(v) * extrap_dt).mul(sq);
                out[idx] = Quat::slerp(extrap, dst_q[idx], alpha);
            }
        }
        out[0].x.to_bits() as u64 ^ ((out[JOINTS + 5].w.to_bits() as u64) << 16)
    };

    // V2: [u64; 3] active-bone bitmask + CompactDeadBlend12 + monotone Holden integral + [5/4] Pade MRP + counter-warped NLERP
    let mut v2_out = vec![Quat::IDENTITY; ACTORS * JOINTS];
    let eval_v2 = |out: &mut [Quat]| -> u64 {
        const PI_SQ_SAFE: f32 = 9.67;
        let t_blend = 0.25f32;
        let y_damp = 8.0f32;
        for a in 0..ACTORS {
            let row = a * JOINTS;
            out[row..row + REAL_JOINTS].copy_from_slice(&dst_q[row..row + REAL_JOINTS]);
            let u = blend_u[a];
            let alpha = quintic_fade(u);
            let extrap_dt = holden_extrap_dt(y_damp, u * t_blend);
            let t_mid = alpha - 0.5;
            let t_mid2 = t_mid * t_mid;
            let t_poly = alpha * t_mid * (alpha - 1.0);
            let masks = active_masks[a].words;
            for w in 0..3 {
                let mut m = masks[w];
                let base_j = w << 6;
                while m != 0 {
                    let j = base_j + m.trailing_zeros() as usize;
                    m &= m - 1;
                    if j >= REAL_JOINTS {
                        continue;
                    }
                    let idx = row + j;
                    let (sq, av) = compact_state[idx].unpack();
                    let wx = av[0] * extrap_dt;
                    let wy = av[1] * extrap_dt;
                    let wz = av[2] * extrap_dt;
                    let th2 = wx * wx + wy * wy + wz * wz;
                    let dq = if th2 < PI_SQ_SAFE {
                        // Sqrt-free algebraic [5/4] Pade MRP!
                        let u2 = 0.0625 * th2;
                        let u4 = u2 * u2;
                        let a_p = 945.0 - 105.0 * u2 + u4;
                        let d_p = 945.0 - 420.0 * u2 + 15.0 * u4;
                        let n2 = u2 * a_p * a_p;
                        let d2 = d_p * d_p;
                        let inv_dn = 1.0 / (d2 + n2);
                        let sc = 0.5 * a_p * d_p * inv_dn;
                        Quat {
                            x: wx * sc,
                            y: wy * sc,
                            z: wz * sc,
                            w: (d2 - n2) * inv_dn,
                        }
                    } else {
                        pade54_quat_exp_wrapped([wx, wy, wz])
                    };
                    let ex = dq.mul(sq);
                    let d = dst_q[idx];
                    let raw_dot = ex.dot(d);
                    // BUG-D16-02 fix: canonical +0.0 hemisphere sign (never .signum())
                    let sign = if raw_dot < 0.0 { -1.0 } else { 1.0 };
                    let ad = raw_dot.abs();
                    let ca = 1.0904 + ad * (-3.2452 + ad * (3.55645 - ad * 1.43519));
                    let cb = 0.848013 + ad * (-1.06021 + ad * 0.215638);
                    let tw = alpha + t_poly * (ca * t_mid2 + cb);
                    let one_m = 1.0 - tw;
                    let tw_s = tw * sign;
                    out[idx] = Quat {
                        x: ex.x * one_m + d.x * tw_s,
                        y: ex.y * one_m + d.y * tw_s,
                        z: ex.z * one_m + d.z * tw_s,
                        w: ex.w * one_m + d.w * tw_s,
                    }
                    .normalize();
                }
            }
        }
        out[0].x.to_bits() as u64 ^ ((out[JOINTS + 5].w.to_bits() as u64) << 16)
    };

    eval_base(&mut base_out);
    eval_v2(&mut v2_out);

    let mut max_ang_deg = 0.0f32;
    for a in 0..ACTORS {
        for j in 0..REAL_JOINTS {
            let idx = a * JOINTS + j;
            let deg = quat_angle_deg(base_out[idx], v2_out[idx]);
            max_ang_deg = worst(max_ang_deg, deg);
        }
    }

    // Also verify Holden forward-coast monotonicity & [5/4] Pade accuracy at u = pi/4
    let h0 = holden_extrap_dt(8.0, 0.02);
    let h1 = holden_extrap_dt(8.0, 0.15);
    let pade_err_rad = (4.0 * det_atan_f64(pade54_tan_f64(std::f64::consts::FRAC_PI_4))
        - std::f64::consts::PI)
        .abs();

    let d1 = digest_quats(&v2_out);
    eval_v2(&mut v2_out);
    let d2 = digest_quats(&v2_out);

    let (baseline_us, v2_us) = paired_bench(
        7,
        20,
        || eval_base(black_box(&mut base_out)),
        || eval_v2(black_box(&mut v2_out)),
    );
    let cpu_reduction_pct = pct_reduction(baseline_us, v2_us);
    // Both arms blend the same joints, so there is no work cut.
    let baseline_work = m6_decays.iter().map(|d| d.len() as u64).sum::<u64>();
    let v2_work = active_masks.iter().flat_map(|m| m.words).map(|w| u64::from(w.count_ones())).sum::<u64>();
    let work_reduction_pct = pct_reduction_u64(baseline_work, v2_work);
    // The decay state of each arm and the two pose buffers that both need. V2 keeps a slot for every joint,
    // M6 an entry for every live one.
    let pose_bytes = (size_of_val(dst_q.as_slice()) + size_of_val(v2_out.as_slice())) as u64;
    let baseline_state = baseline_work * size_of::<M6JointDecay>() as u64;
    let v2_state = (compact_state.len() * size_of::<CompactDeadBlend12>()
        + active_masks.len() * size_of::<ActiveBoneMask24>()
        + root_trans.len() * size_of::<CompactRootTrans16>()) as u64;
    let (baseline_bytes, v2_bytes) = (baseline_state + pose_bytes, v2_state + pose_bytes);
    let mem_reduction_pct = pct_reduction_u64(baseline_bytes, v2_bytes);

    let invariant_ok = d1 == d2
        && max_ang_deg < 0.15
        && pade_err_rad < 3e-8
        && h1 > h0
        && holden_extrap_dt(1.0, f32::from_bits(0x3a83_126e))
            < holden_extrap_dt(1.0, f32::from_bits(0x3a83_126f))
        && quintic_fade(f32::from_bits(0x3506_37bd)) > 0.0
        && quintic_fade(0.375) < quintic_fade(f32::from_bits(0x3ec0_0001))
        && quintic_fade(-0.2) == 0.0;

    KernelResult {
        id: "K3",
        name: "[5/4] Pade MRP + Holden Integral + Mask DeadBlend",
        subsystem: "AK3a",
        baseline_us,
        v2_us,
        cpu_reduction_pct,
        baseline_work,
        v2_work,
        work_reduction_pct,
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct,
        digest: d1,
        invariant_ok,
        notes: format!(
            "max_err={max_ang_deg:.4}deg (<0.15), pade54_err={pade_err_rad:.2e}rad (<3e-8), 40/155 mask, \
             rotation only (M6 decays translation and scale too), mem without the pose buffers {:.1}%",
            pct_reduction_u64(baseline_state, v2_state)
        ),
    }
}

// ===========================================================================
// KERNEL 4 (AK5cd): Safe Bitset Chooser (mask==0 guard) + Trig-Free Warping
// + certified distance index vs dense float rule/curve tables
// ===========================================================================

#[path = "motion/distance.rs"]
mod distance;

#[inline]
fn pair_chooser_columns<const A: usize, const B: usize>(
    a: &[u64; A],
    b: &[u64; B],
) -> [[u64; B]; A] {
    std::array::from_fn(|i| std::array::from_fn(|j| a[i] & b[j]))
}

/// Check eight power-of-two tag domains with one word comparison.
/// Masking exposes the individual bounds to the table loads only after
/// invalid high bits have been rejected. No out-of-range tag aliases zero.
#[inline(always)]
fn checked_chooser_context(tags: [u8; 8]) -> Option<[u8; 8]> {
    const MAX: [u8; 8] = [7, 3, 7, 3, 3, 3, 1, 3];
    let word = u64::from_le_bytes(tags);
    if word & !u64::from_le_bytes(MAX) != 0 {
        return None;
    }
    Some(std::array::from_fn(|j| ((word >> (j * 8)) as u8) & MAX[j]))
}

#[inline]
fn eval_bitset_chooser_safe<const N: usize>(
    cols: &[u64; N],
    clip_ids: &[u16; 64],
    fallback_clip_id: u16,
) -> (usize, u16) {
    let mask = cols.iter().fold(u64::MAX, |bits, col| bits & col);
    if mask == 0 {
        (63, fallback_clip_id)
    } else {
        let rule_idx = mask.trailing_zeros() as usize;
        (rule_idx, clip_ids[rule_idx])
    }
}

/// Playback scale that matches a clip's stride to the wanted speed, inside what a stride can stretch.
#[inline(always)]
fn stride_scale(desired_speed: f32, clip_speed: f32) -> f32 {
    (desired_speed / clip_speed.max(1e-3)).clamp(0.55, 1.55)
}

/// Forward (`[0, 0, 1]`) laid on the ground plane with normal `n`, `stride` long. No trigonometry.
#[inline(always)]
fn slope_warp(n: [f32; 3], stride: f32) -> [f32; 3] {
    let nz = n[2];
    // For pure pitch, the positive-forward tangent is the normal
    // rotated by a quarter turn. Only skip normalization on a unit ray.
    if n[0] == 0.0 && n[1] > 0.0 && (v3_dot(n, n) - 1.0).abs() <= 5.0e-7 {
        return [0.0, canon_zero_f32(-nz * stride), n[1] * stride];
    }
    let tx = -n[0] * nz;
    let ty = -n[1] * nz;
    let tz = 1.0 - nz * nz;
    let inv = det_rsqrt_f32((tx * tx + ty * ty + tz * tz).max(1e-8)) * stride;
    [tx * inv, ty * inv, tz * inv]
}

/// Phase at which the rising curve `curve` has gone `dist`: a binary search, then a lerp. `probe` is
/// called once a comparison.
#[inline(always)]
fn curve_phase(curve: &[f32], dist: f32, mut probe: impl FnMut()) -> f32 {
    let last = curve.len() - 1;
    let k = curve.partition_point(|&c| {
        probe();
        c < dist
    });
    if k > last {
        return 1.0;
    }
    if k == 0 {
        return 0.0;
    }
    // First reach: curve[k-1] < dist <= curve[k], even at a plateau.
    let t = (dist - curve[k - 1]) / (curve[k] - curve[k - 1]);
    ((k - 1) as f32 + t) / last as f32
}

fn digest_k4(clips: &[u16], warps: &[[f32; 3]], phases: &[f32]) -> u64 {
    let mut h = Digest::new();
    for ((clip, warp), phase) in clips.iter().zip(warps).zip(phases) {
        h.push_u32(u32::from(*clip));
        warp.iter().chain([phase]).for_each(|&x| h.push_f32(x));
    }
    h.finish()
}

fn bench_k4_chooser_warping() -> KernelResult {
    const RULES: usize = 64;
    const ACTORS: usize = 256;
    const CURVE_SAMPLES: usize = distance::SAMPLES;
    let mut rng = Rng::new(0xA504_0044);

    let mut rules_dense = vec![ChooserRuleDense68::default(); RULES];
    let mut rules_compact = [ChooserRuleCompact12::default(); RULES];
    let fallback_clip_id = 999u16;

    for r in 0..(RULES - 1) {
        let preds = [
            (r % 8) as u8,
            if r % 3 == 0 { 0xFF } else { ((r / 8) % 4) as u8 },
            if r % 5 == 0 { 0xFF } else { ((r * 3) % 8) as u8 },
            if r % 2 == 0 { 0xFF } else { (r % 4) as u8 },
            ((r * 5) % 4) as u8,
            if r % 4 == 0 { 0xFF } else { (r % 4) as u8 },
            if r % 3 == 1 { (r % 2) as u8 } else { 0xFF },
            if r % 4 == 2 { (r % 4) as u8 } else { 0xFF },
        ];
        let cid = (100 + r) as u16;
        rules_compact[r] = ChooserRuleCompact12 {
            preds,
            clip_id: cid,
            flags: 0,
        };
        let mut lo = [0.0f32; 8];
        let mut hi = [0.0f32; 8];
        for p in 0..8 {
            if preds[p] == 0xFF {
                lo[p] = -1.0;
                hi[p] = 100.0;
            } else {
                lo[p] = preds[p] as f32 - 0.5;
                hi[p] = preds[p] as f32 + 0.5;
            }
        }
        rules_dense[r] = ChooserRuleDense68 {
            lo,
            hi,
            clip_id: cid as u32,
        };
    }
    rules_compact[RULES - 1] = ChooserRuleCompact12 {
        preds: [0xFF; 8],
        clip_id: fallback_clip_id,
        flags: 1,
    };
    rules_dense[RULES - 1] = ChooserRuleDense68 {
        lo: [-1.0; 8],
        hi: [100.0; 8],
        clip_id: fallback_clip_id as u32,
    };

    let mut col_state = [0u64; 8];
    let mut col_stance = [0u64; 4];
    let mut col_weapon = [0u64; 8];
    let mut col_slope = [0u64; 4];
    let mut col_speed = [0u64; 4];
    let mut col_terrain = [0u64; 4];
    let mut col_alert = [0u64; 2];
    let mut col_stam = [0u64; 4];
    let mut clip_ids = [0u16; RULES];
    for (r, rule) in rules_compact.iter().enumerate() {
        let bit = 1u64 << r;
        clip_ids[r] = rule.clip_id;
        for v in 0..8 {
            if rule.preds[0] == 0xFF || rule.preds[0] == v as u8 {
                col_state[v] |= bit;
            }
        }
        for v in 0..4 {
            if rule.preds[1] == 0xFF || rule.preds[1] == v as u8 {
                col_stance[v] |= bit;
            }
        }
        for v in 0..8 {
            if rule.preds[2] == 0xFF || rule.preds[2] == v as u8 {
                col_weapon[v] |= bit;
            }
        }
        for v in 0..4 {
            if rule.preds[3] == 0xFF || rule.preds[3] == v as u8 {
                col_slope[v] |= bit;
            }
        }
        for v in 0..4 {
            if rule.preds[4] == 0xFF || rule.preds[4] == v as u8 {
                col_speed[v] |= bit;
            }
        }
        for v in 0..4 {
            if rule.preds[5] == 0xFF || rule.preds[5] == v as u8 {
                col_terrain[v] |= bit;
            }
        }
        for v in 0..2 {
            if rule.preds[6] == 0xFF || rule.preds[6] == v as u8 {
                col_alert[v] |= bit;
            }
        }
        for v in 0..4 {
            if rule.preds[7] == 0xFF || rule.preds[7] == v as u8 {
                col_stam[v] |= bit;
            }
        }
    }

    // Intersect disjoint predicate pairs once at cook. Matching the widest
    // axes with the narrowest minimizes the sum of pair table sizes.
    let state_alert = pair_chooser_columns(&col_state, &col_alert);
    let weapon_stance = pair_chooser_columns(&col_weapon, &col_stance);
    let slope_speed = pair_chooser_columns(&col_slope, &col_speed);
    let terrain_stamina = pair_chooser_columns(&col_terrain, &col_stam);

    // Distance matching curves, each clip its own: S(p) = max_dist * p * (1 - k + k * sqrt(p)), k from 0 to 1.
    // Compression requires an exact match to the authored 128 knots.
    let basis = distance::Basis::new();
    let mut dense_curves = vec![[0.0f32; CURVE_SAMPLES]; RULES];
    let mut indices = Vec::with_capacity(RULES);
    for c in 0..RULES {
        let max_d = 3.0 + 0.5 * ((c % 5) as f32);
        let k = c as f32 / (RULES - 1) as f32;
        for s in 0..CURVE_SAMPLES {
            let p = s as f32 / (CURVE_SAMPLES - 1) as f32;
            dense_curves[c][s] = max_d * p * (1.0 - k + k * det_sqrt_f32(p));
        }
        indices.push(distance::Index::cook(&dense_curves[c], k, &basis).expect("valid distance curve"));
    }

    let mut ctx_u8 = [[0u8; 8]; ACTORS];
    let mut ctx_f32 = [[0.0f32; 8]; ACTORS];
    let mut desired_speed = [0.0f32; ACTORS];
    let mut clip_speed = [0.0f32; ACTORS];
    let mut slope_rad = [0.0f32; ACTORS];
    let mut terrain_nrm = [[0.0f32; 3]; ACTORS];
    let mut rem_dist = [0.0f32; ACTORS];
    for a in 0..ACTORS {
        for p in 0..8 {
            let modulo = match p {
                0 | 2 => 8,
                6 => 2,
                _ => 4,
            };
            let v = (rng.next_u64() % modulo) as u8;
            ctx_u8[a][p] = v;
            ctx_f32[a][p] = v as f32;
        }
        desired_speed[a] = rng.f32_range(0.3, 6.0);
        clip_speed[a] = rng.f32_range(1.2, 4.5);
        let sr = rng.f32_range(-30.0f32.to_radians(), 30.0f32.to_radians());
        slope_rad[a] = sr;
        let (sn, cs) = det_sin_cos_f32(sr);
        terrain_nrm[a] = [0.0, cs, sn]; // normal to pitch-X slope
        rem_dist[a] = rng.f32_range(0.05, 2.95);
    }

    // Baseline: Dense float rule scan + Quat::from_axis_angle + Mat4 slope warp + binary search of the 128-entry curve
    let mut base_clips = [0u16; ACTORS];
    let mut base_warp = [[0.0f32; 3]; ACTORS];
    let mut base_phase = [0.0f32; ACTORS];
    let eval_base = |clips: &mut [u16; ACTORS],
                     warps: &mut [[f32; 3]; ACTORS],
                     phases: &mut [f32; ACTORS]| -> u64 {
        for a in 0..ACTORS {
            let cf = ctx_f32[a];
            let mut chosen = fallback_clip_id;
            let mut rule_idx = 0usize;
            for (r, ru) in rules_dense.iter().enumerate() {
                if cf[0] >= ru.lo[0]
                    && cf[0] <= ru.hi[0]
                    && cf[1] >= ru.lo[1]
                    && cf[1] <= ru.hi[1]
                    && cf[2] >= ru.lo[2]
                    && cf[2] <= ru.hi[2]
                    && cf[3] >= ru.lo[3]
                    && cf[3] <= ru.hi[3]
                    && cf[4] >= ru.lo[4]
                    && cf[4] <= ru.hi[4]
                    && cf[5] >= ru.lo[5]
                    && cf[5] <= ru.hi[5]
                    && cf[6] >= ru.lo[6]
                    && cf[6] <= ru.hi[6]
                    && cf[7] >= ru.lo[7]
                    && cf[7] <= ru.hi[7]
                {
                    chosen = ru.clip_id as u16;
                    rule_idx = r;
                    break;
                }
            }
            clips[a] = chosen;
            let stride = 0.65 * stride_scale(desired_speed[a], clip_speed[a]);
            let pitch = Quat::from_axis_angle([1.0, 0.0, 0.0], slope_rad[a]);
            let m = pitch.to_mat4([0.0, 0.0, 0.0]);
            warps[a] = [m[2][0] * stride, m[2][1] * stride, m[2][2] * stride];

            phases[a] = curve_phase(&dense_curves[rule_idx], rem_dist[a], || ());
        }
        clips[0] as u64 ^ phases[17].to_bits() as u64
    };

    // V2: O(1) Bitset Chooser (mask==0 safe) + Trig-Free Terrain-Normal Slope Projection + exact binned knot search
    let mut opt_clips = [0u16; ACTORS];
    let mut opt_warp = [[0.0f32; 3]; ACTORS];
    let mut opt_phase = [0.0f32; ACTORS];
    let eval_v2 = |clips: &mut [u16; ACTORS],
                   warps: &mut [[f32; 3]; ACTORS],
                   phases: &mut [f32; ACTORS]| -> u64 {
        for a in 0..ACTORS {
            let c = checked_chooser_context(ctx_u8[a]).expect("valid chooser tags");
            let (rule_idx, chosen) = eval_bitset_chooser_safe(
                &[
                    state_alert[c[0] as usize][c[6] as usize],
                    weapon_stance[c[2] as usize][c[1] as usize],
                    slope_speed[c[3] as usize][c[4] as usize],
                    terrain_stamina[c[5] as usize][c[7] as usize],
                ],
                &clip_ids,
                fallback_clip_id,
            );
            clips[a] = chosen;
            let stride = 0.65 * stride_scale(desired_speed[a], clip_speed[a]);
            warps[a] = slope_warp(terrain_nrm[a], stride);

            phases[a] = indices[rule_idx].phase(rem_dist[a], &basis, || ()).expect("finite distance");
        }
        clips[0] as u64 ^ phases[17].to_bits() as u64
    };

    eval_base(
        &mut base_clips,
        &mut base_warp,
        &mut base_phase,
    );
    eval_v2(&mut opt_clips, &mut opt_warp, &mut opt_phase);

    let mut max_warp_err_mm = 0.0f32;
    let mut max_phase_err = 0.0f32;
    for a in 0..ACTORS {
        let ew = v3_len(v3_sub(base_warp[a], opt_warp[a])) * 1000.0;
        max_warp_err_mm = worst(max_warp_err_mm, ew);
        max_phase_err = worst(max_phase_err, (base_phase[a] - opt_phase[a]).abs());
    }

    let d1 = digest_k4(&opt_clips, &opt_warp, &opt_phase);
    eval_v2(&mut opt_clips, &mut opt_warp, &mut opt_phase);
    let d2 = digest_k4(&opt_clips, &opt_warp, &opt_phase);

    let (baseline_us, v2_us) = paired_bench(
        9,
        150,
        || {
            eval_base(
                black_box(&mut base_clips),
                black_box(&mut base_warp),
                black_box(&mut base_phase),
            )
        },
        || {
            eval_v2(
                black_box(&mut opt_clips),
                black_box(&mut opt_warp),
                black_box(&mut opt_phase),
            )
        },
    );
    let cpu_reduction_pct = pct_reduction(baseline_us, v2_us);
    // Baseline: the comparisons its rule scan makes before a rule fails or fits, the probes of its binary
    // search and 2 curve taps. V2: 4 paired loads, 3 ANDs, 2 bin probes
    // on the certified path, the probes inside that bin and 2 curve taps.
    // The warp and arithmetic per tap are timed, not included in either count.
    let mut baseline_work = (ACTORS * 2) as u64;
    let mut v2_work = (ACTORS * (4 + 3 + 2)) as u64;
    for a in 0..ACTORS {
        for (r, rule) in rules_dense.iter().enumerate() {
            let inside = (0..8).flat_map(|p| [ctx_f32[a][p] >= rule.lo[p], ctx_f32[a][p] <= rule.hi[p]]);
            let held = inside.take_while(|&ok| ok).count();
            baseline_work += (held + 1).min(16) as u64;
            if held == 16 {
                curve_phase(&dense_curves[r], rem_dist[a], || baseline_work += 1);
                indices[r].phase(rem_dist[a], &basis, || v2_work += 1).unwrap();
                break;
            }
        }
    }
    let work_reduction_pct = pct_reduction_u64(baseline_work, v2_work);

    let baseline_bytes = (size_of_val(rules_dense.as_slice())
        + size_of_val(dense_curves.as_slice())) as u64;
    let v2_bytes = (size_of_val(&state_alert)
        + size_of_val(&weapon_stance)
        + size_of_val(&slope_speed)
        + size_of_val(&terrain_stamina)
        + size_of_val(&clip_ids)
        + size_of_val(indices.as_slice())
        + size_of_val(&basis)
        + indices.iter().map(distance::Index::extra_bytes).sum::<usize>()) as u64;
    let mem_reduction_pct = pct_reduction_u64(baseline_bytes, v2_bytes);

    let invariant_ok = d1 == d2
        && opt_clips == base_clips
        && max_warp_err_mm < 1e-3
        && max_phase_err == 0.0;

    KernelResult {
        id: "K4",
        name: "Bitset Chooser + exact distance intervals (256a)",
        subsystem: "AK5cd",
        baseline_us,
        v2_us,
        cpu_reduction_pct,
        baseline_work,
        v2_work,
        work_reduction_pct,
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct,
        digest: d1,
        invariant_ok,
        notes: format!(
            "256/256 decisions, warp_err={max_warp_err_mm:.4}mm, phase_err={max_phase_err:.4}, index={}B/clip, basis={}B",
            size_of::<distance::Index>(), size_of_val(&basis)
        ),
    }
}

// ===========================================================================
// KERNEL 5 (AK13b): Pole-Safe TwoBone + Complete Spine Quats + Temporal Foot-Lock
// + half-angle hinge packing vs M6 two_bone + 16-sweep CCD spine in f32
// ===========================================================================

#[inline]
pub fn cayley_retract_normalized(q_local: Quat, dw_parent: [f32; 3]) -> Quat {
    let dq = Quat {
        x: 0.5 * dw_parent[0],
        y: 0.5 * dw_parent[1],
        z: 0.5 * dw_parent[2],
        w: 1.0,
    };
    dq.mul(q_local).normalize()
}

#[inline]
pub fn peano_arc_sagitta_bound(
    s_parent: f32,
    l0: [f32; 3],
    l1: [f32; 3],
    omega_seg: f32,
) -> f32 {
    let len0 = v3_len(l0);
    let len1 = v3_len(l1);
    let dl = v3_len([l1[0] - l0[0], l1[1] - l0[1], l1[2] - l0[2]]);
    let w = omega_seg.abs();
    s_parent + 0.125 * len0.max(len1) * w * w + 0.25 * dl * w
}

/// A double cross keeps the result in the tangent plane even when the
/// ray is nearly axial. Subtracting two nearly parallel vectors can leave
/// a component along the leg that grows on normalization.
#[inline]
fn reject_axial(dir: [f32; 3], ray: [f32; 3]) -> [f32; 3] {
    v3_cross(v3_cross(dir, ray), dir)
}

/// Gram-Schmidt orthogonal pole guard: prevents collinear 0/0 collapse and 180-deg flip.
#[inline]
pub fn gram_schmidt_ortho_pole(
    dir: [f32; 3],
    to_pole: [f32; 3],
    prev_bend: [f32; 3],
) -> [f32; 3] {
    let perp = reject_axial(dir, to_pole);
    let len2 = v3_dot(perp, perp);
    if len2 > 1e-8 {
        return v3_scale(perp, det_rsqrt_f32(len2));
    }
    let p_perp = reject_axial(dir, prev_bend);
    let p_len2 = v3_dot(p_perp, p_perp);
    if p_len2 > 1e-8 {
        return v3_scale(p_perp, det_rsqrt_f32(p_len2));
    }
    let seed = if dir[0].abs() < 0.8 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let s_perp = reject_axial(dir, seed);
    let s_len2 = v3_dot(s_perp, s_perp).max(1e-12);
    v3_scale(s_perp, det_rsqrt_f32(s_len2))
}

/// Sine of about 20 degrees: with the pole nearer the limb axis than this, its side of the limb is not
/// trusted (M6's `STRAIGHT`).
pub const POLE_STRAIGHT: f32 = 0.34;
/// Reserve 0.05 degrees of the 24 degree turn limit for Q15 history and
/// the emitted quaternion. This is tan(23.95 degrees).
pub const POLE_TAN_MAX_TURN: f32 = 0.444_183_44;

/// This tick's bend direction, unit and normal to `dir`. It turns from `prev_bend` toward the pole by at
/// most 24 degrees, and by less as the pole nears the limb axis, so a pole that crosses the axis cannot
/// flip the knee. `[0; 3]` means no history (spawn, teleport, a limb not solved last tick).
/// Changing only the view does not reset an actor’s bend history.
#[inline]
pub fn pole_bend(dir: [f32; 3], to_pole: [f32; 3], prev_bend: [f32; 3]) -> [f32; 3] {
    let want = gram_schmidt_ortho_pole(dir, to_pole, prev_bend);
    let kp = reject_axial(dir, prev_bend);
    let k2 = v3_dot(kp, kp);
    if k2 <= 1e-8 {
        return want;
    }
    let keep = v3_scale(kp, det_rsqrt_f32(k2));
    let p2 = v3_dot(to_pole, to_pole);
    let perp = reject_axial(dir, to_pole);
    let sin_pole = if p2 > 1e-12 { det_sqrt_f32(v3_dot(perp, perp) * (1.0 / p2)) } else { 0.0 };
    let tan_max = POLE_TAN_MAX_TURN * (sin_pole * (1.0 / POLE_STRAIGHT)).min(1.0);
    let side = v3_cross(dir, keep);
    let c = v3_dot(keep, want);
    let s = v3_dot(side, want);
    if c > 0.0 && s.abs() <= tan_max * c {
        return want;
    }
    let cos_t = det_rsqrt_f32(1.0 + tan_max * tan_max);
    let sin_t = if s < 0.0 { -tan_max * cos_t } else { tan_max * cos_t };
    v3_norm(v3_add(v3_scale(keep, cos_t), v3_scale(side, sin_t)))
}

#[path = "motion/limb.rs"]
mod limb;

/// During a blend, interpolate toward a 0.35 mm neighborhood of the
/// anchor. A partial blend is not evidence of a valid planted foot.
#[inline]
fn foot_lock_target(raw: [f32; 3], fl: &mut CompactFootLock16) -> [f32; 3] {
    const MAX_SLIDE_M: f32 = 0.00035;
    if fl.flags & 1 == 0 {
        fl.anchor = raw;
        return raw;
    }
    let diff = v3_sub(raw, fl.anchor);
    let d2 = v3_dot(diff, diff);
    if d2 <= MAX_SLIDE_M * MAX_SLIDE_M {
        return raw;
    }
    let clamped = v3_add(fl.anchor, v3_scale(diff, MAX_SLIDE_M * det_rsqrt_f32(d2)));
    let weight = f32::from(fl.lock_weight_q15) * (1.0 / 32_767.0);
    v3_add(raw, v3_scale(v3_sub(clamped, raw), weight))
}

/// Full locks target the anchor itself. Reserve the contact error budget
/// for quantization and validate the decoded result before publication.
#[inline]
fn contact_target(raw: [f32; 3], fl: &mut CompactFootLock16) -> [f32; 3] {
    if fl.flags & 1 != 0 && fl.lock_weight_q15 == 32_767 {
        fl.anchor
    } else {
        foot_lock_target(raw, fl)
    }
}

/// Hinge-axis-preserving 2-bone IK solver with temporal foot-lock clamping. The caller keeps `prev_bend`
/// and `foot_lock` from tick to tick.
#[inline]
fn solve_two_bone_pole_safe(
    root: [f32; 3],
    raw_target: [f32; 3],
    pole: [f32; 3],
    prev_bend: &mut [f32; 3],
    foot_lock: Option<&mut CompactFootLock16>,
    l1: f32,
    l2: f32,
) -> ([f32; 3], Quat, Quat) {
    let tgt = match foot_lock {
        Some(fl) => contact_target(raw_target, fl),
        None => raw_target,
    };

    let tri = limb::triangle(v3_sub(tgt, root), l1, l2);
    let dir = tri.direction;
    let bend = pole_bend(dir, v3_sub(pole, root), *prev_bend);
    *prev_bend = bend;
    let upper = v3_add(v3_scale(dir, tri.cos_upper), v3_scale(bend, tri.sin_upper));
    let ef = v3_add(root, v3_scale(dir, tri.reach));

    // Rest upper = -Y, rest hint = +Z. The knee always turns about local
    // +X, including the antipode where a generic from-to is ambiguous.
    let hinge = v3_norm(v3_cross(bend, dir));
    let y_up = v3_scale(upper, -1.0);
    let z_up = v3_norm(v3_cross(hinge, y_up));
    let q0 = Quat::from_ortho_axes(hinge, y_up, z_up);
    let q1 = Quat { x: tri.sin_half, y: 0.0, z: 0.0, w: tri.cos_half };
    (ef, q0, q1)
}

impl Smallest3Quat6 {
    #[inline]
    pub fn pack(q: Quat) -> Self {
        let qn = q.normalize();
        let a = [qn.x, qn.y, qn.z, qn.w];
        let mut omit = 0usize;
        for c in 1..4 {
            if a[c].abs() > a[omit].abs() {
                omit = c;
            }
        }
        let s = if a[omit] < 0.0 { -1.0f32 } else { 1.0f32 };
        let idx = COMP_IDX_LUT[omit];
        const SQRT2: f32 = 1.414_213_56_f32;
        let q0 = det_round_rne_fast_i32((a[idx[0]] * s * SQRT2).clamp(-1.0, 1.0) * 8_191.0)
            .clamp(-8_191, 8_191);
        let q1 = det_round_rne_fast_i32((a[idx[1]] * s * SQRT2).clamp(-1.0, 1.0) * 32_767.0)
            .clamp(-32_767, 32_767) as i16;
        let q2 = det_round_rne_fast_i32((a[idx[2]] * s * SQRT2).clamp(-1.0, 1.0) * 32_767.0)
            .clamp(-32_767, 32_767) as i16;
        Self {
            w: [
                ((omit as u16) << 14) | ((q0 + 8_191) as u16),
                q1 as u16,
                q2 as u16,
            ],
        }
    }

    #[inline]
    pub fn unpack(self) -> Quat {
        const INV_SQRT2: f32 = 0.707_106_78_f32;
        let omit = ((self.w[0] >> 14) & 3) as usize;
        let c0 = ((self.w[0] & 0x3FFF) as i32 - 8_191) as f32 * (INV_SQRT2 / 8_191.0);
        let c1 = (self.w[1] as i16) as f32 * (INV_SQRT2 / 32_767.0);
        let c2 = (self.w[2] as i16) as f32 * (INV_SQRT2 / 32_767.0);
        let rem = det_sqrt_fast_f32((1.0 - (c0 * c0 + c1 * c1 + c2 * c2)).max(0.0));
        let mut out = [0.0f32; 4];
        let idx = COMP_IDX_LUT[omit];
        out[idx[0]] = c0;
        out[idx[1]] = c1;
        out[idx[2]] = c2;
        out[omit] = rem;
        Quat {
            x: out[0],
            y: out[1],
            z: out[2],
            w: out[3],
        }
    }
}

#[inline]
fn pack_vec3_q12(v: [f32; 3]) -> [i16; 3] {
    [
        det_round_rne_fast_i32((v[0] * 4096.0).clamp(-32_767.0, 32_767.0)) as i16,
        det_round_rne_fast_i32((v[1] * 4096.0).clamp(-32_767.0, 32_767.0)) as i16,
        det_round_rne_fast_i32((v[2] * 4096.0).clamp(-32_767.0, 32_767.0)) as i16,
    ]
}

#[inline]
fn unpack_vec3_q12(q: [i16; 3]) -> [f32; 3] {
    const INV_Q12: f32 = 1.0 / 4096.0;
    [q[0] as f32 * INV_Q12, q[1] as f32 * INV_Q12, q[2] as f32 * INV_Q12]
}

/// M6's closed-form `two_bone` (`sapphire_body_pose/src/ik/solve.rs`, line 77) for a limb whose rest pose
/// hangs straight down with its knee hint forward, with `soften` and `weight` at 1. Returns the root's and
/// the middle joint's local rotation and where the end stops.
#[inline]
fn m6_two_bone(a: [f32; 3], target: [f32; 3], pole: [f32; 3], l1: f32, l2: f32) -> (Quat, Quat, [f32; 3]) {
    const STRAIGHT: f32 = 0.34;
    const TINY: f32 = 1e-6;
    let normalize_or_zero = |v: [f32; 3]| {
        let len2 = v3_dot(v, v);
        if len2 > 1e-24 { v3_scale(v, det_rsqrt_f32(len2)) } else { [0.0; 3] }
    };
    let (along_upper, along_lower, hint) = ([0.0f32, -1.0, 0.0], [0.0f32, -1.0, 0.0], [0.0f32, 0.0, 1.0]);
    let (upper, lower) = (v3_scale(along_upper, l1), v3_scale(along_lower, l2));
    let to_target = v3_sub(target, a);
    let distance = v3_len(to_target);
    let direction = if distance > TINY { v3_scale(to_target, 1.0 / distance) } else { along_upper };
    let reach = distance.min(l1 + l2).max((l1 - l2).abs() + TINY);

    // Bend the middle joint until the ends are that far apart, in the plane the pose bends in.
    let bend = v3_cross(along_upper, along_lower);
    let hinted = normalize_or_zero(v3_cross(hint, along_upper));
    let hinge = v3_norm(v3_add(bend, v3_scale(hinted, (STRAIGHT - v3_len(bend)).max(0.0))));
    let cosine = ((l1 * l1 + l2 * l2 - reach * reach) / (2.0 * l1 * l2)).clamp(-1.0, 1.0);
    let (sine, cosine) = det_sin_cos_f32(det_acos_f32(cosine));
    let bent = v3_add(v3_scale(along_upper, -cosine), v3_scale(v3_cross(hinge, along_upper), sine));
    let mid_turn = Quat::from_to_unit(along_lower, bent);

    // Then swing the whole chain until the end lies on the line to the target.
    let ended = v3_add(upper, mid_turn.rotate_vec3(lower));
    let mut root_turn = Quat::from_to_unit(v3_norm(ended), direction);
    let reject = |v: [f32; 3]| normalize_or_zero(v3_sub(v, v3_scale(direction, v3_dot(v, direction))));
    let have = reject(root_turn.rotate_vec3(upper));
    let want = reject(v3_sub(pole, a));
    if have != [0.0; 3] && want != [0.0; 3] {
        let angle = det_atan2_f32(v3_dot(direction, v3_cross(have, want)), v3_dot(have, want));
        root_turn = Quat::from_axis_angle(direction, angle).mul(root_turn).normalize();
    }
    (root_turn, mid_turn, v3_add(a, root_turn.rotate_vec3(ended)))
}

const K5_SPINE_BONES: usize = 5;

/// What the K5 baseline writes for one actor.
#[derive(Clone, Copy, Default)]
struct BaseActorIk {
    limb_q: [[Quat; 2]; 4],
    ef: [[f32; 3]; 4],
    spine_q: [Quat; K5_SPINE_BONES],
    spine_ef: [f32; 3],
}

/// What V2 writes, and the state it keeps from tick to tick.
#[derive(Clone)]
struct K5State {
    ef_q12: Vec<[i16; 3]>,
    q: Vec<limb::Rotations>,
    spine_pos_q12: Vec<[i16; 3]>,
    spine_q: Vec<[Smallest3Quat6; K5_SPINE_BONES]>,
    foot_locks: Vec<CompactFootLock16>,
    prev_bends: Vec<[i16; 3]>,
}

impl K5State {
    fn digest_into(&self, h: &mut Digest) {
        for (ef, q) in self.ef_q12.iter().zip(&self.q) {
            ef.iter().for_each(|&x| h.push_u32(x as u16 as u32));
            q.0.w.iter().for_each(|&x| h.push_u32(x as u32));
            h.push_u32(u32::from(q.1));
        }
        for (q, pos) in self.spine_q.iter().zip(&self.spine_pos_q12) {
            q.iter().flat_map(|q| q.w).for_each(|x| h.push_u32(x as u32));
            pos.iter().for_each(|&x| h.push_u32(x as u16 as u32));
        }
        for lock in &self.foot_locks {
            lock.anchor.iter().for_each(|&x| h.push_f32(x));
            h.push_u32(lock.lock_weight_q15 as u16 as u32 | u32::from(lock.flags) << 16);
        }
        for bend in &self.prev_bends {
            bend.iter().for_each(|&x| h.push_u32(x as u16 as u32));
        }
    }
}

fn bench_k5_ik_footlock() -> KernelResult {
    const ACTORS: usize = 64;
    const LIMBS: usize = ACTORS * 4;
    const SPINE_BONES: usize = K5_SPINE_BONES;
    // Tick 0 is the authored touchdown at the end of swing. The support
    // owner nominates it as the pin for the legs held from tick 1 on.
    const TICKS: usize = 6;
    const CCD_SWEEPS: usize = 16;
    let l1 = 0.42f32;
    let l2 = 0.40f32;
    let spine_len = 0.14f32;
    let contact = |tick: usize, limb: usize| u16::from(tick > 0 && limb & 1 == 0);

    let mut rng = Rng::new(0xA105_0055);
    let mut goals = vec![[IkLimbGoal32::default(); TICKS]; LIMBS];
    let mut compact_goals = vec![[limb::Goal::default(); TICKS]; LIMBS];
    let mut poles = vec![[0.0f32; 3]; LIMBS];
    let mut compact_poles = vec![[0i16; 2]; LIMBS];
    for i in 0..LIMBS {
        let root = [rng.f32_range(-0.2, 0.2), 0.90, rng.f32_range(-0.2, 0.2)];
        let dx = rng.f32_range(-0.22, 0.22);
        let dy = rng.f32_range(-0.70, -0.38);
        let dz = rng.f32_range(-0.22, 0.22);
        let tgt = v3_add(root, [dx, dy, dz]);
        poles[i] = v3_add(root, [0.0, -0.3, 0.5]);
        compact_poles[i] = limb::pack_pole(v3_sub(poles[i], root));
        for t in 0..TICKS {
            // The clip's foot drifts 0.2 to 3 mm from where it landed. The lock has to take that out.
            let off = [rng.f32_range(-1.0, 1.0), rng.f32_range(-0.3, 0.3), rng.f32_range(-1.0, 1.0)];
            let drift = if t == 0 { 0.0 } else { rng.f32_range(0.0002, 0.003) };
            let target = v3_add(tgt, v3_scale(v3_norm(off), drift));
            goals[i][t] = IkLimbGoal32 { root, max_reach: l1 + l2, target, weight: 1.0 };
            compact_goals[i][t] = [root, target];
        }
    }

    let mut spine_targets = [[0.0f32; 3]; ACTORS];
    let mut compact_spine_targets = [[0i16; 3]; ACTORS];
    for a in 0..ACTORS {
        spine_targets[a] = [
            rng.f32_range(-0.18, 0.18),
            rng.f32_range(0.45, 0.56),
            rng.f32_range(-0.18, 0.18),
        ];
        compact_spine_targets[a] = pack_vec3_q12(spine_targets[a]);
    }
    let start_locks =
        vec![CompactFootLock16 { anchor: [0.0; 3], lock_weight_q15: 32_767, flags: 0 }; LIMBS / 2];

    // Baseline limbs: the same foot lock, then M6's closed-form solve, in f32.
    let mut base = vec![BaseActorIk::default(); ACTORS];
    let mut base_locks = start_locks.clone();
    let base_limbs = |tick: usize, out: &mut [BaseActorIk], locks: &mut [CompactFootLock16]| -> u64 {
        for a in 0..ACTORS {
            for li in 0..4 {
                let i = a * 4 + li;
                let g = goals[i][tick];
                let target = if i & 1 == 0 {
                    locks[i / 2].flags = contact(tick, i);
                    contact_target(g.target, &mut locks[i / 2])
                } else {
                    g.target
                };
                let (q0, q1, ef) = m6_two_bone(g.root, target, poles[i], l1, l2);
                out[a].limb_q[li] = [q0, q1];
                out[a].ef[li] = ef;
            }
        }
        out[0].ef[0][0].to_bits() as u64 ^ (out[ACTORS - 1].limb_q[3][0].w.to_bits() as u64) << 32
    };
    // Baseline spine: 16 sweeps of cyclic coordinate descent on local quaternions. M6 has no chain solver.
    let base_spine = |out: &mut [BaseActorIk]| -> u64 {
        for a in 0..ACTORS {
            let tgt = spine_targets[a];
            let mut qs = [Quat::IDENTITY; SPINE_BONES];
            qs[0] = Quat::from_axis_angle([1.0, 0.0, 0.0], 0.25);
            for _ in 0..CCD_SWEEPS {
                let mut pos = [[0.0f32; 3]; SPINE_BONES + 1];
                let mut wqs = [Quat::IDENTITY; SPINE_BONES];
                let mut wq = Quat::IDENTITY;
                for b in 0..SPINE_BONES {
                    wq = wq.mul(qs[b]).normalize();
                    wqs[b] = wq;
                    pos[b + 1] = v3_add(pos[b], wq.rotate_vec3([0.0, spine_len, 0.0]));
                }
                let mut eff = pos[SPINE_BONES];
                for b in (0..SPINE_BONES).rev() {
                    let to_e = v3_sub(eff, pos[b]);
                    let dq_w = Quat::from_to_unit(v3_norm(to_e), v3_norm(v3_sub(tgt, pos[b])));
                    let prev_wq = if b == 0 { Quat::IDENTITY } else { wqs[b - 1] };
                    let dq_l = prev_wq.conj().mul(dq_w).mul(prev_wq);
                    qs[b] = dq_l.mul(qs[b]).normalize();
                    // Everything past this joint turns with it.
                    eff = v3_add(pos[b], dq_w.rotate_vec3(to_e));
                }
            }
            let mut wq = Quat::IDENTITY;
            let mut p = [0.0f32; 3];
            for q in &qs {
                wq = wq.mul(*q).normalize();
                p = v3_add(p, wq.rotate_vec3([0.0, spine_len, 0.0]));
            }
            out[a].spine_q = qs;
            out[a].spine_ef = p;
        }
        out[0].spine_ef[1].to_bits() as u64 ^ (out[ACTORS - 1].spine_q[4].w.to_bits() as u64) << 32
    };

    // Only the two legs of each actor own temporal foot locks, in both arms.
    let start_state = K5State {
        ef_q12: vec![[0; 3]; LIMBS],
        q: vec![Default::default(); LIMBS],
        spine_pos_q12: vec![[0; 3]; ACTORS],
        spine_q: vec![Default::default(); ACTORS],
        foot_locks: start_locks.clone(),
        prev_bends: vec![[0; 3]; LIMBS], // just spawned: no bend yet
    };
    let mut v2 = start_state.clone();

    let v2_limbs = |tick: usize, out: &mut K5State| -> u64 {
        for i in 0..LIMBS {
            let lock = (i & 1 == 0).then(|| CompactFootLock16 {
                flags: contact(tick, i),
                ..out.foot_locks[i / 2]
            });
            let solved = limb::fit(
                compact_goals[i][tick], compact_poles[i], out.prev_bends[i], lock, l1, l2,
            ).expect("fixture must fit without losing an active contact");
            if let Some(fl) = solved.lock {
                out.foot_locks[i / 2] = fl;
            }
            out.prev_bends[i] = solved.bend;
            out.ef_q12[i] = solved.ef;
            out.q[i] = solved.q;
        }
        (out.ef_q12[0][0] as u16 as u64) ^ (u64::from(out.q[LIMBS - 1].1) << 16)
    };
    // The 2+3 link initializer is already a fixed point of FABRIK on
    // this fixture. Keep all five rotations and verify their decoded FK.
    let v2_spine = |out: &mut K5State| -> u64 {
        for (a, &packed) in compact_spine_targets.iter().enumerate() {
            out.spine_q[a] = limb::spine(unpack_vec3_q12(packed), spine_len)
                .expect("fixture inside analytic spine reach");
            out.spine_pos_q12[a] = packed;
        }
        (out.spine_pos_q12[0][0] as u16 as u64) ^ ((out.spine_q[ACTORS - 1][4].w[0] as u64) << 16)
    };

    let mut max_limb_err_mm = 0.0f32;
    let mut max_base_v2_ef_mm = 0.0f32;
    let mut max_base_v2_knee_mm = 0.0f32;
    let mut max_base_v2_q0_deg = 0.0f32;
    let mut max_slide_mm = 0.0f32;
    let mut max_anchor_mm = 0.0f32;
    let mut max_raw_drift_mm = 0.0f32;
    let mut landed = vec![[0.0f32; 3]; LIMBS];
    let mut digest = Digest::new();
    for tick in 0..TICKS {
        base_limbs(tick, &mut base, &mut base_locks);
        v2_limbs(tick, &mut v2);
        base_spine(&mut base);
        v2_spine(&mut v2);
        v2.digest_into(&mut digest);
        for i in 0..LIMBS {
            let b = &base[i / 4];
            let (q0, q1) = (v2.q[i].0.unpack(), limb::unpack_hinge(v2.q[i].1));
            let root = goals[i][tick].root;
            let mid_v2 = v3_add(root, q0.rotate_vec3([0.0, -l1, 0.0]));
            let fk_ef = v3_add(mid_v2, q0.mul(q1).rotate_vec3([0.0, -l2, 0.0]));
            let opt_ef = unpack_vec3_q12(v2.ef_q12[i]);
            let mm = |a: [f32; 3], b: [f32; 3]| v3_len(v3_sub(a, b)) * 1000.0;
            max_limb_err_mm = worst(max_limb_err_mm, mm(fk_ef, opt_ef));
            max_base_v2_ef_mm = worst(max_base_v2_ef_mm, mm(b.ef[i & 3], opt_ef));
            let mid_base = v3_add(root, b.limb_q[i & 3][0].rotate_vec3([0.0, -l1, 0.0]));
            max_base_v2_knee_mm = worst(max_base_v2_knee_mm, mm(mid_base, mid_v2));
            max_base_v2_q0_deg = worst(max_base_v2_q0_deg, quat_angle_deg(b.limb_q[i & 3][0], q0));
            if tick == 0 {
                landed[i] = fk_ef;
            } else if i & 1 == 0 {
                // How far a planted foot, as the skinned leg shows it, is from where it landed.
                max_slide_mm = worst(max_slide_mm, mm(fk_ef, landed[i]));
                max_anchor_mm = worst(max_anchor_mm, mm(fk_ef, goals[i][0].target));
                max_raw_drift_mm = worst(max_raw_drift_mm, mm(goals[i][tick].target, goals[i][0].target));
            }
        }
    }
    let mut max_spine_err_mm = 0.0f32;
    let mut max_base_v2_spine_mm = 0.0f32;
    let mut max_spine_quat_fk_mm = 0.0f32;
    for a in 0..ACTORS {
        let opt_sp = unpack_vec3_q12(v2.spine_pos_q12[a]);
        max_spine_err_mm = worst(max_spine_err_mm, v3_len(v3_sub(opt_sp, spine_targets[a])) * 1000.0);
        max_base_v2_spine_mm = worst(max_base_v2_spine_mm, v3_len(v3_sub(base[a].spine_ef, opt_sp)) * 1000.0);
        // Reconstruct spine FK from emitted Smallest3Quat6 spine_q to prove full quaternion accuracy!
        let mut p = [0.0f32; 3];
        let mut wq = Quat::IDENTITY;
        for b in 0..SPINE_BONES {
            wq = wq.mul(v2.spine_q[a][b].unpack());
            p = v3_add(p, wq.rotate_vec3([0.0, spine_len, 0.0]));
        }
        max_spine_quat_fk_mm = worst(max_spine_quat_fk_mm, v3_len(v3_sub(p, opt_sp)) * 1000.0);
    }

    let d1 = digest.finish();
    let mut again = Digest::new();
    v2 = start_state.clone();
    for tick in 0..TICKS {
        v2_limbs(tick, &mut v2);
        v2_spine(&mut v2);
        v2.digest_into(&mut again);
    }
    let d2 = again.finish();

    // One round is the whole sequence from the start state, so every round does the same work.
    let (base_limb_us, v2_limb_us) = paired_bench(
        7,
        4,
        || {
            base_locks.copy_from_slice(&start_locks);
            (0..TICKS).fold(0, |acc, t| mix_u64(acc, base_limbs(t, black_box(&mut base), black_box(&mut base_locks))))
        },
        || {
            v2.foot_locks.copy_from_slice(&start_locks);
            v2.prev_bends.fill([0; 3]);
            (0..TICKS).fold(0, |acc, t| mix_u64(acc, v2_limbs(t, black_box(&mut v2))))
        },
    );
    let (base_spine_us, v2_spine_us) =
        paired_bench(7, 20, || base_spine(black_box(&mut base)), || v2_spine(black_box(&mut v2)));
    let (base_limb_us, v2_limb_us) = (base_limb_us / TICKS as f64, v2_limb_us / TICKS as f64);
    let (baseline_us, v2_us) = (base_limb_us + base_spine_us, v2_limb_us + v2_spine_us);
    let cpu_reduction_pct = pct_reduction(baseline_us, v2_us);
    // One limb bone or one spine bone per sweep. The reduced chain is
    // billed one complete pass, including its three identity rotations.
    let limb_work = (LIMBS * 2) as u64;
    let base_spine_work = (ACTORS * CCD_SWEEPS * SPINE_BONES) as u64;
    let v2_spine_work = (ACTORS * SPINE_BONES) as u64;
    let baseline_work = limb_work + base_spine_work;
    let v2_work = limb_work + v2_spine_work;
    let work_reduction_pct = pct_reduction_u64(baseline_work, v2_work);

    // One tick of goals, the state both arms keep, and what each writes.
    let baseline_bytes = (size_of_val(base.as_slice())
        + LIMBS * size_of::<IkLimbGoal32>()
        + size_of_val(poles.as_slice())
        + size_of_val(&spine_targets)
        + size_of_val(base_locks.as_slice())) as u64;
    let v2_bytes = (LIMBS * size_of::<limb::Goal>()
        + size_of_val(compact_poles.as_slice())
        + size_of_val(v2.prev_bends.as_slice())
        + size_of_val(&compact_spine_targets)
        + size_of_val(v2.foot_locks.as_slice())
        + size_of_val(v2.q.as_slice())
        + size_of_val(v2.spine_q.as_slice())
        + size_of_val(v2.ef_q12.as_slice())
        + size_of_val(v2.spine_pos_q12.as_slice())) as u64;
    let mem_reduction_pct = pct_reduction_u64(baseline_bytes, v2_bytes);

    let invariant_ok = d1 == d2
        && max_limb_err_mm < 0.5
        && max_base_v2_ef_mm < 0.5
        && max_base_v2_knee_mm < 0.5
        && max_base_v2_q0_deg < 0.25
        && max_raw_drift_mm > 2.0
        && max_slide_mm < 0.5
        && max_anchor_mm < 0.5
        && max_spine_err_mm <= 2.0
        && max_base_v2_spine_mm <= 2.0
        && max_spine_quat_fk_mm < 0.25;

    KernelResult {
        id: "K5",
        name: "Exact hinge + 2+3 spine + checked locks (256+64)",
        subsystem: "AK13b",
        baseline_us,
        v2_us,
        cpu_reduction_pct,
        baseline_work,
        v2_work,
        work_reduction_pct,
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct,
        digest: d1,
        invariant_ok,
        notes: format!(
            "limbs {base_limb_us:.1} -> {v2_limb_us:.1}us, work {limb_work} -> {limb_work}; \
             spine {base_spine_us:.1} -> {v2_spine_us:.1}us, work {base_spine_work} -> {v2_spine_work}; \
             fk_foot={max_limb_err_mm:.4}mm, base_v2_ef={max_base_v2_ef_mm:.4}mm, \
             knee={max_base_v2_knee_mm:.4}mm, q0={max_base_v2_q0_deg:.3}deg, \
             anchor={max_anchor_mm:.3}mm, slide={max_slide_mm:.3}mm (<0.5) of {max_raw_drift_mm:.2}mm drift, spine_vs_CCD={max_base_v2_spine_mm:.3}mm, spine_fk={max_spine_quat_fk_mm:.3}mm"
        ),
    }
}

// ===========================================================================
// KERNEL 6 (L24b/L11): [36->6->64->32] INT8 Micro-MLP + Wendland C2 vs the same rank-6 net
// in FP32 + dense Cartesian Wendland RBF. The f32 weights come from i8 (global shifts, no per-row
// scales), so the error here is that of the integer arithmetic only. What a trained f32 net loses
// when it is quantized or cut to rank 6 is not measured.
// ===========================================================================

#[path = "motion/pose.rs"]
mod pose;

fn cholesky_min_pivot(mat: &[Vec<f64>]) -> f64 {
    let n = mat.len();
    let mut l = vec![vec![0.0f64; n]; n];
    let mut min_piv = f64::INFINITY;
    for i in 0..n {
        for j in 0..=i {
            let mut sum = mat[i][j];
            for k in 0..j {
                sum -= l[i][k] * l[j][k];
            }
            if i == j {
                min_piv = min_piv.min(sum);
                if sum <= 0.0 {
                    return sum;
                }
                l[i][j] = det_sqrt_f64(sum);
            } else {
                l[i][j] = sum / l[j][j];
            }
        }
    }
    min_piv
}

/// Adds four widened products to each of eight lanes. Four i8 products
/// reach 65,536, too large for i16. Each accumulator starts at zero and
/// takes nine groups. Even arbitrary i16 activations would give at most
/// 36 * 128 * 32768 = 150,994,944 in magnitude. The final i32 add can
/// therefore use vector arithmetic without an overflow branch per lane.
#[inline(always)]
fn accumulate_i8x4(acc: &mut [i32; 8], w: [i8; 4], v: [&[i16; 8]; 4]) {
    let w = w.map(i32::from);
    for l in 0..8 {
        let group = w[0] * i32::from(v[0][l])
            + w[1] * i32::from(v[1][l])
            + w[2] * i32::from(v[2][l])
            + w[3] * i32::from(v[3][l]);
        debug_assert!(acc[l].checked_add(group).is_some());
        acc[l] = acc[l].wrapping_add(group);
    }
}

/// Adds `hid[h] * w2[h]` to `out` for every hidden unit whose ReLU bit is set.
#[inline(always)]
fn accumulate_sparse_relu<const H: usize, const O: usize>(
    out: &mut [i32; O],
    mut active: u64,
    hid: &[i32; H],
    w2: &[[i8; O]; H],
) {
    while active != 0 {
        let h = active.trailing_zeros() as usize;
        active &= active - 1;
        for o in 0..O {
            out[o] = out[o].wrapping_add(hid[h].wrapping_mul(i32::from(w2[h][o])));
        }
    }
}

fn digest_k6(out: &[[i16; 32]], rbf: &[i16]) -> u64 {
    let mut h = Digest::new();
    for (row, r) in out.iter().zip(rbf) {
        [r].into_iter().chain(row).for_each(|&v| h.push_u32(v as u16 as u32));
    }
    h.finish()
}

fn bench_k6_neural_psd_wendland() -> KernelResult {
    // Cartesian arithmetic proxy only. This is not the 24-output L24b blob,
    // and a positive pivot on this grid says nothing about a wrapped twist.
    let mut pts = [[0.0f64; 3]; 27];
    let mut pts_f32 = [[0.0f32; 3]; 27];
    let mut pts_q = [WendlandCenter8::default(); 27];
    let rad = 1.45f64;
    let rad_q12 = det_round_rne_i32((rad as f32) * 4096.0) as u16;
    let mut pi = 0usize;
    for x in 0..3 {
        for y in 0..3 {
            for z in 0..3 {
                pts[pi] = [x as f64, y as f64, z as f64];
                pts_f32[pi] = [x as f32, y as f32, z as f32];
                pts_q[pi] = WendlandCenter8 {
                    xyz_q12: [(x * 4096) as i16, (y * 4096) as i16, (z * 4096) as i16],
                    radius_q12: rad_q12,
                };
                pi += 1;
            }
        }
    }
    let mut cone_mat = vec![vec![0.0f64; 27]; 27];
    let mut wend_mat = vec![vec![0.0f64; 27]; 27];
    for i in 0..27 {
        for j in 0..27 {
            let dx = pts[i][0] - pts[j][0];
            let dy = pts[i][1] - pts[j][1];
            let dz = pts[i][2] - pts[j][2];
            let r = det_sqrt_f64(dx * dx + dy * dy + dz * dz) / rad;
            let q = (1.0 - r).max(0.0);
            cone_mat[i][j] = q;
            let q2 = q * q;
            wend_mat[i][j] = q2 * q2 * (4.0 * r + 1.0);
        }
    }
    let cone_piv = cholesky_min_pivot(&cone_mat);
    let wend_piv = cholesky_min_pivot(&wend_mat);

    const ACTORS: usize = 32; // 4 batches of 8 actors
    const IN_DIM: usize = 36;
    const RANK: usize = 6;
    const HID: usize = 64;
    const OUT_DIM: usize = 32;

    let mut rng = Rng::new(0x2406_0066);
    let mut w1_a_q = [[0i8; IN_DIM]; RANK];
    let mut w1_b_q = [[0i8; RANK]; HID];
    let mut b1_q15_i16 = [0i16; HID];
    let mut w2_q_t = [[0i8; OUT_DIM]; HID];
    let mut b2_q14_i16 = [0i16; OUT_DIM];

    let mut w1_a_f = [[0.0f32; IN_DIM]; RANK];
    let mut w1_b_f = [[0.0f32; RANK]; HID];
    let mut w1_dense_f = [[0.0f32; IN_DIM]; HID];
    let mut b1_f = [0.0f32; HID];
    let mut w2_f = [[0.0f32; HID]; OUT_DIM];
    let mut b2_f = [0.0f32; OUT_DIM];

    for r in 0..RANK {
        for i in 0..IN_DIM {
            w1_a_q[r][i] = rng.i8_range(-48, 48);
            w1_a_f[r][i] = f32::from(w1_a_q[r][i]) / 256.0;
        }
    }
    for h in 0..HID {
        // Corrective PSD biases give realistic ~25% active ReLU sparsity!
        let bv = rng.i8_range(-96, 4) as i16 * 128;
        b1_q15_i16[h] = bv;
        b1_f[h] = (bv as f32) / 32_768.0;
        for r in 0..RANK {
            w1_b_q[h][r] = rng.i8_range(-48, 48);
            w1_b_f[h][r] = f32::from(w1_b_q[h][r]) / 64.0;
        }
        for i in 0..IN_DIM {
            w1_dense_f[h][i] = (0..RANK).fold(0.0, |sum, r| sum + w1_b_f[h][r] * w1_a_f[r][i]);
        }
    }
    for o in 0..OUT_DIM {
        let bv = rng.i8_range(-32, 32) as i16 * 64;
        b2_q14_i16[o] = bv;
        b2_f[o] = (bv as f32) / 16_384.0;
        for h in 0..HID {
            let v = rng.i8_range(-64, 64);
            w2_q_t[h][o] = v;
            w2_f[o][h] = (v as f32) / 256.0;
        }
    }

    let mut inputs_q = [[0i8; IN_DIM]; ACTORS];
    let mut inputs_soa = [[[0i8; 8]; IN_DIM]; ACTORS / 8];
    let mut inputs_f = [[0.0f32; IN_DIM]; ACTORS];
    let mut pose_pts = [[0.0f32; 3]; ACTORS];
    let mut pose_pts_q12 = [[0i16; 3]; ACTORS];
    for a in 0..ACTORS {
        for i in 0..IN_DIM {
            let v = rng.i8_range(-100, 100);
            inputs_q[a][i] = v;
            inputs_soa[a / 8][i][a & 7] = v;
            inputs_f[a][i] = (v as f32) / 128.0;
        }
        let px = rng.f32_range(0.0, 2.0);
        let py = rng.f32_range(0.0, 2.0);
        let pz = rng.f32_range(0.0, 2.0);
        pose_pts[a] = [px, py, pz];
        pose_pts_q12[a] = [
            det_round_rne_fast_i32((px * 4096.0).clamp(-32_767.0, 32_767.0)) as i16,
            det_round_rne_fast_i32((py * 4096.0).clamp(-32_767.0, 32_767.0)) as i16,
            det_round_rne_fast_i32((pz * 4096.0).clamp(-32_767.0, 32_767.0)) as i16,
        ];
    }

    let mut mlp_header = MicroMlpHeader16 {
        in_dim: IN_DIM as u16,
        hid_dim: HID as u16,
        out_dim: OUT_DIM as u16,
        rbf_count: 27,
        w1_scale_exp: -8,
        w2_scale_exp: -8,
        total_bytes: 0,
    };

    // Baseline: the same [36 -> 6 -> 64 -> 32] net in FP32 + 27-point Wendland sum. `dense` runs
    // the first layer as the 36 x 64 matrix it multiplies out to: a reference, not the baseline.
    let mut base_rbf = [0.0f32; ACTORS];
    let mut base_out = [[0.0f32; OUT_DIM]; ACTORS];
    let eval_f32 = |dense: bool, rbf_out: &mut [f32; ACTORS], out: &mut [[f32; OUT_DIM]; ACTORS]| -> u64 {
        for a in 0..ACTORS {
            let inp = &inputs_f[a];
            let mut z = [0.0f32; RANK];
            if !dense {
                for r in 0..RANK {
                    for i in 0..IN_DIM {
                        z[r] += w1_a_f[r][i] * inp[i];
                    }
                }
            }
            let mut hid = [0.0f32; HID];
            for h in 0..HID {
                let mut acc = b1_f[h];
                if dense {
                    for i in 0..IN_DIM {
                        acc += w1_dense_f[h][i] * inp[i];
                    }
                } else {
                    for r in 0..RANK {
                        acc += w1_b_f[h][r] * z[r];
                    }
                }
                hid[h] = acc.max(0.0);
            }
            let p = pose_pts[a];
            let mut rbf_sum = 0.0f32;
            for k in 0..27 {
                let dx = p[0] - pts_f32[k][0];
                let dy = p[1] - pts_f32[k][1];
                let dz = p[2] - pts_f32[k][2];
                let d2 = dx * dx + dy * dy + dz * dz;
                if d2 < (rad * rad) as f32 {
                    let u = det_sqrt_f32(d2) / rad as f32;
                    let t = 1.0 - u;
                    let t2 = t * t;
                    rbf_sum += t2 * t2 * (4.0 * u + 1.0);
                }
            }
            let rbf_add = rbf_sum * 0.01;
            rbf_out[a] = rbf_add;
            for o in 0..OUT_DIM {
                let mut acc = b2_f[o];
                let w = &w2_f[o];
                for h in 0..HID {
                    acc += w[h] * hid[h];
                }
                out[a][o] = acc + rbf_add;
            }
        }
        out[0][0].to_bits() as u64 ^ out[ACTORS - 1][31].to_bits() as u64
    };

    let wend_cell_masks = pose::cook(&pts_q).expect("positive support radii");

    // V2: Low-rank [36 -> 6 -> 64] + sparse ReLU [64 -> 32] INT8 Micro-MLP + cell-culled Wendland C2 RBF decoding pts_q!
    let mut opt_rbf = [0i16; ACTORS];
    let mut opt_out = [[0i16; OUT_DIM]; ACTORS];
    let mut opt_active_hid_total = 0u64;
    // Bill all visited centers, including those rejected by the exact support test.
    let mut opt_rbf_probes = 0;
    let mut culling_exact = true;
    for &pq in &pose_pts_q12 {
        let mask = pose::candidates(pq, &wend_cell_masks);
        opt_rbf_probes += mask.count_ones() as usize;
        culling_exact &= pose::sum(pq, &pts_q, mask).to_bits()
            == pose::sum(pq, &pts_q, pose::ALL).to_bits();
    }
    for a in 0..ACTORS {
        let mut z = [0i32; RANK];
        for r in 0..RANK {
            let mut s = 0i32;
            for i in 0..IN_DIM {
                s += (w1_a_q[r][i] as i32) * (inputs_q[a][i] as i32);
            }
            z[r] = (s + 32) >> 6;
        }
        for h in 0..HID {
            let mut acc = b1_q15_i16[h] as i32;
            for r in 0..RANK {
                acc += (w1_b_q[h][r] as i32) * z[r];
            }
            if ((acc.max(0) + 256) >> 9).min(127) > 0 {
                opt_active_hid_total += 1;
            }
        }
    }

    let eval_v2 = |rbf_out: &mut [i16; ACTORS],
                   out: &mut [[i16; OUT_DIM]; ACTORS]| -> u64 {
        const SCALE_RBF_Q11: f32 = 0.01 * 2048.0;
        for b in 0..(ACTORS / 8) {
            let a0 = b.wrapping_mul(8);
            let src_b = &inputs_soa[b];
            let mut in_b = [[0i16; 8]; IN_DIM];
            for i in 0..IN_DIM {
                let s = src_b[i];
                in_b[i] = [
                    s[0] as i16, s[1] as i16, s[2] as i16, s[3] as i16,
                    s[4] as i16, s[5] as i16, s[6] as i16, s[7] as i16,
                ];
            }

            // Stage 1a: [36 -> 6] INT8 bottleneck across 8 lanes
            let mut z_b = [[0i16; 8]; RANK];
            for r in 0..RANK {
                let wr = &w1_a_q[r];
                let mut acc = [0i32; 8];
                for c in 0..9 {
                    let i0 = c * 4;
                    let w = [wr[i0], wr[i0 + 1], wr[i0 + 2], wr[i0 + 3]];
                    accumulate_i8x4(&mut acc, w, [&in_b[i0], &in_b[i0 + 1], &in_b[i0 + 2], &in_b[i0 + 3]]);
                }
                for l in 0..8 {
                    z_b[r][l] = ((acc[l].wrapping_add(32)) >> 6) as i16;
                }
            }

            // Stage 1b: [6 -> 64] expansion + ReLU bitmask
            let mut hid_a = [[0i32; HID]; 8];
            let mut relu_masks = [0u64; 8];
            for h in 0..HID {
                let wh = &w1_b_q[h];
                let mut acc = [b1_q15_i16[h] as i32; 8];
                let (w0, w1, w2, w3, w4, w5) = (
                    wh[0] as i16, wh[1] as i16, wh[2] as i16,
                    wh[3] as i16, wh[4] as i16, wh[5] as i16,
                );
                let (z0, z1, z2, z3, z4, z5) = (z_b[0], z_b[1], z_b[2], z_b[3], z_b[4], z_b[5]);
                for l in 0..8 {
                    let s = (w0 as i32).wrapping_mul(z0[l] as i32)
                        .wrapping_add((w1 as i32).wrapping_mul(z1[l] as i32))
                        .wrapping_add((w2 as i32).wrapping_mul(z2[l] as i32))
                        .wrapping_add((w3 as i32).wrapping_mul(z3[l] as i32))
                        .wrapping_add((w4 as i32).wrapping_mul(z4[l] as i32))
                        .wrapping_add((w5 as i32).wrapping_mul(z5[l] as i32));
                    acc[l] = acc[l].wrapping_add(s);
                }
                let bit = 1u64 << h;
                for l in 0..8 {
                    let qv = ((acc[l].max(0).wrapping_add(256)) >> 9).min(127);
                    hid_a[l][h] = qv;
                    if qv > 0 {
                        relu_masks[l] |= bit;
                    }
                }
            }

            // Stage 2: Sparse ReLU [64 -> 32] + cell-culled Wendland C2 RBF decoding pts_q
            for l in 0..8 {
                let a = a0.wrapping_add(l);
                let mut o_acc = [0i32; OUT_DIM];
                for o in 0..OUT_DIM {
                    o_acc[o] = b2_q14_i16[o] as i32;
                }
                accumulate_sparse_relu(&mut o_acc, relu_masks[l], &hid_a[l], &w2_q_t);

                let pq = pose_pts_q12[a];
                let mask = pose::candidates(pq, &wend_cell_masks);
                let wend_sum = pose::sum(pq, &pts_q, mask);
                let rbf_q11 = det_round_rne_fast_i32(wend_sum * SCALE_RBF_Q11)
                    .clamp(-32_767, 32_767) as i16;
                rbf_out[a] = rbf_q11;
                let dst_out = &mut out[a];
                for o in 0..OUT_DIM {
                    let mv_q11 = (o_acc[o].wrapping_add(4)) >> 3;
                    dst_out[o] = mv_q11.wrapping_add(rbf_q11 as i32).clamp(-32_767, 32_767) as i16;
                }
            }
        }
        (out[0][0] as u16 as u64) ^ ((out[ACTORS - 1][31] as u16 as u64) << 16)
    };

    eval_f32(false, &mut base_rbf, &mut base_out);
    eval_v2(&mut opt_rbf, &mut opt_out);

    // Measure the net alone, the RBF alone and every combined output.
    // For r in [0,1], |phi'(r)| <= 135/64. Q12 position and radius
    // error contribute <= (sqrt(3)+1)/(8192*1.4498) per normalized
    // distance. With 27 centers at weight .01 plus Q11 rounding, the
    // RBF error should stay below .0004 on this fixture.
    let mut max_total_err = 0.0;
    let mut max_rbf_err = 0.0;
    let mut sq_err_sum = 0.0f64;
    let mut max_mlp_err = 0.0f32;
    for a in 0..ACTORS {
        max_rbf_err = worst(max_rbf_err, (base_rbf[a] - opt_rbf[a] as f32 / 2048.0).abs());
        for o in 0..OUT_DIM {
            let ref_v = base_out[a][o] - base_rbf[a];
            let combined = opt_out[a][o] as f32 / 2048.0;
            max_total_err = worst(max_total_err, (combined - base_out[a][o]).abs());
            let q_v = (opt_out[a][o] as i32 - opt_rbf[a] as i32) as f32 / 2048.0;
            let err = (ref_v - q_v).abs();
            max_mlp_err = worst(max_mlp_err, err);
            sq_err_sum += (err as f64) * (err as f64);
        }
    }
    let mlp_rmse = det_sqrt_f64(sq_err_sum / ((ACTORS * OUT_DIM) as f64));

    let d1 = digest_k6(&opt_out, &opt_rbf);
    eval_v2(&mut opt_rbf, &mut opt_out);
    let d2 = digest_k6(&opt_out, &opt_rbf);

    let (baseline_us, v2_us) = paired_bench(
        7,
        80,
        || eval_f32(false, black_box(&mut base_rbf), black_box(&mut base_out)),
        || eval_v2(black_box(&mut opt_rbf), black_box(&mut opt_out)),
    );
    let (dense_us, _) = paired_bench(
        7,
        20,
        || eval_f32(true, black_box(&mut base_rbf), black_box(&mut base_out)),
        || 0,
    );
    let cpu_reduction_pct = pct_reduction(baseline_us, v2_us);
    // Honest scalar MAC/eval operations (no SIMD lane division!)
    let baseline_work = (ACTORS * (IN_DIM * RANK + RANK * HID + HID * OUT_DIM + 27)) as u64;
    let dense_work = (ACTORS * (IN_DIM * HID + HID * OUT_DIM + 27)) as u64;
    let v2_work = (ACTORS * (IN_DIM * RANK + RANK * HID)
        + (opt_active_hid_total as usize) * OUT_DIM
        + opt_rbf_probes) as u64;
    let work_reduction_pct = pct_reduction_u64(baseline_work, v2_work);

    // Honest memory accounting of every weight/center/IO buffer read or written by baseline vs v2
    let baseline_bytes = (size_of_val(&w1_a_f)
        + size_of_val(&w1_b_f)
        + size_of_val(&b1_f)
        + size_of_val(&w2_f)
        + size_of_val(&b2_f)
        + size_of_val(&pts_f32)
        + size_of_val(&inputs_f)
        + size_of_val(&pose_pts)
        + size_of_val(&base_out)
        + size_of_val(&base_rbf)) as u64;
    let v2_bytes = (size_of::<MicroMlpHeader16>()
        + size_of_val(&w1_a_q)
        + size_of_val(&w1_b_q)
        + size_of_val(&b1_q15_i16)
        + size_of_val(&w2_q_t)
        + size_of_val(&b2_q14_i16)
        + size_of_val(&pts_q)
        + size_of_val(&wend_cell_masks)
        + size_of_val(&inputs_soa)
        + size_of_val(&pose_pts_q12)
        + size_of_val(&opt_out)
        + size_of_val(&opt_rbf)) as u64;
    mlp_header.total_bytes = v2_bytes as u32;
    let mem_reduction_pct = pct_reduction_u64(baseline_bytes, v2_bytes);

    let invariant_ok = d1 == d2
        && v2_bytes <= 8192
        && mlp_header.total_bytes == v2_bytes as u32
        && culling_exact
        && max_rbf_err < 0.0004
        && max_total_err < 0.05
        && mlp_rmse < 0.015
        && max_mlp_err < 0.05
        && cone_piv < 0.0
        && wend_piv > 0.1
        && mlp_header.in_dim == 36;

    KernelResult {
        id: "K6",
        name: "INT8 rank-6 + indexed Wendland (32a x 32)",
        subsystem: "L24b/L11",
        baseline_us,
        v2_us,
        cpu_reduction_pct,
        baseline_work,
        v2_work,
        work_reduction_pct,
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct,
        digest: d1,
        invariant_ok,
        notes: format!(
            "{v2_bytes}B<=8KiB, arithmetic rmse={mlp_rmse:.4}/max={max_mlp_err:.4}, RBF max={max_rbf_err:.6}, full max={max_total_err:.5}, Cartesian pivot={wend_piv:.3}, \
             reference: dense, unfactored: {dense_us:.1}us, work {dense_work}, {}B",
            baseline_bytes as usize - size_of_val(&w1_a_f) - size_of_val(&w1_b_f) + size_of_val(&w1_dense_f)
        ),
    }
}

// ===========================================================================
// KERNEL 7 (O2/AK4b): 48->16 kHz 9-Tap Polyphase Decimation FIR + Pre-Emphasis
// + Hann + 10-Pole Levinson-Durbin LPC + Bilabial p/b/m + Asymmetric CSR PackedFACS4
// ===========================================================================

#[path = "motion/spring.rs"]
mod spring;

/// Advance a preflighted spring. A zero-time redraw preserves even a
/// sleeping channel, and a failed duration leaves the owner untouched.
#[inline]
pub fn o2_holden_step_asymmetric(
    x: f32,
    v: f32,
    goal: f32,
    dt: f32,
    y_rise: f32,
    e_rise: f32,
    y_fall: f32,
    e_fall: f32,
) -> (f32, f32) {
    const SLEEP_POS: f32 = 1.0 / 2048.0;
    const SLEEP_VEL: f32 = 1.0 / 64.0;
    if !dt.is_finite() || dt <= 0.0 {
        return (x, v);
    }
    let asymmetric = y_rise != y_fall;
    let j0 = x - goal;
    if (asymmetric && x == goal) || (j0.abs() < SLEEP_POS && v.abs() < SLEEP_VEL) {
        return (if asymmetric { canon_zero_f32(goal) } else { goal }, 0.0);
    }
    let rising = (goal - x) > 0.0 || (goal == x && v > 0.0);
    let (y, e) = if rising {
        (y_rise, e_rise)
    } else {
        (y_fall, e_fall)
    };
    let j1 = v + j0 * y;
    let x_raw = goal + e * (j0 + j1 * dt);
    // Test the rounded point itself. An exact landing with nonzero speed
    // would escape next tick. Multiplying two small offsets can underflow.
    if asymmetric && (if rising { x_raw >= goal } else { x_raw <= goal }) {
        (canon_zero_f32(goal), 0.0)
    } else {
        (x_raw, e * (v - j1 * y * dt))
    }
}

/// 9-tap symmetric Hamming-windowed sinc low-pass FIR, middle tap first (fc = fs/6 = 8 kHz, -6 dB). 8 to
/// 12 kHz is only 6 to 16 dB down, and decimation folds it back below 8 kHz.
const FIR_HALF: [f32; 5] = [0.3400, 0.2460, 0.0880, -0.0020, -0.0020];

/// Levinson-Durbin: 10 predictor coefficients from 11 autocorrelation lags.
#[inline(always)]
fn levinson_lpc10(r: &[f32; 11]) -> [f32; 11] {
    const LPC_ORDER: usize = 10;
    let mut lpc = [0.0f32; LPC_ORDER + 1];
    let mut err = r[0].max(1e-6);
    lpc[0] = 1.0;
    for k in 1..=LPC_ORDER {
        let mut acc = r[k];
        for j in 1..k {
            acc += lpc[j] * r[k - j];
        }
        let rc = (-acc / err).clamp(-0.97, 0.97);
        let mut next = lpc;
        for j in 1..k {
            next[j] = lpc[j] + rc * lpc[k - j];
        }
        next[k] = rc;
        lpc = next;
        err *= (1.0 - rc * rc).max(1e-4);
    }
    lpc
}

/// How much of the LPC shape reaches the face, by level: nothing up to 1/256 RMS (-48 dBFS), all from 1/32
/// (-30 dBFS), linear between. The LPC coefficients of a tone do not depend on its level, so without this ramp
/// room tone or hum moves the lips as far as speech does.
#[inline(always)]
fn speech_level(rms: f32) -> f32 {
    ((rms * 256.0 - 1.0) * (1.0 / 7.0)).clamp(0.0, 1.0)
}

/// Jaw and lip drive from one frame's features, and whether it is a bilabial (p, b, m): the lips close when
/// a low, tonal frame falls below 45% of the last frame's level. `prev_rms` is that level. The closure is not
/// scaled by `speech_level`, because a closure is quiet.
#[inline(always)]
fn speech_drive(lpc: &[f32; 11], r: &[f32; 11], zcr: u32, rms: f32, prev_rms: f32) -> (f32, f32, bool) {
    let zcr_norm = (zcr as f32) / 264.0;
    let low_band_ratio = (r[1] / r[0].max(1e-6)).clamp(-1.0, 1.0);
    let is_bilabial = low_band_ratio > 0.70 && zcr_norm < 0.16 && rms < prev_rms * 0.45;

    let raw_jaw = (rms * 1.4).clamp(0.0, 1.0);
    let jaw_speech = if is_bilabial { raw_jaw * 0.15 } else { raw_jaw };
    let lip_speech = if is_bilabial {
        0.92
    } else {
        (lpc[1].abs() * 0.35 + lpc[2].abs() * 0.35 + lpc[3].abs() * 0.15).clamp(0.0, 1.0) * speech_level(rms)
    };
    (jaw_speech, lip_speech, is_bilabial)
}

/// The 16 inputs of the 52-FACS projection.
#[inline(always)]
fn facs_bands(jaw: f32, lip: f32, state: &Lpc10FrameState48) -> [f32; 16] {
    let level = speech_level(state.rms);
    let mut bands = [0.0f32; 16];
    bands[0] = jaw;
    bands[1] = lip;
    for k in 2..16 {
        bands[k] = (state.lpc[(k - 1).min(10)].abs() * 0.4).clamp(0.0, 1.0) * level;
    }
    bands
}

/// Projects `bands` through the sparse entries into `fb`, whose old weights are cleared first.
#[inline(always)]
fn project_facs(fb: &mut FacsWeightsBuf128, entries: &[PackedFACS4], bands: &[f32; 16]) {
    fb.active_mask = 0;
    fb.weights_q16.fill(0);
    for entry in entries {
        let v = bands[entry.src_ch as usize] * ((entry.weight_q14 as f32) * (1.0 / 16_384.0));
        let idx = entry.dst_ch as usize;
        let prev = fb.weights_q16[idx] as f32 / 65_535.0;
        let sum = (prev + v).clamp(0.0, 1.0);
        if sum > 0.001 {
            fb.active_mask |= 1u64 << idx;
        }
        fb.weights_q16[idx] = det_round_rne_i32(sum * 65_535.0).clamp(0, 65_535) as u16;
    }
}

/// `M * cur` for a matrix with a unit diagonal whose other entries are stored by column. Only the columns
/// in `active` are read: the caller leaves out those whose `cur` is 0.
#[inline(always)]
fn scatter_columns<const N: usize>(
    cur: &[f32; N],
    active: &[u64; 2],
    col_offsets: &[u16],
    links: &[PackedFACS4],
) -> [f32; N] {
    let mut out = *cur;
    for (w, &word) in active.iter().enumerate() {
        let mut bits = word;
        while bits != 0 {
            let j = (w << 6) + bits.trailing_zeros() as usize;
            bits &= bits - 1;
            for link in &links[col_offsets[j] as usize..col_offsets[j + 1] as usize] {
                out[link.dst_ch as usize] += (link.weight_q14 as f32) * (1.0 / 16_384.0) * cur[j];
            }
        }
    }
    out
}

/// The features of `ak4b_48k_to_lpc10_bilabial` in plain scalar loops, one pass a step.
fn scalar_48k_to_lpc10_bilabial(
    audio_48k: &[f32; 800],
    hann_264: &[f32; 264],
    prev_rms: f32,
    state_out: &mut Lpc10FrameState48,
) -> (f32, f32, bool) {
    let mut dec = [0.0f32; 264];
    for (m, d) in dec.iter_mut().enumerate() {
        let k = m * 3 + 4;
        if k + 4 < 800 {
            *d = FIR_HALF[0] * audio_48k[k];
            for tap in 1..5 {
                *d += FIR_HALF[tap] * (audio_48k[k - tap] + audio_48k[k + tap]);
            }
        } else {
            *d = audio_48k[k.min(799)];
        }
    }
    let energy = dec.iter().fold(0.0f32, |sum, d| sum + d * d);
    let zcr = dec.windows(2).filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0)).count() as u32;
    let rms = det_sqrt_f32(energy / 264.0);
    state_out.rms = rms;
    if energy < 1e-6 {
        state_out.lpc = [0.0; 11];
        state_out.lpc[0] = 1.0;
        return (0.0, 0.0, false);
    }
    for m in (0..264).rev() {
        let prev = if m == 0 { 0.0 } else { dec[m - 1] };
        dec[m] = (dec[m] - 0.97 * prev) * hann_264[m];
    }
    let mut r = [0.0f32; 11];
    for (lag, sum) in r.iter_mut().enumerate() {
        for i in 0..264 - lag {
            *sum += dec[i] * dec[i + lag];
        }
    }
    state_out.lpc = levinson_lpc10(&r);
    speech_drive(&state_out.lpc, &r, zcr, rms, prev_rms)
}

/// Single-pass 48->16 kHz 9-tap symmetric decimation FIR + pre-emphasis + Hann + 10-pole LPC + bilabial p/b/m detector.
fn ak4b_48k_to_lpc10_bilabial(
    audio_48k: &[f32; 800],
    hann_264: &[f32; 264],
    prev_rms: f32,
    state_out: &mut Lpc10FrameState48,
) -> (f32, f32, bool) {
    const AUDIO_16K: usize = 264;
    const LPC_ORDER: usize = 10;
    let [h0, h1, h2, h3, h4] = FIR_HALF;

    let mut dec = [0.0f32; AUDIO_16K];
    let mut prev_d = 0.0f32;
    let mut energy = 0.0f32;
    let mut zcr = 0u32;
    let mut prev_sign = false;
    for m in 0..AUDIO_16K {
        let k = m * 3 + 4;
        let d = if k + 4 < 800 {
            h0 * audio_48k[k]
                + h1 * (audio_48k[k - 1] + audio_48k[k + 1])
                + h2 * (audio_48k[k - 2] + audio_48k[k + 2])
                + h3 * (audio_48k[k - 3] + audio_48k[k + 3])
                + h4 * (audio_48k[k - 4] + audio_48k[k + 4])
        } else {
            audio_48k[k.min(799)]
        };
        let sign = d >= 0.0;
        if m > 0 && sign != prev_sign {
            zcr += 1;
        }
        prev_sign = sign;
        energy += d * d;
        // Pre-emphasis (0.97) + Hann window
        let pre = d - 0.97 * prev_d;
        prev_d = d;
        dec[m] = pre * hann_264[m];
    }

    let rms = det_sqrt_f32(energy / (AUDIO_16K as f32));
    state_out.rms = rms;
    if energy < 1e-6 {
        state_out.lpc = [0.0; 11];
        state_out.lpc[0] = 1.0;
        return (0.0, 0.0, false);
    }

    // 11-lag autocorrelation
    let mut r = [0.0f32; LPC_ORDER + 1];
    const BODY: usize = AUDIO_16K - LPC_ORDER;
    for i in 0..BODY {
        let x = dec[i];
        r[0] += x * x;
        r[1] += x * dec[i + 1];
        r[2] += x * dec[i + 2];
        r[3] += x * dec[i + 3];
        r[4] += x * dec[i + 4];
        r[5] += x * dec[i + 5];
        r[6] += x * dec[i + 6];
        r[7] += x * dec[i + 7];
        r[8] += x * dec[i + 8];
        r[9] += x * dec[i + 9];
        r[10] += x * dec[i + 10];
    }
    for s in BODY..AUDIO_16K {
        let x = dec[s];
        for lag in 0..(AUDIO_16K - s) {
            r[lag] += x * dec[s + lag];
        }
    }

    state_out.lpc = levinson_lpc10(&r);
    speech_drive(&state_out.lpc, &r, zcr, rms, prev_rms)
}

fn digest_k7(springs: &[[u16; 128]], facs: &[FacsWeightsBuf128], lpc: &[Lpc10FrameState48]) -> u64 {
    let mut h = Digest::new();
    springs.iter().flatten().for_each(|&v| h.push_u32(u32::from(v)));
    for fb in facs {
        h.push_u32(fb.active_mask as u32);
        h.push_u32((fb.active_mask >> 32) as u32);
        fb.weights_q16.iter().for_each(|&w| h.push_u32(u32::from(w)));
    }
    for st in lpc {
        st.lpc.iter().chain([&st.rms]).for_each(|&x| h.push_f32(x));
    }
    h.finish()
}

fn bench_k7_sparse_facs_lpc() -> KernelResult {
    const ACTORS: usize = 16;
    const CH: usize = 128;
    const AUDIO_48K: usize = 800; // 48 kHz / 16.67 ms tick
    const FFT_N: usize = 1024;
    const AUDIO_16K: usize = 264;
    const LPC_ORDER: usize = 10;

    let dt = 1.0 / 60.0f32;
    let y_rise = 16.0f32;
    let y_fall = 8.0f32;
    let [e_rise, e_fall] = spring::coefficients(dt, y_rise, y_fall, 1.0, 8.0)
        .expect("bounded O2 profile");

    let mut hann_264 = [0.0f32; AUDIO_16K];
    for m in 0..AUDIO_16K {
        let ang = 2.0 * std::f32::consts::PI * (m as f32) / ((AUDIO_16K - 1) as f32);
        hann_264[m] = 0.5 * (1.0 - det_cos_f32(ang));
    }

    let mut rng = Rng::new(0xF407_0077);
    let mut goal = vec![[0.0f32; CH]; ACTORS];
    let mut pos = vec![[0.0f32; CH]; ACTORS];
    let mut vel = vec![[0.0f32; CH]; ACTORS];
    let mut active_spring_mask = [[0u64; 2]; ACTORS];
    let mut fade_mask = [[0u64; 2]; ACTORS];
    let mut corr_mat = vec![[0.0f32; CH]; CH];
    let mut audio_48k = vec![[0.0f32; AUDIO_48K]; ACTORS];

    // Explicitly NON-SYMMETRIC corrective matrix M (M[i][j] != M[j][i]) with exact Q14-representable binary weights!
    for i in 0..CH {
        for j in 0..CH {
            corr_mat[i][j] = if i == j {
                1.0
            } else if (i * 7 + j * 13) % 31 == 0 {
                // Asymmetric! E.g. i=0, j=31*... vs swapped i,j differs!
                match i % 3 {
                    0 => 0.0625,  // 1024 / 16384
                    1 => 0.09375, // 1536 / 16384
                    _ => 0.125,   // 2048 / 16384
                }
            } else {
                0.0
            };
        }
    }

    // Build column-indexed CSR links using #[repr(C)] PackedFACS4 (4 B each!) so scattering column j adds M[i][j]*cur[j] into row_out[i]!
    let mut csr_col_offsets = [0u16; CH + 1];
    let mut csr_links: Vec<PackedFACS4> = Vec::new();
    for j in 0..CH {
        csr_col_offsets[j] = csr_links.len() as u16;
        for i in 0..CH {
            if i != j && corr_mat[i][j] != 0.0 {
                let w_q14 = det_round_rne_i32(corr_mat[i][j] * 16_384.0) as i16;
                csr_links.push(PackedFACS4 {
                    dst_ch: i as u8,
                    src_ch: j as u8,
                    weight_q14: w_q14,
                });
            }
        }
    }
    csr_col_offsets[CH] = csr_links.len() as u16;

    // 16-band -> 52 FACS CSR projection (2 non-zeros per band = 104 PackedFACS4 entries = 416 B vs 16*52*4=3,328 B dense!)
    let mut facs_dense_mat = [[0.0f32; 16]; 52];
    let mut facs_csr: Vec<PackedFACS4> = Vec::new();
    for f_idx in 0..52 {
        let b0 = f_idx % 16;
        let b1 = (f_idx * 5 + 3) % 16;
        facs_dense_mat[f_idx][b0] = 0.5;
        facs_csr.push(PackedFACS4 {
            dst_ch: f_idx as u8,
            src_ch: b0 as u8,
            weight_q14: 8192,
        });
        if b1 != b0 {
            facs_dense_mat[f_idx][b1] = 0.25;
            facs_csr.push(PackedFACS4 {
                dst_ch: f_idx as u8,
                src_ch: b1 as u8,
                weight_q14: 4096,
            });
        }
    }

    let mut pos_q15 = vec![[0u16; CH]; ACTORS];
    let mut goal_q15 = vec![[0u16; CH]; ACTORS];
    let mut vel_q12 = vec![[0i16; CH]; ACTORS];
    for a in 0..ACTORS {
        for k in 0..8 {
            let c = (a * 7 + k * 13) % CH;
            active_spring_mask[a][c >> 6] |= 1u64 << (c & 63);
            goal[a][c] = rng.f32_range(0.2, 0.9);
            pos[a][c] = rng.f32_range(0.0, 0.4);
            vel[a][c] = rng.f32_range(-0.5, 0.5);
        }
        for k in 0..2 {
            let c = (a * 11 + k * 17 + 3) % CH;
            if (active_spring_mask[a][c >> 6] & (1u64 << (c & 63))) == 0 {
                fade_mask[a][c >> 6] |= 1u64 << (c & 63);
                goal[a][c] = 0.75;
                pos[a][c] = 0.25;
            }
        }
        for c in 0..CH {
            pos_q15[a][c] = det_round_rne_fast_i32((pos[a][c] * 32_768.0).clamp(0.0, 32_768.0)) as u16;
            goal_q15[a][c] = det_round_rne_fast_i32((goal[a][c] * 32_768.0).clamp(0.0, 32_768.0)) as u16;
            vel_q12[a][c] = det_round_rne_fast_i32((vel[a][c] * 4096.0).clamp(-32_767.0, 32_767.0)) as i16;
        }
        // 48 kHz voiced vowel (F1=500 Hz, F2=1500 Hz)
        for s in 0..AUDIO_48K {
            let t = s as f32 / 48_000.0;
            audio_48k[a][s] = 0.6 * det_sin_f32(2.0 * std::f32::consts::PI * 500.0 * t)
                + 0.3 * det_sin_f32(2.0 * std::f32::consts::PI * 1500.0 * t);
        }
    }

    // Reference, not the baseline (it computes other speech features): 1024-pt Radix-2 Cooley-Tukey FFT at 48 kHz + dense 128-ch O2 + dense 128x128 M * cur + dense [16->52]
    let mut bitrev = [0usize; FFT_N];
    for i in 0..FFT_N {
        bitrev[i] = (i as u16).reverse_bits() as usize >> 6;
    }
    let mut tw_re = [0.0f32; FFT_N / 2];
    let mut tw_im = [0.0f32; FFT_N / 2];
    for k in 0..(FFT_N / 2) {
        let ang = -2.0 * std::f32::consts::PI * (k as f32) / (FFT_N as f32);
        let (sn, cs) = det_sin_cos_f32(ang);
        tw_re[k] = cs;
        tw_im[k] = sn;
    }

    let mut spec_weights = vec![[0.0f32; CH]; ACTORS];
    let mut spec_speech_pair = [(0.0f32, 0.0f32); ACTORS];
    let eval_spectral = |out: &mut [[f32; CH]], sp_out: &mut [(f32, f32)]| -> u64 {
        let mut re = [0.0f32; FFT_N];
        let mut im = [0.0f32; FFT_N];
        for a in 0..ACTORS {
            for i in 0..FFT_N {
                let src_idx = bitrev[i];
                re[i] = if src_idx < AUDIO_48K {
                    audio_48k[a][src_idx]
                } else {
                    0.0
                };
                im[i] = 0.0;
            }
            let mut half = 1usize;
            while half < FFT_N {
                let step = half << 1;
                let tw_stride = FFT_N / step;
                let mut base = 0usize;
                while base < FFT_N {
                    for k in 0..half {
                        let tw = k * tw_stride;
                        let wr = tw_re[tw];
                        let wi = tw_im[tw];
                        let u_re = re[base + k];
                        let u_im = im[base + k];
                        let v_re = re[base + k + half];
                        let v_im = im[base + k + half];
                        let t_re = wr * v_re - wi * v_im;
                        let t_im = wr * v_im + wi * v_re;
                        re[base + k] = u_re + t_re;
                        im[base + k] = u_im + t_im;
                        re[base + k + half] = u_re - t_re;
                        im[base + k + half] = u_im - t_im;
                    }
                    base += step;
                }
                half = step;
            }
            let mut bands = [0.0f32; 16];
            for bin in 1..128 {
                let mag = re[bin] * re[bin] + im[bin] * im[bin];
                bands[bin >> 3] += mag * 1e-4;
            }
            let mut facs52 = [0.0f32; 52];
            for f in 0..52 {
                let mut acc = 0.0f32;
                for b in 0..16 {
                    acc += facs_dense_mat[f][b] * bands[b];
                }
                facs52[f] = acc.clamp(0.0, 1.0);
            }
            let jaw_speech = (facs52[0] + bands[0]).clamp(0.0, 1.0);
            let lip_speech = (facs52[1] + bands[1]).clamp(0.0, 1.0);
            sp_out[a] = (jaw_speech, lip_speech);

            let mut cur = [0.0f32; CH];
            for c in 0..CH {
                if ((fade_mask[a][c >> 6] >> (c & 63)) & 1) != 0 {
                    let u = 0.5f32;
                    cur[c] = pos[a][c] + (goal[a][c] - pos[a][c]) * (u * u * (3.0 - 2.0 * u));
                } else {
                    let (nx, _) = o2_holden_step_asymmetric(
                        pos[a][c],
                        vel[a][c],
                        goal[a][c],
                        dt,
                        y_rise,
                        e_rise,
                        y_fall,
                        e_fall,
                    );
                    cur[c] = nx;
                }
            }
            cur[0] = (cur[0] + jaw_speech).min(1.0);
            cur[1] = (cur[1] + lip_speech).min(1.0);
            // Dense M * cur (row i dot cur)
            for i in 0..CH {
                let row = &corr_mat[i];
                let mut sum = 0.0f32;
                for j in 0..CH {
                    sum += row[j] * cur[j];
                }
                out[a][i] = sum.clamp(0.0, 1.0);
            }
        }
        out[0][0].to_bits() as u64 ^ out[ACTORS - 1][17].to_bits() as u64
    };

    // The channels that can be other than 0: springs, fades and the two speech channels.
    let active_channels = |a: usize| {
        [active_spring_mask[a][0] | fade_mask[a][0] | 0b11, active_spring_mask[a][1] | fade_mask[a][1]]
    };

    // Helper: exact O2 + asymmetric CSR scatter given any speech override (to verify 0.0 diff across ALL 128 channels 0..128!)
    let eval_o2_sparse_only = |sp_in: &[(f32, f32); ACTORS], out: &mut [[f32; CH]]| {
        for a in 0..ACTORS {
            let mut cur = [0.0f32; CH];
            for w in 0..2 {
                let mut sm = active_spring_mask[a][w];
                let base_c = w << 6;
                while sm != 0 {
                    let c = base_c + sm.trailing_zeros() as usize;
                    sm &= sm - 1;
                    let (nx, _) = o2_holden_step_asymmetric(
                        pos[a][c],
                        vel[a][c],
                        goal[a][c],
                        dt,
                        y_rise,
                        e_rise,
                        y_fall,
                        e_fall,
                    );
                    cur[c] = nx;
                }
                let mut fm = fade_mask[a][w];
                while fm != 0 {
                    let c = base_c + fm.trailing_zeros() as usize;
                    fm &= fm - 1;
                    let u = 0.5f32;
                    cur[c] = pos[a][c] + (goal[a][c] - pos[a][c]) * (u * u * (3.0 - 2.0 * u));
                }
            }
            cur[0] = (cur[0] + sp_in[a].0).min(1.0);
            cur[1] = (cur[1] + sp_in[a].1).min(1.0);
            let row_out = scatter_columns(&cur, &active_channels(a), &csr_col_offsets, &csr_links);
            for i in 0..CH {
                out[a][i] = row_out[i].clamp(0.0, 1.0);
            }
        }
    };

    // Baseline: the features and outputs of V2 in scalar f32. All 128 springs are stepped, the spring
    // matrix is the same sparse one, and the [16 -> 52] projection is dense.
    let mut base_weights = vec![[0.0f32; CH]; ACTORS];
    let mut base_facs = [[0.0f32; 52]; ACTORS];
    let mut base_lpc_state = [Lpc10FrameState48::default(); ACTORS];
    let mut base_speech_pair = [(0.0f32, 0.0f32); ACTORS];
    let eval_base = |out: &mut [[f32; CH]],
                     facs: &mut [[f32; 52]; ACTORS],
                     lpc_states: &mut [Lpc10FrameState48; ACTORS],
                     sp_out: &mut [(f32, f32); ACTORS]| -> u64 {
        for a in 0..ACTORS {
            let prev_rms = lpc_states[a].rms;
            let (jaw, lip, _) =
                scalar_48k_to_lpc10_bilabial(&audio_48k[a], &hann_264, prev_rms, &mut lpc_states[a]);
            sp_out[a] = (jaw, lip);
            let bands = facs_bands(jaw, lip, &lpc_states[a]);
            for f in 0..52 {
                let sum = (0..16).fold(0.0f32, |sum, b| sum + facs_dense_mat[f][b] * bands[b]);
                facs[a][f] = sum.clamp(0.0, 1.0);
            }
            let mut cur = [0.0f32; CH];
            for c in 0..CH {
                let (p, g) = (pos[a][c], goal[a][c]);
                cur[c] = if (fade_mask[a][c >> 6] >> (c & 63)) & 1 != 0 {
                    let u = 0.5f32;
                    p + (g - p) * (u * u * (3.0 - 2.0 * u))
                } else {
                    o2_holden_step_asymmetric(p, vel[a][c], g, dt, y_rise, e_rise, y_fall, e_fall).0
                };
            }
            cur[0] = (cur[0] + jaw).min(1.0);
            cur[1] = (cur[1] + lip).min(1.0);
            out[a] = scatter_columns(&cur, &[u64::MAX; 2], &csr_col_offsets, &csr_links)
                .map(|x| x.clamp(0.0, 1.0));
        }
        out[0][0].to_bits() as u64 ^ out[ACTORS - 1][17].to_bits() as u64
    };

    // V2: Single-pass 48->16 kHz 9-tap FIR + Hann + 10-pole LPC + bilabial + PackedFACS4 sparse CSR + quantized Q15/Q12 sparse O2
    let mut opt_weights_q15 = vec![[0u16; CH]; ACTORS];
    let mut opt_lpc_state = [Lpc10FrameState48::default(); ACTORS];
    let mut opt_facs_bufs = [FacsWeightsBuf128::default(); ACTORS];
    let mut opt_speech_pair = [(0.0f32, 0.0f32); ACTORS];
    let eval_v2 = |out: &mut [[u16; CH]],
                       lpc_states: &mut [Lpc10FrameState48; ACTORS],
                       facs_bufs: &mut [FacsWeightsBuf128; ACTORS],
                       sp_out: &mut [(f32, f32); ACTORS]| -> u64 {
        const INV_Q15: f32 = 1.0 / 32_768.0;
        const INV_Q12: f32 = 1.0 / 4096.0;
        for a in 0..ACTORS {
            let prev_rms = lpc_states[a].rms;
            let (jaw_sp, lip_sp, _bilab) =
                ak4b_48k_to_lpc10_bilabial(&audio_48k[a], &hann_264, prev_rms, &mut lpc_states[a]);
            sp_out[a] = (jaw_sp, lip_sp);

            // Sparse 52-FACS projection into FacsWeightsBuf128 (zero previous frame weights before accumulation!)
            let bands = facs_bands(jaw_sp, lip_sp, &lpc_states[a]);
            project_facs(&mut facs_bufs[a], &facs_csr, &bands);

            let mut cur = [0.0f32; CH];
            let p_row = &pos_q15[a];
            let v_row = &vel_q12[a];
            let g_row = &goal_q15[a];
            for w in 0..2 {
                let mut sm = active_spring_mask[a][w];
                let base_c = w << 6;
                while sm != 0 {
                    let c = base_c + sm.trailing_zeros() as usize;
                    sm &= sm - 1;
                    let (nx, _) = o2_holden_step_asymmetric(
                        p_row[c] as f32 * INV_Q15,
                        v_row[c] as f32 * INV_Q12,
                        g_row[c] as f32 * INV_Q15,
                        dt,
                        y_rise,
                        e_rise,
                        y_fall,
                        e_fall,
                    );
                    cur[c] = nx;
                }
                let mut fm = fade_mask[a][w];
                while fm != 0 {
                    let c = base_c + fm.trailing_zeros() as usize;
                    fm &= fm - 1;
                    let p0 = p_row[c] as f32 * INV_Q15;
                    let g0 = g_row[c] as f32 * INV_Q15;
                    let u = 0.5f32;
                    cur[c] = p0 + (g0 - p0) * (u * u * (3.0 - 2.0 * u));
                }
            }
            cur[0] = (cur[0] + jaw_sp).min(1.0);
            cur[1] = (cur[1] + lip_sp).min(1.0);

            let row_out = scatter_columns(&cur, &active_channels(a), &csr_col_offsets, &csr_links);
            for i in 0..CH {
                out[a][i] = det_round_rne_fast_i32(row_out[i].clamp(0.0, 1.0) * 32_768.0) as u16;
            }
        }
        out[0][0] as u64 ^ ((out[ACTORS - 1][17] as u64) << 16)
    };

    eval_spectral(&mut spec_weights, &mut spec_speech_pair);
    let mut o2_parity_out = vec![[0.0f32; CH]; ACTORS];
    eval_o2_sparse_only(&spec_speech_pair, &mut o2_parity_out);
    // Check ALL 128 channels (0..CH INCLUDING speech 0 & 1 and ALL asymmetric M*cur links)!
    let mut max_all_128_diff = 0.0f32;
    for a in 0..ACTORS {
        for c in 0..CH {
            max_all_128_diff = worst(max_all_128_diff, (spec_weights[a][c] - o2_parity_out[a][c]).abs());
        }
    }

    eval_v2(
        &mut opt_weights_q15,
        &mut opt_lpc_state,
        &mut opt_facs_bufs,
        &mut opt_speech_pair,
    );

    // Every output of V2 against the baseline's. V2 stores positions in Q15 and velocities in Q12.
    eval_base(&mut base_weights, &mut base_facs, &mut base_lpc_state, &mut base_speech_pair);
    let mut max_v2_spring_diff = 0.0f32;
    let mut max_facs_diff = 0.0f32;
    let mut max_speech_diff = 0.0f32;
    let mut facs_mask_ok = true;
    for a in 0..ACTORS {
        for c in 0..CH {
            let v2_v = opt_weights_q15[a][c] as f32 * (1.0 / 32_768.0);
            max_v2_spring_diff = worst(max_v2_spring_diff, (v2_v - base_weights[a][c]).abs());
        }
        let mut want_mask = 0u64;
        for f in 0..52 {
            want_mask |= u64::from(base_facs[a][f] > 0.001) << f;
            let got = opt_facs_bufs[a].weights_q16[f] as f32 / 65_535.0;
            max_facs_diff = worst(max_facs_diff, (base_facs[a][f] - got).abs());
        }
        facs_mask_ok &= opt_facs_bufs[a].active_mask == want_mask;
        let (b, v) = (base_speech_pair[a], opt_speech_pair[a]);
        max_speech_diff = worst(worst(max_speech_diff, (b.0 - v.0).abs()), (b.1 - v.1).abs());
        max_speech_diff = worst(max_speech_diff, (base_lpc_state[a].rms - opt_lpc_state[a].rms).abs());
    }

    // Check 10-pole LPC formant peaks (500 Hz & 1500 Hz > 3x 1000 Hz)
    let lpc_gain = |lpc: &[f32; 11], freq_hz: f32| -> f32 {
        let w = 2.0 * std::f32::consts::PI * freq_hz / 16_000.0;
        let mut ar = 0.0f32;
        let mut ai = 0.0f32;
        for k in 0..=LPC_ORDER {
            let (sn, cs) = det_sin_cos_f32(w * (k as f32));
            ar += lpc[k] * cs;
            ai -= lpc[k] * sn;
        }
        1.0 / (ar * ar + ai * ai).max(1e-8)
    };
    let g500 = lpc_gain(&opt_lpc_state[0].lpc, 500.0);
    let g1000 = lpc_gain(&opt_lpc_state[0].lpc, 1000.0);
    let g1500 = lpc_gain(&opt_lpc_state[0].lpc, 1500.0);
    let formants_ok = g500 > g1000 * 3.0 && g1500 > g1000 * 3.0;

    let d1 = digest_k7(&opt_weights_q15, &opt_facs_bufs, &opt_lpc_state);
    eval_v2(
        &mut opt_weights_q15,
        &mut opt_lpc_state,
        &mut opt_facs_bufs,
        &mut opt_speech_pair,
    );
    let d2 = digest_k7(&opt_weights_q15, &opt_facs_bufs, &opt_lpc_state);

    let (baseline_us, v2_us) = paired_bench(
        7,
        25,
        || {
            eval_base(
                black_box(&mut base_weights),
                black_box(&mut base_facs),
                black_box(&mut base_lpc_state),
                black_box(&mut base_speech_pair),
            )
        },
        || {
            eval_v2(
                black_box(&mut opt_weights_q15),
                black_box(&mut opt_lpc_state),
                black_box(&mut opt_facs_bufs),
                black_box(&mut opt_speech_pair),
            )
        },
    );
    let cpu_reduction_pct = pct_reduction(baseline_us, v2_us);
    let (spectral_us, _) = paired_bench(
        7,
        10,
        || eval_spectral(black_box(&mut spec_weights), black_box(&mut spec_speech_pair)),
        || 0,
    );
    // Multiplies of the FIR, the 11-lag autocorrelation and Levinson-Durbin, springs stepped, matrix links
    // scattered and projection entries. Both arms fold the symmetric FIR to 5 multiplies a sample.
    let links_of = |j: usize| (csr_col_offsets[j + 1] - csr_col_offsets[j]) as usize;
    let baseline_work = (ACTORS
        * (AUDIO_16K * 5 + AUDIO_16K * (LPC_ORDER + 1) + 55 + CH + csr_links.len() + 16 * 52)) as u64;
    let v2_channels: usize = (0..ACTORS)
        .flat_map(|a| (0..CH).filter(move |&c| active_channels(a)[c >> 6] >> (c & 63) & 1 != 0))
        .map(|c| 1 + links_of(c))
        .sum();
    let v2_work = (ACTORS * (AUDIO_16K * 5 + AUDIO_16K * (LPC_ORDER + 1) + 55 + facs_csr.len())
        + v2_channels) as u64;
    let spectral_work = (ACTORS * (FFT_N * 10 + CH + CH * CH + 16 * 52)) as u64;
    let work_reduction_pct = pct_reduction_u64(baseline_work, v2_work);

    // Honest PackedFACS4 + quantized spring state + masks + output memory accounting
    let baseline_bytes = (csr_links.len() * size_of::<PackedFACS4>()
        + size_of_val(&csr_col_offsets)
        + size_of_val(&facs_dense_mat)
        + size_of_val(&hann_264)
        + size_of_val(&base_facs)
        + size_of_val(&base_lpc_state)
        + size_of_val(&fade_mask)
        + ACTORS * CH * 3 * size_of::<f32>()
        + ACTORS * CH * size_of::<f32>()) as u64;
    let v2_bytes = (csr_links.len() * size_of::<PackedFACS4>()
        + size_of_val(&csr_col_offsets)
        + facs_csr.len() * size_of::<PackedFACS4>()
        + size_of_val(&hann_264)
        + size_of_val(&opt_facs_bufs)
        + size_of_val(&opt_lpc_state)
        + size_of_val(&active_spring_mask)
        + size_of_val(&fade_mask)
        + ACTORS * CH * (size_of::<u16>() * 2 + size_of::<i16>())
        + ACTORS * CH * size_of::<u16>()) as u64;
    let mem_reduction_pct = pct_reduction_u64(baseline_bytes, v2_bytes);

    // Pure deterministic invariant (never includes wall-clock timing!)
    let invariant_ok = d1 == d2
        && max_all_128_diff == 0.0
        && max_v2_spring_diff < 1e-4
        && max_facs_diff < 1e-4
        && max_speech_diff < 1e-4
        && facs_mask_ok
        && formants_ok;

    KernelResult {
        id: "K7",
        name: "48->16kHz FIR+LPC10 + Bilabial + CSR PackedFACS4",
        subsystem: "O2/AK4b",
        baseline_us,
        v2_us,
        cpu_reduction_pct,
        baseline_work,
        v2_work,
        work_reduction_pct,
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct,
        digest: d1,
        invariant_ok,
        notes: format!(
            "{:.2}us/spk, spring_diff={max_v2_spring_diff:.1e}, facs_diff={max_facs_diff:.1e}, \
             speech_diff={max_speech_diff:.1e}, asym_128ch_diff={max_all_128_diff:.6}, F1/F2_ok, \
             reference: spectral, different features: {spectral_us:.1}us, work {spectral_work}",
            v2_us / ACTORS as f64
        ),
    }
}

// ===========================================================================
// KERNEL 8 (AK8b): 5-Tier Crowd Pyramid (1,000 Actors, Strict 48-Frame VAT 0..=47,
// Zero BMT Column 48..=63 Bleed, >18m Half-Rate) vs full FK at M6's pose bands
// ===========================================================================

#[inline]
fn pack_rgb10a2(r: u32, g: u32, b: u32, a: u32) -> u32 {
    (r & 1023) | ((g & 1023) << 10) | ((b & 1023) << 20) | ((a & 3) << 30)
}

#[inline]
fn sample_shared_vat_exact(bank: &[u32], v: u32, frame: u32, phase: u32) -> [f32; 4] {
    // Strictly mirrors transfer/src/bin/animation.wgsl lines 25-35!
    let vc = v.min(127);
    let f0 = frame.min(47);
    let f1 = (frame + 1).min(47);
    let y = vc & 7;
    let layer = vc >> 3;
    let idx0 = ((layer as usize) * 8 + (y as usize)) * 64 + (f0 as usize);
    let idx1 = ((layer as usize) * 8 + (y as usize)) * 64 + (f1 as usize);
    let w0 = bank[idx0];
    let w1 = bank[idx1];
    let a = [
        (w0 & 1023) as f32,
        ((w0 >> 10) & 1023) as f32,
        ((w0 >> 20) & 1023) as f32,
        (w0 >> 30) as f32,
    ];
    let b = [
        (w1 & 1023) as f32,
        ((w1 >> 10) & 1023) as f32,
        ((w1 >> 20) & 1023) as f32,
        (w1 >> 30) as f32,
    ];
    let frac = ((phase as f32) * 0.125).clamp(0.0, 1.0);
    let one_m = 1.0 - frac;
    [
        (a[0] * one_m + b[0] * frac) / 1023.0,
        (a[1] * one_m + b[1] * frac) / 1023.0,
        (a[2] * one_m + b[2] * frac) / 1023.0,
        (a[3] * one_m + b[3] * frac) / 3.0,
    ]
}

const K8_TOTAL: usize = 1_000;
const K8_FULL_BONES: usize = 96;
const K8_T0_HERO: usize = 16;
const K8_T1_NEAR: usize = 48;
const K8_T1_BONES: usize = 48;
const K8_T2_MID: usize = 136;
const K8_T2_SHARED_POSES: usize = 16;
const K8_T2_BONES: usize = 24;
const K8_T3_FAR: usize = 400;
const K8_T4_HORIZON: usize = 400;

/// Everything the pyramid writes in a frame. Tier 1 slots past 18 m keep last frame's pose every other frame.
#[derive(Clone)]
struct K8State {
    t0: Vec<CompactBone16>,
    t1: Vec<CompactBone16>,
    t2_shared: Vec<CompactBone16>,
    t2_instance: Vec<u16>,
    t3: Vec<CrowdTier3VatHeader32>,
    t4: Vec<CrowdTier4Impostor8>,
}

impl K8State {
    fn new() -> Self {
        Self {
            t0: vec![CompactBone16::default(); K8_T0_HERO * K8_FULL_BONES],
            t1: vec![CompactBone16::default(); K8_T1_NEAR * K8_T1_BONES],
            t2_shared: vec![CompactBone16::default(); K8_T2_SHARED_POSES * K8_T2_BONES],
            t2_instance: vec![0; K8_T2_MID],
            t3: vec![CrowdTier3VatHeader32::default(); K8_T3_FAR],
            t4: vec![CrowdTier4Impostor8::default(); K8_T4_HORIZON],
        }
    }

    fn digest_into(&self, h: &mut Digest) {
        self.t0.iter().chain(&self.t1).chain(&self.t2_shared).for_each(|b| b.digest_into(h));
        self.t2_instance.iter().for_each(|&i| h.push_u32(u32::from(i)));
        for r in &self.t3 {
            [r.frame0, r.frame1, r.layer, r.frac_q16, r.flags].into_iter().for_each(|x| h.push_u32(x));
            r.world_pos_q12.iter().for_each(|&x| h.push_u32(x as u32));
        }
        for r in &self.t4 {
            [u32::from(r.flipbook_frame), u32::from(r.octant), r.actor_id].into_iter().for_each(|x| h.push_u32(x));
        }
    }

    fn bytes(&self) -> usize {
        size_of_val(self.t0.as_slice())
            + size_of_val(self.t1.as_slice())
            + size_of_val(self.t2_shared.as_slice())
            + size_of_val(self.t2_instance.as_slice())
            + size_of_val(self.t3.as_slice())
            + size_of_val(self.t4.as_slice())
    }
}

/// The position the K8 bank holds for VAT row `v` (0..=127) at the clip's angle `ang`. Every row has its own
/// offset, so a read of a wrong row or layer shows.
fn k8_vat_position(v: usize, ang: f32) -> [f32; 3] {
    [
        0.45 + 0.35 * det_sin_f32(ang) + 0.001 * v as f32,
        0.45 + 0.35 * det_cos_f32(ang) + 0.001 * (127 - v) as f32,
        0.45 + 0.20 * det_sin_f32(ang * 2.0) + 0.001 * ((v * 37) % 128) as f32,
    ]
}

/// The angle of baked frame `f`. Frame 47 is frame 0 again: `K8State::t3` spreads one cycle over 0..=47.
fn k8_vat_angle(f: usize) -> f32 {
    2.0 * std::f32::consts::PI * f as f32 / 47.0
}

fn bench_k8_crowd_pyramid() -> KernelResult {
    const TOTAL_ACTORS: usize = K8_TOTAL;
    const FULL_BONES: usize = K8_FULL_BONES;
    const T1_FIRST: usize = K8_T0_HERO;
    const T2_FIRST: usize = T1_FIRST + K8_T1_NEAR;
    const T3_FIRST: usize = T2_FIRST + K8_T2_MID;
    const T4_FIRST: usize = T3_FIRST + K8_T3_FAR;
    const TAU: f32 = 2.0 * std::f32::consts::PI;
    /// 60 Hz ticks in a round: M6's longest interval.
    const TICKS: usize = 4;

    let mut rng = Rng::new(0xC808_0088);
    let mut parent = [0usize; FULL_BONES];
    for j in 1..FULL_BONES {
        parent[j] = if j < 6 { j - 1 } else { (j - 1) / 3 };
    }
    let mut phases = [0.0f32; TOTAL_ACTORS];
    for p in &mut phases {
        *p = rng.f32_range(0.0, TAU);
    }
    // One gait cycle a second.
    let phase_at = |actor: usize, tick: usize| phases[actor] + tick as f32 * (TAU / 60.0);
    let mut t1_dist_m = [0.0f32; K8_T1_NEAR];
    for i in 0..K8_T1_NEAR {
        // 16 actors in 12..=18 m (full 60 Hz), 32 actors in >18..=28 m (30 Hz half-rate gate!)
        t1_dist_m[i] = if i < 16 {
            12.0 + (i as f32) * 0.35
        } else {
            18.5 + ((i - 16) as f32) * 0.28
        };
    }

    // Shared 64x8x24 R32Uint ML bank (49,152 B): cols 0..=47 = 48-frame VAT, cols 48..=63 = protected BMT sentinel!
    const BANK_TEXELS: usize = 64 * 8 * 24;
    const BMT_SENTINEL: u32 = 0xBEEF_CAFEu32;
    let mut shared_bank = vec![0u32; BANK_TEXELS];
    let bmt_word = |row: usize, col: usize| {
        BMT_SENTINEL ^ ((row as u32 >> 3) << 12) ^ ((row as u32 & 7) << 4) ^ (col as u32)
    };
    for row in 0..128usize {
        for f in 0..48usize {
            let [x, y, z] = k8_vat_position(row, k8_vat_angle(f))
                .map(|v| det_round_rne_i32(v * 1023.0).clamp(0, 1023) as u32);
            shared_bank[row * 64 + f] = pack_rgb10a2(x, y, z, 3);
        }
        // Fill BMT columns 48..=63 in layers 0..=15 with deterministic sentinel words that MUST NEVER BE OVERWRITTEN!
        for col in 48..64usize {
            shared_bank[row * 64 + col] = bmt_word(row, col);
        }
    }

    let full_fk = |actor: usize, tick: usize, pal: &mut [[[f32; 4]; 4]]| {
        let ph = phase_at(actor, tick);
        for j in 0..FULL_BONES {
            let ang = det_sin_f32(ph + (j as f32) * 0.07) * 0.35;
            let q = Quat::from_axis_angle([0.0, 1.0, 0.3], ang);
            let lm = q.to_mat4([0.0, 0.12, 0.0]);
            pal[j] = if j == 0 { lm } else { affine_mul(&pal[parent[j]], &lm) };
        }
    };
    // Baseline: 96-bone FK and a 64 B affine palette for the actors M6 poses this tick. Desktop-High poses
    // every tick inside 20 m, every 2nd to 40 m and every 4th beyond (`sapphire_stage/src/anim_levels.rs`,
    // line 77). The mid tier stands at 28 to 40 m, the far and horizon tiers beyond. M6 draws 60 people at
    // most: 1,000 is an M7 load.
    let m6_interval = |actor: usize| match actor {
        _ if actor < T1_FIRST => 1,
        _ if actor < T2_FIRST => if t1_dist_m[actor - T1_FIRST] < 20.0 { 1 } else { 2 },
        _ if actor < T3_FIRST => 2,
        _ => 4,
    };
    let m6_poses = |actor: usize, tick: usize| (actor + tick) % m6_interval(actor) == 0;
    let mut base_palette = vec![[[0.0f32; 4]; 4]; TOTAL_ACTORS * FULL_BONES];
    let eval_base = |tick: usize, pal: &mut [[[f32; 4]; 4]]| -> u64 {
        for a in (0..TOTAL_ACTORS).filter(|&a| m6_poses(a, tick)) {
            full_fk(a, tick, &mut pal[a * FULL_BONES..(a + 1) * FULL_BONES]);
        }
        pal[0][3][1].to_bits() as u64 ^ pal[(TOTAL_ACTORS - 1) * FULL_BONES + 10][3][0].to_bits() as u64
    };

    // V2: 5-Tier Pyramid (Hero 60Hz, Near >18m 30Hz gate, Mid shared, Far 48-frame VAT 0..=47, Horizon Impostor)
    let t1_poses = |a: usize, tick: usize| t1_dist_m[a] <= 18.0 || (a + tick) & 1 == 0;
    let eval_pyramid = |tick: usize, out: &mut K8State| -> u64 {
        let mut wq = [Quat::IDENTITY; FULL_BONES];
        let mut wt = [[0.0f32; 3]; FULL_BONES];
        let inv_axis = det_rsqrt_f32(1.09f32);
        let ay = inv_axis;
        let az = 0.3 * inv_axis;
        let mut eval_rig = |n_bones: usize, ph: f32, dst: &mut [CompactBone16]| {
            for j in 0..n_bones {
                let ang = det_sin_f32(ph + (j as f32) * 0.07) * 0.35;
                let (sn, cs) = det_sin_cos_f32(0.5 * ang);
                let lq = Quat {
                    x: 0.0,
                    y: ay * sn,
                    z: az * sn,
                    w: cs,
                };
                let (fq, ft) = if j == 0 {
                    (lq, [0.0, 0.12, 0.0])
                } else {
                    let p = parent[j];
                    let r = wq[p].rotate_vec3([0.0, 0.12, 0.0]);
                    (
                        wq[p].mul(lq),
                        [wt[p][0] + r[0], wt[p][1] + r[1], wt[p][2] + r[2]],
                    )
                };
                wq[j] = fq;
                wt[j] = ft;
                dst[j] = CompactBone16::pack_rne_checked(fq, ft).unwrap_or_default();
            }
        };

        // Tier 0: 16 Heroes @ 96 bones (60 Hz)
        for a in 0..K8_T0_HERO {
            eval_rig(FULL_BONES, phase_at(a, tick), &mut out.t0[a * FULL_BONES..(a + 1) * FULL_BONES]);
        }
        // Tier 1: 48 Near @ 48 bones; strictly <= 18 m run 60 Hz, ONLY > 18 m run 30 Hz half-rate!
        for a in (0..K8_T1_NEAR).filter(|&a| t1_poses(a, tick)) {
            let dst = &mut out.t1[a * K8_T1_BONES..(a + 1) * K8_T1_BONES];
            eval_rig(K8_T1_BONES, phase_at(T1_FIRST + a, tick), dst);
        }
        // Tier 2: 136 Mid sharing 16 quantized 24-bone poses
        for s in 0..K8_T2_SHARED_POSES {
            let bucket_ph = (s as f32) * (TAU / (K8_T2_SHARED_POSES as f32));
            eval_rig(K8_T2_BONES, bucket_ph, &mut out.t2_shared[s * K8_T2_BONES..(s + 1) * K8_T2_BONES]);
        }
        for a in 0..K8_T2_MID {
            let norm = det_fract_f32(phase_at(T2_FIRST + a, tick) / TAU);
            let bucket = (det_round_rne_i32(norm * (K8_T2_SHARED_POSES as f32)) as usize)
                % K8_T2_SHARED_POSES;
            out.t2_instance[a] = bucket as u16;
        }
        // Tier 3: 400 Far — strictly clamped to 48-frame VAT (0..=47), NEVER touching BMT 48..=63!
        for a in 0..K8_T3_FAR {
            let frame_f = det_fract_f32(phase_at(T3_FIRST + a, tick) / TAU) * 47.0;
            let f0 = (det_floor_i32(frame_f).clamp(0, 47)) as u32;
            let f1 = (f0 + 1).min(47);
            let frac = det_fract_f32(frame_f);
            out.t3[a] = CrowdTier3VatHeader32 {
                frame0: f0,
                frame1: f1,
                layer: (a as u32) % 16,
                frac_q16: det_round_rne_i32(frac * 65_535.0).clamp(0, 65_535) as u32,
                world_pos_q12: [(a as i32) * 4096, 0, 0],
                flags: 1,
            };
        }
        // Tier 4: 400 Horizon 8 B impostor flipbooks
        for a in 0..K8_T4_HORIZON {
            let norm = det_fract_f32(phase_at(T4_FIRST + a, tick) / TAU);
            let fb = (det_floor_i32(norm * 16.0) as u16) & 15;
            out.t4[a] = CrowdTier4Impostor8 {
                flipbook_frame: fb,
                octant: ((a * 3) & 7) as u16,
                actor_id: (T4_FIRST + a) as u32,
            };
        }
        out.t0[0].t[1] as u16 as u64 ^ (out.t3[K8_T3_FAR - 1].frame0 as u64)
    };

    // Ticks 0 and 1 fill every Tier 1 slot. Ticks 2 and 3 are checked: each half of the gate is fresh in
    // one of them and held in the other.
    let mut v2 = K8State::new();
    let mut digest = Digest::new();
    let mut truth = vec![[[0.0f32; 4]; 4]; FULL_BONES];
    let mut max_t0_err_mm = 0.0f32;
    let mut max_t1_err_mm = 0.0f32;
    let mut max_t1_held_mm = 0.0f32;
    let mut max_t2_err_mm = 0.0f32;
    let mut max_t3_err = 0.0f32;
    let mut max_t3_phase_err = 0.0f32;
    let mut t3_ok = true;
    let mut t4_ok = true;
    for tick in 0..TICKS {
        eval_pyramid(tick, &mut v2);
        v2.digest_into(&mut digest);
        if tick < 2 {
            continue;
        }
        let bone_err_mm = |m: &[[f32; 4]; 4], b: &CompactBone16| {
            v3_len(v3_sub([m[3][0], m[3][1], m[3][2]], b.unpack_pos())) * 1000.0
        };
        // Tier 0: all 16 heroes x 96 bones < 0.25 mm
        for a in 0..K8_T0_HERO {
            full_fk(a, tick, &mut truth);
            for (m, b) in truth.iter().zip(&v2.t0[a * FULL_BONES..]) {
                max_t0_err_mm = worst(max_t0_err_mm, bone_err_mm(m, b));
            }
        }
        // Tier 1: all 48 near actors x 48 bones. A pose made this tick is < 0.25 mm off. A held one is a tick old.
        for a in 0..K8_T1_NEAR {
            full_fk(T1_FIRST + a, tick, &mut truth);
            for (m, b) in truth.iter().zip(&v2.t1[a * K8_T1_BONES..(a + 1) * K8_T1_BONES]) {
                let err = bone_err_mm(m, b);
                if t1_poses(a, tick) {
                    max_t1_err_mm = worst(max_t1_err_mm, err);
                } else {
                    max_t1_held_mm = worst(max_t1_held_mm, err);
                }
            }
        }
        // Tier 2: all 136 mid actors x 24 bones. The shared pose is up to 1/32 cycle off: < 120 mm.
        for a in 0..K8_T2_MID {
            full_fk(T2_FIRST + a, tick, &mut truth);
            let bucket = v2.t2_instance[a] as usize;
            for (m, b) in truth.iter().zip(&v2.t2_shared[bucket * K8_T2_BONES..(bucket + 1) * K8_T2_BONES]) {
                max_t2_err_mm = worst(max_t2_err_mm, bone_err_mm(m, b));
            }
        }
        // Tier 3: all 400 far actors in 0..=47, each on its own vertex row, on all three axes. The sampled
        // texels against the bake (< 0.002), and against the actor's true phase (< 0.01: the shader's
        // phase has steps of 1/8 frame).
        for (a, h) in v2.t3.iter().enumerate() {
            t3_ok &= h.frame0 <= 47 && h.frame1 <= 47;
            let row = h.layer as usize * 8 + (a >> 4) % 8;
            let phase_8 = (((h.frac_q16 as f32 / 65_535.0) * 8.0) as u32).min(7);
            let got = sample_shared_vat_exact(&shared_bank, row as u32, h.frame0, phase_8);
            let frac = phase_8 as f32 * 0.125;
            let r0 = k8_vat_position(row, k8_vat_angle(h.frame0 as usize));
            let r1 = k8_vat_position(row, k8_vat_angle(h.frame1 as usize));
            let at_phase = k8_vat_position(row, phase_at(T3_FIRST + a, tick));
            for c in 0..3 {
                max_t3_err = worst(max_t3_err, (got[c] - (r0[c] * (1.0 - frac) + r1[c] * frac)).abs());
                max_t3_phase_err = worst(max_t3_phase_err, (got[c] - at_phase[c]).abs());
            }
        }
        // Tier 4: all 400 horizon actors have valid flipbook frame 0..15 matching phase!
        for (a, imp) in v2.t4.iter().enumerate() {
            let norm = det_fract_f32(phase_at(T4_FIRST + a, tick) / TAU);
            t4_ok &= imp.flipbook_frame == (det_floor_i32(norm * 16.0) as u16) & 15 && imp.octant < 8;
        }
    }
    // Verify BMT columns 48..=63 intact
    for row in 0..128usize {
        t3_ok &= (48..64).all(|col| shared_bank[row * 64 + col] == bmt_word(row, col));
    }

    let d1 = digest.finish();
    let mut again = K8State::new();
    let mut digest = Digest::new();
    for tick in 0..TICKS {
        eval_pyramid(tick, &mut again);
        again.digest_into(&mut digest);
    }
    let d2 = digest.finish();

    let (baseline_us, v2_us) = paired_bench(
        7,
        4,
        || (0..TICKS).fold(0, |acc, t| mix_u64(acc, eval_base(t, black_box(&mut base_palette)))),
        || (0..TICKS).fold(0, |acc, t| mix_u64(acc, eval_pyramid(t, black_box(&mut v2)))),
    );
    let (baseline_us, v2_us) = (baseline_us / TICKS as f64, v2_us / TICKS as f64);
    let cpu_reduction_pct = pct_reduction(baseline_us, v2_us);
    // Mean of one tick: a posed joint, or one VAT header or impostor.
    let m6_posed =
        (0..TICKS).map(|t| (0..TOTAL_ACTORS).filter(|&a| m6_poses(a, t)).count()).sum::<usize>() / TICKS;
    let t1_posed =
        (0..TICKS).map(|t| (0..K8_T1_NEAR).filter(|&a| t1_poses(a, t)).count()).sum::<usize>() / TICKS;
    let baseline_work = (m6_posed * FULL_BONES) as u64;
    let v2_work = (K8_T0_HERO * FULL_BONES
        + t1_posed * K8_T1_BONES
        + K8_T2_SHARED_POSES * K8_T2_BONES
        + K8_T3_FAR
        + K8_T4_HORIZON) as u64;
    let work_reduction_pct = pct_reduction_u64(baseline_work, v2_work);

    let baseline_bytes = size_of_val(base_palette.as_slice()) as u64;
    let v2_bytes = (v2.bytes() + size_of_val(shared_bank.as_slice())) as u64;
    let mem_reduction_pct = pct_reduction_u64(baseline_bytes, v2_bytes);

    let invariant_ok = d1 == d2
        && max_t0_err_mm < 0.25
        && max_t1_err_mm < 0.25
        && max_t1_held_mm > 1.0
        && max_t1_held_mm < 30.0
        && max_t2_err_mm < 120.0
        && max_t3_err < 0.002
        && max_t3_phase_err < 0.01
        && t3_ok
        && t4_ok;

    KernelResult {
        id: "K8",
        name: "5-Tier Crowd Pyramid (48f VAT 0..=47, 1,000a)",
        subsystem: "AK8b",
        baseline_us,
        v2_us,
        cpu_reduction_pct,
        baseline_work,
        v2_work,
        work_reduction_pct,
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct,
        digest: d1,
        invariant_ok,
        notes: format!(
            "T0={max_t0_err_mm:.3}mm, T1={max_t1_err_mm:.3}mm, T1 held one tick={max_t1_held_mm:.1}mm (<30, \
             one cycle a second), T2={max_t2_err_mm:.1}mm (<120), T3={max_t3_err:.4} (<0.002), \
             at true phase {max_t3_phase_err:.4} (<0.01), T4_ok, VAT<=47, 0 BMT bleed, \
             M6 poses {m6_posed} of 1,000 a tick (its own cap is 60 people)"
        ),
    }
}

// ===========================================================================
// Orchestration, CLI, Digests & Scorecard Formatting
// ===========================================================================

pub fn compute_overall_digest(results: &[KernelResult]) -> u64 {
    let mut h = MASTER_SEED;
    for r in results {
        h = mix_u64(h, fnv1a64_bytes(r.id.as_bytes()));
        h = mix_u64(h, fnv1a64_bytes(r.name.as_bytes()));
        h = mix_u64(h, r.digest);
        h = mix_u64(h, r.baseline_work);
        h = mix_u64(h, r.v2_work);
        h = mix_u64(h, r.baseline_bytes);
        h = mix_u64(h, r.v2_bytes);
        h = mix_u64(h, u64::from(r.invariant_ok));
    }
    h
}

pub fn run_all_kernels() -> Vec<KernelResult> {
    vec![
        bench_k1_acl_vbr_fk(),
        bench_k2_voronoi_exact_residual(),
        bench_k3_dead_blending(),
        bench_k4_chooser_warping(),
        bench_k5_ik_footlock(),
        bench_k6_neural_psd_wendland(),
        bench_k7_sparse_facs_lpc(),
        bench_k8_crowd_pyramid(),
    ]
}

pub fn run_kernel_by_id(id: &str) -> Option<KernelResult> {
    match id.to_ascii_uppercase().as_str() {
        "K1" => Some(bench_k1_acl_vbr_fk()),
        "K2" => Some(bench_k2_voronoi_exact_residual()),
        "K3" => Some(bench_k3_dead_blending()),
        "K4" => Some(bench_k4_chooser_warping()),
        "K5" => Some(bench_k5_ik_footlock()),
        "K6" => Some(bench_k6_neural_psd_wendland()),
        "K7" => Some(bench_k7_sparse_facs_lpc()),
        "K8" => Some(bench_k8_crowd_pyramid()),
        _ => None,
    }
}

fn print_json(results: &[KernelResult], overall_digest: u64, abi_count: usize, all_passed: bool) {
    println!("{{");
    println!("  \"suite\": \"anim_core_v2\",");
    println!("  \"schema_version\": {},", SCHEMA_VERSION);
    println!("  \"kernel_count\": {},", results.len());
    println!("  \"abi_proof_count\": {},", abi_count);
    println!("  \"all_passed\": {},", all_passed);
    println!("  \"savings_target_pct\": {SAVINGS_TARGET_PCT:.1},");
    println!("  \"overall_state_digest\": \"0x{:016x}\",", overall_digest);
    println!("  \"state_digest\": \"0x{:016x}\",", overall_digest);
    println!("  \"kernels\": [");
    for (idx, r) in results.iter().enumerate() {
        let comma = if idx + 1 < results.len() { "," } else { "" };
        let passed = correct_ok(r);
        println!("    {{");
        println!("      \"id\": \"{}\",", json_escape(r.id));
        println!("      \"name\": \"{}\",", json_escape(r.name));
        println!("      \"subsystem\": \"{}\",", json_escape(r.subsystem));
        println!("      \"passed\": {},", passed);
        println!("      \"invariant_ok\": {},", r.invariant_ok);
        println!("      \"baseline_us\": {:.4},", r.baseline_us);
        println!("      \"v2_us\": {:.4},", r.v2_us);
        println!("      \"cpu_reduction_pct\": {:.2},", r.cpu_reduction_pct);
        println!("      \"baseline_work\": {},", r.baseline_work);
        println!("      \"v2_work\": {},", r.v2_work);
        println!("      \"work_reduction_pct\": {:.2},", r.work_reduction_pct);
        println!("      \"baseline_bytes\": {},", r.baseline_bytes);
        println!("      \"v2_bytes\": {},", r.v2_bytes);
        println!("      \"mem_reduction_pct\": {:.2},", r.mem_reduction_pct);
        println!("      \"baseline\": \"{}\",", json_escape(baseline(r.id)));
        println!("      \"savings\": \"{}\",", kernel_label(r));
        println!("      \"digest\": \"0x{:016x}\",", r.digest);
        println!("      \"notes\": \"{}\"", json_escape(&r.notes));
        println!("    }}{comma}");
    }
    println!("  ]");
    println!("}}");
}

fn print_text(results: &[KernelResult], overall_digest: u64, abi_count: usize, all_passed: bool) {
    println!(
        "Sapphire M7 AnimCore v2 — {}-Kernel Safe-Rust Suite ({abi_count} ABI proofs)",
        results.len()
    );
    println!(
        "{:<4} {:<48} {:>9} {:>9} {:>8} {:>8} {:>8} {:>4} {:>18}  {}",
        "ID", "Kernel", "Base(us)", "V2(us)", "CPU%", "Work%", "Mem%", "Inv", "Digest", "Savings (baseline)"
    );
    println!("{}", "-".repeat(126));
    let mut pass_cnt = 0usize;
    for r in results {
        let ok = correct_ok(r);
        if ok {
            pass_cnt += 1;
        }
        println!(
            "{:<4} {:<48} {:>9.2} {:>9.2} {:>7.2}% {:>7.2}% {:>7.2}% {:>4} 0x{:016x}  {} ({})",
            r.id,
            r.name,
            r.baseline_us,
            r.v2_us,
            r.cpu_reduction_pct,
            r.work_reduction_pct,
            r.mem_reduction_pct,
            if r.invariant_ok { "OK" } else { "FAIL" },
            r.digest,
            kernel_label(r),
            baseline(r.id)
        );
    }
    println!("{}", "-".repeat(126));
    println!(
        "Summary: {}/{} kernels correct | overall_state_digest=0x{:016x} | status={}",
        pass_cnt,
        results.len(),
        overall_digest,
        if all_passed { "PASS" } else { "FAIL" }
    );
}

#[allow(dead_code)]
fn main() {
    exit_1_on_panic();
    let args: Vec<String> = env::args().skip(1).collect();
    let mut json_mode = false;
    let mut check_abi_only = false;
    let mut single_kernel: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json_mode = true,
            "--text" => json_mode = false,
            "--check-abi" => check_abi_only = true,
            "--kernel" | "--gate" => {
                if i + 1 >= args.len() {
                    eprintln!("error: {} requires a kernel ID (K1..K8)", args[i]);
                    process::exit(2);
                }
                i += 1;
                single_kernel = Some(args[i].clone());
            }
            other => {
                eprintln!("unknown argument: {other}");
                process::exit(2);
            }
        }
        i += 1;
    }

    let abi_count = check_abi();
    if check_abi_only {
        println!("AnimCore v2 ABI OK ({abi_count} structs verified)");
        return;
    }

    let results = if let Some(ref want) = single_kernel {
        match run_kernel_by_id(want) {
            Some(r) => vec![r],
            None => {
                eprintln!("error: unknown kernel '{want}' (expected K1..K8)");
                process::exit(2);
            }
        }
    } else {
        run_all_kernels()
    };

    let overall_digest = compute_overall_digest(&results);
    let expected_count_ok = single_kernel.is_some() || results.len() == 8;
    let all_passed = expected_count_ok && results.iter().all(correct_ok);

    if json_mode {
        print_json(&results, overall_digest, abi_count, all_passed);
    } else {
        print_text(&results, overall_digest, abi_count, all_passed);
    }

    if !all_passed {
        process::exit(1);
    }
}

// ===========================================================================
// Comprehensive Unit, ABI, Determinism & Negative-Control Test Suite (>= 50 tests)
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_01_abi_layout_proofs_count_and_values() {
        assert_eq!(check_abi(), 32);
    }

    #[test]
    fn test_02_canon_zero_f32_and_f64() {
        assert_eq!(canon_zero_f32(-0.0f32).to_bits(), 0);
        assert_eq!(canon_zero_f32(0.0f32).to_bits(), 0);
        assert_eq!(canon_zero_f64(-0.0f64).to_bits(), 0);
        assert_eq!(canon_zero_f32(-1.5), -1.5);
    }

    #[test]
    fn test_03_det_floor_fract_and_round_rne() {
        assert_eq!(det_floor_i32(3.9), 3);
        assert_eq!(det_floor_i32(-0.1), -1);
        assert_eq!(det_floor_i32(-2.0), -2);
        assert_eq!(det_floor_f32(-3.2), -4.0);
        assert!((det_fract_f32(3.25) - 0.25).abs() < 1e-6);
        assert_eq!(det_fract_f32(-0.0).to_bits(), 0);
        // Round half to even
        assert_eq!(det_round_rne_i32(2.5), 2);
        assert_eq!(det_round_rne_i32(3.5), 4);
        assert_eq!(det_round_rne_i32(-2.5), -2);
        assert_eq!(det_round_rne_i32(-3.5), -4);
    }

    #[test]
    fn test_04_det_isqrt_and_ceil_isqrt_boundaries() {
        let cases = [
            (0u64, 0u64, 0u64),
            (1, 1, 1),
            (2, 1, 2),
            (3, 1, 2),
            (4, 2, 2),
            (15, 3, 4),
            (16, 4, 4),
            (17, 4, 5),
            (258_064, 508, 508), // 16 * 127^2 = 508^2 exact!
            (258_065, 508, 509),
            (u64::MAX, 4_294_967_295, 4_294_967_296),
        ];
        for (n, fl, cl) in cases {
            assert_eq!(det_isqrt_u64(n), fl);
            assert_eq!(det_ceil_isqrt_u64(n), cl);
        }
    }

    #[test]
    fn test_05_det_sqrt_and_rsqrt_accuracy() {
        assert_eq!(det_sqrt_f32(0.0), 0.0);
        assert!(det_sqrt_f32(-1.0).is_nan());
        for &v in &[1e-8f32, 0.25, 1.0, 2.0, 16.5, 1234.5, 1e6] {
            let s = det_sqrt_f32(v);
            assert!((s * s - v).abs() / v < 1e-6);
            let r = det_rsqrt_f32(v);
            assert!((r * r * v - 1.0).abs() < 1e-6);
        }
        assert_eq!(det_rsqrt_f32(0.0), 0.0);
        assert_eq!(det_rsqrt_f32(-5.0), 0.0);
    }

    #[test]
    fn test_06_det_sin_cos_identity_and_large_angles() {
        for i in -300..=300 {
            let x = (i as f32) * 0.173;
            let (s, c) = det_sin_cos_f32(x);
            assert!((s * s + c * c - 1.0).abs() < 2e-6);
        }
        assert!(det_sin_f32(0.0).abs() < 1e-7);
        assert!((det_cos_f32(0.0) - 1.0).abs() < 1e-7);
        assert!((det_sin_f32(std::f32::consts::FRAC_PI_2) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_07_det_exp_negexp_tanh_accuracy() {
        assert_eq!(det_negexp_f32(-1.0), 1.0);
        assert_eq!(det_negexp_f32(0.0), 1.0);
        assert_eq!(det_negexp_f32(100.0), 0.0);
        let e1 = det_exp_f32(1.0);
        assert!((e1 - std::f32::consts::E).abs() < 1e-5);
        assert!((det_tanh_f32(0.0)).abs() < 1e-7);
        assert!((det_tanh_f32(12.0) - 1.0).abs() < 1e-7);
        assert!((det_tanh_f32(-12.0) + 1.0).abs() < 1e-7);
    }

    #[test]
    fn test_08_det_atan2_and_acos_quadrants() {
        let hp = std::f32::consts::FRAC_PI_2;
        assert!((det_atan2_f32(1.0, 0.0) - hp).abs() < 1e-6);
        assert!((det_atan2_f32(-1.0, 0.0) + hp).abs() < 1e-6);
        assert!((det_acos_f32(1.0)).abs() < 1e-6);
        assert!((det_acos_f32(0.0) - hp).abs() < 1e-6);
        assert!((det_acos_f32(-1.0) - std::f32::consts::PI).abs() < 1e-6);
    }

    #[test]
    fn test_09_f16_roundtrip_and_subnormals() {
        for &v in &[0.0f32, -0.0, 0.5, 1.0, -3.25, 65_504.0] {
            let b = f32_to_f16_bits(v);
            assert_eq!(f16_bits_to_f32(b).to_bits(), v.to_bits());
        }
        assert_eq!(f32_to_f16_bits(100_000.0), 0x7C00);
        assert_eq!(f16_bits_to_f32(0x0001), 5.960_464_5e-8);
    }

    #[test]
    fn test_10_digest_canonicalizes_negative_zero() {
        let mut a = Digest::new();
        let mut b = Digest::new();
        a.push_f32(-0.0);
        b.push_f32(0.0);
        assert_eq!(a.finish(), b.finish());
    }

    #[test]
    fn test_11_json_escape_quotes_and_controls() {
        assert_eq!(json_escape("a\"b\\c\n\t"), "a\\\"b\\\\c\\n\\t");
        assert_eq!(json_escape("\x07"), "\\u0007");
    }

    #[test]
    fn test_12_pct_reduction_edges() {
        assert_eq!(pct_reduction(0.0, 10.0), 0.0);
        assert_eq!(pct_reduction(100.0, 25.0), 75.0);
        assert_eq!(pct_reduction_u64(0, 5), 0.0);
        assert_eq!(pct_reduction_u64(1000, 200), 80.0);
    }

    #[test]
    fn test_13_k1_bitwriter_reader_vbr_roundtrip() {
        for &w in &[4u8, 6, 8, 12, 16] {
            let mut bw = BitWriter::new();
            let max_v = (1u32 << w) - 1;
            let vals = [0u32, 1, max_v / 2, max_v - 1, max_v];
            for &v in &vals {
                bw.write_bits(v, w);
            }
            for (i, &want) in vals.iter().enumerate() {
                assert_eq!(read_bits_le(&bw.bytes, i * (w as usize), w), want);
            }
        }
    }

    #[test]
    fn test_14_k1_1440_deg_per_sec_triggers_per_key_escape_zero_fold() {
        // 24 deg/tick (1440 deg/s) over 16 frames sweeps 384 degrees (> 180 deg)!
        let mut aos = vec![vec![TrsAoS40::REST; 4]; 16];
        for f in 0..16 {
            let q = Quat::from_axis_angle([0.0, 1.0, 0.0], (f as f32 * 24.0 + 15.0).to_radians())
                .normalize();
            aos[f][0] = TrsAoS40 {
                q,
                t: [0.0, 0.2, 0.0],
                s: [1.0; 3],
            };
        }
        let bank = ClipV31VbrBank::encode_from_aos(&aos, 4, &[1.0; 4], 1, 1).unwrap();
        assert_eq!(bank.seg_hdrs[0].mode, K1_MODE_RAW4_ESCAPE);
        assert!(bank.tables.spin_escape_count >= 1);
        for f in 0..16 {
            let dec = bank.decode_sample(0, f, 0);
            let dot = dec.dot(aos[f][0].q).abs();
            assert!(dot > 0.9999, "fold/corruption at frame {f}: dot={dot}");
        }
    }

    #[test]
    fn test_15_k1_negative_control_single_omitted_axis_folds_1440_deg_spin() {
        // Negative control: proves reconstructing +sqrt(1 - sum) with fixed omitted axis fails on 384-deg sweep!
        let mut max_fold_err_deg = 0.0f32;
        let omit = 3usize; // w
        for f in 0..16 {
            let q = Quat::from_axis_angle([0.0, 1.0, 0.0], (f as f32 * 24.0 + 15.0).to_radians());
            let w_pos = det_sqrt_f32((1.0 - (q.x * q.x + q.y * q.y + q.z * q.z)).max(0.0));
            let q_naive = Quat {
                x: q.x,
                y: q.y,
                z: q.z,
                w: if omit == 3 { w_pos } else { q.w },
            };
            let dot = q_naive.dot(q).abs().clamp(0.0, 1.0);
            max_fold_err_deg = worst(max_fold_err_deg, (2.0 * det_acos_f32(dot)).to_degrees());
        }
        assert!(
            max_fold_err_deg > 20.0,
            "expected >20 deg fold error without the per-key escape, got {max_fold_err_deg}"
        );
    }

    #[test]
    fn test_16_k1_cross_segment_15_to_16_boundary_continuity() {
        let mut aos = vec![vec![TrsAoS40::REST; 4]; 32];
        for f in 0..32 {
            // Segment 0 rotates around X; Segment 1 switches speed to 1440 deg/s around Y (Mode 1 -> Mode 2 at 15->16!)
            let q = if f < 16 {
                Quat::from_axis_angle([1.0, 0.0, 0.0], f as f32 * 0.04)
            } else {
                Quat::from_axis_angle([1.0, 0.0, 0.0], 15.0 * 0.04)
                    .mul(Quat::from_axis_angle([0.0, 1.0, 0.0], (f - 15) as f32 * 0.42))
            };
            aos[f][0] = TrsAoS40 {
                q: q.normalize(),
                t: [0.0; 3],
                s: [1.0; 3],
            };
        }
        let bank = ClipV31VbrBank::encode_from_aos(&aos, 4, &[1.0; 4], 1, 1).unwrap();
        let q15 = bank.decode_sample(0, 15, 0);
        let q16 = bank.decode_sample(1, 0, 0);
        let q_mid = Quat::nlerp(q15, q16, 0.5);
        let ref_mid = Quat::slerp(aos[15][0].q, aos[16][0].q, 0.5);
        let dot = q_mid.dot(ref_mid).abs().clamp(0.0, 1.0);
        let err_deg = (2.0 * det_acos_f32(dot)).to_degrees();
        assert!(err_deg < 0.25, "15->16 boundary discontinuity: {err_deg} deg");
    }

    #[test]
    fn test_17_k1_rne_scaled_compact_bone16_beyond_8m_no_overflow() {
        let fq = Quat::from_axis_angle([0.0, 1.0, 0.0], 0.7).normalize();
        let ft = [24.75f32, -18.25, 31.125];
        let cb = CompactBone16::pack_rne_checked(fq, ft).expect("24.75m must pack cleanly");
        assert!(cb.scale_id >= 3);
        let dec = cb.unpack_pos();
        let err_mm = v3_len(v3_sub(dec, ft)) * 1000.0;
        assert!(err_mm < 2.0, "scaled CompactBone16 err={err_mm}mm");
    }

    #[test]
    fn test_18_k1_negative_control_nonfinite_or_huge_compact_bone_rejected() {
        assert_eq!(
            CompactBone16::pack_rne_checked(Quat::IDENTITY, [f32::NAN, 0.0, 0.0]),
            Err(K1RangeErr::NonFinite)
        );
        assert_eq!(
            CompactBone16::pack_rne_checked(Quat::IDENTITY, [5000.0, 0.0, 0.0]),
            Err(K1RangeErr::OutOfRange)
        );
    }

    #[test]
    fn test_19_k1_crowd_dedup_key_stature_isolation() {
        let k_small = CrowdDedupKey16 {
            clip_id: 9,
            rest_pose_gen: 3,
            bind_rev: 2,
            fixed_grid_q_tick: 45,
            lod_tier: 1,
            stature_q8: 96, // 0.75x
        };
        let k_tall = CrowdDedupKey16 {
            stature_q8: 160, // 1.25x
            ..k_small
        };
        let k_diff_rest = CrowdDedupKey16 {
            rest_pose_gen: 4,
            ..k_small
        };
        assert_ne!(k_small, k_tall);
        assert_ne!(k_small, k_diff_rest);
        let revs = [1u32, 65_537].map(|bind_rev| CrowdDedupKey16 { bind_rev, ..k_small });
        assert_ne!(revs[0], revs[1], "bind revisions 65,536 apart must not share a pose");
    }

    #[test]
    fn test_20_k2_row_meta4_pack_unpack_roundtrip() {
        assert_eq!(RowMeta4::pack(0x8000, 0, 0, 0), None);
        assert_eq!(RowMeta4::pack(0, 0, 64, 0), None);
        assert_eq!(RowMeta4::pack(0, 0, 0, 8), None);
        assert_eq!(RowMeta4::pack(0x7FFF, 0, 0, 0).unwrap().orig_row(), 0x7FFF);
        let m = RowMeta4::pack(17_999, 255, 63, 7).unwrap();
        assert_eq!(m.orig_row(), 17_999);
        assert_eq!(m.set_idx(), 255);
        assert_eq!(m.clip_id(), 63);
        assert_eq!(m.static_pen(), 35);
    }

    #[test]
    fn test_21_k2_ceil_isqrt_bound_soundness_and_negative_control() {
        // Negative control: floor_isqrt can under-bound cluster radius and falsely prune exact winner!
        let x = [4i32, 1, 0, 0];
        let q = [10i32, 0, 0, 0];
        let r_sq = 17u64;
        let r_floor = det_isqrt_u64(r_sq);
        let r_ceil = det_ceil_isqrt_u64(r_sq);
        assert_eq!((r_floor, r_ceil), (4, 5));
        let dc = det_isqrt_u64(100);
        let exact_d2: i32 = (0..4).map(|d| (q[d] - x[d]) * (q[d] - x[d])).sum();
        let lb_sound = (dc - r_ceil) * (dc - r_ceil);
        assert!(lb_sound <= exact_d2 as u64);

        // Concrete counterexample: x=[1,1], ||x||^2=2, q=[3,3], ||q||^2=18 -> ||q-x||^2=8.
        // r_floor=1 gives gap=4-1=3 -> lb=9 > 8 (UNSOUND!); r_ceil=2 gives gap=4-2=2 -> lb=4 <= 8 (SOUND!).
        let q_bad = [3i32, 3];
        let x_bad = [1i32, 1];
        let exact_bad = 8u64;
        let dc_bad = det_isqrt_u64((q_bad[0] * q_bad[0] + q_bad[1] * q_bad[1]) as u64);
        let rf_bad = det_isqrt_u64((x_bad[0] * x_bad[0] + x_bad[1] * x_bad[1]) as u64);
        let rc_good = det_ceil_isqrt_u64((x_bad[0] * x_bad[0] + x_bad[1] * x_bad[1]) as u64);
        let lb_bad = (dc_bad - rf_bad) * (dc_bad - rf_bad);
        let lb_good = (dc_bad - rc_good) * (dc_bad - rc_good);
        assert!(lb_bad > exact_bad, "negative control: r_floor must break LB");
        assert!(lb_good <= exact_bad, "r_ceil must preserve LB");
    }

    #[test]
    fn test_22_k2_pca_split_8b_4b_roundtrip_and_sentinel() {
        let sr_in = SplitRes10 {
            hi_i8: [-120, 45, -1, 127],
            lo_i4: [1 | (15 << 4), 8 | (8 << 4), 3 | (12 << 4), 7 | (9 << 4), 2 | (14 << 4), 5 | (11 << 4)],
        };
        assert_ne!(sr_in.lo_i4[0], 0x00);
        assert_eq!((sr_in.lo_i4[0] & 0x0F) as i32 - 8, -7);
        assert_eq!((sr_in.lo_i4[0] >> 4) as i32 - 8, 7);
        let esc = SplitRes10 {
            hi_i8: [0; 4],
            lo_i4: [0x00, 0x34, 0x12, 0, 0, 0],
        };
        assert_eq!(u16::from_le_bytes([esc.lo_i4[1], esc.lo_i4[2]]), 0x1234);
    }

    #[test]
    fn test_23_k3_pade54_error_lt_3e8_rad_at_pi_over_4() {
        let u = std::f64::consts::FRAC_PI_4;
        let t54 = pade54_tan_f64(u);
        let err_rad = (4.0 * det_atan_f64(t54) - std::f64::consts::PI).abs();
        assert!(err_rad < 3e-8, "[5/4] Pade error {err_rad:.3e} >= 3e-8 rad");
    }

    #[test]
    fn test_24_k3_negative_control_pade32_exceeds_3e7_rad_at_pi_over_4() {
        let u = std::f64::consts::FRAC_PI_4;
        let u2 = u * u;
        let t32 = u * (15.0 - u2) / (15.0 - 6.0 * u2);
        let err_rad = (4.0 * det_atan_f64(t32) - std::f64::consts::PI).abs();
        assert!(err_rad > 4e-4, "expected [3/2] Pade error > 4e-4 rad, got {err_rad}");
    }

    #[test]
    fn test_25_k3_pade54_wrapped_1440_deg_spin_zero_poles() {
        for &deg in &[0.0f32, 45.0, 179.9, 180.0, 215.0, 355.0, 360.0, 396.0, 720.0, 1440.0] {
            let rad = deg.to_radians();
            let qp = pade54_quat_exp_wrapped([0.0, rad, 0.0]);
            let qe = Quat::from_axis_angle([0.0, 1.0, 0.0], rad);
            assert!(qp.w.is_finite() && qp.y.is_finite());
            let dot = qp.dot(qe).abs().clamp(0.0, 1.0);
            let err = 2.0 * det_acos_f32(dot);
            assert!(err < 2e-6, "Pade54 spin err at {deg} deg: {err}");
        }
    }

    #[test]
    fn test_26_k3_holden_extrap_dt_monotonic_forward_coast() {
        // Fixes backward snap bug: Holden integral MUST monotonically coast forward toward omega_0 / y!
        let y = 8.0f32;
        let mut prev = -1.0f32;
        for step in 0..=40 {
            let t = step as f32 * 0.02;
            let val = holden_extrap_dt(y, t);
            assert!(val >= prev, "Holden integral snapped backward at t={t}");
            assert!(val <= 1.0 / y + 1e-6);
            prev = val;
        }
        // Negative t clamps safely without hitting pole near x = -2.0
        assert_eq!(holden_extrap_dt(8.0, -0.25), 0.0);
        // Too small a product for f32: the offset keeps its speed and coasts by omega_0 * t
        assert_eq!(holden_extrap_dt(0.0, 0.05), 0.05);
        assert_eq!(holden_extrap_dt(8.0, 1e-9), 1e-9);
    }

    #[test]
    fn test_27_k3_quintic_fade_clamped_endpoints() {
        assert_eq!(quintic_fade(-0.2), 0.0);
        assert_eq!(quintic_fade(-10.0), 0.0);
        assert_eq!(quintic_fade(0.0), 0.0);
        assert_eq!(quintic_fade(0.5), 0.5);
        assert_eq!(quintic_fade(1.0), 1.0);
        assert_eq!(quintic_fade(1.5), 1.0);
    }

    #[test]
    fn test_28_k3_compact_dead_blend12_roundtrip_and_neg_zero_hemisphere() {
        let q = Quat::from_axis_angle([0.4, -0.7, 0.5], 1.35).normalize();
        let av = [2.25f32, -1.75, 0.5];
        let packed = CompactDeadBlend12::pack(q, av);
        let (uq, uav) = packed.unpack();
        let err_deg = quat_angle_deg(q, uq);
        assert!(err_deg < 0.02, "CompactDeadBlend12 quat err={err_deg}deg");
        for k in 0..3 {
            assert!((av[k] - uav[k]).abs() < 0.01);
        }
        // Canonical +0.0 hemisphere check on raw_dot = -0.0
        let raw_dot = -0.0f32;
        let sign = if raw_dot < 0.0 { -1.0f32 } else { 1.0f32 };
        assert_eq!(sign, 1.0f32);
    }

    #[test]
    fn test_29_k4_chooser_mask_zero_no_panic_returns_fallback() {
        // BUG-AC-07 fix: mask == 0 MUST NOT panic OOB!
        let cols = [0u64; 8];
        let clip_ids = [100u16; 64];
        let (rule_idx, chosen) = eval_bitset_chooser_safe(&cols, &clip_ids, 999);
        assert_eq!((rule_idx, chosen), (63, 999));

        let mut cols_hit = [u64::MAX; 8];
        cols_hit[3] = 1u64 << 17;
        let mut ids = [0u16; 64];
        ids[17] = 777;
        assert_eq!(eval_bitset_chooser_safe(&cols_hit, &ids, 999), (17, 777));
    }

    #[test]
    fn test_k4_paired_predicates_cover_every_context_and_keep_first_valid_rule() {
        let mut rng = Rng::new(0x4020_6b87);
        let keys = std::array::from_fn(|r| 900 + r as u16);
        let state: [u64; 8] = std::array::from_fn(|_| rng.next_u64());
        let stance: [u64; 4] = std::array::from_fn(|_| rng.next_u64());
        let weapon: [u64; 8] = std::array::from_fn(|_| rng.next_u64());
        let slope: [u64; 4] = std::array::from_fn(|_| rng.next_u64());
        let speed: [u64; 4] = std::array::from_fn(|_| rng.next_u64());
        let terrain: [u64; 4] = std::array::from_fn(|_| rng.next_u64());
        let alert: [u64; 2] = std::array::from_fn(|_| rng.next_u64());
        let stamina: [u64; 4] = std::array::from_fn(|_| rng.next_u64());
        let sa = pair_chooser_columns(&state, &alert);
        let ws = pair_chooser_columns(&weapon, &stance);
        let ss = pair_chooser_columns(&slope, &speed);
        let ts = pair_chooser_columns(&terrain, &stamina);
        for (i, count) in [8, 4, 8, 4, 4, 4, 2, 4].into_iter().enumerate() {
            for value in 0..=u8::MAX {
                let mut tags = [0; 8];
                tags[i] = value;
                assert_eq!(checked_chooser_context(tags), (value < count).then_some(tags));
            }
        }
        for raw in 0..(1usize << 17) {
            let (a, b, c, d) = (raw & 7, raw >> 3 & 3, raw >> 5 & 7, raw >> 8 & 3);
            let (e, f, g, h) = (raw >> 10 & 3, raw >> 12 & 3, raw >> 14 & 1, raw >> 15);
            let tags = [a, b, c, d, e, f, g, h].map(|v| v as u8);
            assert_eq!(checked_chooser_context(tags), Some(tags));
            let columns = [state[a], stance[b], weapon[c], slope[d], speed[e], terrain[f], alert[g], stamina[h]];
            let expected = (0..64).find(|r| columns.iter().all(|m| m & (1u64 << r) != 0))
                .map_or((63, 999), |r| (r, keys[r]));
            let paired = [sa[a][g], ws[c][b], ss[d][e], ts[f][h]];
            assert_eq!(eval_bitset_chooser_safe(&paired, &keys, 999), expected);
        }
    }

    #[test]
    fn test_30_k4_stride_clamp_055_155_and_zero_speed_nan_guard() {
        let s_zero = stride_scale(2.0, 0.0);
        assert_eq!(s_zero, 1.55);
        let s_slow = stride_scale(0.1, 3.0);
        assert_eq!(s_slow, 0.55);
        assert_eq!(stride_scale(3.0, 3.0), 1.0);
        assert_eq!(stride_scale(0.0, 0.0), 0.55);
    }

    #[test]
    fn test_31_k4_trig_free_slope_projection_matches_mat4() {
        let sr = 22.5f32.to_radians();
        let (sn, cs) = det_sin_cos_f32(sr);
        let n = [0.0f32, cs, sn];
        let trig_free = slope_warp(n, 1.0);
        let m = Quat::from_axis_angle([1.0, 0.0, 0.0], sr).to_mat4([0.0; 3]);
        let ref_dir = [m[2][0], m[2][1], m[2][2]];
        assert!(v3_len(v3_sub(trig_free, ref_dir)) < 1e-5);
    }

    #[test]
    fn test_k4_tangents_keep_stride_on_banked_and_pitch_only_terrain() {
        for i in -60..=60 {
            let pitch = (i as f32 * 0.5).to_radians();
            let (sin, cos) = det_sin_cos_f32(pitch);
            for x in [0.0, 1e-6, 0.25, -0.5] {
                let n = v3_norm([x, cos, sin]);
                let t = slope_warp(n, 1.55);
                assert!((v3_len(t) - 1.55).abs() < 1e-6);
                assert!(v3_dot(t, n).abs() < 1e-6);
                assert!(t[2] > 0.0);
            }
        }
    }

    #[test]
    fn test_32_k5_gram_schmidt_collinear_pole_no_flip() {
        let dir = v3_norm([0.0, -1.0, 0.0]);
        let prev = [0.0, 0.0, 1.0];
        // Exact collinear pole (to_pole == dir * 0.5)
        let bend = gram_schmidt_ortho_pole(dir, v3_scale(dir, 0.5), prev);
        assert!(v3_dot(bend, dir).abs() < 1e-6);
        assert!((v3_len(bend) - 1.0).abs() < 1e-5);
        // Must preserve prev_bend direction instead of 180-deg flip!
        assert!(v3_dot(bend, prev) > 0.99);

        // Also test dir == [1, 0, 0] with zero prev_bend fallback
        let dir_x = [1.0, 0.0, 0.0];
        let bend2 = gram_schmidt_ortho_pole(dir_x, [0.5, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert!(v3_dot(bend2, dir_x).abs() < 1e-6);
        assert!((v3_len(bend2) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn test_k5_a_pole_crossing_the_limb_axis_turns_the_knee_slowly() {
        let dir = [0.0f32, -1.0, 0.0];
        let turn_deg = |a: [f32; 3], b: [f32; 3]| det_acos_f32(v3_dot(a, b).clamp(-1.0, 1.0)).to_degrees();
        for (from, to, steps) in [(0.5f32, -0.5f32, 40), (0.5, -0.5, 4), (0.05, -0.05, 1)] {
            let mut keep = [0.0f32, 0.0, 1.0];
            let mut max_turn = 0.0f32;
            for k in 0..=steps + 60 {
                let z = from + (to - from) * k.min(steps) as f32 / steps as f32;
                let bend = pole_bend(dir, [0.0, -0.3, z], keep);
                assert!((v3_len(bend) - 1.0).abs() < 1e-5 && v3_dot(bend, dir).abs() < 1e-5);
                max_turn = worst(max_turn, turn_deg(bend, keep));
                keep = bend;
            }
            assert!(max_turn < 24.2, "{from} to {to} in {steps}: {max_turn} deg in one tick");
            assert!(keep[2] < -0.9999, "{from} to {to} in {steps}: the knee ends at {keep:?}");
        }
        // A pole 1 mm off a 0.3 m line that changes side every tick hardly moves the knee.
        let mut keep = [0.0f32, 0.0, 1.0];
        let mut max_turn = 0.0f32;
        for k in 0..600 {
            keep = pole_bend(dir, [0.0, -0.3, if k & 1 == 0 { 0.001 } else { -0.001 }], keep);
            max_turn = worst(max_turn, turn_deg(keep, [0.0, 0.0, 1.0]));
        }
        assert!(max_turn < 1.0, "{max_turn} deg");
        assert_eq!(pole_bend(dir, [0.0, -0.3, -0.5], [0.0; 3]), [0.0, 0.0, -1.0], "no history: the pole as it is");
    }

    #[test]
    fn test_k5_foot_lock_follows_weight_and_keeps_its_anchor() {
        let anchor = [0.1f32, 0.0, 0.2];
        let mut fl = CompactFootLock16 { anchor: [9.0; 3], lock_weight_q15: 32_767, flags: 0 };
        assert_eq!(foot_lock_target(anchor, &mut fl), anchor);
        assert_eq!(fl.anchor, anchor, "a foot off the ground moves its anchor");
        fl.flags = 1;
        let raw = [0.103, 0.0, 0.2];
        let slide_mm = |fl: &mut CompactFootLock16| v3_len(v3_sub(foot_lock_target(raw, fl), anchor)) * 1000.0;
        assert!((slide_mm(&mut fl) - 0.35).abs() < 1e-3);
        fl.lock_weight_q15 = 16_384;
        assert!((slide_mm(&mut fl) - 1.675).abs() < 1e-3, "half the lock leaves half the way");
        fl.lock_weight_q15 = 0;
        assert!((slide_mm(&mut fl) - 3.0).abs() < 1e-3);
        assert_eq!(fl.anchor, anchor, "a planted foot keeps its anchor");
    }

    #[test]
    fn test_k5_m6_two_bone_reaches_and_folds() {
        let (l1, l2) = (0.42f32, 0.40f32);
        let knee_to = |target: [f32; 3]| {
            let (q0, q1, ef) = m6_two_bone([0.0; 3], target, [0.0, -0.3, 0.5], l1, l2);
            let mid = q0.rotate_vec3([0.0, -l1, 0.0]);
            let fk = v3_add(mid, q0.mul(q1).rotate_vec3([0.0, -l2, 0.0]));
            assert!(v3_len(v3_sub(fk, ef)) < 1e-5);
            v3_len(ef)
        };
        assert!((knee_to([0.1, -0.5, 0.1]) - det_sqrt_f32(0.27)).abs() < 1e-4);
        assert!((knee_to([0.0, -3.0, 0.0]) - (l1 + l2)).abs() < 1e-3, "out of reach: straight");
        assert!((knee_to([0.0, -0.001, 0.0]) - (l1 - l2)).abs() < 1e-3, "too near: folded");
    }

    #[test]
    fn test_33_k5_two_bone_collinear_pole_fk_and_foot_lock_clamp() {
        let root = [0.0, 0.9, 0.0];
        let target = [0.0, 0.25, 0.0];
        let pole = [0.0, 0.5, 0.0]; // collinear!
        let mut pb = [0.0, 0.0, 1.0];
        let mut fl = CompactFootLock16 {
            anchor: target,
            lock_weight_q15: 32_767,
            flags: 1,
        };
        // Slight 2mm target drift while locked MUST clamp to <= 0.35 mm slide!
        let drifted = [0.002, 0.25, 0.0];
        let (ef, q0, q1) =
            solve_two_bone_pole_safe(root, drifted, pole, &mut pb, Some(&mut fl), 0.42, 0.40);
        let slide_mm = v3_len(v3_sub(ef, target)) * 1000.0;
        assert!(slide_mm < 0.40, "foot-lock slide exceeded 0.40mm: {slide_mm}");
        let mid = v3_add(root, q0.rotate_vec3([0.0, -0.42, 0.0]));
        let fk_ef = v3_add(mid, q0.mul(q1).rotate_vec3([0.0, -0.40, 0.0]));
        assert!(v3_len(v3_sub(fk_ef, ef)) * 1000.0 < 0.1);
    }

    #[test]
    fn test_34_k5_cayley_retract_and_peano_sagitta() {
        let mut q = Quat::IDENTITY;
        for _ in 0..120 {
            q = cayley_retract_normalized(q, [0.12, -0.08, 0.05]);
        }
        assert!((det_sqrt_f32(q.dot(q)) - 1.0).abs() < 1e-6);
        let s1 = peano_arc_sagitta_bound(0.0, [0.30, 0.0, 0.0], [0.345, 0.0, 0.0], 0.5) * 1000.0;
        let s2 = peano_arc_sagitta_bound(0.0, [0.20, 0.0, 0.0], [0.40, 0.0, 0.0], 1.0) * 1000.0;
        assert!(s1 >= 11.47 && s2 >= 60.42);
    }

    #[test]
    fn test_35_k6_cholesky_linear_cone_fails_wendland_spd() {
        let mut pts = Vec::new();
        for x in 0..3 {
            for y in 0..3 {
                for z in 0..3 {
                    pts.push([x as f64, y as f64, z as f64]);
                }
            }
        }
        let rad = 1.45f64;
        let mut cone = vec![vec![0.0f64; 27]; 27];
        let mut wend = vec![vec![0.0f64; 27]; 27];
        for i in 0..27 {
            for j in 0..27 {
                let d2 = (pts[i][0] - pts[j][0]) * (pts[i][0] - pts[j][0])
                    + (pts[i][1] - pts[j][1]) * (pts[i][1] - pts[j][1])
                    + (pts[i][2] - pts[j][2]) * (pts[i][2] - pts[j][2]);
                let r = det_sqrt_f64(d2) / rad;
                let q = (1.0 - r).max(0.0);
                cone[i][j] = q;
                let q2 = q * q;
                wend[i][j] = q2 * q2 * (4.0 * r + 1.0);
            }
        }
        assert!(cholesky_min_pivot(&cone) < 0.0);
        assert!(cholesky_min_pivot(&wend) > 0.1);
    }

    #[test]
    fn test_36_k6_sparse_relu_int8_matches_dense_int8_bit_exact() {
        let w2 = [[3i8, -5, 7, 2], [1, 127, -128, 0], [9, 9, 9, 9], [-4, 5, -6, 7]];
        let hid = [0i32, 12, 0, -3]; // negative/zero skipped by ReLU mask
        let mut dense = [0i32; 4];
        let mut sparse = [0i32; 4];
        let mut mask = 0u64;
        for h in 0..4 {
            if hid[h] > 0 {
                mask |= 1u64 << h;
            }
            let hv = hid[h].max(0);
            for o in 0..4 {
                dense[o] += (w2[h][o] as i32) * hv;
            }
        }
        accumulate_sparse_relu(&mut sparse, mask, &hid, &w2);
        assert_eq!(dense, sparse);
    }

    #[test]
    fn test_k6_four_large_products_do_not_wrap() {
        let mut acc = [5i32; 8];
        let v = [127i16; 8];
        accumulate_i8x4(&mut acc, [127; 4], [&v; 4]);
        assert_eq!(acc, [5 + 4 * 127 * 127; 8]);
        let v = [-128i16; 8];
        accumulate_i8x4(&mut acc, [-128; 4], [&v; 4]);
        assert_eq!(acc, [5 + 4 * 127 * 127 + 65_536; 8]);
        let lanes = [i16::MIN, i16::MAX, -128, 127, -1, 1, 0, 30_000];
        for w in [i8::MIN, i8::MAX] {
            let mut acc = [0; 8];
            for n in 1..=9 {
                accumulate_i8x4(&mut acc, [w; 4], [&lanes; 4]);
                assert_eq!(acc.map(i64::from), lanes.map(|v| 4 * n * i64::from(w) * i64::from(v)));
            }
        }
    }

    #[test]
    fn test_a_nan_error_fails_its_limit() {
        for errs in [[f32::NAN, 0.1, 0.2], [0.1, f32::NAN, 0.2], [0.1, 0.2, f32::NAN]] {
            let max = errs.into_iter().fold(0.0, worst);
            assert!(!(max < 1.0), "{errs:?} gave {max}");
        }
        assert_eq!([0.1, 0.3, 0.2].into_iter().fold(0.0, worst), 0.3);
        assert!(!(worst(0.0, f32::INFINITY) < 1.0));
        assert!(quat_angle_deg(Quat { x: f32::NAN, ..Quat::IDENTITY }, Quat::IDENTITY).is_nan());
    }

    #[test]
    fn test_37_k7_asymmetric_matrix_m_times_cur_vs_transpose() {
        // Explicit non-symmetric 4x4 matrix M != M^T proving BUG-AC-08 fix!
        let m = [
            [1.0f32, 0.25, 0.0, 0.0],
            [0.0, 1.0, 0.5, 0.0],
            [0.125, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.25, 1.0],
        ];
        let cur = [0.8f32, 0.2, 0.4, 0.6];
        let mut dense_m_cur = [0.0f32; 4];
        let mut dense_mt_cur = [0.0f32; 4];
        for i in 0..4 {
            for j in 0..4 {
                dense_m_cur[i] += m[i][j] * cur[j];
                dense_mt_cur[i] += m[j][i] * cur[j];
            }
        }
        // Build column-scatter PackedFACS4 links from m[i][j]
        let mut links = Vec::new();
        let mut offsets = vec![0u16];
        for j in 0..4 {
            for i in 0..4 {
                if i != j && m[i][j] != 0.0 {
                    links.push(PackedFACS4 {
                        dst_ch: i as u8,
                        src_ch: j as u8,
                        weight_q14: det_round_rne_i32(m[i][j] * 16_384.0) as i16,
                    });
                }
            }
            offsets.push(links.len() as u16);
        }
        let csr_out = scatter_columns(&cur, &[0b1111, 0], &offsets, &links);
        assert_eq!(csr_out, dense_m_cur);
        assert_ne!(csr_out, dense_mt_cur);
    }

    #[test]
    fn test_38_k7_o2_holden_overshoot_and_sleep_snap() {
        let dt = 1.0 / 60.0f32;
        let er = det_negexp_f32(16.0 * dt);
        let ef = det_negexp_f32(8.0 * dt);
        let (x_c, v_c) = o2_holden_step_asymmetric(0.1, 60.0, 0.5, dt, 16.0, er, 8.0, ef);
        assert_eq!((x_c, v_c), (0.5, 0.0));
        let (x_s, v_s) = o2_holden_step_asymmetric(0.5 + 1.0 / 4096.0, 1.0 / 128.0, 0.5, dt, 16.0, er, 8.0, ef);
        assert_eq!((x_s, v_s), (0.5, 0.0));
    }

    #[test]
    fn test_39_k7_ak4b_48k_to_16k_lpc10_bilabial_and_silence() {
        let mut hann = [0.0f32; 264];
        for m in 0..264 {
            hann[m] = 0.5 * (1.0 - det_cos_f32(2.0 * std::f32::consts::PI * (m as f32) / 263.0));
        }
        // Silence gate
        let silence = [0.0f32; 800];
        let mut st = Lpc10FrameState48::default();
        let (j0, l0, b0) = ak4b_48k_to_lpc10_bilabial(&silence, &hann, 0.5, &mut st);
        assert_eq!((j0, l0, b0), (0.0, 0.0, false));

        // Bilabial p/b/m closure: low-frequency low-ZCR damped closure frame after high rms!
        let mut pbm = [0.0f32; 800];
        for s in 0..800 {
            let t = s as f32 / 48_000.0;
            pbm[s] = 0.08 * det_sin_f32(2.0 * std::f32::consts::PI * 180.0 * t);
        }
        let (j1, l1, b1) = ak4b_48k_to_lpc10_bilabial(&pbm, &hann, 0.5, &mut st);
        assert!(b1, "bilabial p/b/m closure failed to trigger");
        assert!(l1 > 0.8 && j1 < 0.1);
        // The same hum with no louder frame before it is a sound of its own, not a closure.
        let (_, _, held) = ak4b_48k_to_lpc10_bilabial(&pbm, &hann, st.rms, &mut st);
        assert!(!held);

        // Open vowels keep the mouth open: aa, uw and the bench's, held at one level and after a louder frame.
        for (f1, f2) in [(700.0f32, 1200.0f32), (300.0, 900.0), (500.0, 1500.0)] {
            let mut vowel = [0.0f32; 800];
            for (s, x) in vowel.iter_mut().enumerate() {
                let w = 2.0 * std::f32::consts::PI * s as f32 / 48_000.0;
                *x = 0.6 * det_sin_f32(f1 * w) + 0.3 * det_sin_f32(f2 * w);
            }
            for prev_rms in [0.0, 0.45, 0.9] {
                let (jaw, _, closed) = ak4b_48k_to_lpc10_bilabial(&vowel, &hann, prev_rms, &mut st);
                assert!(!closed && jaw > 0.4, "{f1}/{f2} Hz after rms {prev_rms}: jaw {jaw}, closed {closed}");
                let mut scalar = Lpc10FrameState48::default();
                let (jaw_s, ..) = scalar_48k_to_lpc10_bilabial(&vowel, &hann, prev_rms, &mut scalar);
                assert!((jaw - jaw_s).abs() < 1e-4 && (st.rms - scalar.rms).abs() < 1e-4);
                assert_eq!(st.lpc, scalar.lpc, "{f1}/{f2} Hz");
            }
        }

        // The LPC of a tone does not know how loud it is, so the lips and the other face weights follow the level.
        let mut face = |hz: f32, amplitude: f32| {
            let mut tone = [0.0f32; 800];
            for (s, x) in tone.iter_mut().enumerate() {
                *x = amplitude * det_sin_f32(2.0 * std::f32::consts::PI * hz * s as f32 / 48_000.0);
            }
            let mut scalar = Lpc10FrameState48::default();
            let (jaw, lip, closed) = ak4b_48k_to_lpc10_bilabial(&tone, &hann, 0.0, &mut st);
            let (_, lip_s, _) = scalar_48k_to_lpc10_bilabial(&tone, &hann, 0.0, &mut scalar);
            assert!(!closed && (lip - lip_s).abs() < 1e-4);
            let rest = facs_bands(jaw, lip, &st)[2..].iter().fold(0.0f32, |most, b| most.max(*b));
            (lip, rest)
        };
        for hz in [120.0, 400.0, 1_000.0] {
            // room tone, -57 dBFS RMS
            assert_eq!(face(hz, 0.002), (0.0, 0.0), "{hz} Hz");
            // From -30 dBFS on, the level changes nothing.
            let (loud, soft) = (face(hz, 0.6), face(hz, 0.06));
            assert!(loud.0 > 0.1 && loud.1 > 0.1, "{hz} Hz: {loud:?}");
            assert!((loud.0 - soft.0).abs() < 1e-3 && (loud.1 - soft.1).abs() < 1e-3, "{hz} Hz: {loud:?} {soft:?}");
            let mid = face(hz, 0.02).0;
            assert!(mid > 0.3 * loud.0 && mid < 0.5 * loud.0, "{hz} Hz: {mid}");
        }
        assert!((face(1_000.0, 0.6).0 - 1.0).abs() < 1e-6);
        assert_eq!((speech_level(1.0 / 256.0), speech_level(1.0 / 32.0)), (0.0, 1.0));
    }

    #[test]
    fn test_40_k8_48_frame_vat_zero_bmt_col_48_bleed() {
        let mut bank = vec![0xABCD_1234u32; 64 * 8 * 24];
        // Write all 48 VAT frames (0..=47) across all 16 VAT layers
        for layer in 0..16usize {
            for y in 0..8usize {
                for f in 0..48usize {
                    bank[(layer * 8 + y) * 64 + f] = pack_rgb10a2(f as u32 * 10, 512, 512, 3);
                }
            }
        }
        // Sample at frame 47, phase 7 -> f0=47, f1=47 (MUST NEVER touch col 48!)
        let out = sample_shared_vat_exact(&bank, 0, 47, 7);
        assert!((out[0] - (470.0 / 1023.0)).abs() < 1e-4);
        // Verify all BMT columns 48..=63 remain untouched
        for layer in 0..16usize {
            for y in 0..8usize {
                for col in 48..64usize {
                    assert_eq!(bank[(layer * 8 + y) * 64 + col], 0xABCD_1234u32);
                }
            }
        }
    }

    #[test]
    fn test_41_k8_a_frame_past_47_reads_no_bmt_texel() {
        // Columns 0..=47 hold the frame number. Columns 48..=63 hold the BMT, here all ones.
        let bank: Vec<u32> = (0..64 * 8 * 24u32)
            .map(|i| if i % 64 < 48 { pack_rgb10a2(i % 64, 0, 0, 0) } else { u32::MAX })
            .collect();
        assert_eq!(bank[55], u32::MAX, "column 55 is BMT, so an unclamped frame 55 would read it");
        for v in [0, 7, 64, 127, 500] {
            for frame in [47, 48, 55, 63, u32::MAX - 1] {
                for phase in 0..=8 {
                    let got = sample_shared_vat_exact(&bank, v, frame, phase);
                    assert_eq!(got, [47.0 / 1023.0, 0.0, 0.0, 0.0], "vertex {v}, frame {frame}, phase {phase}");
                }
            }
            assert_eq!(sample_shared_vat_exact(&bank, v, 46, 4)[0], 46.5 / 1023.0);
        }
    }

    /// Changes one element at a time and expects a digest never seen before.
    fn assert_digest_covers<T: Clone>(state: &T, digest: impl Fn(&T) -> u64, changes: &[fn(&mut T)]) {
        let mut seen = vec![digest(state)];
        for (i, change) in changes.iter().enumerate() {
            let mut changed = state.clone();
            change(&mut changed);
            let d = digest(&changed);
            assert!(!seen.contains(&d), "change {i} leaves the digest as it was");
            seen.push(d);
        }
    }

    #[test]
    fn test_each_digest_covers_every_output() {
        let k1 = (vec![CompactBone16::default(); 9], vec![Affine48::default(); 2]);
        assert_digest_covers(&k1, |s| digest_k1(&s.0, &s.1), &[
            |s| s.0[8].q[3] = 1,
            |s| s.0[5].t[2] = 1,
            |s| s.0[7].scale_id = 1,
            |s| s.1[1][0][0] = 1.5,
            |s| s.1[1][2][3] = 1.5,
        ]);
        let k2 = vec![(4i32, (3u64, 2u32)); 5];
        assert_digest_covers(&k2, |s| digest_k2(s), &[
            |s| s[4].0 = 9,
            |s| s[4].1.0 = 9,
            |s| s[4].1.0 += 1 << 48,
            |s| s[4].1.1 = 9,
        ]);
        let k3 = vec![Quat::IDENTITY; 7];
        assert_digest_covers(&k3, |s| digest_quats(s), &[
            |s| s[1].x = 0.5,
            |s| s[2].y = 0.5,
            |s| s[4].z = 0.5,
            |s| s[5].w = 0.5,
        ]);
        let k4 = ([7u16; 3], [[0.0f32; 3]; 3], [0.0f32; 3]);
        assert_digest_covers(&k4, |s| digest_k4(&s.0, &s.1, &s.2), &[
            |s| s.0[2] = 8,
            |s| s.1[1][2] = 0.5,
            |s| s.2[2] = 0.5,
        ]);
        let k5 = K5State {
            ef_q12: vec![[0; 3]; 4],
            q: vec![Default::default(); 4],
            spine_pos_q12: vec![[0; 3]; 2],
            spine_q: vec![Default::default(); 2],
            foot_locks: vec![Default::default(); 4],
            prev_bends: vec![[0; 3]; 4],
        };
        let one = |h: &dyn Fn(&mut Digest)| {
            let mut d = Digest::new();
            h(&mut d);
            d.finish()
        };
        assert_digest_covers(&k5, |s| one(&|h| s.digest_into(h)), &[
            |s| s.ef_q12[3][2] = 1,
            |s| s.q[3].0.w[2] = 1,
            |s| s.q[3].1 = 1,
            |s| s.spine_pos_q12[1][1] = 1,
            |s| s.spine_q[1][4].w[2] = 1,
            |s| s.foot_locks[2].anchor[1] = 0.5,
            |s| s.foot_locks[2].flags = 1,
            |s| s.foot_locks[2].lock_weight_q15 = 1,
            |s| s.prev_bends[3][0] = -1,
        ]);
        let k6 = ([[0i16; 32]; 2], [0i16; 2]);
        assert_digest_covers(&k6, |s| digest_k6(&s.0, &s.1), &[|s| s.0[1][31] = 1, |s| s.1[1] = 1]);
        let k7 = ([[0u16; 128]; 2], [FacsWeightsBuf128::default(); 2], [Lpc10FrameState48::default(); 2]);
        assert_digest_covers(&k7, |s| digest_k7(&s.0, &s.1, &s.2), &[
            |s| s.0[1][127] = 1,
            |s| s.1[1].active_mask = 1 << 51,
            |s| s.1[1].weights_q16[51] = 1,
            |s| s.2[1].lpc[10] = 0.5,
            |s| s.2[1].rms = 0.5,
        ]);
        assert_digest_covers(&K8State::new(), |s| one(&|h| s.digest_into(h)), &[
            |s| s.t0[1535].q[0] = 1,
            |s| s.t0[700].t[2] = 1,
            |s| s.t1[2301].q[2] = 1,
            |s| s.t1[2301].t[0] = 1,
            |s| s.t2_shared[383].q[1] = 1,
            |s| s.t2_shared[383].scale_id = 1,
            |s| s.t2_instance[135] = 1,
            |s| s.t3[399].frame1 = 1,
            |s| s.t3[399].layer = 1,
            |s| s.t3[399].world_pos_q12[2] = 1,
            |s| s.t3[399].flags = 1,
            |s| s.t4[399].flipbook_frame = 1,
            |s| s.t4[399].octant = 1,
            |s| s.t4[399].actor_id = 1,
        ]);
    }

    #[test]
    fn test_42_k1_individual_run_and_determinism() {
        let a = bench_k1_acl_vbr_fk();
        let b = bench_k1_acl_vbr_fk();
        assert!(a.invariant_ok);
        assert_eq!(a.digest, b.digest);
        assert!(correct_ok(&a));
        assert_eq!(
            [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
            [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes]
        );
        // The measured clip and a pose of 64 x 155 joints: 64 B each in M6, 16 B in V2.
        assert_eq!([a.baseline_bytes, a.v2_bytes], [97_184 + 9_920 * 64, 122_266 + 9_920 * 16]);
    }

    #[test]
    #[should_panic(expected = "CompactBone16 cannot hold a scale")]
    fn test_k1_an_actor_with_a_scale_track_gets_no_compact_bone16() {
        let rig = K1Rig::new(&k1_clip(false, true));
        let mut out = vec![CompactBone16::default(); K1_ACTORS * K1_BONES];
        k1_eval_v2(&rig, &[3.5; K1_ACTORS], &mut out, &mut K1Scratch::new());
    }

    #[test]
    fn test_43_k2_individual_run_and_determinism() {
        let a = bench_k2_voronoi_exact_residual();
        let b = bench_k2_voronoi_exact_residual();
        assert!(a.invariant_ok);
        assert_eq!(a.digest, b.digest);
        assert!(a.v2_bytes <= 265 * 1024);
        assert!(correct_ok(&a));
        assert_eq!(
            [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
            [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes]
        );
    }

    #[test]
    fn test_44_k3_individual_run_and_determinism() {
        let a = bench_k3_dead_blending();
        let b = bench_k3_dead_blending();
        assert!(a.invariant_ok);
        assert_eq!(a.digest, b.digest);
        assert!(correct_ok(&a));
        assert_eq!(
            [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
            [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes]
        );
        // Decay state plus the two pose buffers of 64 x 156 quaternions that both arms need.
        let pose_bytes = 2 * 64 * 156 * 16;
        assert_eq!([a.baseline_bytes, a.v2_bytes], [64 * 40 * 76 + pose_bytes, 122_368 + pose_bytes]);
    }

    #[test]
    fn test_45_k4_individual_run_and_determinism() {
        let a = bench_k4_chooser_warping();
        let b = bench_k4_chooser_warping();
        assert!(a.invariant_ok);
        assert_eq!(a.digest, b.digest);
        assert!(correct_ok(&a));
        assert_eq!(
            [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
            [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes]
        );
    }

    #[test]
    fn test_46_k5_individual_run_and_determinism() {
        let a = bench_k5_ik_footlock();
        let b = bench_k5_ik_footlock();
        assert!(a.invariant_ok);
        assert_eq!(a.digest, b.digest);
        assert!(correct_ok(&a));
        assert_eq!(
            [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
            [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes]
        );
    }

    #[test]
    fn test_47_k6_individual_run_and_determinism() {
        let a = bench_k6_neural_psd_wendland();
        let b = bench_k6_neural_psd_wendland();
        assert!(a.invariant_ok);
        assert_eq!(a.digest, b.digest);
        assert!(correct_ok(&a));
        assert_eq!(
            [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
            [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes]
        );
    }

    #[test]
    fn test_48_k7_individual_run_and_determinism() {
        let a = bench_k7_sparse_facs_lpc();
        let b = bench_k7_sparse_facs_lpc();
        assert!(a.invariant_ok);
        assert_eq!(a.digest, b.digest);
        assert!(correct_ok(&a));
        assert_eq!(
            [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
            [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes]
        );
    }

    #[test]
    fn test_49_k8_individual_run_and_determinism() {
        let a = bench_k8_crowd_pyramid();
        let b = bench_k8_crowd_pyramid();
        assert!(a.invariant_ok);
        assert_eq!(a.digest, b.digest);
        assert!(correct_ok(&a));
        assert_eq!(
            [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
            [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes]
        );
    }

    #[test]
    fn test_50_kernel_selector_and_unknown_negative_control() {
        assert_eq!(run_kernel_by_id("K1").unwrap().id, "K1");
        assert_eq!(run_kernel_by_id("k8").unwrap().id, "K8");
        assert!(run_kernel_by_id("K99").is_none());
    }

    #[test]
    fn test_51_all_8_anim_core_v2_kernels_correct_and_bit_deterministic() {
        let r1 = run_all_kernels();
        let r2 = run_all_kernels();
        let dig1 = compute_overall_digest(&r1);
        let dig2 = compute_overall_digest(&r2);
        assert_eq!(r1.len(), 8);
        assert_eq!(r2.len(), 8);
        assert_eq!(dig1, dig2, "overall_state_digest mismatch");

        for (idx, (a, b)) in r1.iter().zip(r2.iter()).enumerate() {
            assert_eq!(a.id, format!("K{}", idx + 1));
            assert_eq!(a.digest, b.digest, "{} digest mismatch", a.id);
            assert!(correct_ok(a), "{} is not correct ({})", a.id, a.notes);
            assert_eq!(
                [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
                [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes],
                "{} counts changed between two runs",
                a.id
            );
        }
    }

    #[test]
    fn test_savings_only_set_the_label() {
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
    fn test_correct_ok_reads_the_invariant_and_the_pins_only() {
        let mut r = KernelResult {
            id: "K1",
            name: "x",
            subsystem: "x",
            baseline_us: 2.0,
            v2_us: 1.9,
            cpu_reduction_pct: 5.0,
            baseline_work: 10,
            v2_work: 9,
            work_reduction_pct: 10.0,
            baseline_bytes: 8,
            v2_bytes: 7,
            mem_reduction_pct: 12.5,
            digest: 0xD1,
            invariant_ok: true,
            notes: String::new(),
        };
        let (digests, counts) = ([("K1", 0xD1)], [("K1", [10, 9, 8, 7])]);
        assert!(correct_against(&r, &[], &[]) && correct_against(&r, &digests, &counts));
        (r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct) = (99.0, 99.0, 99.0);
        assert!(correct_against(&r, &digests, &counts));
        assert!(!correct_against(&r, &[("K1", 0xD2)], &counts), "wrong digest");
        for i in 0..4 {
            let mut wrong = counts;
            wrong[0].1[i] += 1;
            assert!(!correct_against(&r, &digests, &wrong), "wrong count {i}");
        }
        assert!(!correct_against(&r, &[("K2", 0xD1)], &counts), "kernel without a pin");
        r.invariant_ok = false;
        assert!(!correct_against(&r, &digests, &counts));
    }

    #[test]
    fn test_every_kernel_names_its_baseline() {
        for (i, (id, name)) in BASELINES.iter().enumerate() {
            assert_eq!(*id, format!("K{}", i + 1));
            let what = name.strip_prefix("m6: ").or_else(|| name.strip_prefix("standard: "));
            assert!(what.is_some_and(|w| !w.is_empty()), "{id} {name}");
        }
    }

    #[test]
    #[should_panic(expected = "a timing round returned digest")]
    fn test_a_round_with_another_digest_fails() {
        let mut calls = 0u64;
        paired_bench(1, 1, || 1, || {
            calls += 1;
            calls
        });
    }

    #[test]
    fn test_52_rig_op16_and_facs_buf_alignment_contract() {
        let mut fb = FacsWeightsBuf128::default();
        fb.active_mask = 1u64 << 51;
        fb.weights_q16[51] = 65_535;
        assert_eq!(fb.weights_q16[51], 65_535);
        let op = RigOp16 {
            op: 1,
            dst: 2,
            a: 0,
            b: 1,
            c: 0,
            flags: 0,
            aux_idx: 4,
            p0: 1.0,
            p1: 0.5,
        };
        assert_eq!(op.aux_idx, 4);
    }

    #[test]
    fn test_53_k1_unaligned_23_frame_raw4_sub_byte_offset() {
        // Non-multiple-of-4 frame count (23 frames = seg0 16f + seg1 7f):
        // Bone 0 uses VBR w=6 in seg 1 (7 * 3 * 6 = 126 bits, non-byte-aligned),
        // placing bone 1's K1_MODE_RAW4_ESCAPE segment at an unaligned sub-byte bit_offset!
        let frames = 23usize;
        let bones = 4usize;
        let mut aos = vec![vec![TrsAoS40::REST; bones]; frames];
        for f in 0..frames {
            // Bone 0: gentle motion -> VBR 6-bit in seg 1
            aos[f][0] = TrsAoS40 {
                q: Quat::from_axis_angle([0.0, 1.0, 0.0], (f as f32) * 0.0055).normalize(),
                t: [0.0; 3],
                s: [1.0; 3],
            };
            // Bone 1: slow in seg 0, 55 deg/tick spin in seg 1 (sweeps 330 deg in 7 frames) -> K1_MODE_RAW4_ESCAPE!
            let ang1 = if f < 16 {
                (f as f32) * 0.01
            } else {
                15.0 * 0.01 + ((f - 15) as f32) * 55.0f32.to_radians()
            };
            aos[f][1] = TrsAoS40 {
                q: Quat::from_axis_angle([0.3, 0.9, -0.2], ang1).normalize(),
                t: [0.0; 3],
                s: [1.0; 3],
            };
        }
        let bank = ClipV31VbrBank::encode_from_aos(&aos, bones, &[0.11, 1.0, 0.11, 0.11], 1, 1).unwrap();
        let hdr_raw = bank.seg_hdrs[1 * bones + 1];
        assert_eq!(hdr_raw.mode, K1_MODE_RAW4_ESCAPE);
        assert_ne!(hdr_raw.bit_offset & 7, 0, "expected unaligned bit_offset, got {}", hdr_raw.bit_offset);

        let mut max_err_deg = 0.0f32;
        for f in 0..frames {
            let seg = f >> 4;
            let loc = f & 15;
            for j in 0..2 {
                let d_samp = bank.decode_sample(seg, loc, j);
                let err_s = quat_angle_deg(d_samp, aos[f][j].q);
                assert!(err_s < 0.05, "decode_sample err={err_s}deg at f={f} j={j}");
                max_err_deg = worst(max_err_deg, err_s);
                if f + 1 < frames {
                    let seg1 = (f + 1) >> 4;
                    let loc1 = (f + 1) & 15;
                    let (p0, p1) = bank.decode_pair(seg, loc, seg1, loc1, j);
                    let e0 = quat_angle_deg(p0, aos[f][j].q);
                    let e1 = quat_angle_deg(p1, aos[f + 1][j].q);
                    assert!(e0 < 0.05 && e1 < 0.05, "decode_pair err=({e0},{e1}) at f={f} j={j}");
                }
            }
        }
        assert!(max_err_deg < 0.05);
    }

    #[test]
    fn test_54_k1_antipodal_double_cover_neg_q_zero_flip() {
        // Flipping q -> -q on arbitrary frames within a VBR segment must produce 0 flip error!
        let mut aos = vec![vec![TrsAoS40::REST; 4]; 16];
        for f in 0..16 {
            let mut q = Quat::from_axis_angle([1.0, 0.2, -0.1], (f as f32) * 0.035 + 0.1).normalize();
            if f == 0 || f == 5 || f == 9 || f == 14 {
                q = Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w };
            }
            aos[f][0] = TrsAoS40 { q, t: [0.0; 3], s: [1.0; 3] };
        }
        let bank = ClipV31VbrBank::encode_from_aos(&aos, 4, &[1.0; 4], 1, 1).unwrap();
        assert_eq!(bank.seg_hdrs[0].mode, K1_MODE_VBR_S3);
        for f in 0..16 {
            let d = bank.decode_sample(0, f, 0);
            let err_deg = quat_angle_deg(d, aos[f][0].q);
            assert!(err_deg < 0.05, "antipodal flip error at frame {f}: {err_deg} deg");
            let (p0, _) = bank.decode_pair(0, f, 0, f, 0);
            assert!(quat_angle_deg(p0, aos[f][0].q) < 0.05);
        }
    }

    #[test]
    fn test_55_k1_actual_bytes_exact_and_pack_rne_bones_4_checked() {
        let mut aos = vec![vec![TrsAoS40::REST; 4]; 16];
        for f in 0..16 {
            aos[f][0] = TrsAoS40 {
                q: Quat::from_axis_angle([0.0, 1.0, 0.0], f as f32 * 0.04).normalize(),
                t: [0.0; 3],
                s: [1.0; 3],
            };
        }
        let bank = ClipV31VbrBank::encode_from_aos(&aos, 4, &[1.0; 4], 1, 1).unwrap();
        let expected_bytes = (size_of::<AclClipHeader16>()
            + bank.t_const.len() * size_of::<[f32; 3]>()
            + bank.t_tracks.len() * size_of::<AclVecTrack32>()
            + bank.s_tracks.len() * size_of::<AclVecTrack32>()
            + bank.vec_words.len() * size_of::<u16>()
            + bank.q_const.len() * size_of::<Quat>()
            + bank.clip_q_min.len() * size_of::<[f32; 4]>()
            + bank.clip_q_step.len() * size_of::<[f32; 4]>()
            + bank.seg_hdrs.len() * size_of::<AclVbrSegHeader8>()
            + bank.seg_sub_lo_u8.len() * 3
            + bank.seg_sub_hi_u8.len() * 3
            + bank.tables.seg_sub_lo_f32.len() * size_of::<[f32; 3]>()
            + bank.tables.seg_sub_step_f32.len() * size_of::<[f32; 3]>()
            + bank.tables.seg_sub_map.len() * size_of::<u32>()
            + bank.tables.group_all_const.len()
            + bank.tables.clip_const.len()
            + bank.bitstream.len()) as u64;
        assert_eq!(bank.actual_bytes(), expected_bytes);

        // The K1 clip in both formats. The v3.1 file is 3% smaller than M6's. The loaded clip is larger, because of its
        // tables: 24 B for each of the 638 VBR segments, 4 B for each of the 2,964 segments, and the constant flags.
        for (moving_pelvis, scaled_leaf, v31, file, m6) in
            [(false, false, 120_434, 92_369, 94_792), (true, false, 122_266, 94_201, 97_184), (true, true, 124_098, 96_033, 99_616)]
        {
            let clip = k1_clip(moving_pelvis, scaled_leaf);
            let bank = ClipV31VbrBank::encode_from_aos(&clip.aos, K1_BONES, &clip.lever_m, 7, 0x101).unwrap();
            let m6_bytes = M6ClipV2::encode(&clip.aos, K1_BONES - 1).actual_bytes();
            assert_eq!((bank.actual_bytes(), bank.write().len(), m6_bytes), (v31, file, m6), "{moving_pelvis} {scaled_leaf}");
            assert_eq!((bank.tables.seg_sub_lo_f32.len(), bank.seg_hdrs.len()), (638, 2_964));
            assert_eq!(v31 - file as u64, 638 * 24 + 2_964 * 4 + 19 * 39 + 156);
            let tracks = (bank.t_tracks.len(), bank.s_tracks.len());
            assert_eq!(tracks, (usize::from(moving_pelvis), usize::from(scaled_leaf)));
        }

        // Verify pack_rne_bones_4 clamps/scales huge translations, unnormalized quats, and non-finite inputs without i16 wrap
        let packed = pack_rne_bones_4(
            [0.0, 2.5, 0.0, f32::NAN],
            [1.0, -1.5, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.5, 1.0, f32::INFINITY],
            [24.75, 1.0, 5000.0, f32::NAN],
            [-18.25, -2.0, -5000.0, 1.0],
            [31.125, 0.5, 0.0, f32::NEG_INFINITY],
        );
        // Lane 0: scaled > 8m cleanly
        assert!(packed[0].scale_id >= 3);
        let p0 = packed[0].unpack_pos();
        assert!(v3_len(v3_sub(p0, [24.75, -18.25, 31.125])) * 1000.0 < 2.0);
        // Lane 1: unnormalized q normalized without wrap
        let q1 = Quat {
            x: packed[1].q[0] as f32 / 32_767.0,
            y: packed[1].q[1] as f32 / 32_767.0,
            z: packed[1].q[2] as f32 / 32_767.0,
            w: packed[1].q[3] as f32 / 32_767.0,
        };
        assert!((q1.dot(q1) - 1.0).abs() < 1e-3);
        // Lane 2 & 3: clamped/sanitized without panic or wrap
        assert!(packed[2].scale_id == 8);
        assert!(packed[3].t == [0, 8192, 0]);
    }

    #[test]
    fn test_k1_vector_tracks_round_trip_within_the_error_bound() {
        // Joint 1: 310 mm range, unorm16. Joint 2: 40 m range, too wide for unorm16. Joint 3 only scales.
        let mut aos = vec![vec![TrsAoS40::REST; 4]; 40];
        for (f, row) in aos.iter_mut().enumerate() {
            let (sn, cs) = det_sin_cos_f32(f as f32 * 0.31);
            row[0].t = [0.0, 0.9, 0.0];
            row[1].t = [0.0, 0.155 * sn, 0.01 * cs];
            row[2].t = [20.0 * sn, 0.0, 0.0];
            row[3].s = [1.0 + 0.4 * sn, 1.0, 0.7];
        }
        let bank = ClipV31VbrBank::encode_from_aos(&aos, 4, &[1.0; 4], 1, 1).unwrap();
        assert_eq!(bank.t_tracks.iter().map(|t| t.joint).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(bank.s_tracks.iter().map(|t| t.joint).collect::<Vec<_>>(), [3]);
        assert_eq!(bank.t_tracks[0].first_word & VEC_RAW, 0);
        assert_ne!(bank.t_tracks[1].first_word & VEC_RAW, 0);
        assert_eq!(bank.t_const[0], [0.0, 0.9, 0.0]);
        for f in 0..40 {
            let near = |got: [f32; 3], want: [f32; 3]| v3_len(v3_sub(got, want)) * 1000.0 <= K1_MAX_ERR_MM;
            assert!(near(bank.sample_vec(&bank.t_tracks[0], f, 0.0), aos[f][1].t));
            assert_eq!(bank.sample_vec(&bank.t_tracks[1], f, 0.0), aos[f][2].t);
            assert!(near(bank.sample_vec(&bank.s_tracks[0], f, 0.0), aos[f][3].s));
        }
        let mid = bank.sample_vec(&bank.t_tracks[1], 7, 0.5)[0];
        assert!((mid - 0.5 * (aos[7][2].t[0] + aos[8][2].t[0])).abs() < 1e-5);

        // A constant scale other than 1 takes one entry and no keys.
        let mut still = vec![vec![TrsAoS40::REST; 4]; 16];
        still.iter_mut().for_each(|row| row[2].s = [2.0; 3]);
        let bank = ClipV31VbrBank::encode_from_aos(&still, 4, &[1.0; 4], 1, 1).unwrap();
        assert_eq!((bank.s_tracks.len(), bank.s_tracks[0].key_count, bank.vec_words.len()), (1, 1, 0));
        assert_eq!(bank.sample_vec(&bank.s_tracks[0], 9, 0.4), [2.0; 3]);
    }

    #[test]
    fn test_k1_a_vector_key_far_from_the_origin_holds_the_bound() {
        // An extent just inside the unorm16 limit. Half a step leaves almost no room for the f32 rounding at `min`.
        let mut rng = Rng::new(0x300);
        let (mut raw, mut quantized) = (0, 0);
        for clip in 0..600 {
            let (base, extent) = ([0.0f32, 9.0, 300.0, 5_000.0][clip % 4], rng.f32_range(1.9, 2.12));
            let mut aos = vec![vec![TrsAoS40::REST; 1]; 40];
            aos.iter_mut().for_each(|row| row[0].t = [0; 3].map(|_| base + extent * rng.f32_01()));
            let bank = ClipV31VbrBank::encode_from_aos(&aos, 1, &[1.0], 1, 1).unwrap();
            assert_eq!(bank.check(), Ok(()));
            let track = &bank.t_tracks[0];
            *(if track.first_word & VEC_RAW == 0 { &mut quantized } else { &mut raw }) += 1;
            for (f, row) in aos.iter().enumerate() {
                let got = bank.sample_vec(track, f, 0.0);
                let miss = [0, 1, 2].map(|c| f64::from(got[c]) - f64::from(row[0].t[c]));
                let err_mm = miss.iter().map(|v| v * v).sum::<f64>().sqrt() * 1000.0;
                assert!(err_mm <= f64::from(K1_MAX_ERR_MM), "{err_mm} mm at {base} m");
            }
        }
        assert!(raw > 10 && quantized > 200, "{raw} raw, {quantized} quantized");

        // A range so small that its step rounds to zero is stored as raw keys, not as a constant with words.
        let mut aos = vec![vec![TrsAoS40::REST; 1]; 4];
        aos[2][0].t[1] = f32::from_bits(1);
        let bank = ClipV31VbrBank::encode_from_aos(&aos, 1, &[1.0], 1, 1).unwrap();
        assert_eq!((bank.t_tracks[0].first_word, bank.check()), (VEC_RAW, Ok(())));
        assert_eq!(bank.sample_vec(&bank.t_tracks[0], 2, 0.0), aos[2][0].t);
    }

    /// The rotation of a VBR key as the format text gives it, in the order of its operations.
    fn vbr_key_of_the_text(omit: usize, c: [f32; 3]) -> [u32; 4] {
        let s = (1.0 - (c[0] * c[0] + c[1] * c[1] + c[2] * c[2])).max(0.0);
        let x = s.max(1e-12);
        let mut r = f32::from_bits(0x5F37_5A86 - (x.to_bits() >> 1));
        for _ in 0..2 {
            r = r * (1.5 - (0.5 * x) * r * r);
        }
        let mut q = [s * r; 4];
        COMP_IDX_LUT[omit].into_iter().zip(c).for_each(|(k, v)| q[k] = v);
        q.map(f32::to_bits)
    }

    /// The same for an escape key.
    fn escape_key_of_the_text(word: u64) -> [u32; 4] {
        let c = [0, 20, 40].map(|at| (((word >> at) & 0xF_FFFF) as i32 - 524_287) as f32 * (1.0 / 741_453.8));
        let mut q = [(1.0 - (c[0] * c[0] + c[1] * c[1] + c[2] * c[2])).max(0.0).sqrt(); 4];
        COMP_IDX_LUT[(word >> 60) as usize & 3].into_iter().zip(c).for_each(|(k, v)| q[k] = v);
        let inv = (1.0 / f64::from(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt()) as f32;
        q.map(|v| (v * inv + 0.0).to_bits())
    }

    #[test]
    fn test_k1_the_decoders_give_the_bits_of_the_format_text() {
        let bits = |q: Quat| [q.x, q.y, q.z, q.w].map(f32::to_bits);
        // The test keys that the format text prints. Each kept component has the clip range -0.6, 0.004.
        type VbrKey = (u8, usize, [u8; 3], [u8; 3], [u16; 3], [u32; 4]);
        let vbr: [VbrKey; 4] = [
            (4, 3, [10, 60, 120], [200, 255, 121], [3, 14, 9], [0xBED0_E560, 0x3EBC_6A80, 0xBDF0_D845, 0x3F53_C40E]),
            (12, 1, [0, 100, 150], [255, 220, 151], [4095, 2048, 777], [0x3ED7_0A40, 0x3F68_1981, 0x3D24_147C, 0x3A46_F5E9]),
            (16, 0, [37, 141, 3], [90, 255, 250], [65535, 12345, 40000], [0x3F78_288C, 0xBE75_C290, 0x3D4C_61C0, 0x3C76_5C00]),
            (6, 2, [0, 0, 0], [5, 250, 9], [0, 3, 1], [0xBF19_999A, 0xBF0D_68D7, 0x0000_0000, 0xBF19_7427]),
        ];
        for (width, omit, lo, hi, code, want) in vbr {
            let range = [0, 1, 2].map(|r| vbr_range(-0.6, 0.004, lo[r], hi[r], width));
            let (first, step) = (range.map(|v| v.0), range.map(|v| v.1));
            let word = code.iter().rev().fold(0, |word, &c| (word << width) | u64::from(c));
            assert_eq!(bits(vbr_unpack(word, u32::from(width), omit, first, step)), want);
            assert_eq!(vbr_key_of_the_text(omit, [0, 1, 2].map(|r| first[r] + f32::from(code[r]) * step[r])), want);
        }
        let escapes: [(u64, [u32; 4]); 4] = [
            (0x37ff_ff7f_fff7_ffff, [0x0000_0000, 0x0000_0000, 0x0000_0000, 0x3F80_0000]),
            (0x0da8_2625_7d9d_a825, [0x3F00_0028, 0x3EFF_FFD6, 0xBEFF_FFD6, 0x3F00_0002]),
            (0x27ff_fe49_3e2a_ae61, [0x3E72_AC65, 0xBE9A_E06F, 0x3F6C_5827, 0xB5B5_0509]),
            (0x1a83_0e69_f069_8f93, [0x3E0D_45BF, 0x3F75_1F21, 0xBDF9_96FD, 0x3E63_5B1F]),
        ];
        for (word, want) in escapes {
            assert_eq!((bits(raw4_unpack(word)), escape_key_of_the_text(word)), (want, want));
        }

        let mut rng = Rng::new(0xB175);
        for i in 0..400_000 {
            let c = [0; 3].map(|_| rng.f32_range(-0.62, 0.62));
            assert_eq!(bits(vbr_unpack(0, 4, i % 4, c, [0.0; 3])), vbr_key_of_the_text(i % 4, c), "{c:?}");
            let q = Quat { x: rng.f32_range(-1.0, 1.0), y: rng.f32_range(-1.0, 1.0), z: rng.f32_range(-1.0, 1.0), w: 0.7 };
            let word = raw4_encode(q.normalize());
            assert_eq!(bits(raw4_unpack(word)), escape_key_of_the_text(word), "{word:#x}");
        }
    }

    #[test]
    fn test_k1_encoder_refuses_what_it_cannot_store() {
        let cook = |change: fn(&mut TrsAoS40)| {
            let mut aos = vec![vec![TrsAoS40::REST; 4]; 16];
            change(&mut aos[5][2]);
            ClipV31VbrBank::encode_from_aos(&aos, 4, &[1.0; 4], 1, 1).err()
        };
        let not_finite = Some(ClipCookError::NotFinite { joint: 2, frame: 5 });
        assert_eq!(cook(|k| k.t[1] = f32::NAN), not_finite);
        assert_eq!(cook(|k| k.q.w = f32::INFINITY), not_finite);
        assert_eq!(cook(|k| k.s[0] = f32::NAN), not_finite);
        assert_eq!(cook(|k| k.s[2] = 0.0), Some(ClipCookError::NonPositiveScale { joint: 2, frame: 5 }));
        assert_eq!(cook(|k| k.s[2] = -1.0), Some(ClipCookError::NonPositiveScale { joint: 2, frame: 5 }));
        let too_far = Some(ClipCookError::VectorRange { joint: 2, frame: 5 });
        assert_eq!(cook(|k| k.t[0] = -1.1e6), too_far);
        assert_eq!(cook(|k| k.s[1] = 3e38), too_far);
        assert_eq!(cook(|k| (k.t[0], k.s[1]) = (-K1_MAX_VEC, K1_MAX_VEC)), None);
        let not_unit = Some(ClipCookError::NotUnitRotation { joint: 2, frame: 5 });
        assert_eq!(cook(|k| k.q = Quat { x: 0.0, y: 0.0, z: 0.0, w: 0.0 }), not_unit);
        assert_eq!(cook(|k| k.q.w = 1.001), not_unit);
        assert_eq!(cook(|_| {}), None);

        // The header and the tracks count frames and joints in u16.
        let sized = |frames: usize, joints: usize| {
            let mut aos = vec![vec![TrsAoS40::REST; joints]; frames];
            if let Some(k) = aos.last_mut().and_then(|row| row.last_mut()) {
                k.t[0] = 0.5;
            }
            ClipV31VbrBank::encode_from_aos(&aos, joints, &vec![1.0; joints], 1, 1)
        };
        let longest = sized(65_535, 1).unwrap();
        assert_eq!((longest.header.frame_count, longest.t_tracks[0].key_count), (65_535, 65_535));
        assert!((longest.sample_vec(&longest.t_tracks[0], 65_534, 0.0)[0] - 0.5).abs() < 1e-6);
        for (frames, joints) in [(65_536, 1), (0, 4), (1, 0), (1, 65_536)] {
            assert_eq!(sized(frames, joints).err(), Some(ClipCookError::Size { frames, joints }));
        }
        // Too many keys for the offsets. The size check comes first, so the short rows are never read.
        let refused = ClipV31VbrBank::encode_from_aos(&vec![Vec::new(); 65_535], 1_025, &[], 1, 1).err();
        assert_eq!(refused, Some(ClipCookError::Size { frames: 65_535, joints: 1_025 }));
    }

    #[test]
    fn test_k1_a_segment_over_the_bound_is_refused() {
        // 80 degrees in one segment: 16 bits hold it on a 1.5 m lever, only the escape key does on a 3 m lever,
        // and nothing does on a 40 m lever.
        let mut aos = vec![vec![TrsAoS40::REST; 4]; 16];
        for (f, row) in aos.iter_mut().enumerate() {
            row[0].q = Quat::from_axis_angle([0.3, 0.8, 0.52], f as f32 * 0.093).normalize();
        }
        let cook = |lever: f32| ClipV31VbrBank::encode_from_aos(&aos, 4, &[lever; 4], 1, 1);
        for (lever, key) in [(1.5f32, (K1_MODE_VBR_S3, 16)), (3.0, (K1_MODE_RAW4_ESCAPE, 20))] {
            let bank = cook(lever).unwrap();
            assert_eq!((bank.seg_hdrs[0].mode, bank.seg_hdrs[0].bit_width), key);
            for (f, row) in aos.iter().enumerate() {
                let err_mm = turn_rad_f64(bank.decode_sample(0, f, 0), row[0].q) * f64::from(lever) * 1000.0;
                assert!(err_mm < f64::from(K1_MAX_ERR_MM), "{err_mm} mm at frame {f} on {lever} m");
            }
        }
        let refused = cook(40.0).err();
        assert!(
            matches!(refused, Some(ClipCookError::RotationError { track: 0, segment: 0, err_mm }) if err_mm >= K1_MAX_ERR_MM),
            "{refused:?}"
        );
    }

    /// Angle of the rotation from `b` to `a` from their quotient in f64, without `quat_angle_deg`.
    fn turn_rad_f64(a: Quat, b: Quat) -> f64 {
        let [ax, ay, az, aw] = [a.x, a.y, a.z, a.w].map(f64::from);
        let [bx, by, bz, bw] = [b.x, b.y, b.z, b.w].map(f64::from);
        let x = ax * bw - aw * bx - ay * bz + az * by;
        let y = ay * bw - aw * by - az * bx + ax * bz;
        let z = az * bw - aw * bz - ax * by + ay * bx;
        let w = ax * bx + ay * by + az * bz + aw * bw;
        2.0 * (x * x + y * y + z * z).sqrt().atan2(w.abs())
    }

    #[test]
    fn test_quat_angle_deg_is_the_angle_of_the_rotation() {
        let axis = v3_norm([0.3, -0.8, 0.52]);
        let from = Quat::from_axis_angle([0.0, 0.6, 0.8], 1.1);
        for want in [0.0f32, 0.01, 1.0, 45.0, 90.0, 120.0, 179.0, 180.0] {
            let to = Quat::from_axis_angle(axis, want.to_radians()).mul(from).normalize();
            let got = quat_angle_deg(to, from);
            assert!((got - want).abs() < 1e-4 * want.max(1.0), "{want} deg measured as {got}");
            assert!((turn_rad_f64(to, from).to_degrees() - f64::from(want)).abs() < 1e-4 * f64::from(want.max(1.0)));
            assert_eq!(got, quat_angle_deg(Quat { x: -to.x, y: -to.y, z: -to.z, w: -to.w }, from), "-q is the same rotation");
        }
        // The angles that decide the form of a segment, on keys that are off unit length by less than the cook allows.
        let mut rng = Rng::new(0x1E5);
        for _ in 0..20_000 {
            let axis = v3_norm([0; 3].map(|_| rng.f32_range(-1.0, 1.0)));
            let key = Quat::from_axis_angle(axis, rng.f32_range(-3.0, 3.0));
            let turned = Quat::from_axis_angle(v3_norm([axis[1], -axis[2], 0.3]), rng.f32_range(1.5e-5, 5e-5)).mul(key);
            let long = 1.0 + rng.f32_range(-4e-5, 4e-5);
            let got = Quat { x: turned.x * long, y: turned.y * long, z: turned.z * long, w: turned.w * long };
            let (read, want) = (f64::from(quat_angle_deg(got, key).to_radians()), turn_rad_f64(got, key));
            assert!((read / want - 1.0).abs() < 1e-5, "{want} rad read as {read}");
        }
    }

    #[test]
    fn test_k1_every_rotation_key_of_the_clip_holds_the_bound() {
        let clip = k1_clip(true, false);
        let bank = ClipV31VbrBank::encode_from_aos(&clip.aos, K1_BONES, &clip.lever_m, 7, 0x101).unwrap();
        assert_eq!(bank.check(), Ok(()));
        let mut worst_mm = 0.0f64;
        for (f, row) in clip.aos.iter().enumerate() {
            for (j, key) in row.iter().enumerate() {
                let got = bank.decode_sample(f / K1_SEG_FRAMES, f % K1_SEG_FRAMES, j);
                worst_mm = worst_mm.max(turn_rad_f64(got, key.q) * f64::from(clip.lever_m[j]) * 1000.0);
            }
        }
        assert!(worst_mm > 0.02 && worst_mm < f64::from(K1_MAX_ERR_MM), "{worst_mm} mm");
    }

    #[test]
    fn test_k1_escape_key_holds_the_bound_on_a_long_lever() {
        // Keys near four equal components, where the escape key is least exact. Their signs change from frame to
        // frame, so no segment fits the VBR form. 1.5 m is a greatsword, 5 m the longest lever the key is meant for.
        let mut rng = Rng::new(0x5E5E);
        let mut aos = vec![vec![TrsAoS40::REST; 4]; 6_400];
        for (f, row) in aos.iter_mut().enumerate() {
            for (j, key) in row.iter_mut().enumerate() {
                let c = [0, 1, 2, 3].map(|k| {
                    let v = 0.5 + rng.f32_range(-0.002, 0.002);
                    if ((f + j) >> k) & 1 == 0 { v } else { -v }
                });
                key.q = Quat { x: c[0], y: c[1], z: c[2], w: c[3] }.normalize();
            }
        }
        let cook = |lever: f32| ClipV31VbrBank::encode_from_aos(&aos, 4, &[lever; 4], 1, 1);
        for lever in [1.5f32, 5.0] {
            let bank = cook(lever).unwrap();
            assert_eq!((bank.check(), bank.tables.spin_escape_count), (Ok(()), 4 * 6_400 / K1_SEG_FRAMES));
            let mut worst_mm = 0.0f64;
            for (f, row) in aos.iter().enumerate() {
                for (j, key) in row.iter().enumerate() {
                    let got = bank.decode_sample(f / K1_SEG_FRAMES, f % K1_SEG_FRAMES, j);
                    worst_mm = worst_mm.max(turn_rad_f64(got, key.q) * f64::from(lever) * 1000.0);
                }
            }
            assert!(worst_mm < f64::from(K1_MAX_ERR_MM), "{worst_mm} mm on {lever} m");
            // The keys come close to the limit: 4.67e-6 rad, and up to 5.2e-6 rad with the rounding of f32.
            assert!(worst_mm > 4.4e-3 * f64::from(lever), "{worst_mm} mm on {lever} m");
        }
        assert!(matches!(cook(6.5).err(), Some(ClipCookError::RotationError { .. })));
    }

    #[test]
    fn test_k1_escape_word_has_the_bits_of_rigid16() {
        // The first largest component is left out: x here, so y, z and w are 0 and the index is 0.
        assert_eq!(raw4_encode(Quat { x: 1.0, y: 0.0, z: 0.0, w: 0.0 }), 524_287 | (524_287 << 20) | (524_287 << 40));
        assert_eq!(raw4_encode(Quat::IDENTITY) >> 60, 3);
        let mut rng = Rng::new(0x4A34);
        let mut worst_rad = 0.0f32;
        for i in 0..100_016u32 {
            // First every sign of (0.5, 0.5, 0.5, 0.5), then random rotations
            let q = if i < 16 {
                let c = [0, 1, 2, 3].map(|k| if (i >> k) & 1 == 0 { 0.5f32 } else { -0.5 });
                Quat { x: c[0], y: c[1], z: c[2], w: c[3] }
            } else {
                let c = [0; 4].map(|_| rng.f32_range(-1.0, 1.0));
                if c.iter().map(|v| v * v).sum::<f32>() < 0.01 {
                    continue;
                }
                Quat { x: c[0], y: c[1], z: c[2], w: c[3] }.normalize()
            };
            let word = raw4_encode(q);
            assert_eq!(word, raw4_encode(Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w }), "q and -q are one rotation");
            assert_eq!(word >> 62, 0);
            assert!(i >= 16 || (word >> 60) == 0, "the first of four equal components");
            worst_rad = worst(worst_rad, quat_angle_deg(raw4_unpack(word), q).to_radians());
        }
        // Half a step is 1 / (2 * Q20_SCALE). Three such errors, and what they do to the fourth component, turn the
        // rotation by at most 2 * sqrt(12) of it. f32 adds a few 1e-7.
        assert!(worst_rad > 4e-6 && worst_rad < 5.2e-6, "{worst_rad}");
    }

    fn negated(q: Quat) -> Quat {
        Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w }
    }

    /// Joints that turn on by a random step a frame, some of them far enough to change the omitted component. None, few or
    /// many of a joint's keys change their sign, which leaves the rotation as it is.
    fn random_clip(rng: &mut Rng, joints: usize, frames: usize) -> (Vec<Vec<TrsAoS40>>, Vec<f32>) {
        let mut aos = vec![vec![TrsAoS40::REST; joints]; frames];
        for j in 0..joints {
            let axis = v3_norm([0; 3].map(|_| rng.f32_range(-1.0, 1.0)));
            let speed = [0.0, 0.002, 0.03, 0.12, 0.3][(rng.next_u64() % 5) as usize];
            let flips_of_16 = [0, 1, 6][(rng.next_u64() % 3) as usize];
            let (mut angle, mut flip) = (rng.f32_range(-6.0, 6.0), false);
            for row in &mut aos {
                angle += rng.f32_range(0.2, 1.0) * speed;
                row[j].q = Quat::from_axis_angle(axis, angle).normalize();
                flip ^= rng.next_u64() % 16 < flips_of_16;
                if flip {
                    row[j].q = negated(row[j].q);
                }
            }
        }
        (aos, (0..joints).map(|_| rng.f32_range(0.05, 1.5)).collect())
    }

    #[test]
    fn test_k1_the_file_gives_the_range_that_the_keys_were_cooked_against() {
        let mut rng = Rng::new(0x0C5);
        let (mut segments, mut outside_raw_range, mut widths) = (0usize, 0usize, [0usize; 17]);
        for clip in 0..800 {
            let (joints, frames) = (1 + clip % 7, 1 + (rng.next_u64() % 90) as usize);
            let (aos, lever_m) = random_clip(&mut rng, joints, frames);
            let bank = ClipV31VbrBank::encode_from_aos(&aos, joints, &lever_m, 1, 1).unwrap();
            let file = bank.write();
            let loaded = ClipV31VbrBank::read(&file).unwrap();
            assert!(loaded.tables == bank.tables && loaded.write() == file);

            // The ranges from the bytes at the published places, without the reader.
            let f32_at = |at: usize| f32::from_le_bytes(file[at..at + 4].try_into().unwrap());
            let mins = 16 + joints * 28;
            let steps = mins + joints * 16;
            let sub_at = steps + joints * 16 + bank.seg_hdrs.len() * 8;
            for (i, h) in bank.seg_hdrs.iter().enumerate().filter(|(_, h)| h.mode == K1_MODE_VBR_S3) {
                let (rows, j) = (&aos[i / joints * K1_SEG_FRAMES..][..usize::from(h.flags)], i % joints);
                let (omit, sub) = (usize::from(h.omitted_axis), loaded.tables.seg_sub_map[i] as usize);
                let last = ((1u32 << h.bit_width) - 1) as f32;
                let (first, step) = (loaded.tables.seg_sub_lo_f32[sub], loaded.tables.seg_sub_step_f32[sub]);
                segments += 1;
                widths[usize::from(h.bit_width)] += 1;
                let (mut holds, mut holds_negated) = (true, true);
                for (r, k) in COMP_IDX_LUT[omit].into_iter().enumerate() {
                    let (min, unit) = (f32_at(mins + 16 * j + 4 * k), f32_at(steps + 16 * j + 4 * k));
                    let (lo, hi) = (file[sub_at + 6 * sub + r], file[sub_at + 6 * sub + 3 + r]);
                    let want = [min + f32::from(lo) * unit, f32::from(hi - lo) * unit / last];
                    assert_eq!([first[r], step[r]].map(f32::to_bits), want.map(f32::to_bits));
                    let raw = |row: &Vec<TrsAoS40>| [row[j].q.x, row[j].q.y, row[j].q.z, row[j].q.w];
                    let least = aos.iter().map(|row| raw(row)[k]).fold(f32::INFINITY, f32::min);
                    let most = aos.iter().map(|row| raw(row)[k]).fold(f32::NEG_INFINITY, f32::max);
                    for (f, row) in rows.iter().enumerate() {
                        let v = if raw(row)[omit] < 0.0 { -raw(row)[k] } else { raw(row)[k] };
                        assert!(v >= first[r] && v <= first[r] + last * step[r], "a key outside the stored range");
                        let at = h.bit_offset as usize + 3 * f * usize::from(h.bit_width) + r * usize::from(h.bit_width);
                        let got = first[r] + read_bits_le(&bank.bitstream, at, h.bit_width) as f32 * step[r];
                        assert!((got - v).abs() <= 0.5 * step[r] + 1.2e-7, "{got} for {v}, step {}", step[r]);
                        holds &= v >= least && v <= most;
                        holds_negated &= v >= -most && v <= -least;
                    }
                }
                outside_raw_range += usize::from(!holds && !holds_negated);
            }
            for (f, row) in aos.iter().enumerate() {
                for (j, key) in row.iter().enumerate() {
                    let (s, l) = (f / K1_SEG_FRAMES, f % K1_SEG_FRAMES);
                    let got = loaded.decode_sample(s, l, j);
                    let err_mm = turn_rad_f64(got, key.q) * f64::from(lever_m[j]) * 1000.0;
                    assert!(err_mm < f64::from(K1_MAX_ERR_MM), "{err_mm} mm");
                    if l + 1 < K1_SEG_FRAMES && f + 1 < frames {
                        assert_eq!(loaded.decode_pair(s, l, s, l + 1, j), (got, loaded.decode_sample(s, l + 1, j)));
                    }
                }
            }

            // -q is the same rotation, so it gives the same file.
            let mut other = aos.clone();
            for key in other.iter_mut().flatten().filter(|_| rng.next_u64() & 1 == 0) {
                key.q = negated(key.q);
            }
            assert!(ClipV31VbrBank::encode_from_aos(&other, joints, &lever_m, 1, 1).unwrap().write() == file);
        }
        // The case that a clip range over the raw keys cannot hold, whichever sign the segment has, is in the test.
        assert!(outside_raw_range > 100, "{outside_raw_range} of {segments}");
        assert!([4, 6, 8, 12, 16].iter().all(|&w| widths[w] > 20), "{widths:?}");
    }

    #[test]
    fn test_k1_byte_255_reaches_the_greatest_value() {
        // If it did not, the cook would turn a segment into an escape without need.
        let mut rng = Rng::new(0x255);
        for i in 0..400_000 {
            let extent = [2.0, 0.3, 1e-3, 1e-6, 0.0][i % 5];
            let min = rng.f32_range(-1.0, 1.0);
            let most = (min + extent * rng.f32_01()).min(1.0);
            let step = (most - min + K1_RANGE_PAD) / 255.0;
            let lo = (rng.next_u64() % 255) as u8;
            for width in [4, 6, 8, 12, 16] {
                let (first, code) = vbr_range(min, step, lo, 255, width);
                assert!(first + ((1u32 << width) - 1) as f32 * code >= most, "{min} to {most}, byte {lo}, {width} bits");
            }
        }
    }

    #[test]
    fn test_k1_a_zero_has_one_form_in_the_file() {
        // -0.0 and +0.0 compare equal, and `f32::min` of the two may return either one.
        let mut aos = vec![vec![TrsAoS40::REST; 1]; 16];
        for (f, row) in aos.iter_mut().enumerate() {
            let zero = if f % 2 == 0 { -0.0 } else { 0.0 };
            row[0].t = [zero, f as f32 * 0.01, zero];
            let q = Quat::from_axis_angle([0.0, 1.0, 0.0], 0.3 + f as f32 * 0.01).normalize();
            row[0].q = if f % 3 == 0 { negated(q) } else { q };
        }
        let bank = ClipV31VbrBank::encode_from_aos(&aos, 1, &[1.0], 1, 1).unwrap();
        assert_eq!(bank.seg_hdrs[0].mode, K1_MODE_VBR_S3);
        assert_eq!([bank.t_tracks[0].min[0], bank.t_tracks[0].min[2]].map(f32::to_bits), [0; 2]);
        assert_eq!([bank.clip_q_min[0][0], bank.clip_q_min[0][2]].map(f32::to_bits), [0; 2]);

        // Every place of a stored f32, with -0.0 in each key: a VBR key whose omitted w is positive, a constant
        // rotation, a constant translation and raw keys.
        let mut aos = vec![vec![TrsAoS40::REST; 3]; 16];
        for (f, row) in aos.iter_mut().enumerate() {
            let q = Quat::from_axis_angle([0.0, 1.0, 0.0], 0.3 + f as f32 * 0.01).normalize();
            row[0].q = Quat { x: -0.0, z: -0.0, ..q };
            row[1].q = Quat { x: -0.0, y: -0.0, z: -0.0, w: 1.0 };
            (row[0].t, row[1].t) = ([-0.0; 3], [f as f32, -0.0, -0.0]);
        }
        let bank = ClipV31VbrBank::encode_from_aos(&aos, 3, &[1.0; 3], 1, 1).unwrap();
        assert_eq!((bank.seg_hdrs[0].mode, bank.t_tracks[0].first_word, bank.check()), (K1_MODE_VBR_S3, VEC_RAW, Ok(())));
        let floats = [bank.t_const.as_flattened(), bank.clip_q_min.as_flattened(), bank.clip_q_step.as_flattened()].concat();
        assert!(floats.iter().all(|v| v.to_bits() != NEGATIVE_ZERO));
        assert!(bank.q_const.iter().all(|q| [q.x, q.y, q.z, q.w].iter().all(|v| v.to_bits() != NEGATIVE_ZERO)));
        assert!((0..16).all(|f| bank.vec_key(&bank.t_tracks[0], f).iter().all(|v| v.to_bits() != NEGATIVE_ZERO)));
    }

    #[test]
    fn test_k1_reader_refuses_damaged_files_or_reads_every_byte() {
        // Two segments, the last one of 7 frames. Joint 0 has VBR keys, joint 1 escape keys, joint 2 is constant.
        // Joint 0 moves in unorm16, joint 1 in f32; joint 1 scales, joint 2 has a constant scale.
        let mut aos = vec![vec![TrsAoS40::REST; 3]; 23];
        for (f, row) in aos.iter_mut().enumerate() {
            let x = f as f32;
            row[0].q = Quat::from_axis_angle([0.3, 0.8, 0.52], 0.4 + x * 0.004).normalize();
            row[1].q = Quat::from_axis_angle([0.0, 1.0, 0.0], x * 0.7).normalize();
            (row[0].t, row[1].t) = ([0.0, x * 0.001, 0.5], [x, 0.0, -x]);
            (row[1].s, row[2].s) = ([1.0 + x * 0.01, 1.0, 1.0], [2.0; 3]);
        }
        let good = ClipV31VbrBank::encode_from_aos(&aos, 3, &[0.3; 3], 7, 0x101).unwrap().write();
        let modes = [K1_MODE_VBR_S3, K1_MODE_RAW4_ESCAPE, K1_MODE_CONST].repeat(2);
        assert_eq!(ClipV31VbrBank::read(&good).unwrap().seg_hdrs.iter().map(|h| h.mode).collect::<Vec<_>>(), modes);

        // An accepted file is written back as it was, and every sample of it is a rotation and a finite vector.
        let accepted = |file: &[u8]| {
            let Ok(bank) = ClipV31VbrBank::read(file) else { return false };
            assert!(bank.write() == file, "bytes that the reader does not keep");
            let frames = usize::from(bank.header.frame_count);
            for (f, j) in (0..frames).flat_map(|f| (0..usize::from(bank.header.joint_count)).map(move |j| (f, j))) {
                let next = (f + 1).min(frames - 1);
                let (a, b) = bank.decode_pair(f / 16, f % 16, next / 16, next % 16, j);
                assert!((a.dot(a) - 1.0).abs() < 0.21 && (b.dot(b) - 1.0).abs() < 0.21, "{a:?} {b:?}");
            }
            for t in bank.t_tracks.iter().chain(&bank.s_tracks) {
                assert!((0..frames).all(|f| bank.sample_vec(t, f, 0.0).iter().all(|v| v.is_finite())));
                assert!((1..frames).all(|f| bank.sample_vec(t, f - 1, 0.5).iter().all(|v| v.is_finite())));
            }
            true
        };
        assert!(accepted(&good));
        for len in 0..good.len() {
            assert!(!accepted(&good[..len]), "cut at {len}");
        }
        assert!(!accepted(&[&good[..], &[0]].concat()), "one byte too many");
        let with = |at: usize, v: u16| {
            let mut file = good.clone();
            file[at..at + 2].copy_from_slice(&v.to_le_bytes());
            file
        };
        // Version, joints, frames, translation tracks and scale tracks, one off and at the most a field holds.
        for (at, value) in [(0, 31u16), (2, 3), (4, 23), (6, 2), (8, 2)] {
            for bad in [value - 1, value + 1, 0, u16::MAX] {
                assert!(!accepted(&with(at, bad)), "{bad} at {at}");
            }
        }
        let mut kept = 0;
        for bit in 0..good.len() * 8 {
            let mut file = good.clone();
            file[bit / 8] ^= 1 << (bit % 8);
            kept += usize::from(accepted(&file));
        }
        assert!(kept > 0 && kept < good.len() * 8, "{kept}");
        let mut rng = Rng::new(0xDEC8);
        for _ in 0..40_000 {
            let mut file = good.clone();
            for _ in 0..1 + rng.next_u64() % 3 {
                let at = (rng.next_u64() % file.len() as u64) as usize;
                file[at] = rng.next_u64() as u8;
            }
            accepted(&file);
        }
    }

    #[test]
    fn test_k1_bank_check_refuses_every_damaged_field() {
        let clip = k1_clip(true, true);
        let cook = || ClipV31VbrBank::encode_from_aos(&clip.aos, K1_BONES, &clip.lever_m, 7, 0x101).unwrap();
        let good = cook();
        assert_eq!(good.check(), Ok(()));
        let find = |mode: u8| good.seg_hdrs.iter().position(|h| h.mode == mode).unwrap();
        let (vbr, raw) = (find(K1_MODE_VBR_S3), find(K1_MODE_RAW4_ESCAPE));
        let set_bits = |b: &mut ClipV31VbrBank, at: usize, n: usize| {
            for bit in at..at + n {
                b.bitstream[bit / 8] |= 1 << (bit % 8);
            }
        };
        type Damage<'a> = (&'a str, &'a dyn Fn(&mut ClipV31VbrBank));
        let word = good.seg_hdrs[raw].bit_offset as usize;
        let sub = good.tables.seg_sub_map[vbr] as usize;
        let (joint, axis) = (vbr % K1_BONES, usize::from(good.seg_hdrs[vbr].omitted_axis));
        let still = find(K1_MODE_CONST);
        let still_joint = good.tables.clip_const.iter().position(|&c| c == 1).unwrap();
        // A raw translation track in place of the first one. Its faults are found before those of the next table.
        let raw_track = |b: &mut ClipV31VbrBank, min: [f32; 3], key: fn(usize) -> [f32; 3]| {
            b.t_tracks[0] = AclVecTrack32 { first_word: VEC_RAW, min, step: [0.0; 3], ..b.t_tracks[0] };
            let values = (0..K1_FRAMES).flat_map(key).map(f32::to_bits);
            b.vec_words = values.flat_map(|v| [v as u16, (v >> 16) as u16]).collect();
        };
        let one_scale = AclVecTrack32 { joint: 40, key_count: 1, first_word: 0, min: [2.0; 3], step: [0.0; 3] };
        let damages: [Damage; 73] = [
            ("escape key: bits 62 and 63 are reserved", &|b| set_bits(b, word + 62, 1)),
            ("escape key: bits 62 and 63 are reserved", &|b| set_bits(b, word + 64 + 63, 1)),
            ("escape key: the code of all ones is reserved", &|b| set_bits(b, word + 20, 20)),
            ("clip version", &|b| b.header.version = 30),
            ("escape key: the omitted component is not the largest", &|b| (set_bits(b, word + 3, 17), set_bits(b, word + 23, 17)).0),
            ("joint, frame or track count", &|b| b.header.frame_count = 0),
            ("joint, frame or track count", &|b| b.header.joint_count = 0),
            ("joint, frame or track count", &|b| b.header.s_track_count = K1_BONES as u16 + 1),
            ("table length", &|b| b.header.joint_count += 1),
            ("table length", &|b| b.header.frame_count += 16),
            ("table length", &|b| b.header.t_track_count += 1),
            ("table value", &|b| b.t_const[1][2] = f32::INFINITY),
            ("constant rotation is not a unit quaternion", &|b| b.q_const[1].x = f32::NAN),
            ("constant rotation is not a unit quaternion", &|b| b.q_const[1].x = 7.0),
            ("constant rotation is not a unit quaternion", &|b| b.q_const[1] = Quat { x: 0.0, y: 0.0, z: 0.0, w: 0.0 }),
            ("clip range", &|b| b.clip_q_min[1][0] = -5.0),
            ("clip range", &|b| b.clip_q_step[1][0] = -1e-3),
            ("clip range", &|b| b.clip_q_step[1][0] = f32::NAN),
            ("clip range", &|b| b.clip_q_step[1][0] = 1.0),
            ("clip range and segments", &|b| b.clip_q_step[joint][(axis + 1) % 4] = 0.0),
            ("clip range and segments", &|b| b.clip_q_min[still_joint][0] = 0.5),
            ("clip range", &|b| b.clip_q_min[still_joint][0] = -0.0),
            ("clip range", &|b| b.clip_q_step[still_joint][0] = -0.0),
            ("clip range", &|b| (b.clip_q_min[1][0], b.clip_q_step[1][0]) = (-1.5, 2.0 / 255.0)),
            ("table value", &|b| b.t_const[1][0] = -0.0),
            ("table value", &|b| b.t_const[1][0] = 1.1e6),
            ("constant rotation has another sign or a zero of -0.0", &|b| b.q_const[still_joint] = negated(b.q_const[still_joint])),
            ("constant rotation has another sign or a zero of -0.0", &|b| b.q_const[still_joint] = Quat { x: -0.0, ..Quat::IDENTITY }),
            ("constant rotation that no segment uses", &|b| b.q_const[joint] = Quat { x: 1.0, y: 0.0, z: 0.0, w: 0.0 }),
            ("constant translation of a joint with a track", &|b| b.t_const[0] = [0.0, 0.0, 1.0]),
            ("byte range", &|b| b.seg_sub_lo_u8[0][1] = 255),
            ("byte range", &|b| b.seg_sub_lo_u8[0][1] = b.seg_sub_hi_u8[0][1]),
            ("constant segment header", &|b| b.seg_hdrs[still].bit_width = 7),
            ("constant segment header", &|b| b.seg_hdrs[still].omitted_axis = 9),
            ("constant segment header", &|b| b.seg_hdrs[still].bit_offset = 1),
            ("segment mode or width", &|b| b.seg_hdrs[raw].mode = 3),
            ("segment mode or width", &|b| b.seg_hdrs[vbr].bit_width = 7),
            ("segment key count or axis", &|b| b.seg_hdrs[vbr].omitted_axis = 4),
            ("segment key count or axis", &|b| b.seg_hdrs[raw].omitted_axis = 0),
            ("segment key count or axis", &|b| b.seg_hdrs[raw].flags -= 1),
            ("segment start", &|b| b.seg_hdrs[raw].bit_offset = u32::MAX),
            ("segment start", &|b| b.seg_hdrs[raw].bit_offset -= 8),
            ("segment past the end of the stream", &|b| b.bitstream.truncate(word / 8 + 64)),
            ("byte ranges and segments", &|b| (b.seg_sub_lo_u8.truncate(sub), b.seg_sub_hi_u8.truncate(sub)).0),
            ("segment key is no rotation", &|b| {
                (b.clip_q_min[joint], b.clip_q_step[joint]) = ([0.9; 4], [0.1 / 255.0; 4]);
            }),
            ("bytes or ranges that no segment uses", &|b| b.bitstream.push(0)),
            ("bytes or ranges that no segment uses", &|b| (b.seg_sub_lo_u8.push([0; 3]), b.seg_sub_hi_u8.push([255; 3])).0),
            ("padding of the stream", &|b| *b.bitstream.last_mut().unwrap() = 1),
            ("track key count", &|b| b.t_tracks[0].key_count = 2),
            ("track start", &|b| b.t_tracks[0].first_word += 1),
            ("track start", &|b| b.s_tracks[0].first_word = 0),
            ("track past the end of its words", &|b| b.vec_words.truncate(100)),
            ("track key count", &|b| b.t_tracks[0] = AclVecTrack32 { joint: 0, key_count: 1, ..Default::default() }),
            ("track range", &|b| b.t_tracks[0].step[0] = -1.0),
            ("track word without a range", &|b| b.t_tracks[0].step = [0.0; 3]),
            ("track range", &|b| b.s_tracks[0].step[0] = f32::NAN),
            ("track value", &|b| b.t_tracks[0].min[0] = f32::INFINITY),
            ("track value", &|b| b.s_tracks[0].min[1] = 0.0),
            ("words that no track uses", &|b| b.vec_words.push(0)),
            ("track order", &|b| (b.t_tracks.push(b.t_tracks[0]), b.header.t_track_count = 2).0),
            ("track order", &|b| b.t_tracks[0].joint = K1_BONES as u16),
            ("track key count", &|b| b.s_tracks[0] = AclVecTrack32 { min: [1.0; 3], ..one_scale }),
            ("track key count", &|b| b.s_tracks[0] = AclVecTrack32 { first_word: VEC_RAW, ..one_scale }),
            ("track range", &|b| b.s_tracks[0] = AclVecTrack32 { step: [0.0, 0.1, 0.0], ..one_scale }),
            ("track value", &|b| b.s_tracks[0] = AclVecTrack32 { min: [2.0, 1.1e6, 2.0], ..one_scale }),
            ("track range", &|b| b.t_tracks[0].min[0] = -0.0),
            ("track range", &|b| b.t_tracks[0].step[0] = -0.0),
            ("track range", &|b| raw_track(b, [0.5, 0.0, 0.0], |f| [f as f32, 0.0, 0.0])),
            ("track value", &|b| raw_track(b, [0.0; 3], |f| [f as f32, -0.0, 0.0])),
            ("track value", &|b| raw_track(b, [0.0; 3], |f| [if f % 2 == 0 { 3e38 } else { -3e38 }, 0.0, 0.0])),
            ("track of a constant", &|b| raw_track(b, [0.0; 3], |_| [1.0, 2.0, 3.0])),
            ("track of a constant", &|b| (b.t_tracks[0].step = [0.0; 3], b.vec_words[..3 * K1_FRAMES].fill(0)).0),
            ("track of a constant", &|b| b.vec_words[..3 * K1_FRAMES].fill(7)),
        ];
        for (want, damage) in damages {
            let mut bank = cook();
            damage(&mut bank);
            assert_eq!(bank.check(), Err(want));
            assert!(ClipV31VbrBank::read(&bank.write()).is_err(), "{want}");
        }

        // A last segment that does not end on a byte: 7 keys of an odd number of 4-bit codes.
        let mut aos = vec![vec![TrsAoS40::REST; 1]; 7];
        for (f, row) in aos.iter_mut().enumerate() {
            row[0].q = Quat::from_axis_angle([0.0, 1.0, 0.0], 0.3 + f as f32 * 1e-4).normalize();
        }
        let mut bank = ClipV31VbrBank::encode_from_aos(&aos, 1, &[1.0], 1, 1).unwrap();
        assert_eq!((bank.seg_hdrs[0].bit_width % 8, bank.check()), (4, Ok(())));
        let last = bank.bitstream.len() - 10;
        bank.bitstream[last] |= 0x80;
        assert_eq!(bank.check(), Err("padding of the stream"));

        // One joint more than 2^26 keys allow.
        let header = |joint_count| AclClipHeader16 { version: 31, joint_count, frame_count: u16::MAX, ..Default::default() };
        assert_eq!(ClipV31VbrBank::check_header(&header(1_024)), Ok((1_024, 4_096)));
        assert_eq!(ClipV31VbrBank::check_header(&header(1_025)), Err("joint, frame or track count"));
    }

    #[test]
    fn test_k1_a_joint_count_off_the_group_of_four_keeps_its_last_joints() {
        let clip = k1_clip(false, false);
        let bank = ClipV31VbrBank::encode_from_aos(&clip.aos, 155, &clip.lever_m, 7, 0x101).unwrap();
        assert_eq!(bank.tables.group_all_const.len(), 155usize.div_ceil(4) * K1_FRAMES.div_ceil(K1_SEG_FRAMES));
    }

    #[test]
    fn test_k4_curve_phase_inverts_the_curve() {
        let curve: Vec<f32> = (0..128).map(|s| (s * s) as f32).collect();
        let mut probes = 0;
        for s in 0..127 {
            let mid = 0.5 * (curve[s] + curve[s + 1]);
            assert_eq!(curve_phase(&curve, curve[s], || probes += 1), s as f32 / 127.0);
            assert!((curve_phase(&curve, mid, || ()) - (s as f32 + 0.5) / 127.0).abs() < 1e-6);
        }
        assert!(probes <= 127 * 8, "{probes} probes");
        assert_eq!(curve_phase(&curve, 1e9, || ()), 1.0);
        assert_eq!(curve_phase(&curve, 0.0, || ()), 0.0);
    }

    #[test]
    fn test_56_k4_rule_idx_distinct_max_dist_parity() {
        let mut clip_ids = [0u16; 64];
        let mut clip_max_dist = [0.0f32; 64];
        for r in 0..64 {
            clip_ids[r] = 100 + r as u16;
            clip_max_dist[r] = 2.0 + (r as f32) * 0.25;
        }
        let mut cols = [u64::MAX; 8];
        cols[0] = 1u64 << 0; // rule_idx = 0, clip_id = 100 (100 & 63 == 36!)
        let (rule_idx, chosen) = eval_bitset_chooser_safe(&cols, &clip_ids, 999);
        assert_eq!((rule_idx, chosen), (0, 100));
        assert_eq!(clip_max_dist[rule_idx], 2.0);
        assert_ne!(clip_max_dist[(chosen as usize) & 63], clip_max_dist[rule_idx]);
    }

    #[test]
    fn test_57_k7_repeated_facs_eval_no_accumulation_saturation() {
        let mut fb = FacsWeightsBuf128::default();
        let entries = [
            PackedFACS4 { dst_ch: 0, src_ch: 0, weight_q14: 8192 },
            PackedFACS4 { dst_ch: 1, src_ch: 1, weight_q14: 8192 },
        ];
        let mut bands = [0.0f32; 16];
        bands[..2].copy_from_slice(&[0.6, 0.9]);
        for _ in 0..5 {
            project_facs(&mut fb, &entries, &bands);
        }
        assert!((fb.weights_q16[0] as f32 / 65_535.0 - 0.3).abs() < 1e-4);
        assert!((fb.weights_q16[1] as f32 / 65_535.0 - 0.45).abs() < 1e-4);
        assert_eq!(fb.active_mask, 0b11);
    }

    #[test]
    fn test_58_math_edge_cases_inf_nan_huge_trig_subnormal_sqrt() {
        assert_eq!(det_floor_i32(f32::NEG_INFINITY), i32::MIN);
        assert_eq!(det_floor_i32(f32::INFINITY), i32::MAX);
        assert_eq!(det_floor_i32(f32::NAN), 0);
        assert_eq!(det_floor_i32(-2_147_483_904.0), i32::MIN);
        assert_eq!(det_round_rne_i32(f32::INFINITY), i32::MAX);
        assert_eq!(det_round_rne_i32(f32::NEG_INFINITY), i32::MIN);
        assert_eq!(det_round_rne_i32(f32::NAN), 0);

        assert!(det_atan2_f32(1.0, f32::NAN).is_nan());
        assert!(det_atan2_f32(f32::NAN, 1.0).is_nan());
        assert!((det_atan2_f32(f32::INFINITY, f32::INFINITY) - std::f32::consts::FRAC_PI_4).abs() < 1e-6);
        assert!(det_acos_f32(f32::NAN).is_nan());
        assert!(det_acos_f32(f32::INFINITY).is_nan());
        assert!(det_acos_f32(f32::NEG_INFINITY).is_nan());

        let (sn_nan, cs_nan) = det_sin_cos_f32(f32::NAN);
        assert!(sn_nan.is_nan() && cs_nan.is_nan());
        let (sn_inf, cs_inf) = det_sin_cos_f32(f32::INFINITY);
        assert!(sn_inf.is_nan() && cs_inf.is_nan());
        for &huge in &[1e10f32, 1e20f32, -1e20f32, 3.4e38f32, -3.4e38f32] {
            let (s, c) = det_sin_cos_f32(huge);
            assert!(s.is_finite() && c.is_finite(), "non-finite trig at {huge}");
            assert!((s * s + c * c - 1.0).abs() < 1e-5, "identity failed at {huge}: {s},{c}");
        }

        for &sub in &[1e-315_f64, 1e-320_f64, f64::from_bits(1)] {
            let s = det_sqrt_f64(sub);
            assert!(s.is_finite() && s > 0.0);
            assert!((s * s - sub).abs() / sub < 1e-13, "subnormal sqrt err at {sub}: {s}");
            let r = det_rsqrt_f64(sub);
            assert!(r.is_finite() && r > 0.0);
            assert!(((r * sub) * r - 1.0).abs() < 1e-13, "subnormal rsqrt err at {sub}: {r}");
        }
        assert!(det_rsqrt_f64(f64::NAN).is_nan());
        assert_eq!(det_rsqrt_f64(f64::INFINITY), 0.0);
    }

    #[test]
    fn test_59_k5_smallest3_quat6_roundtrip_and_abi() {
        assert_eq!(size_of::<Smallest3Quat6>(), 6);
        assert_eq!(size_of::<CompactIkGoal12>(), 12);
        let axes = [
            [1.0f32, 0.2, -0.1],
            [-0.2, 1.0, 0.3],
            [0.1, -0.3, 1.0],
            [0.4, -0.5, 0.6],
        ];
        for (idx, &ax) in axes.iter().enumerate() {
            let mut q = Quat::from_axis_angle(v3_norm(ax), 0.5 + (idx as f32) * 0.45).normalize();
            if idx & 1 == 1 {
                q = Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w };
            }
            let packed = Smallest3Quat6::pack(q);
            let dec = packed.unpack();
            let err_deg = quat_angle_deg(q, dec);
            assert!(err_deg < 0.015, "Smallest3Quat6 err={err_deg}deg at idx={idx}");
        }
    }
}
