#![forbid(unsafe_code)]
//! Sapphire M7 — WorldRenderCore v2 18-Kernel SOTA Safe-Rust Benchmark, ABI & Determinism Suite.
//!
//! Standalone zero-external-crate Rust (`std` only, `#![forbid(unsafe_code)]`).
//! Compiles offline in one invocation with:
//!   rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/world_render_core_v2.rs
//! (adding `-C target-feature=-fma` on x86_64).
//!
//! Covers all 9 Pillar-02 Rendering & World designs (`D12`–`D18`, `D38`–`D39`) across 4 submodules:
//!   world_render_v2/anime_cinema_vfx.rs    G1..G5   (D12 AN2/3/4b/7, D13 FM1-4, D16 AK1c/1d/19, D17 VX1-3/TBOC/Ribbons/Meter)
//!   world_render_v2/city_crowd_biome.rs    G6..G9   (D14 WL2/3/5/8/12/13, D15 BI1a/5/6)
//!   world_render_v2/nav_tactical_ai.rs     G10..G13 (D18 AI1-5: BSP-Clip/RunMerge2D, NibbleFlow384, BitSliceST, Q15 EQS & 5-Senses)
//!   world_render_v2/creatures_openworld.rs G14..G18 (D38 CR1-4 IK/RMF/Slime/Swarms/Aero/DeltaVat16, D39 HI1/3/4/5/7/9)
//!
//! CLI flags:
//!   --text (default)     Human-readable scorecard table
//!   --json               Machine-readable JSON report
//!   --kernel <G1..G18>   Run a single kernel (alias: --gate <G1..G18>)
//!   --check-abi          Verify compile-time and runtime ABI layout invariants
//!   --hearing            Run the paired G13 indoor speech experiment (JSON)
//!   --hearing-witness    Resolve the Bronze Watch warning at three aperture states (JSON)
//!   --vat-hold           Run the G15 static and moving vertex controls (JSON)

#[path = "world_render_v2/anime_cinema_vfx.rs"]
pub mod anime_cinema_vfx;
#[path = "world_render_v2/city_crowd_biome.rs"]
pub mod city_crowd_biome;
#[path = "world_render_v2/nav_tactical_ai.rs"]
pub mod nav_tactical_ai;
#[path = "world_render_v2/creatures_openworld.rs"]
pub mod creatures_openworld;
#[path = "hearing/mod.rs"]
pub mod hearing;

use std::env;
use std::hint::black_box;
use std::process;
use std::time::Instant;

// ---------------------------------------------------------------------------
// Shared Benchmark Contract & Constants (G1..G18)
// ---------------------------------------------------------------------------

pub const SCHEMA_VERSION: &str = "world_render_core_v2.0";
#[allow(dead_code)]
pub const MASTER_SEED: u64 = 0x5A99_410E_0007_0202;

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

#[allow(dead_code)]
pub type KernelReport = KernelResult;

// ---------------------------------------------------------------------------
// Deterministic Zero-FMA / Zero-libm Pure-Rust Math Library
// ---------------------------------------------------------------------------

#[allow(dead_code)]
#[inline]
pub fn canon_zero_f32(x: f32) -> f32 {
    if x == 0.0 {
        0.0f32
    } else {
        x
    }
}

#[allow(dead_code)]
#[inline]
pub fn canon_zero_f64(x: f64) -> f64 {
    if x == 0.0 {
        0.0f64
    } else {
        x
    }
}

/// Pure-integer exact floor(f32) -> i32 (no host libm, overflow-check safe).
#[allow(dead_code)]
#[inline]
pub fn det_floor_i32(x: f32) -> i32 {
    if x.is_nan() {
        return 0;
    }
    if x <= (i32::MIN as f32) {
        return i32::MIN;
    }
    if x >= (i32::MAX as f32) {
        return i32::MAX;
    }
    let t = x as i32;
    if (t as f32) > x {
        t.saturating_sub(1)
    } else {
        t
    }
}

/// Pure-integer exact ceil(f32) -> i32 (no host libm, overflow-check safe).
#[allow(dead_code)]
#[inline]
pub fn det_ceil_i32(x: f32) -> i32 {
    if x.is_nan() {
        return 0;
    }
    if x <= (i32::MIN as f32) {
        return i32::MIN;
    }
    if x >= (i32::MAX as f32) {
        return i32::MAX;
    }
    let t = x as i32;
    if (t as f32) < x {
        t.saturating_add(1)
    } else {
        t
    }
}

/// Pure-integer exact floor(f64) -> i64 (no host libm, overflow-check safe).
#[allow(dead_code)]
#[inline]
pub fn det_floor_i64(x: f64) -> i64 {
    if x.is_nan() {
        return 0;
    }
    if x <= (i64::MIN as f64) {
        return i64::MIN;
    }
    if x >= (i64::MAX as f64) {
        return i64::MAX;
    }
    let t = x as i64;
    if (t as f64) > x {
        t.saturating_sub(1)
    } else {
        t
    }
}

/// Pure-integer exact floor(f32) -> f32 (no host libm).
#[allow(dead_code)]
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

/// Pure-integer round-to-nearest-even f32 -> i32 (no host libm, overflow-check safe).
#[allow(dead_code)]
#[inline]
pub fn det_round_rne_i32(x: f32) -> i32 {
    if x.is_nan() {
        return 0;
    }
    if x <= (i32::MIN as f32) {
        return i32::MIN;
    }
    if x >= (i32::MAX as f32) {
        return i32::MAX;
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

/// Pure-integer exact integer floor-sqrt of u64 (bit-exact across all ISAs).
#[allow(dead_code)]
#[inline]
pub fn det_isqrt_u64(n: u64) -> u64 {
    if n <= 1 {
        return n;
    }
    let shift = (63 - n.leading_zeros()) & !1;
    let mut x = 1u64 << ((shift >> 1) + 1);
    loop {
        let nx = (x + n / x) >> 1;
        if nx >= x {
            return x;
        }
        x = nx;
    }
}

/// Pure-integer exact integer ceil-sqrt of u64 (never rounds down — safe for Voronoi bounds).
#[allow(dead_code)]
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

/// Pure-Rust zero-libm IEEE-754 f32 sqrt via signed-exponent bit-seeded Newton-Raphson (0 external symbols).
#[allow(dead_code)]
#[inline]
pub fn det_sqrt_f32(x: f32) -> f32 {
    if !(x > 0.0) {
        return if x == 0.0 { 0.0 } else { f32::NAN };
    }
    if !x.is_finite() {
        return x;
    }
    let xd = x as f64;
    let bits = xd.to_bits() as i64;
    let guess_bits = (((bits - 0x3FF0_0000_0000_0000i64) >> 1) + 0x3FF0_0000_0000_0000i64) as u64;
    let mut g = f64::from_bits(guess_bits);
    g = 0.5 * (g + xd / g);
    g = 0.5 * (g + xd / g);
    g = 0.5 * (g + xd / g);
    g = 0.5 * (g + xd / g);
    g as f32
}

/// Pure-Rust zero-libm IEEE-754 f64 sqrt via signed-exponent bit-seeded Newton-Raphson
/// with exact subnormal pre-scaling (5 iters -> <= 0.5 ULP across all positive normals & subnormals).
#[allow(dead_code)]
#[inline]
pub fn det_sqrt_f64(x: f64) -> f64 {
    if !(x > 0.0) {
        return if x == 0.0 { 0.0 } else { f64::NAN };
    }
    if !x.is_finite() {
        return x;
    }
    let (xv, post_scale) = if x < f64::MIN_POSITIVE {
        // 2^54 normalizes all f64 subnormals; sqrt(2^54) = 2^27
        (x * 18_014_398_509_481_984.0_f64, 7.450_580_596_923_828e-9_f64)
    } else {
        (x, 1.0_f64)
    };
    let bits = xv.to_bits() as i64;
    let guess_bits = (((bits - 0x3FF0_0000_0000_0000i64) >> 1) + 0x3FF0_0000_0000_0000i64) as u64;
    let mut g = f64::from_bits(guess_bits);
    g = 0.5 * (g + xv / g);
    g = 0.5 * (g + xv / g);
    g = 0.5 * (g + xv / g);
    g = 0.5 * (g + xv / g);
    g = 0.5 * (g + xv / g);
    g * post_scale
}

/// Pure-Rust zero-libm Kahan bit-seeded 2-step Halley cbrt(f32) with subnormal & Inf/NaN safety (< 1 ULP).
#[allow(dead_code)]
#[inline]
pub fn det_cbrt_f32(x: f32) -> f32 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    let neg = x < 0.0;
    let ax = if neg { -x } else { x };
    let (av, post_scale) = if ax < f32::MIN_POSITIVE {
        // 2^24 normalizes all f32 subnormals; cbrt(2^24) = 2^8 = 256
        (ax * 16_777_216.0_f32, 0.003_906_25_f64)
    } else {
        (ax, 1.0_f64)
    };
    let b = av.to_bits();
    let g_bits = (b / 3).wrapping_add(0x2A51_067F);
    let mut y = f32::from_bits(g_bits) as f64;
    let a = av as f64;
    // Two Halley steps in f64 achieve full f32 precision (< 0.5 ULP)
    let y3 = y * y * y;
    y = y * (y3 + 2.0 * a) / (2.0 * y3 + a);
    let y3b = y * y * y;
    y = y * (y3b + 2.0 * a) / (2.0 * y3b + a);
    let r = (y * post_scale) as f32;
    if neg {
        -r
    } else {
        r
    }
}

/// Pure-Rust zero-libm Cody-Waite range-reduced Taylor sin & cos, absolute error at most 1.2e-7 for |x| <= 1e5.
/// Every finite f32 is safe; a nonfinite input gives NaN.
#[allow(dead_code)]
#[inline]
pub fn det_sin_cos_f32(x: f32) -> (f32, f32) {
    if !x.is_finite() {
        return (f32::NAN, f32::NAN);
    }
    const TWO_PI_HI: f64 = 6.283_185_306_936_502; // exact 26-bit mantissa
    const TWO_PI_LO: f64 = 2.430_842_361_408_464_6e-10;
    const INV_TWO_PI: f64 = 0.159_154_943_091_895_35;
    const INV_FRAC_PI_2: f64 = 0.636_619_772_367_581_4;
    const PI_2_HI: f64 = 1.570_796_326_794_896_6;
    const PI_2_LO: f64 = 6.123_233_995_736_766e-17;
    let mut xd = x as f64;
    if xd > 1.0e7 || xd < -1.0e7 {
        // Zero-libm power-of-two range reduction safe for all finite f32 up to f32::MAX (no fmod).
        for _ in 0..8 {
            let ax = if xd < 0.0 { -xd } else { xd };
            if ax <= 1.0e7 {
                break;
            }
            let q_abs = ax * INV_TWO_PI;
            // Round q_abs down to an exact 26-bit float integer so q_step * TWO_PI_HI is exact
            let e = ((q_abs.to_bits() >> 52) & 0x7FF) as i32;
            let shift = (e - 1023 - 20).max(0) as u32;
            let q_step = if shift > 0 {
                let mask = !((1u64 << shift.min(52)) - 1);
                f64::from_bits(q_abs.to_bits() & mask)
            } else {
                (q_abs as i64) as f64
            };
            let s = if xd < 0.0 { -q_step } else { q_step };
            xd = (xd - s * TWO_PI_HI) - s * TWO_PI_LO;
        }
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
    // Degree-9 Taylor sin & degree-8 Taylor cos on [-pi/4, pi/4]
    let s = r * (1.0 + r2 * (-0.166_666_666_666_666_66 + r2 * (0.008_333_333_333_333_333 + r2 * (-0.000_198_412_698_412_698_4 + r2 * 2.755_731_922_398_589e-6))));
    let c = 1.0 + r2 * (-0.5 + r2 * (0.041_666_666_666_666_664 + r2 * (-0.001_388_888_888_888_889 + r2 * 2.480_158_730_158_73e-5)));
    let (sv, cv) = match q.rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    };
    (canon_zero_f32(sv as f32), canon_zero_f32(cv as f32))
}

#[allow(dead_code)]
#[inline]
pub fn det_sin_f32(x: f32) -> f32 {
    det_sin_cos_f32(x).0
}

#[allow(dead_code)]
#[inline]
pub fn det_cos_f32(x: f32) -> f32 {
    det_sin_cos_f32(x).1
}

/// Pure-Rust zero-libm exp(f32) via range reduction x = k*ln(2) + r, |r| <= ln(2)/2.
#[allow(dead_code)]
#[inline]
pub fn det_exp_f32(x: f32) -> f32 {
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
                            + r * (0.001_388_888_888_888_889 + r * 0.000_198_412_698_412_698_4))))));
    let scale_bits = ((k + 1023) as u64) << 52;
    let scale = f64::from_bits(scale_bits);
    (p * scale) as f32
}

/// Pure-Rust zero-libm fast negative exponential exp(-x) for x >= 0 (max err < 5e-7).
#[allow(dead_code)]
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

/// Pure-Rust zero-libm natural logarithm ln(f32) for x > 0 (exact +Inf / NaN / 0 handling).
#[allow(dead_code)]
#[inline]
pub fn det_ln_f32(x: f32) -> f32 {
    if !(x > 0.0) {
        return if x == 0.0 { f32::NEG_INFINITY } else { f32::NAN };
    }
    if !x.is_finite() {
        return x;
    }
    let xd = x as f64;
    let bits = xd.to_bits();
    let e = ((bits >> 52) & 0x7FF) as i64 - 1023;
    let mut m = f64::from_bits((bits & 0x000F_FFFF_FFFF_FFFF) | 0x3FF0_0000_0000_0000);
    let mut exp = e;
    if m > 1.414_213_562_373_095_1 {
        m *= 0.5;
        exp += 1;
    }
    let y = (m - 1.0) / (m + 1.0);
    let y2 = y * y;
    let ln_m = 2.0
        * y
        * (1.0
            + y2 * (0.333_333_333_333_333_3
                + y2 * (0.2
                    + y2 * (0.142_857_142_857_142_85
                        + y2 * (0.111_111_111_111_111_1 + y2 * 0.090_909_090_909_090_91)))));
    ((exp as f64) * 0.693_147_180_559_945_3 + ln_m) as f32
}

#[allow(dead_code)]
#[inline]
pub fn det_log2_f32(x: f32) -> f32 {
    det_ln_f32(x) * 1.442_695_040_888_963_4_f32
}

#[allow(dead_code)]
#[inline]
pub fn det_pow_f32(base: f32, exp: f32) -> f32 {
    if base <= 0.0 {
        return if exp == 0.0 { 1.0 } else { 0.0 };
    }
    det_exp_f32(exp * det_ln_f32(base))
}

/// Pure-Rust zero-libm atan(f32) on all finite inputs (max err < 2e-7).
#[allow(dead_code)]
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

#[allow(dead_code)]
#[inline]
pub fn det_atan2_f32(y: f32, x: f32) -> f32 {
    if y.is_nan() || x.is_nan() {
        return f32::NAN;
    }
    const PI: f32 = std::f32::consts::PI;
    const FRAC_PI_2: f32 = std::f32::consts::FRAC_PI_2;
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

#[allow(dead_code)]
#[inline]
pub fn det_acos_f32(x: f32) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    let xc = x.clamp(-1.0, 1.0);
    let s = det_sqrt_f32((1.0 - xc * xc).max(0.0));
    det_atan2_f32(s, xc)
}

/// Pure-integer bit-exact IEEE-754 binary32 -> binary16 round-to-nearest-even.
#[allow(dead_code)]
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

/// Pure-integer bit-exact IEEE-754 binary16 -> binary32 decode.
#[allow(dead_code)]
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

/// Canonical WebGPU-Core RGB9E5 packer with strict `e <= 31` clamp & NaN/Inf sanitization (round-half-to-even).
#[allow(dead_code)]
#[inline]
pub fn pack_rgb9e5(r: f32, g: f32, b: f32) -> u32 {
    #[inline]
    fn sanitize(v: f32) -> f32 {
        if v.is_nan() || v <= 0.0 {
            0.0
        } else if v > 65408.0 {
            65408.0
        } else {
            v
        }
    }
    let r = sanitize(r);
    let g = sanitize(g);
    let b = sanitize(b);
    let m = r.max(g).max(b);
    if m == 0.0 {
        return 0;
    }
    let exp_bits = ((m.to_bits() >> 23) & 0xFF) as i32 - 127;
    let mut e = (exp_bits + 16).clamp(0, 31);
    let mut scale = f32::from_bits(((127 + (24 - e)) as u32) << 23);
    let mut mr = det_round_rne_i32(r * scale);
    let mut mg = det_round_rne_i32(g * scale);
    let mut mb = det_round_rne_i32(b * scale);
    if mr == 512 || mg == 512 || mb == 512 {
        if e < 31 {
            e += 1;
            scale = f32::from_bits(((127 + (24 - e)) as u32) << 23);
            mr = det_round_rne_i32(r * scale);
            mg = det_round_rne_i32(g * scale);
            mb = det_round_rne_i32(b * scale);
        }
    }
    let mr = mr.clamp(0, 511) as u32;
    let mg = mg.clamp(0, 511) as u32;
    let mb = mb.clamp(0, 511) as u32;
    mr | (mg << 9) | (mb << 18) | ((e as u32) << 27)
}

#[allow(dead_code)]
#[inline]
pub fn unpack_rgb9e5(w: u32) -> [f32; 3] {
    let e = ((w >> 27) & 31) as i32;
    let scale = f32::from_bits(((127 + (e - 24)) as u32) << 23);
    [
        ((w & 511) as f32) * scale,
        (((w >> 9) & 511) as f32) * scale,
        (((w >> 18) & 511) as f32) * scale,
    ]
}

// ---------------------------------------------------------------------------
// Canonical Cross-Submodule Shared ABI Types (Synced 1:1 with WorldSimCore v2)
// ---------------------------------------------------------------------------

/// Pure-integer 64-entry Q15 sine LUT (0 host `libm`, 0 FMA) for gust phase modulation.
#[allow(dead_code)]
pub const WIND_SIN_LUT_64_Q15: [i16; 64] = [
    0, 3212, 6393, 9512, 12539, 15446, 18204, 20787, 23170, 25330, 27245, 28898, 30273, 31357,
    32138, 32610, 32767, 32610, 32138, 31357, 30273, 28898, 27245, 25330, 23170, 20787, 18204,
    15446, 12539, 9512, 6393, 3212, 0, -3212, -6393, -9512, -12539, -15446, -18204, -20787,
    -23170, -25330, -27245, -28898, -30273, -31357, -32138, -32610, -32767, -32610, -32138,
    -31357, -30273, -28898, -27245, -25330, -23170, -20787, -18204, -15446, -12539, -9512, -6393,
    -3212,
];

/// Unified L2 Atmospheric Wind Profile (32 B exact POD, signed `alt_m`, no padding).
/// Byte-identical to `world_sim_v2/seams_sandbox_parallel.rs::SimWindProfile32`.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimWindProfile32 {
    pub base_wind_q8: [i16; 3],
    pub gust_amp_q8: u16,
    /// Altitude shear multiplier, Q8, at 8 knots 640 m apart (0..=4,480 m), linear between knots.
    pub alt_shear_lut_q8: [i16; 8],
    /// 0 = Atmosphere, 1 = VacuumSpace (exact 0 wind).
    pub realm_surface_mode: u8,
    pub weather_rev_lo: u8,
    pub gust_phase_q16: u16,
    pub thermal_updraft_q8: i16,
    /// Clockwise turn of the horizontal wind at 4,480 m, Q8 degrees, growing linearly from 0 m.
    pub ekman_veer_q8: i16,
}

const _: () = assert!(std::mem::size_of::<SimWindProfile32>() == 32);
const _: () = assert!(std::mem::align_of::<SimWindProfile32>() == 16);
const _: () = {
    use std::mem::offset_of;
    assert!(offset_of!(SimWindProfile32, base_wind_q8) == 0);
    assert!(offset_of!(SimWindProfile32, gust_amp_q8) == 6);
    assert!(offset_of!(SimWindProfile32, alt_shear_lut_q8) == 8);
    assert!(offset_of!(SimWindProfile32, realm_surface_mode) == 24);
    assert!(offset_of!(SimWindProfile32, weather_rev_lo) == 25);
    assert!(offset_of!(SimWindProfile32, gust_phase_q16) == 26);
    assert!(offset_of!(SimWindProfile32, thermal_updraft_q8) == 28);
    assert!(offset_of!(SimWindProfile32, ekman_veer_q8) == 30);
};

#[allow(dead_code)]
impl SimWindProfile32 {
    /// Canonical 32 B little-endian POD byte serialization.
    pub fn to_pod_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out[0..2].copy_from_slice(&self.base_wind_q8[0].to_le_bytes());
        out[2..4].copy_from_slice(&self.base_wind_q8[1].to_le_bytes());
        out[4..6].copy_from_slice(&self.base_wind_q8[2].to_le_bytes());
        out[6..8].copy_from_slice(&self.gust_amp_q8.to_le_bytes());
        for i in 0..8 {
            let off = 8 + i * 2;
            out[off..off + 2].copy_from_slice(&self.alt_shear_lut_q8[i].to_le_bytes());
        }
        out[24] = self.realm_surface_mode;
        out[25] = self.weather_rev_lo;
        out[26..28].copy_from_slice(&self.gust_phase_q16.to_le_bytes());
        out[28..30].copy_from_slice(&self.thermal_updraft_q8.to_le_bytes());
        out[30..32].copy_from_slice(&self.ekman_veer_q8.to_le_bytes());
        out
    }

    /// `None` for a `realm_surface_mode` other than 0 and 1. Every other bit pattern is a valid value.
    pub fn from_pod_bytes(bytes: &[u8; 32]) -> Option<Self> {
        if bytes[24] > 1 {
            return None;
        }
        let mut shear = [0i16; 8];
        for i in 0..8 {
            let off = 8 + i * 2;
            shear[i] = i16::from_le_bytes([bytes[off], bytes[off + 1]]);
        }
        Some(Self {
            base_wind_q8: [
                i16::from_le_bytes([bytes[0], bytes[1]]),
                i16::from_le_bytes([bytes[2], bytes[3]]),
                i16::from_le_bytes([bytes[4], bytes[5]]),
            ],
            gust_amp_q8: u16::from_le_bytes([bytes[6], bytes[7]]),
            alt_shear_lut_q8: shear,
            realm_surface_mode: bytes[24],
            weather_rev_lo: bytes[25],
            gust_phase_q16: u16::from_le_bytes([bytes[26], bytes[27]]),
            thermal_updraft_q8: i16::from_le_bytes([bytes[28], bytes[29]]),
            ekman_veer_q8: i16::from_le_bytes([bytes[30], bytes[31]]),
        })
    }

    /// Pure integer non-FMA L2 wind query supporting signed `alt_m: i16` (caves/valleys `y < 0`
    /// clamp to the 0 m knot), 64-entry Q15 sine-LUT gusting, and local FD1 perturbation.
    #[inline]
    pub fn sample_wind_q8(&self, alt_m: i16, indoor_blocks_weather: bool, fd1_local_q8: [i16; 3]) -> [i16; 3] {
        if self.realm_surface_mode == 1 {
            return [0, 0, 0];
        }
        if indoor_blocks_weather {
            return [fd1_local_q8[0] >> 2, fd1_local_q8[1] >> 2, fd1_local_q8[2] >> 2];
        }
        let a = (alt_m as i32).clamp(0, 4_480);
        let k = (a / 640).min(6);
        let f = a - k * 640;
        let lut = &self.alt_shear_lut_q8;
        let (k0, k1) = (lut[k as usize] as i32, lut[k as usize + 1] as i32);
        let shear_q8 = k0 + (k1 - k0) * f / 640;
        let gust_sin_q15 = WIND_SIN_LUT_64_Q15[((self.gust_phase_q16 >> 10) & 63) as usize] as i32;
        let gust_q8 = ((self.gust_amp_q8 as i32) * gust_sin_q15) >> 15;
        let mut hx = ((self.base_wind_q8[0] as i32 * shear_q8) >> 8) + gust_q8;
        let mut hz = ((self.base_wind_q8[2] as i32 * shear_q8) >> 8) + (gust_q8 >> 1);
        // Veer angle in 1/65,536 turns: 92,160 = 360 degrees in Q8.
        let turn = (self.ekman_veer_q8 as i64 * a as i64 * 65_536 / (4_480 * 92_160)) as i32;
        if turn != 0 {
            let sin_q15 = |p: i32| {
                let i = ((p >> 10) & 63) as usize;
                let t = p & 1_023;
                (WIND_SIN_LUT_64_Q15[i] as i32 * (1_024 - t) + WIND_SIN_LUT_64_Q15[(i + 1) & 63] as i32 * t) >> 10
            };
            let (sn, cs) = (sin_q15(turn) as i64, sin_q15(turn + 16_384) as i64);
            let (x, z) = (hx as i64, hz as i64);
            hx = ((x * cs - z * sn) >> 15) as i32;
            hz = ((z * cs + x * sn) >> 15) as i32;
        }
        let wx = hx + (fd1_local_q8[0] as i32);
        let wy = (((self.base_wind_q8[1] as i32) * shear_q8) >> 8)
            + (self.thermal_updraft_q8 as i32)
            + (fd1_local_q8[1] as i32);
        let wz = hz + (fd1_local_q8[2] as i32);
        [
            wx.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            wy.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            wz.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        ]
    }
}

/// 4 B acoustic path label of `PortalAcousticCacheV2`. `dist_q2` is 0..=254 in 0.25 m steps (0 to 63.50 m) and
/// `loss_db_q1` 0..=254 in 0.5 dB steps; 255 is unreachable in both. `hops_and_flags`: bits 0-1 hops, bit 2
/// `open_direct`, bit 3 valid, bits 4-7 the door in the destination room's own list. `path_id`: bits 0-3 the
/// destination room, bit 7 the slot.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PortalPath32 {
    pub dist_q2: u8,
    pub loss_db_q1: u8,
    pub hops_and_flags: u8,
    pub path_id: u8,
}

const _: () = assert!(std::mem::size_of::<PortalPath32>() == 4);
const _: () = {
    use std::mem::{align_of, offset_of};
    assert!(align_of::<PortalPath32>() == 1);
    assert!(offset_of!(PortalPath32, dist_q2) == 0);
    assert!(offset_of!(PortalPath32, loss_db_q1) == 1);
    assert!(offset_of!(PortalPath32, hops_and_flags) == 2);
    assert!(offset_of!(PortalPath32, path_id) == 3);
};

#[allow(dead_code)]
impl PortalPath32 {
    /// Empty slot or unreachable room. Readers test bit 3.
    pub const NONE: Self = Self { dist_q2: 255, loss_db_q1: 255, hops_and_flags: 0, path_id: 0 };

    #[inline]
    pub const fn to_u32(self) -> u32 {
        (self.dist_q2 as u32)
            | ((self.loss_db_q1 as u32) << 8)
            | ((self.hops_and_flags as u32) << 16)
            | ((self.path_id as u32) << 24)
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        (self.hops_and_flags & 8) != 0
    }

    /// Distance in 0.25 m and loss in 0.5 dB, or `None` when there is no path.
    pub fn sums(self) -> Option<(u32, u32)> {
        self.is_valid().then_some((self.dist_q2 as u32, self.loss_db_q1 as u32))
    }
}

/// 24 B cross-realm BS3 acoustic link, byte-identical in OpsStudio O8.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bs3PortalLink24 {
    pub entry_plane: u8,
    pub exit_plane: u8,
    pub entry_room: u8,
    pub exit_room: u8,
    pub open_q8: u8,
    pub loss_db_q1: u8,
    pub exit_portal: u8,
    pub flags: u8,
    pub rot_s3: u32,
    pub entry_pos_q2: [i16; 3],
    pub exit_pos_q2: [i16; 3],
}

const _: () = assert!(std::mem::size_of::<Bs3PortalLink24>() == 24);
const _: () = {
    use std::mem::{align_of, offset_of};
    assert!(align_of::<Bs3PortalLink24>() == 4);
    assert!(offset_of!(Bs3PortalLink24, entry_plane) == 0);
    assert!(offset_of!(Bs3PortalLink24, exit_plane) == 1);
    assert!(offset_of!(Bs3PortalLink24, entry_room) == 2);
    assert!(offset_of!(Bs3PortalLink24, exit_room) == 3);
    assert!(offset_of!(Bs3PortalLink24, open_q8) == 4);
    assert!(offset_of!(Bs3PortalLink24, loss_db_q1) == 5);
    assert!(offset_of!(Bs3PortalLink24, exit_portal) == 6);
    assert!(offset_of!(Bs3PortalLink24, flags) == 7);
    assert!(offset_of!(Bs3PortalLink24, rot_s3) == 8);
    assert!(offset_of!(Bs3PortalLink24, entry_pos_q2) == 12);
    assert!(offset_of!(Bs3PortalLink24, exit_pos_q2) == 18);
};

/// Canonical 2,256 B Top-2 Pareto `PortalAcousticCacheV2` (byte-identical to `world_sim_v2/seams_sandbox_parallel.rs`).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct PortalAcousticCacheV2 {
    pub icell_id: u32,
    pub sound_portal_rev: u32,
    pub flags: u32,
    pub bs3_link_count: u32,
    pub pairs: [[[PortalPath32; 2]; 16]; 16],
    pub bs3_links: [Bs3PortalLink24; 8],
}

const _: () = assert!(std::mem::size_of::<PortalAcousticCacheV2>() == 2256);
const _: () = assert!(std::mem::align_of::<PortalAcousticCacheV2>() == 16);
const _: () = {
    use std::mem::offset_of;
    assert!(offset_of!(PortalAcousticCacheV2, icell_id) == 0);
    assert!(offset_of!(PortalAcousticCacheV2, sound_portal_rev) == 4);
    assert!(offset_of!(PortalAcousticCacheV2, flags) == 8);
    assert!(offset_of!(PortalAcousticCacheV2, bs3_link_count) == 12);
    assert!(offset_of!(PortalAcousticCacheV2, pairs) == 16);
    assert!(offset_of!(PortalAcousticCacheV2, bs3_links) == 2064);
};

#[allow(dead_code)]
impl PortalAcousticCacheV2 {
    pub const fn zeroed() -> Self {
        Self {
            icell_id: 0,
            sound_portal_rev: 0,
            flags: 0,
            bs3_link_count: 0,
            pairs: [[[PortalPath32::NONE; 2]; 16]; 16],
            bs3_links: [Bs3PortalLink24 {
                entry_plane: 0,
                exit_plane: 0,
                entry_room: 0,
                exit_room: 0,
                open_q8: 0,
                loss_db_q1: 0,
                exit_portal: 0,
                flags: 0,
                rot_s3: 0,
                entry_pos_q2: [0; 3],
                exit_pos_q2: [0; 3],
            }; 8],
        }
    }

    #[inline]
    pub fn max_hearing_passes(&self, src: usize, dst: usize, intra_dist_q2: u8, max_dist_q2: u8, max_loss_q1: u8) -> bool {
        // A test of the two stored labels only. Use hearing::Snapshot for speech witnesses.
        if src >= 16 || dst >= 16 {
            return false;
        }
        let candidates = self.pairs[src][dst];
        for p in candidates {
            if !p.is_valid() {
                continue;
            }
            // A sum of 255 or more is out of range: reject it, never clamp it.
            let total_d = p.dist_q2 as u16 + intra_dist_q2 as u16;
            if total_d < 255 && total_d <= max_dist_q2 as u16 && p.loss_db_q1 < 255 && p.loss_db_q1 <= max_loss_q1 {
                return true;
            }
        }
        false
    }
}

/// Up to 16 rooms with up to 16 doors each, as directed edges. Every door needs its reverse edge.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct PortalGraph16 {
    pub deg: [u8; 16],
    pub to: [[u8; 16]; 16],
    pub dist_dm: [[u16; 16]; 16],
    pub loss_db_q1: [[u8; 16]; 16],
}

#[allow(dead_code)]
impl PortalGraph16 {
    pub const fn new() -> Self {
        Self { deg: [0; 16], to: [[0; 16]; 16], dist_dm: [[0; 16]; 16], loss_db_q1: [[0; 16]; 16] }
    }

    /// Add one door as its two directed edges.
    pub fn add_door(&mut self, a: usize, b: usize, dist_dm: u16, loss_db_q1: u8) {
        for (u, v) in [(a, b), (b, a)] {
            let e = self.deg[u] as usize;
            assert!(e < 16, "a room has at most 16 doors");
            self.to[u][e] = v as u8;
            self.dist_dm[u][e] = dist_dm;
            self.loss_db_q1[u][e] = loss_db_q1;
            self.deg[u] += 1;
        }
    }

    /// Index in room `v`'s own list of the door that leads back to `u` through edge `ei`.
    fn exit_portal(&self, u: usize, ei: usize) -> u8 {
        let v = self.to[u][ei] as usize;
        let nth = self.to[u][..ei].iter().filter(|&&n| n as usize == v).count();
        (0..self.deg[v] as usize)
            .filter(|&j| self.to[v][j] as usize == u)
            .nth(nth)
            .expect("every door has its reverse edge") as u8
    }

    /// Reference for [`Self::pareto_row`]: every walk of at most 3 doors from `u` to `dst`, as (sum of edge
    /// distances, sum of losses), without the walks of which a sum reaches 255.
    fn walks(&self, u: usize, dst: usize, hops: u8, (d, l): (u32, u32), out: &mut Vec<(u32, u32)>) {
        if d >= 255 || l >= 255 {
            return;
        }
        if u == dst {
            out.push((d, l));
        }
        if hops == 3 {
            return;
        }
        for e in 0..self.deg[u] as usize {
            let ed = (self.dist_dm[u][e] as u32 * 2 + 4) / 5;
            self.walks(self.to[u][e] as usize, dst, hops + 1, (d + ed, l + self.loss_db_q1[u][e] as u32), out);
        }
    }

    /// Least loss, then nearest if strictly shorter, by exhaustive search. The historical
    /// two-label build can disagree when a discarded prefix alone avoids a 255 sentinel.
    pub fn exhaustive_pair(&self, src: usize, dst: usize) -> [Option<(u32, u32)>; 2] {
        let mut all = Vec::new();
        self.walks(src, dst, 0, (0, 0), &mut all);
        let quiet = all.iter().copied().min_by_key(|p| (p.1, p.0));
        let near = quiet.and_then(|q| all.iter().copied().filter(|p| p.0 < q.0).min());
        [quiet, near]
    }

    /// Historical two-label row used by G7 and G13's uniform shortcut. Each edge rounds up
    /// to 0.25 m. At most three hops, stopping a path at a sum of 255. General G13 speech
    /// uses hearing::Snapshot. O8 now enumerates every prefix before certifying a row.
    /// Returns the row and the directed edges visited.
    pub fn pareto_row(&self, src: usize) -> ([[PortalPath32; 2]; 16], u64) {
        let mut row = [[PortalPath32::NONE; 2]; 16];
        row[src][0] = PortalPath32 { dist_q2: 0, loss_db_q1: 0, hops_and_flags: 8 | 4, path_id: 0 };
        let (mut frontier, mut work) = (1u16 << src, 0u64);
        for hop in 1..=3u8 {
            let prev = row;
            let mut next = 0u16;
            while frontier != 0 {
                let u = frontier.trailing_zeros() as usize;
                frontier &= frontier - 1;
                for ei in 0..self.deg[u] as usize {
                    work += 1;
                    let v = self.to[u][ei] as usize;
                    let ed = (self.dist_dm[u][ei] as u32 * 2 + 4) / 5;
                    let el = self.loss_db_q1[u][ei] as u32;
                    for p in prev[u].iter().filter(|p| p.is_valid()) {
                        let (d, l) = (p.dist_q2 as u32 + ed, p.loss_db_q1 as u32 + el);
                        if d >= 255 || l >= 255 {
                            continue;
                        }
                        let direct = u8::from(hop == 1 && el <= 6) << 2;
                        let cand = PortalPath32 {
                            dist_q2: d as u8,
                            loss_db_q1: l as u8,
                            hops_and_flags: hop | direct | 8 | self.exit_portal(u, ei) << 4,
                            path_id: 0,
                        };
                        if pareto2_insert(&mut row[v], cand) {
                            next |= 1 << v;
                        }
                    }
                }
            }
            frontier = next;
        }
        for (dst, pair) in row.iter_mut().enumerate() {
            for (slot, p) in pair.iter_mut().enumerate().filter(|(_, p)| p.is_valid()) {
                p.path_id = dst as u8 | (slot as u8) << 7;
            }
        }
        (row, work)
    }
}

/// Slot 0 = least loss (ties: shorter), slot 1 = shortest path strictly shorter than slot 0, else `NONE`.
#[allow(dead_code)]
fn pareto2_insert(pair: &mut [PortalPath32; 2], c: PortalPath32) -> bool {
    let covers = |a: &PortalPath32, b: &PortalPath32| a.dist_q2 <= b.dist_q2 && a.loss_db_q1 <= b.loss_db_q1;
    if pair.iter().any(|p| p.is_valid() && covers(p, &c)) {
        return false;
    }
    let mut kept = [c, PortalPath32::NONE, PortalPath32::NONE];
    let mut n = 1;
    for p in pair.iter().filter(|p| p.is_valid() && !covers(&c, p)) {
        kept[n] = *p;
        n += 1;
    }
    let best = *kept[..n].iter().min_by_key(|p| (p.loss_db_q1, p.dist_q2)).expect("kept holds c");
    let near = kept[..n].iter().filter(|p| p.dist_q2 < best.dist_q2).min_by_key(|p| (p.dist_q2, p.loss_db_q1));
    let next = [best, near.copied().unwrap_or(PortalPath32::NONE)];
    let changed = next != *pair;
    *pair = next;
    changed
}

// ---------------------------------------------------------------------------
// Deterministic PRNG, FNV-1a Hashing & Paired Interleaved AB/BA Timing
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct SplitMix64(pub u64);

#[allow(dead_code)]
impl SplitMix64 {
    #[inline]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    #[inline]
    pub fn f32_01(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / 16_777_216.0)
    }

    #[inline]
    pub fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32_01()
    }
}

pub const FNV_OFFSET: u64 = 0xCBF2_9CE4_8422_2325;
pub const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;

#[allow(dead_code)]
#[inline]
pub fn fnv_mix_u64(h: u64, v: u64) -> u64 {
    let mut x = h;
    for b in v.to_le_bytes() {
        x ^= b as u64;
        x = x.wrapping_mul(FNV_PRIME);
    }
    x
}

#[allow(dead_code)]
#[inline]
pub fn fnv_mix_u32(h: u64, v: u32) -> u64 {
    let mut x = h;
    for b in v.to_le_bytes() {
        x ^= b as u64;
        x = x.wrapping_mul(FNV_PRIME);
    }
    x
}

#[allow(dead_code)]
#[inline]
pub fn fnv_mix_f32(h: u64, v: f32) -> u64 {
    fnv_mix_u32(h, canon_zero_f32(v).to_bits())
}

#[allow(dead_code)]
#[inline]
pub fn pct_reduction(base: f64, opt: f64) -> f64 {
    if base <= 0.0 {
        0.0
    } else {
        100.0 * (base - opt) / base
    }
}

#[allow(dead_code)]
#[inline]
pub fn pct_reduction_u64(base: u64, opt: u64) -> f64 {
    if base == 0 {
        0.0
    } else {
        100.0 * (base as f64 - opt as f64) / (base as f64)
    }
}

/// Paired interleaved AB / BA benchmark returning `(median_base_us, median_opt_us)`. Every call of an arm,
/// the warm-up included, must return the same digest, so an arm resets its own state on every call.
#[allow(dead_code)]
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
    let run = paired_rounds(rounds, iters, false, |_| run_base(), |_| run_opt());
    (run.base_us, run.v2_us)
}

/// Times and full-output digests of `paired_bench_hashed`.
#[derive(Clone, Copy, Debug)]
pub struct PairedRun {
    pub base_us: f64,
    pub v2_us: f64,
    pub base_digest: u64,
    pub v2_digest: u64,
}

/// `paired_bench` for kernels whose digest covers every output. Each arm runs its work when it is called
/// with `false`; called with `true` it only returns the digest of the outputs that its last call left. That
/// digest is taken outside the timed section after the warm-up and after every round, and must not change.
pub fn paired_bench_hashed<FB, FO>(rounds: usize, iters: usize, run_base: FB, run_opt: FO) -> PairedRun
where
    FB: FnMut(bool) -> u64,
    FO: FnMut(bool) -> u64,
{
    paired_rounds(rounds, iters, true, run_base, run_opt)
}

fn paired_rounds<FB, FO>(
    rounds: usize,
    iters: usize,
    hashed: bool,
    mut run_base: FB,
    mut run_opt: FO,
) -> PairedRun
where
    FB: FnMut(bool) -> u64,
    FO: FnMut(bool) -> u64,
{
    fn arm<F: FnMut(bool) -> u64>(run: &mut F, n: usize, hashed: bool, seen: &mut [Option<u64>; 2]) -> f64 {
        let t0 = Instant::now();
        for _ in 0..n {
            same_call_digest(&mut seen[0], black_box(run(false)));
        }
        let us = t0.elapsed().as_nanos() as f64 / (1000.0 * n as f64);
        if hashed {
            same_call_digest(&mut seen[1], run(true));
        }
        us
    }
    let r = rounds.max(5);
    let n = iters.max(1);
    let (mut base_seen, mut opt_seen) = ([None; 2], [None; 2]);
    // Warmup pair
    same_call_digest(&mut base_seen[0], black_box(run_base(false)));
    same_call_digest(&mut opt_seen[0], black_box(run_opt(false)));
    if hashed {
        same_call_digest(&mut base_seen[1], run_base(true));
        same_call_digest(&mut opt_seen[1], run_opt(true));
    }

    let mut base_us = Vec::with_capacity(r);
    let mut opt_us = Vec::with_capacity(r);
    for round in 0..r {
        if (round & 1) == 0 {
            base_us.push(arm(&mut run_base, n, hashed, &mut base_seen));
            opt_us.push(arm(&mut run_opt, n, hashed, &mut opt_seen));
        } else {
            opt_us.push(arm(&mut run_opt, n, hashed, &mut opt_seen));
            base_us.push(arm(&mut run_base, n, hashed, &mut base_seen));
        }
    }
    base_us.sort_by(|a, b| a.total_cmp(b));
    opt_us.sort_by(|a, b| a.total_cmp(b));
    PairedRun {
        base_us: base_us[r / 2],
        v2_us: opt_us[r / 2],
        base_digest: base_seen[1].unwrap_or(0),
        v2_digest: opt_seen[1].unwrap_or(0),
    }
}

// ---------------------------------------------------------------------------
// Kernel Registry, ABI Gate & CLI Runner
// ---------------------------------------------------------------------------

pub fn run_all_kernels() -> Vec<KernelResult> {
    let mut out = Vec::with_capacity(18);
    out.extend(anime_cinema_vfx::run_all());
    out.extend(city_crowd_biome::run_all());
    out.extend(nav_tactical_ai::run_all());
    out.extend(creatures_openworld::run_all());
    out
}

pub fn run_kernel_by_id(id: &str) -> Option<KernelResult> {
    anime_cinema_vfx::run_by_id(id)
        .or_else(|| city_crowd_biome::run_by_id(id))
        .or_else(|| nav_tactical_ai::run_by_id(id))
        .or_else(|| creatures_openworld::run_by_id(id))
}

pub fn check_all_abi() -> usize {
    anime_cinema_vfx::abi_proof_count()
        + city_crowd_biome::abi_proof_count()
        + nav_tactical_ai::abi_proof_count()
        + creatures_openworld::abi_proof_count()
}

/// Owner target for the CPU, work and memory cuts. It sets the label and nothing else.
pub const SAVINGS_TARGET_PCT: f64 = 70.0;

/// What each kernel is compared with. "m6: <what>" is an M6 code path and "standard: <name>" is a fair
/// standard algorithm that bills the same things. "uncached" repeats work that an engine keeps, and
/// "synthetic" is any other comparison: the two arms do different work or count by different rules.
/// No saving against the last two may be published. A name can have parts for the parts of a kernel, each
/// with its prefix and divided by "; ". One uncached or synthetic part leaves the kernel without a fair baseline.
pub const BASELINES: [(&str, &str); 18] = [
    ("G1", "standard: full-resolution 8-sector Kuwahara, every actor posed"),
    ("G2", "standard: all 16 ID taps kept, full-frame readback and encode, dense Viterbi"),
    ("G3", "standard: node-graph rig that keeps every node value, plain depth-first refusal search"),
    ("G4", "synthetic: full-quad flipbooks, light grid without the Hi-T mask; m6: dense live particle list"),
    ("G5", "standard: 16-segment dual-rail ribbons, 1 KiB tree meter, 49-tap gather where a pixel is blurred"),
    ("G6", "standard: f32 depth raster of the same size, per-pixel box test"),
    ("G7", "standard: 6 m grid crowd, dense trample layers, full Floyd-Warshall; m6: all-pairs lean of 64"),
    ("G8", "standard: direct residual and height at the same 512 warm Newton nodes with planar IS7 damping"),
    ("G9", "m6: 128 x 72 x 64 froxel grid in two RGBA16F textures; standard: every shelter box tested"),
    ("G10", "standard: merged rectangles, exact bounds, three-way rejection, separate half-plane clips and packed CoW"),
    ("G11", "standard: full reverse Dijkstra per edit"),
    ("G12", "m6: NavGraph::locate grid; standard: scalar StateTree"),
    ("G13", "uncached"), // exhaustive EQS, all-pairs sight and a path search per sound, every tick
    ("G14", "m6: two_bone plus a coxa step; standard: Frenet spine, per-tick gait scan, 60-edge slime"),
    ("G15", "standard: 1 m uniform grid, exact exponentials and Newton catenary, two draw records per fading unit"),
    ("G16", "standard: linear probe textures, one copy per probe, 32x32 cube probes"),
    ("G17", "standard: waves per swimmer, a lens test per tick, plain Golomb-Rice cells, a disk of blocks, 8 sweep steps"),
    ("G18", "standard: bodies sorted into cells, every decal and light per tile, 8-leaf BVH once per tile, packed sky, RGBA16F and R16F"),
];

/// Expected digest of each kernel. Both tables are filled once, in the pin step after every lane has
/// merged. An empty table is not checked; a filled one must hold every kernel.
pub const PINNED_DIGEST: &[(&str, u64)] = &[
    ("G1", 0xad2b3429cbd5ebb7),
    ("G2", 0xfa961772c069d465),
    ("G3", 0x65dde2d9881f9e30),
    ("G4", 0xbf376bd2c6b41556),
    ("G5", 0xb7e571f2de3600af),
    ("G6", 0x1532bd64e890e66c),
    ("G7", 0x5dd376dabe4e68ee),
    ("G8", 0xffc27e26654c40a4),
    ("G9", 0x4795a7ac3e566795),
    ("G10", 0x5569963649432867),
    ("G11", 0xa1da5839fdea0df0),
    ("G12", 0xd28cbada3d233c1f),
    ("G13", 0x420d8b1914959a2a),
    ("G14", 0x78e67bf17eb790cd),
    ("G15", 0x3744764d6298a14c),
    ("G16", 0x8ff37890bfa30ca6),
    ("G17", 0x256a9cd6ca7e99e3),
    ("G18", 0xb3871a298bb8d49c),
];
/// Expected `[baseline_work, v2_work, baseline_bytes, v2_bytes]` of each kernel.
pub const PINNED_COUNTS: &[(&str, [u64; 4])] = &[
    ("G1", [3876180, 142112, 7174080, 1864232]),
    ("G2", [3488496, 574218, 1221888, 502596]),
    ("G3", [18968, 18968, 162800, 69632]),
    ("G4", [1087936, 196250, 741888, 568392]),
    ("G5", [593296, 240544, 2814976, 529896]),
    ("G6", [577388, 22524, 178176, 73760]),
    ("G7", [571328, 330271, 1032324, 319984]),
    ("G8", [8128, 4360, 21784, 21784]),
    ("G9", [1114112, 89983, 9564304, 755552]),
    ("G10", [2403, 2119, 36928, 13512]),
    ("G11", [56654, 5131, 65024, 38912]),
    ("G12", [28393, 8588, 828928, 277888]),
    ("G13", [646128, 184644, 44960, 74032]),
    ("G14", [115744, 12224, 131588, 153932]),
    ("G15", [12073, 9330, 130236, 105794]),
    ("G16", [88224, 46863, 336392, 243240]),
    ("G17", [36018, 18231, 599143, 317772]),
    ("G18", [90301, 70372, 3294146, 1840856]),
];

pub fn baseline(id: &str) -> &'static str {
    BASELINES.iter().find(|b| b.0 == id).expect("every kernel names its baseline").1
}

/// `cuts` holds the CPU, work and memory cuts that exist for the kernel.
pub fn savings_label(baseline: &str, cuts: &[f64]) -> &'static str {
    if !baseline.split("; ").all(|part| part.starts_with("m6: ") || part.starts_with("standard: ")) {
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
/// term, one digest in every timing call, is asserted by `same_call_digest` while the rounds run.
pub fn correct_ok(r: &KernelResult) -> bool {
    correct_against(r, PINNED_DIGEST, PINNED_COUNTS)
}

/// One arm must return the same digest on every call, from the warm-up on.
#[inline]
fn same_call_digest(seen: &mut Option<u64>, got: u64) {
    let first = *seen.get_or_insert(got);
    assert!(first == got, "a timing call returned digest 0x{got:016x}, the first one 0x{first:016x}");
}

/// A failed assert is a correctness failure, so the process ends with 1 and not with Rust's 101.
fn exit_1_on_panic() {
    std::panic::set_hook(Box::new(|info| {
        eprintln!("correctness failure: {info}");
        std::process::exit(1);
    }));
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
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn compute_overall_digest(results: &[KernelResult]) -> u64 {
    let mut h = FNV_OFFSET;
    for r in results {
        for b in r.id.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(FNV_PRIME);
        }
        h = fnv_mix_u64(h, r.digest);
        h = fnv_mix_u64(h, r.baseline_work);
        h = fnv_mix_u64(h, r.v2_work);
        h = fnv_mix_u64(h, r.baseline_bytes);
        h = fnv_mix_u64(h, r.v2_bytes);
        h = fnv_mix_u32(h, if r.invariant_ok { 1 } else { 0 });
    }
    h
}

fn print_json(results: &[KernelResult], all_passed: bool) {
    let overall = compute_overall_digest(results);
    let abi_count = check_all_abi();
    println!("{{");
    println!("  \"suite\": \"world_render_core_v2\",");
    println!("  \"schema_version\": \"{}\",", SCHEMA_VERSION);
    println!("  \"kernel_count\": {},", results.len());
    println!("  \"abi_proof_count\": {},", abi_count);
    println!("  \"all_passed\": {},", all_passed);
    println!("  \"savings_target_pct\": {SAVINGS_TARGET_PCT:.1},");
    println!("  \"overall_state_digest\": \"0x{:016x}\",", overall);
    println!("  \"state_digest\": \"0x{:016x}\",", overall);
    println!("  \"kernels\": [");
    for (idx, r) in results.iter().enumerate() {
        let comma = if idx + 1 < results.len() { "," } else { "" };
        println!("    {{");
        println!("      \"id\": \"{}\",", json_escape(r.id));
        println!("      \"name\": \"{}\",", json_escape(r.name));
        println!("      \"subsystem\": \"{}\",", json_escape(r.subsystem));
        println!("      \"passed\": {},", correct_ok(r));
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
        println!("      \"invariant_ok\": {},", r.invariant_ok);
        println!("      \"notes\": \"{}\"", json_escape(&r.notes));
        println!("    }}{}", comma);
    }
    println!("  ]");
    println!("}}");
}

fn print_text(results: &[KernelResult], all_passed: bool) {
    let overall = compute_overall_digest(results);
    println!(
        "Sapphire M7 WorldRenderCore v2 ({} kernels, {} ABI proofs, digest=0x{:016x})",
        results.len(),
        check_all_abi(),
        overall
    );
    println!(
        "{:<4} {:<34} {:>10} {:>10} {:>8} {:>8} {:>8} {:>5}  {}",
        "ID", "Kernel", "Base(us)", "V2(us)", "CPU%", "Work%", "Mem%", "Inv", "Savings (baseline)"
    );
    for r in results {
        println!(
            "{:<4} {:<34} {:>10.2} {:>10.2} {:>7.2}% {:>7.2}% {:>7.2}% {:>5}  {} ({})",
            r.id,
            r.name,
            r.baseline_us,
            r.v2_us,
            r.cpu_reduction_pct,
            r.work_reduction_pct,
            r.mem_reduction_pct,
            if r.invariant_ok { "OK" } else { "FAIL" },
            kernel_label(r),
            baseline(r.id)
        );
    }
    println!(
        "Summary: {}/{} kernels correct | status={}",
        results.iter().filter(|r| correct_ok(r)).count(),
        results.len(),
        if all_passed { "PASS" } else { "FAIL" }
    );
}

fn main() {
    exit_1_on_panic();
    let args: Vec<String> = env::args().collect();
    if args.len() == 2 && args[1] == "--vat-hold" {
        return creatures_openworld::vat_hold_benchmark();
    }
    if args.len() == 2 && args[1] == "--hearing-witness" {
        return hearing::print_witness();
    }
    if args.len() == 2 && args[1] == "--hearing" {
        return hearing::benchmark();
    }
    let mut json_mode = false;
    let mut check_abi_only = false;
    let mut single_kernel: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json_mode = true,
            "--text" => json_mode = false,
            "--check-abi" => check_abi_only = true,
            "--kernel" | "--gate" => {
                if i + 1 >= args.len() {
                    eprintln!("missing argument for {}", args[i]);
                    process::exit(2);
                }
                single_kernel = Some(args[i + 1].clone());
                i += 1;
            }
            other => {
                eprintln!("unknown argument: {}", other);
                process::exit(2);
            }
        }
        i += 1;
    }

    if check_abi_only {
        let count = check_all_abi();
        println!("ABI OK ({} compile-time proofs verified)", count);
        return;
    }

    let results = if let Some(ref kid) = single_kernel {
        match run_kernel_by_id(kid) {
            Some(r) => vec![r],
            None => {
                eprintln!("unknown kernel id: {}", kid);
                process::exit(2);
            }
        }
    } else {
        run_all_kernels()
    };

    let expected_count_ok = single_kernel.is_some() || results.len() == 18;
    let all_passed = expected_count_ok && results.iter().all(correct_ok);
    if json_mode {
        print_json(&results, all_passed);
    } else {
        print_text(&results, all_passed);
    }
    if !all_passed {
        process::exit(1);
    }
}

#[cfg(test)]
mod root_tests {
    use super::*;

    #[test]
    fn det_math_sin_cos_exp_ln_cbrt_sqrt_accuracy() {
        for i in -200..=200 {
            let x = (i as f32) * 0.137;
            let (s, c) = det_sin_cos_f32(x);
            let norm = s * s + c * c;
            assert!((norm - 1.0).abs() < 2e-6, "sin^2+cos^2 drift at {x}: {norm}");
        }
        for &v in &[0.001f32, 0.25, 1.0, 2.7182817, 16.5, 1234.5] {
            let sq = det_sqrt_f32(v);
            assert!((sq * sq - v).abs() / v < 1e-6);
            let cb = det_cbrt_f32(v);
            assert!((cb * cb * cb - v).abs() / v < 2e-6);
            let el = det_exp_f32(det_ln_f32(v));
            assert!((el - v).abs() / v < 3e-6, "exp(ln({v})) = {el}");
        }
        assert_eq!(det_ceil_isqrt_u64(0), 0);
        assert_eq!(det_ceil_isqrt_u64(16), 4);
        assert_eq!(det_ceil_isqrt_u64(17), 5);
    }

    #[test]
    fn det_f16_and_rgb9e5_roundtrip_and_clamp() {
        for &v in &[0.0f32, 0.5, 1.0, -3.25, 65504.0] {
            let h = f32_to_f16_bits(v);
            assert_eq!(f16_bits_to_f32(h), v);
        }
        // Extreme HDR input > 65472.0 must clamp without overflowing e==32 to black!
        let w = pack_rgb9e5(100_000.0, 100_000.0, 100_000.0);
        let u = unpack_rgb9e5(w);
        assert!(u[0] > 60_000.0 && u[1] > 60_000.0 && u[2] > 60_000.0);
    }

    #[test]
    fn det_atan2_acos_quadrants() {
        let half_pi = std::f32::consts::FRAC_PI_2;
        assert!((det_atan2_f32(1.0, 0.0) - half_pi).abs() < 1e-6);
        assert!((det_atan2_f32(-1.0, 0.0) + half_pi).abs() < 1e-6);
        assert!((det_acos_f32(0.0) - half_pi).abs() < 1e-6);
        assert!(det_acos_f32(1.0).abs() < 1e-6);
        assert!((det_acos_f32(-1.0) - std::f32::consts::PI).abs() < 1e-6);
    }

    #[test]
    fn det_math_special_values_subnormals_and_overflow_safety() {
        // Subnormal f64 sqrt (2^-1074 -> 2^-537)
        let sub64 = f64::from_bits(1);
        let sq64 = det_sqrt_f64(sub64);
        assert!((sq64 * sq64 - sub64).abs() <= sub64 * 1e-12);
        // Subnormal f32 cbrt + Inf/NaN
        let sub32 = f32::from_bits(1);
        let cb32 = det_cbrt_f32(sub32);
        assert!((cb32 * cb32 * cb32 - sub32).abs() / sub32 < 1e-5);
        assert_eq!(det_cbrt_f32(f32::INFINITY), f32::INFINITY);
        assert!(det_cbrt_f32(f32::NAN).is_nan());
        // ln(+Inf) == +Inf, ln(NaN) == NaN
        assert_eq!(det_ln_f32(f32::INFINITY), f32::INFINITY);
        assert!(det_ln_f32(f32::NAN).is_nan());
        // Overflow-safe integer rounding
        assert_eq!(det_floor_i32(-2_147_483_904.0), i32::MIN);
        assert_eq!(det_round_rne_i32(f32::INFINITY), i32::MAX);
        assert_eq!(det_round_rne_i32(f32::NEG_INFINITY), i32::MIN);
        assert_eq!(det_floor_i32(f32::NAN), 0);
        // NaN propagation in atan2 / acos
        assert!(det_atan2_f32(1.0, f32::NAN).is_nan());
        assert!(det_atan2_f32(f32::NAN, 1.0).is_nan());
        assert!(det_acos_f32(f32::NAN).is_nan());
        // pack_rgb9e5 sanitizes NaN and +Inf cleanly
        assert_eq!(pack_rgb9e5(f32::NAN, 0.0, 0.0), 0);
        let u_inf = unpack_rgb9e5(pack_rgb9e5(f32::INFINITY, 1.0, 0.0));
        assert!(u_inf[0] > 60_000.0 && u_inf[0].is_finite());
        // Huge angle sin/cos stays finite & normalized
        let (sh, ch) = det_sin_cos_f32(1.0e20);
        assert!(sh.is_finite() && ch.is_finite());
        assert!((sh * sh + ch * ch - 1.0).abs() < 1e-5);
        assert!(det_sin_cos_f32(f32::NAN).0.is_nan());
        // Canonical shared POD ABI check
        let mut wp = SimWindProfile32::default();
        wp.base_wind_q8 = [256, 0, -128];
        wp.alt_shear_lut_q8 = [256; 8];
        let bytes = wp.to_pod_bytes();
        assert_eq!(SimWindProfile32::from_pod_bytes(&bytes), Some(wp));
    }

    #[test]
    fn det_sin_cos_absolute_error_up_to_1e5() {
        // The reference is the host's f64 sine; only this test uses it.
        let mut rng = SplitMix64::new(0x51C0);
        let mut worst = 0.0f64;
        for i in 0..200_000 {
            let span = [1.0f32, 200.0, 100_000.0][i % 3];
            let x = rng.f32_range(-span, span);
            let (s, c) = det_sin_cos_f32(x);
            worst = worst.max((s as f64 - (x as f64).sin()).abs()).max((c as f64 - (x as f64).cos()).abs());
        }
        assert!(worst <= 1.2e-7, "sin/cos absolute error {worst:e}");
    }

    #[test]
    fn wind_knots_and_ekman_veer() {
        let mut p = SimWindProfile32 {
            base_wind_q8: [2560, 0, 0],
            alt_shear_lut_q8: [256, 320, 384, 448, 512, 576, 640, 768],
            ..Default::default()
        };
        // Knots are exact, the span between them is linear and both ends clamp.
        for k in 0..8 {
            assert_eq!(p.sample_wind_q8(k as i16 * 640, false, [0; 3])[0] as i32, 10 * p.alt_shear_lut_q8[k] as i32);
        }
        assert_eq!(p.sample_wind_q8(320, false, [0; 3])[0], 2880);
        assert_eq!(p.sample_wind_q8(-200, false, [0; 3])[0], 2560);
        assert_eq!(p.sample_wind_q8(4_500, false, [0; 3])[0], 7680);
        // The unit is 1/256 degree of total turn at 4,480 m, clockwise from above: +X turns into +Z.
        p.alt_shear_lut_q8 = [256; 8];
        p.ekman_veer_q8 = 90 * 256;
        assert_eq!(p.sample_wind_q8(0, false, [0; 3]), [2560, 0, 0]);
        let near = |got: [i16; 3], want: [i32; 3]| (0..3).all(|c| (got[c] as i32 - want[c]).abs() <= 2);
        assert!(near(p.sample_wind_q8(4_480, false, [0; 3]), [0, 0, 2560]));
        assert!(near(p.sample_wind_q8(2_240, false, [0; 3]), [1810, 0, 1810]));
        // The gust turns with the wind; the local FD1 field does not.
        p.base_wind_q8 = [0; 3];
        p.gust_amp_q8 = 1024;
        p.gust_phase_q16 = 16 << 10;
        assert!(near(p.sample_wind_q8(4_480, false, [7, 0, 0]), [-511 + 7, 0, 1023]));
        // Bytes 30..32 carry the veer: a nonzero value loads.
        assert_eq!(SimWindProfile32::from_pod_bytes(&p.to_pod_bytes()), Some(p));
        assert_eq!(p.to_pod_bytes()[30..32], (90i16 * 256).to_le_bytes());
    }

    #[test]
    fn wind_profile_refuses_an_unknown_surface_mode() {
        let good = SimWindProfile32 { base_wind_q8: [256, 0, -128], ..Default::default() }.to_pod_bytes();
        for mode in 0..=255u8 {
            let mut bytes = good;
            bytes[24] = mode;
            let loaded = SimWindProfile32::from_pod_bytes(&bytes);
            assert_eq!(loaded.map(|p| p.to_pod_bytes()), (mode <= 1).then_some(bytes), "mode {mode}");
        }
    }

    #[test]
    fn portal_row_equals_the_exhaustive_three_hop_search() {
        let mut rng = SplitMix64::new(0xA0D1);
        for _ in 0..60 {
            let mut g = PortalGraph16::new();
            for _ in 0..20 {
                let (a, b) = ((rng.next_u32() % 16) as usize, (rng.next_u32() % 16) as usize);
                if a != b {
                    // Within 21 m and 42 dB three edges cannot reach 255, so the row is exact.
                    g.add_door(a, b, (rng.next_u32() % 210 + 1) as u16, (rng.next_u32() % 84) as u8);
                }
            }
            for src in 0..16 {
                let (row, _) = g.pareto_row(src);
                for dst in 0..16 {
                    assert_eq!(row[dst].map(PortalPath32::sums), g.exhaustive_pair(src, dst), "{src}->{dst}");
                    assert!(row[dst].iter().all(|p| p.is_valid() || *p == PortalPath32::NONE));
                    for (slot, p) in row[dst].iter().enumerate().filter(|(_, p)| p.is_valid()) {
                        assert_eq!(p.path_id as usize, dst | slot << 7);
                        let door = (p.hops_and_flags >> 4) as usize;
                        assert!(src == dst || door < g.deg[dst] as usize);
                    }
                }
            }
        }
    }

    #[test]
    fn portal_row_rounds_each_edge_and_never_clamps() {
        let mut g = PortalGraph16::new();
        for (a, b, dm, loss) in [(0, 1, 11, 6), (1, 2, 11, 7), (2, 3, 11, 0), (3, 4, 11, 0), (5, 6, 360, 0), (6, 7, 360, 0)] {
            g.add_door(a, b, dm, loss);
        }
        let row = g.pareto_row(0).0;
        assert_eq!((row[3][0].dist_q2, row[3][0].hops_and_flags & 3), (15, 3), "5 + 5 + 5, not ceil(13.2)");
        assert!(!row[4][0].is_valid(), "4 hops");
        // One hop is an open door at a loss of 3 dB, and not at 3.5 dB or over two hops.
        assert_eq!(row[1][0].hops_and_flags & 4, 4);
        assert_eq!(g.pareto_row(1).0[2][0].hops_and_flags & 4, 0);
        assert_eq!(g.pareto_row(2).0[4][0].hops_and_flags & 4, 0);
        // 72 m does not fit in 63.50 m, so the room is unreachable and no range test passes.
        assert_eq!(g.pareto_row(5).0[7], [PortalPath32::NONE; 2]);
        let mut c = PortalAcousticCacheV2::zeroed();
        c.pairs[5] = g.pareto_row(5).0;
        assert!(!c.max_hearing_passes(5, 7, 0, 254, 254));
        assert!(c.max_hearing_passes(5, 6, 110, 254, 0), "36 m + 27.5 m = 63.5 m");
        assert!(!c.max_hearing_passes(5, 6, 111, 255, 0), "a sum of 255 is out of range");
    }

    #[test]
    fn hashed_bench_digests_the_outputs_of_every_round() {
        let (mut out, mut calls) = ([0u64; 2], 0u64);
        let run = paired_bench_hashed(5, 2, |_| 7, |hash| {
            if hash {
                return fnv_mix_u64(FNV_OFFSET, out[0] ^ out[1]);
            }
            calls += 1;
            out = [3, 5];
            1
        });
        assert_eq!((run.base_digest, run.v2_digest), (7, fnv_mix_u64(FNV_OFFSET, 6)));
        assert_eq!(calls, 11, "the hash call does not run the work");
    }

    #[test]
    #[should_panic(expected = "a timing call returned digest")]
    fn hashed_bench_rejects_an_output_that_changes() {
        let mut out = 0u64;
        paired_bench_hashed(5, 1, |_| 7, |hash| {
            if !hash {
                out += 1;
                return 1;
            }
            out
        });
    }

    #[test]
    fn all_abi_proofs_nonzero() {
        assert!(check_all_abi() >= 64);
    }

    #[test]
    fn all_18_kernels_correct_and_bit_deterministic() {
        let (r1, r2) = (run_all_kernels(), run_all_kernels());
        assert_eq!((r1.len(), r2.len()), (18, 18));
        assert_eq!(compute_overall_digest(&r1), compute_overall_digest(&r2));
        for (idx, (a, b)) in r1.iter().zip(r2.iter()).enumerate() {
            assert_eq!(a.id, format!("G{}", idx + 1));
            assert!(correct_ok(a), "{} is not correct ({})", a.id, a.notes);
            assert_eq!(a.digest, b.digest, "{} digest changed between two runs", a.id);
            assert_eq!(
                [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
                [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes],
                "{} counts changed between two runs",
                a.id
            );
        }
    }

    #[test]
    fn savings_only_set_the_label() {
        for fair in ["m6: x", "standard: x", "m6: x; standard: y"] {
            assert_eq!(savings_label(fair, &[70.0, 70.0, 70.0]), "meets target");
            for cuts in [[69.9, 99.0, 99.0], [99.0, 69.9, 99.0], [99.0, 99.0, 69.9]] {
                assert_eq!(savings_label(fair, &cuts), "below target");
            }
            assert_eq!(savings_label(fair, &[99.0]), "meets target"); // a cut that does not exist is left out
        }
        for unfair in ["synthetic", "uncached", "synthetic: x", "synthetic: x; m6: y", "m6: x; synthetic: y", "m6: x; uncached: y"] {
            assert_eq!(savings_label(unfair, &[99.0, 99.0, 99.0]), "no fair baseline");
        }
    }

    #[test]
    fn correct_ok_reads_the_invariant_and_the_pins_only() {
        let mut r = KernelResult {
            id: "G1",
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
        let (digests, counts) = ([("G1", 0xD1)], [("G1", [10, 9, 8, 7])]);
        assert!(correct_against(&r, &[], &[]) && correct_against(&r, &digests, &counts));
        (r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct) = (99.0, 99.0, 99.0);
        assert!(correct_against(&r, &digests, &counts));
        assert!(!correct_against(&r, &[("G1", 0xD2)], &counts), "wrong digest");
        for i in 0..4 {
            let mut wrong = counts;
            wrong[0].1[i] += 1;
            assert!(!correct_against(&r, &digests, &wrong), "wrong count {i}");
        }
        assert!(!correct_against(&r, &[("G2", 0xD1)], &counts), "kernel without a pin");
        r.invariant_ok = false;
        assert!(!correct_against(&r, &digests, &counts));
    }

    #[test]
    fn every_kernel_names_its_baseline() {
        for (i, (id, name)) in BASELINES.iter().enumerate() {
            assert_eq!(*id, format!("G{}", i + 1));
            let named = |part: &str| {
                part.split_once(": ").is_some_and(|(kind, what)| {
                    matches!(kind, "m6" | "standard" | "uncached" | "synthetic") && !what.is_empty()
                })
            };
            assert!(matches!(*name, "uncached" | "synthetic") || name.split("; ").all(named), "{id} {name}");
        }
        let unfair = BASELINES.iter().filter(|b| savings_label(b.1, &[99.0]) == "no fair baseline").map(|b| b.0);
        assert_eq!(unfair.collect::<Vec<_>>(), ["G4", "G13"]);
    }

    #[test]
    #[should_panic(expected = "a timing call returned digest")]
    fn a_round_with_another_digest_fails() {
        let mut calls = 0u64;
        paired_bench(1, 1, || 1, || {
            calls += 1;
            calls
        });
    }

    #[test]
    #[should_panic(expected = "a timing call returned digest")]
    fn a_warm_up_with_another_digest_fails() {
        let mut calls = 0u64;
        paired_bench(5, 1, || 1, || {
            calls += 1;
            calls.min(2)
        });
    }

    #[test]
    #[should_panic(expected = "a timing call returned digest")]
    fn an_arm_that_alternates_inside_a_round_fails() {
        // The warm-up and the last call of every round of two return 1, the other calls 0.
        let mut calls = 0u64;
        paired_bench(5, 2, || 1, || {
            calls += 1;
            calls & 1
        });
    }
}
