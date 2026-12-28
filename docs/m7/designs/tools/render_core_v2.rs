#![forbid(unsafe_code)]
//! Sapphire M7 — RenderCore v2 12-Kernel SOTA Benchmark, ABI & WGSL Contract Suite.
//!
//! Standalone zero-external-crate Rust (`std` only, `#![forbid(unsafe_code)]`, 0 FMA, 0 libm).
//! Compiles offline with:
//!   rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/render_core_v2.rs
//!
//! Implements all 12 bit-deterministic WebGPU-Core rendering kernels (R1..R12):
//!   R1  frame_graph_v2_pso          Equal-descriptor transient pool in pass order (M6 rule) + buffer slab + full-state PSO validator
//!   R2  cluster_cull_v2             2-phase multi-mip Hi-Z + exact normal cone + subpixel + 1,024B 4K DirtyTile + Blelloch (WGSL: phase 1 only)
//!   R3  draw_sort_v2                DrawKey64 cold 64b LSD Radix + in-place dirty bundle repair + StateShadowEncoder
//!   R4  bindless_table_v2_hero_rig  WebGPU-Core texture_2d_array + 2-way DirectMappedEpochCache<16> + HeroLightRig16 + 2-span coalescer
//!   R5  light_cluster_v2            Active-tile 2.5D Z-bin + 16x9 u64x4 masks for lights
//!   R6  vsm_cache_v2                VsmPte64 + 7,680 B page table uniform for 1,744 pages + l0/l1 dirty masks + toroidal scroll + outward f16 D16
//!   R7  gi1_v3_radiance_chebyshev   16x8x16 non-straddling 4x4x4 Morton bricks + ZH2 + Chebyshev^3 + bilinear 2D 3-cascade RC
//!   R8  atmo_lut_v2_tsr_17d         Sky-view LUT + quarter-res clouds + PQ-10000 or Sqrt-Reinhard-16k history codec + bloom
//!   R9  meshlet_dag_v2              Sibling-group monotonic SSE DAG (48 B group bounds, every node tested) + 12B oct20/uv14 + 8B pulled codec + u8 local IB
//!   R10 terrain_clipmap_v2_impostor Fixed-stack CDLOD, edge_corner_lock:u8 beside cutouts only + 3-tap W13 snap + TreeClusterExact40 + 350m impostors
//!   R11 mat_stream_vfx_ui_safety_v2 Analytic MaterialStreamingV2 LRU + Decals + UiAtlasBatchV2 + Zone A_overflow + R16Float FTZ
//!   R12 wgsl_contract_gate          Nested-comment WGSL lexer that allocates nothing + WebGPU-Core/std140/NaN/variable memory verifier
//!
//! CLI flags:
//!   --text (default)     Human summary table
//!   --json               Machine-readable JSON report
//!   --kernel <R1..R12>   Run a single kernel (alias: --gate <R1..R12>)
//!   --check-abi          Verify compile-time and runtime ABI layout invariants
//!   --dump-wgsl <dir>    Export all embedded WebGPU-Core WGSL kernels to <dir>
//!   --dump-dfg <dir>     Bake the R11 DFG ROM and write the physical-domain comparison CSV
//!   --test               Compiled via `rustc --test` for exhaustive unit/ABI proofs

#[path = "wgsl_rules.rs"]
mod wgsl_rules;
#[path = "lighting/dfg.rs"]
mod dfg;

use std::cell::Cell;
use std::f32::consts::PI;
use std::fs;
use std::hint::black_box;
use std::mem::{align_of, offset_of, size_of};
use std::path::{Path, PathBuf};
use std::time::Instant;
use wgsl_rules::{
    is_banned_wgsl_name, is_wgsl_exponent, is_wgsl_line_break, is_wgsl_texture_type, is_wgsl_type_name, WgslLexer, WgslMemory, WgslNesting, WgslTokens,
    WGSL_IS_IDENT,
};

// ---------------------------------------------------------------------------
// Deterministic Zero-FMA / Zero-libm Pure-Rust Math Library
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

/// Pure-integer exact floor(f32) -> i32 (no host libm; non-finite & overflow-safe).
#[inline]
pub fn det_floor_i32(x: f32) -> i32 {
    if !x.is_finite() {
        return if x.is_nan() {
            0
        } else if x < 0.0 {
            i32::MIN
        } else {
            i32::MAX
        };
    }
    if x >= (i32::MAX as f32) {
        return i32::MAX;
    }
    if x <= (i32::MIN as f32) {
        return i32::MIN;
    }
    let t = x as i32;
    if (t as f32) > x {
        t.saturating_sub(1)
    } else {
        t
    }
}

/// Pure-integer exact ceil(f32) -> i32 (no host libm; non-finite & overflow-safe).
#[inline]
pub fn det_ceil_i32(x: f32) -> i32 {
    if !x.is_finite() {
        return if x.is_nan() {
            0
        } else if x < 0.0 {
            i32::MIN
        } else {
            i32::MAX
        };
    }
    if x >= (i32::MAX as f32) {
        return i32::MAX;
    }
    if x <= (i32::MIN as f32) {
        return i32::MIN;
    }
    let t = x as i32;
    if (t as f32) < x {
        t.saturating_add(1)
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

/// Pure-integer exact floor(f64) -> f64 (no host libm).
#[inline]
pub fn det_floor_f64(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    if x >= 4_503_599_627_370_496.0 || x <= -4_503_599_627_370_496.0 {
        return canon_zero_f64(x);
    }
    let t = x as i64;
    let tf = t as f64;
    canon_zero_f64(if tf > x { tf - 1.0 } else { tf })
}

/// Pure-integer round-half-away-from-zero f32 -> f32 (matching Rust f32::round, 0 libm).
#[inline]
pub fn det_round_f32(x: f32) -> f32 {
    if !x.is_finite() {
        return x;
    }
    if x >= 8_388_608.0 || x <= -8_388_608.0 {
        return canon_zero_f32(x);
    }
    // `ax - f` is exact here. `ax + 0.5` is not: it rounds the largest f32 below 0.5 up to 1.0.
    let ax = x.abs();
    let f = det_floor_f32(ax);
    let s = if ax - f >= 0.5 { f + 1.0 } else { f };
    canon_zero_f32(if x < 0.0 { -s } else { s })
}

/// Pure-integer round-to-nearest-even f32 -> i32 (no host libm; non-finite & overflow-safe).
#[inline]
pub fn det_round_rne_i32(x: f32) -> i32 {
    if !x.is_finite() {
        return if x.is_nan() {
            0
        } else if x < 0.0 {
            i32::MIN
        } else {
            i32::MAX
        };
    }
    if x >= (i32::MAX as f32) {
        return i32::MAX;
    }
    if x <= (i32::MIN as f32) {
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

/// Pure-Rust zero-libm IEEE-754 f32 sqrt via bit-seeded Newton-Raphson (0 external symbols).
#[inline]
pub fn det_sqrt_f32(x: f32) -> f32 {
    if !(x > 0.0) {
        return if x == 0.0 { 0.0 } else { f32::NAN };
    }
    if !x.is_finite() {
        return x;
    }
    let xd = x as f64;
    let bits = xd.to_bits();
    let guess_bits = (bits >> 1).wrapping_add(0x1FF8_0000_0000_0000);
    let mut g = f64::from_bits(guess_bits);
    g = 0.5 * (g + xd / g);
    g = 0.5 * (g + xd / g);
    g = 0.5 * (g + xd / g);
    g = 0.5 * (g + xd / g);
    g as f32
}

/// Pure-Rust zero-libm IEEE-754 f64 sqrt via bit-seeded Newton-Raphson (5 iters, error about 1 ULP).
#[inline]
pub fn det_sqrt_f64(x: f64) -> f64 {
    if !(x > 0.0) {
        return if x == 0.0 { 0.0 } else { f64::NAN };
    }
    if !x.is_finite() {
        return x;
    }
    // Scale up f64 subnormals so exponent bit seed stays strictly normal
    let (xn, post_scale) = if x < 2.225_073_858_507_201_4e-308 {
        (x * 1.801_439_850_948_198_4e16, 7.450_580_596_923_828e-9)
    } else {
        (x, 1.0)
    };
    let bits = xn.to_bits();
    let guess_bits = (bits >> 1).wrapping_add(0x1FF8_0000_0000_0000);
    let mut g = f64::from_bits(guess_bits);
    g = 0.5 * (g + xn / g);
    g = 0.5 * (g + xn / g);
    g = 0.5 * (g + xn / g);
    g = 0.5 * (g + xn / g);
    g = 0.5 * (g + xn / g);
    g * post_scale
}

const INV_FRAC_PI_2: f64 = 0.636_619_772_367_581_4;
const PI_2_HI: f64 = 1.570_796_326_794_896_6;
const PI_2_LO: f64 = 6.123_233_995_736_766e-17;

/// Pure-Rust zero-libm range-reduced sin & cos with Payne-Hanek u128 power-of-2 reduction for large |x|.
#[inline]
pub fn det_sin_cos_f32(x: f32) -> (f32, f32) {
    if !x.is_finite() {
        return (f32::NAN, f32::NAN);
    }
    let (r, q, out_sign) = if x.abs() < 8_388_608.0 {
        let xd = x as f64;
        let q_f = xd * INV_FRAC_PI_2;
        let q = if q_f >= 0.0 {
            (q_f + 0.5) as i64
        } else {
            (q_f - 0.5) as i64
        };
        let qf = q as f64;
        ((xd - qf * PI_2_HI) - qf * PI_2_LO, q, 1.0f64)
    } else {
        // 256 fractional bits of 2/pi (MSB first) for exact zero-libm Payne-Hanek reduction up to f32::MAX.
        const INV_PI_2_WORDS: [u64; 4] = [
            0xa2f9_836e_4e44_1529,
            0xfc27_57d1_f534_ddc0,
            0xdb62_9599_3c43_9041,
            0xfe51_63ab_debb_c561,
        ];
        let xb = x.to_bits();
        let out_sign = if (xb >> 31) != 0 { -1.0f64 } else { 1.0f64 };
        let exp = ((xb >> 23) & 0xFF) as i32 - 127;
        let mant = u128::from((xb & 0x007F_FFFF) | 0x0080_0000);
        let shift = (exp - 23).max(0) as u32;
        let d = shift.saturating_sub(3);
        let w = (d >> 6) as usize;
        let b = d & 63;
        let shl = |hi: u64, lo: u64, k: u32| -> u64 {
            if k == 0 {
                hi
            } else {
                (hi << k) | (lo >> (64 - k))
            }
        };
        let top64 = shl(INV_PI_2_WORDS[w], INV_PI_2_WORDS[w + 1], b);
        let bot64 = shl(INV_PI_2_WORDS[w + 1], INV_PI_2_WORDS[w + 2], b);
        let chunk = ((u128::from(top64) << 64) | u128::from(bot64)) >> 24;
        let prod = mant * chunk;
        let frac_bits = 104 + d - shift;
        let mut q = ((prod >> frac_bits) & 3) as i64;
        let frac_mask = (1u128 << frac_bits) - 1;
        let frac_u64 = ((prod & frac_mask) >> (frac_bits - 64)) as u64;
        let mut frac = (frac_u64 as f64) * 5.421_010_862_427_522e-20;
        if frac >= 0.5 {
            frac -= 1.0;
            q = (q + 1) & 3;
        }
        (frac * PI_2_HI, q, out_sign)
    };
    let (s, c) = trig_pair(r);
    let (sv, cv) = match q.rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    };
    (canon_zero_f32((out_sign * sv) as f32), canon_zero_f32(cv as f32))
}

#[inline]
fn trig_pair(r: f64) -> (f64, f64) {
    let r2 = r * r;
    // Degree-9 minimax sin & Degree-8 minimax cos on [-pi/4, pi/4]
    let s = r * (1.0 + r2 * (-0.166_666_666_666_666_66 + r2 * (0.008_333_333_333_333_333 + r2 * (-0.000_198_412_698_412_698_4 + r2 * 2.755_731_922_398_589e-6))));
    let c = 1.0 + r2 * (-0.5 + r2 * (0.041_666_666_666_666_664 + r2 * (-0.001_388_888_888_888_889 + r2 * 2.480_158_730_158_73e-5)));
    (s, c)
}

#[inline]
pub fn det_sin_f32(x: f32) -> f32 {
    det_sin_cos_f32(x).0
}

#[inline]
pub fn det_cos_f32(x: f32) -> f32 {
    det_sin_cos_f32(x).1
}

/// Pure-Rust zero-libm exp(f32) via range reduction x = k*ln(2) + r, |r| <= ln(2)/2.
/// Flushes to zero for x <= -88.72, where the exact result is a subnormal or smaller.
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
                            + r * (0.001_388_888_888_888_889 + r * 0.000_198_412_698_412_698_4))))));
    let scale_bits = ((k + 1023) as u64) << 52;
    let scale = f64::from_bits(scale_bits);
    (p * scale) as f32
}

/// Pure-Rust zero-libm natural logarithm ln(f32) for x > 0.
#[inline]
pub fn det_ln_f32(x: f32) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    if !(x > 0.0) {
        return if x == 0.0 { f32::NEG_INFINITY } else { f32::NAN };
    }
    if x.is_infinite() {
        return f32::INFINITY;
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

#[inline]
pub fn det_log2_f32(x: f32) -> f32 {
    det_ln_f32(x) * 1.442_695_040_888_963_4_f32
}

#[inline]
pub fn det_pow_f32(base: f32, exp: f32) -> f32 {
    if exp == 0.0 {
        return 1.0;
    }
    if base.is_nan() || exp.is_nan() {
        return f32::NAN;
    }
    if base == 0.0 {
        return if exp < 0.0 { f32::INFINITY } else { 0.0 };
    }
    if base < 0.0 {
        return 0.0;
    }
    det_exp_f32(exp * det_ln_f32(base))
}

#[inline]
pub fn det_atan_f32(x: f32) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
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
    if y.is_nan() || x.is_nan() {
        return f32::NAN;
    }
    const FRAC_PI_2: f32 = std::f32::consts::FRAC_PI_2;
    if y.is_infinite() && x.is_infinite() {
        let sy = if y > 0.0 { 1.0 } else { -1.0 };
        return if x > 0.0 {
            sy * std::f32::consts::FRAC_PI_4
        } else {
            sy * (3.0 * std::f32::consts::FRAC_PI_4)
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

#[inline]
pub fn det_to_radians(deg: f32) -> f32 {
    deg * (PI / 180.0)
}

#[inline]
pub fn det_to_degrees(rad: f32) -> f32 {
    rad * (180.0 / PI)
}

// ---------------------------------------------------------------------------
// Deterministic PRNG (SplitMix64) & Canonical FNV-1a Digest
// ---------------------------------------------------------------------------

const MASTER_SEED: u64 = 0x5A99_410E_0007_0001;
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy)]
struct SplitMix64(u64);

impl SplitMix64 {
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
    fn unit_vec3(&mut self) -> [f32; 3] {
        let z = self.f32_range(-1.0, 1.0);
        let phi = self.f32_range(0.0, 2.0 * PI);
        let r = det_sqrt_f32((1.0 - z * z).max(0.0));
        let (sp, cp) = det_sin_cos_f32(phi);
        [r * cp, r * sp, z]
    }
}

#[derive(Clone, Copy)]
struct Digest(u64);

impl Digest {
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
        // Canonicalize -0.0 -> +0.0 for cross-arch bit-exactness.
        let bits = if v == 0.0 { 0u32 } else { v.to_bits() };
        self.push_u32(bits);
    }

    fn finish(self) -> u64 {
        self.0
    }
}

// Digest of each kernel: every field of every element it puts out, in index order.

fn digest_r1(bytes: [u64; 3], rt_slots: &[u16], buf_offsets: &[u32], tiers: &[&[WebGpuPsoKey]], ml_union: u32) -> u64 {
    let mut d = Digest::new();
    bytes.iter().for_each(|&v| d.push_u64(v));
    rt_slots.iter().for_each(|&v| d.push_u32(u32::from(v)));
    buf_offsets.iter().for_each(|&v| d.push_u32(v));
    for keys in tiers {
        d.push_u32(keys.len() as u32);
        for k in *keys {
            let fp = k.fp_128();
            d.push_u64(fp as u64);
            d.push_u64((fp >> 64) as u64);
        }
    }
    d.push_u32(ml_union);
    d.finish()
}

fn digest_r2(visible: &[u32]) -> u64 {
    let mut d = Digest::new();
    d.push_u32(visible.len() as u32);
    visible.iter().for_each(|&id| d.push_u32(id));
    d.finish()
}

/// `cmds` has room for `cmds.len() / bundle_len.len()` words a chunk; only the used ones count.
fn digest_r3(keys: &[u64], cmds: &[u64], bundle_len: &[u32], radix_passes: u32) -> u64 {
    let mut d = Digest::new();
    keys.iter().for_each(|&k| d.push_u64(k));
    for (chunk, &len) in cmds.chunks_exact(cmds.len() / bundle_len.len()).zip(bundle_len) {
        d.push_u32(len);
        chunk[..len as usize].iter().for_each(|&w| d.push_u64(w));
    }
    d.push_u32(radix_passes);
    d.finish()
}

fn digest_r4(rigs: &[HeroLightRig16], upload_bytes: u64) -> u64 {
    let mut d = Digest::new();
    for r in rigs {
        [r.w0_oct24_weight, r.w1_tint_rgb9e5, r.w2_sss_rim, r.w3_face_ctrl].iter().for_each(|&w| d.push_u32(w));
    }
    d.push_u64(upload_bytes);
    d.finish()
}

fn digest_r5(radiance: &[[f32; 3]], state: &LightClusterV2State) -> u64 {
    let mut d = Digest::new();
    radiance.iter().flatten().for_each(|&v| d.push_f32(v));
    state.zbin_masks.iter().chain(&state.tile_masks).flatten().for_each(|&m| d.push_u64(m));
    state.tile_z_range.iter().flatten().for_each(|&z| d.push_u32(u32::from(z)));
    d.finish()
}

fn digest_r6(static_d16: &[u16], dyn_d16: &[u16], z_bounds: &[[u16; 2]], ptes: &[VsmPte64]) -> u64 {
    let mut d = Digest::new();
    static_d16.iter().chain(dyn_d16).chain(z_bounds.iter().flatten()).for_each(|&v| d.push_u32(u32::from(v)));
    for p in ptes {
        d.push_u32(u32::from(p.static_phys_xy) | (u32::from(p.dyn_phys_xy) << 16));
        d.push_u32(p.flags_gen);
    }
    d.finish()
}

fn digest_r7(irradiance: &[f32], uploaded: &[u32]) -> u64 {
    let mut d = Digest::new();
    irradiance.iter().for_each(|&v| d.push_f32(v));
    d.push_u32(uploaded.len() as u32);
    uploaded.iter().for_each(|&w| d.push_u32(w));
    d.finish()
}

fn digest_r8(image: &[[f32; 3]], agx_probe: [f32; 3]) -> u64 {
    let mut d = Digest::new();
    image.iter().chain([&agx_probe]).flatten().for_each(|&v| d.push_f32(v));
    d.finish()
}

fn digest_r9(drawn: &[u32], tris: u64, codec_errors: [f32; 2]) -> u64 {
    let mut d = Digest::new();
    d.push_u32(drawn.len() as u32);
    drawn.iter().for_each(|&id| d.push_u32(id));
    d.push_u64(tris);
    codec_errors.iter().for_each(|&v| d.push_f32(v));
    d.finish()
}

fn digest_r10(nodes: &[TerrainNodeDesc16], visible: &[(u32, TreeClusterExact40)], crowd: u32) -> u64 {
    let mut d = Digest::new();
    d.push_u32(nodes.len() as u32);
    for n in nodes {
        d.push_u32(u32::from(n.origin_patch_xz[0] as u16) | (u32::from(n.origin_patch_xz[1] as u16) << 16));
        d.push_u32(u32::from(n.min_y_q4 as u16) | (u32::from(n.max_y_q4 as u16) << 16));
        d.push_u32(n.lod_lock_morph);
        d.push_u32(n.cutout_page_idx);
    }
    d.push_u32(visible.len() as u32);
    for (id, c) in visible {
        d.push_u32(*id);
        d.push_u32(u32::from(c.anchor_x_q2) | (u32::from(c.anchor_z_q2) << 16));
        d.push_u32(u32::from(c.alive_mask) | (u32::from(c.species_id) << 16) | (u32::from(c.tint_seed) << 24));
        c.slots.iter().for_each(|&s| d.push_u32(u32::from(s)));
    }
    d.push_u32(crowd);
    d.finish()
}

fn digest_r11(pool_bytes: u64, ui_copies: u32, flash_max: u32, slots: &[MatStreamSlot], decals: &[u64], glyph_rows: &[u32]) -> u64 {
    let mut d = Digest::new();
    d.push_u64(pool_bytes);
    d.push_u32(ui_copies);
    d.push_u32(flash_max);
    slots.iter().for_each(|s| d.push_u32(u32::from(s.resident_mip)));
    decals.iter().for_each(|&m| d.push_u64(m));
    glyph_rows.iter().for_each(|&w| d.push_u32(w));
    d.finish()
}

/// The first `embedded` reports are of our own shaders. Other tools own the rest, so an edit there may move the size
/// of a file but not its findings.
fn digest_r12(reports: &[WgslAuditReport], embedded: usize) -> u64 {
    let mut d = Digest::new();
    for (i, WgslAuditReport { m, .. }) in reports.iter().enumerate() {
        if i < embedded {
            d.push_u32(m.bytes as u32);
            d.push_u32(m.lines as u32);
        }
        d.push_u32(m.textures);
        d.push_u32(m.ssbos);
        d.push_u32(m.ubos);
        d.push_u32(m.banned_hits);
        d.push_u32(m.uniform_stride_violations);
        d.push_u32(u32::from(m.nested_comment_unclosed));
        d.push_u32(m.neg_zero_bitcast_hazards);
        d.push_u32(m.nan_leaky_lt_zero_hazards);
        d.push_u32(u32::from(m.core_passed));
    }
    d.finish()
}

// ---------------------------------------------------------------------------
// Paired Interleaved A/B Benchmarking (2 Warmup + Median of 7 Runs)
// ---------------------------------------------------------------------------

/// Every round of an arm must return the same digest.
fn bench_paired_us<FB, FO>(mut base_fn: FB, mut opt_fn: FO) -> (f64, f64)
where
    FB: FnMut() -> u64,
    FO: FnMut() -> u64,
{
    for _ in 0..2 {
        black_box(base_fn());
        black_box(opt_fn());
    }
    let mut base_s = [0.0f64; 7];
    let mut opt_s = [0.0f64; 7];
    let (mut base_seen, mut opt_seen) = (None, None);
    for i in 0..7 {
        if i & 1 == 0 {
            let t0 = Instant::now();
            let base_got = black_box(base_fn());
            base_s[i] = t0.elapsed().as_secs_f64() * 1e6;

            let t1 = Instant::now();
            let opt_got = black_box(opt_fn());
            opt_s[i] = t1.elapsed().as_secs_f64() * 1e6;
            same_round_digest(&mut base_seen, base_got);
            same_round_digest(&mut opt_seen, opt_got);
        } else {
            let t1 = Instant::now();
            let opt_got = black_box(opt_fn());
            opt_s[i] = t1.elapsed().as_secs_f64() * 1e6;

            let t0 = Instant::now();
            let base_got = black_box(base_fn());
            base_s[i] = t0.elapsed().as_secs_f64() * 1e6;
            same_round_digest(&mut base_seen, base_got);
            same_round_digest(&mut opt_seen, opt_got);
        }
    }
    base_s.sort_by(|a, b| a.total_cmp(b));
    opt_s.sort_by(|a, b| a.total_cmp(b));
    (base_s[3].max(1e-3), opt_s[3].max(1e-3))
}

#[derive(Clone, Debug)]
struct KernelResult {
    id: &'static str,
    name: &'static str,
    baseline_us: f64,
    opt_us: f64,
    baseline_work: u64,
    v2_work: u64,
    baseline_bytes: u64,
    v2_bytes: u64,
    cpu_reduction_pct: f64,
    work_reduction_pct: f64,
    mem_reduction_pct: f64,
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
pub const BASELINES: [(&str, &str); 12] = [
    ("R1", "standard: M6's equal-descriptor pool, early-exit relaxation, pairwise check of packed pipeline keys"),
    ("R2", "synthetic"),
    ("R3", "uncached"),
    ("R4", "standard: 16-entry bind-group cache, one group for each history view, dirty-span upload of 64 B rigs"),
    ("R5", "m6: every light tested against a 16 x 9 x 24 froxel grid"),
    ("R6", "m6: whole cascade redrawn when its fit moved or a caster in it changed"),
    ("R7", "standard: plain trace with the same number of rays, whole probe grid uploaded"),
    ("R8", "uncached"),
    ("R9", "standard: same cull and LOD cut, 24 B float vertices and u32 indices"),
    ("R10", "m6: same CDLOD quadtree and chunk cull, 16 B a plant"),
    ("R11", "synthetic"),
    ("R12", "standard: strip comments, split into a token list, then the same rules"),
];

/// Expected digest of each kernel. Both tables are filled once, in the pin step after every lane has
/// merged. An empty table is not checked; a filled one must hold every kernel.
pub const PINNED_DIGEST: &[(&str, u64)] = &[
    ("R1", 0x089cc07cc7ad66c8),
    ("R2", 0xa0a7cf8b740e57b5),
    ("R3", 0x14fc0e36e572f4cd),
    ("R4", 0xcac797dee3a8d4d1),
    ("R5", 0xc28d6d04211cf559),
    ("R6", 0xf47c33762ed2ca93),
    ("R7", 0x2b2f5b809dee4fc2),
    ("R8", 0x08ad64a9f35d7ddf),
    ("R9", 0xdc60ad27a5e03c17),
    ("R10", 0xb978b18f51bf7f24),
    ("R11", 0xbe54f01688d1112e),
    ("R12", 0x16098ee883d9e0dc),
];
/// Expected `[baseline_work, v2_work, baseline_bytes, v2_bytes]` of each kernel.
pub const PINNED_COUNTS: &[(&str, [u64; 4])] = &[
    ("R1", [3246, 709, 39376128, 39376128]),
    ("R2", [174400, 5227, 661844, 202416]),
    ("R3", [262144, 31744, 10476416, 1267760]),
    ("R4", [8, 2, 8516, 2516]),
    ("R5", [908548, 35651, 110592, 5920]),
    ("R6", [246747, 9777, 1714421760, 265027584]),
    ("R7", [7168, 7168, 16384, 1024]),
    ("R8", [21233664, 2717316, 2359296, 418048]),
    ("R9", [17954, 17954, 883296, 459936]),
    ("R10", [13462, 13462, 800000, 125000]),
    ("R11", [36864, 1098, 44756992, 12579328]),
    ("R12", [8148400, 4583040, 25124, 2112]),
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
    savings_label(baseline(r.id), &[r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct])
}

fn correct_against(r: &KernelResult, digests: &[(&str, u64)], counts: &[(&str, [u64; 4])]) -> bool {
    r.invariant_ok
        && pin_ok(digests, r.id, r.digest)
        && pin_ok(counts, r.id, [r.baseline_work, r.v2_work, r.baseline_bytes, r.v2_bytes])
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

// ---------------------------------------------------------------------------
// Canonical #[repr(C)] Binary ABIs & Compile-Time Layout Proofs
// ---------------------------------------------------------------------------

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeroLightRig16 {
    pub w0_oct24_weight: u32,
    pub w1_tint_rgb9e5: u32,
    pub w2_sss_rim: u32,   // [sss:8 | warm_rim:8 | cool_rim:8 | rim_tint_lut_id:8]
    pub w3_face_ctrl: u32, // [yaw_clamp_pi_u8:8 | angel:8 | bangs_shadow:8 | catchlight:7 | active:1]
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalLight64 {
    pub pos_radius: [f32; 4],
    pub color_intensity: [f32; 4],
    pub dir_cone: [f32; 4],
    pub flags_pad: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VsmPte32(pub u32);

/// Separate static @5 vs dynamic @6 physical atlas coordinates + metadata (BUG-D14-01).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VsmPte64 {
    pub static_phys_xy: u16,
    pub dyn_phys_xy: u16,
    pub flags_gen: u32,
}

/// Level 0 of the shadow page table and its header: the first 3,072 B of `VsmPageTable7680`.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct VsmPageTable2LevelUbo {
    pub l0_packed_12b: [[u32; 4]; 164], // 1,744 x 12-bit entries (2,624 B)
    pub header_and_scales: [[u32; 4]; 28], // [0] = f32 bits of inv_static_pages.xy and inv_dyn_pages.xy
}

/// Uniform of the R6 fixture shader `r6_vsm_cache_v2.wgsl`, which reads `VsmPte64` from a storage buffer.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct VsmPageTableMeta {
    pub z_bounds_f16: [[u32; 4]; 128], // 512 x pack2x16float(z_min, z_max)
    pub inv_atlas_scales: [f32; 4],    // static xy, dynamic xy
}

/// Shadow page table of the product at `G0 @34`, the uniform that `r6_vsm_page_table_v2.wgsl` reads as `array<vec4<u32>, 480>`.
/// Character and World fragments already use 4 of 4 storage buffers, so the page entries live here too.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct VsmPageTable7680 {
    pub level0: VsmPageTable2LevelUbo,
    pub ptes: [VsmPte64; 384],
    pub z_bounds_f16: [[u16; 2]; 384], // pack2x16float(z_min, z_max)
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct MeshletCullDesc32 {
    pub center_radius: [f32; 4],
    pub cone_apex_oct: u32,
    pub vtx_offset: u32,
    pub idx_offset: u32,
    pub counts_slot: u32, // [vtx_cnt:8 | tri_cnt:8 | material texture-group slot:16], the slot written at upload
}

/// Both sides of the LOD cut of a meshlet. `self_*` belong to the group whose simplification made the meshlet,
/// `parent_*` to the group it is simplified in, so a parent and its children test the same numbers.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GroupLodDesc48 {
    pub self_sphere: [f32; 4],   // xyz centre, w radius
    pub parent_sphere: [f32; 4], // encloses the self_sphere of every sibling
    pub self_err: f32,           // 0 for a leaf
    pub parent_err: f32,         // DAG_ROOT_ERR for a root
    pub chunk_origin_idx: u32,
    pub child_range: u32, // [first_child:20 | child_count:3 (0 = leaf) | pos_scale_exp:4 | uv_tile_exp:2 | reserved:3]
}

/// SSBO 0 of the shipping cull shader, stride 80; it reads `.cull` for the cone and Hi-Z tests.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct MeshletNode80 {
    pub cull: MeshletCullDesc32,
    pub group: GroupLodDesc48,
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawIndirectArgs16 {
    pub vertex_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_instance: u32,
}

/// 1,024 B (8,192 bits) dirty tile bitset covering 4K 3840x2160 / 32^2 = 120 x 68 = 8,160 tiles.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyTileBitset1024 {
    pub words: [u64; 128],
}

/// Uniform of the cluster cull. The view, projection and eye are those the Hi-Z was drawn with (last
/// frame); `planes` are the current frame's.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct CullUniforms208 {
    pub planes: [[f32; 4]; 6],
    pub view_from_world: [[f32; 4]; 4], // columns
    pub proj_scale: [f32; 4],           // P00, P11, -P20, -P21: jitter and off-centre views work
    pub cam_pos_znear: [f32; 4],
    pub viewport_hiz: [f32; 4], // Hi-Z width and height (0 = the texture's), last usable mip (0 = all), screen pixels per unit at depth 1
}

/// Mip request of one material texture-group slot. A slot is reused only after three frames, because
/// the CPU reads the request two frames late.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MipFeedback8 {
    pub min_mip: u32,
    pub hits: u32, // visible meshlets; 0 means no request
}

/// SSBO 2 of the cluster cull. Each frame starts from a copy of `CullControl17936::START`.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct CullControl17936 {
    pub args: [DrawIndirectArgs16; 32],
    pub phase2_count: u32,
    pub pad: [u32; 3],
    pub dirty_tiles: DirtyTileBitset1024,
    pub feedback: [MipFeedback8; 2_048],
}

impl CullControl17936 {
    pub const START: Self = Self {
        args: [DrawIndirectArgs16 { vertex_count: 0, instance_count: 0, first_vertex: 0, first_instance: 0 }; 32],
        phase2_count: 0,
        pad: [0; 3],
        dirty_tiles: DirtyTileBitset1024 { words: [0; 128] },
        feedback: [MipFeedback8 { min_mip: u32::MAX, hits: 0 }; 2_048],
    };
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuantVtxTier0_12 {
    pub w0: u32, // pos_x: i16 | pos_y: i16
    pub w1: u32, // pos_z: i16 | oct20_lo: 16
    pub w2: u32, // oct20_hi: 4 | uv_u14: 14 | uv_v14: 14
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuantVtxTier1_8 {
    pub w0_pos_11_10_11: u32,
    pub w1_oct16_uv8x2: u32,
}

/// Unified TerrainNodeDesc16 (BUG-D15-02/03): rebase-relative 16m patches + edge_corner_lock:u8 + morph_q7.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerrainNodeDesc16 {
    pub origin_patch_xz: [i16; 2], // 4 B: rebase-relative 16 m integer patch units (+/-524 km) of the -X -Z corner
    pub min_y_q4: i16,             // 2 B: 1/16 m AABB min Y (+/-2,048 m)
    pub max_y_q4: i16,             // 2 B: 1/16 m AABB max Y (+/-2,048 m)
    // 4 B: [lod:4 (0 = 1 m grid) | edge_corner_lock:8 | cliff:1 | morph_q7:7 | splat_tile:8 | pad:4]. Lock bits are
    // N(-Z), S, E(+X), W, NE, NW, SE, SW. morph_q7 is the largest morph in the node, rounded up; 0 skips the coarse taps.
    pub lod_lock_morph: u32,
    pub cutout_page_idx: u32,      // 4 B: [cutout_table_idx:16 | height_page_id:16]
}

/// 16 trees in 40 B, the layout of `P9` (`procgen_v2/proc_pcg.rs`), which cooks it: anchor in 0.25 m steps and
/// 16 slots of `[dx_u6 | dz_u6 << 6 | yaw_u2 << 12 | scale_u2 << 14]`, within 12.5 cm on each axis.
#[repr(C, align(2))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeClusterExact40 {
    pub anchor_x_q2: u16,
    pub anchor_z_q2: u16,
    pub alive_mask: u16,
    pub species_id: u8,
    pub tint_seed: u8,
    pub slots: [u16; 16],
}

impl TreeClusterExact40 {
    #[inline]
    pub const fn pack_slot(dx_u6: u8, dz_u6: u8, yaw_u2: u8, scale_u2: u8) -> u16 {
        ((dx_u6 as u16) & 0x3F)
            | (((dz_u6 as u16) & 0x3F) << 6)
            | (((yaw_u2 as u16) & 0x03) << 12)
            | (((scale_u2 as u16) & 0x03) << 14)
    }

    #[inline]
    pub const fn unpack_slot_q8(self, slot: usize) -> Option<(u32, u32, u8, u8)> {
        if slot >= 16 || ((self.alive_mask >> slot) & 1) == 0 {
            return None;
        }
        let w = self.slots[slot];
        let dx = (w & 0x3F) as u32;
        let dz = ((w >> 6) & 0x3F) as u32;
        let yaw_u2 = ((w >> 12) & 0x03) as u8;
        let scale_u2 = ((w >> 14) & 0x03) as u8;
        let x_q8 = ((self.anchor_x_q2 as u32) << 6) + (dx << 6);
        let z_q8 = ((self.anchor_z_q2 as u32) << 6) + (dz << 6);
        Some((x_q8, z_q8, yaw_u2, scale_u2))
    }

    #[inline]
    pub fn kill_slot(&mut self, slot: usize) {
        if slot < 16 {
            self.alive_mask &= !(1u16 << slot);
        }
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TreeInstance16 {
    pub pos_xyz: [f32; 3],
    pub meta_u32: u32,
}

/// Canonical GpuVfxMeshParticle32 matching D17 P0-04.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuVfxMeshParticle32 {
    pub pos_rel: [f32; 3],
    pub scale_flags: u32,
    pub quat_smallest3: u32,
    pub rgb9e5: u32,
    pub op_k_soft: u32,
    pub aux_frame: u32,
}

/// Canonical SpellImpulse64 with explicit zero-padding layout (BUG-D39-09).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpellImpulse64 {
    pub origin_rel: [f32; 3],
    pub radius_m: f32,
    pub dir_or_axis: [f32; 3],
    pub radial_impulse_ns: f32,
    pub swirl_impulse_ns: f32,
    pub falloff_mode: u8,
    pub flags: u8,
    pub ttl_ticks: u16,
    pub realm_id: u16,
    pub epoch_gen: u16,
    pub owner_id: u32,
    pub cell_xz: [i16; 2],
    pub rebase_epoch: u16,
    pub _pad0: u16,
    pub _pad1: [u32; 2],
}

/// Canonical MaterialParamBlock128 matching test_m7_pbr_workflows.py & proc_gfx.rs offsets 0..128.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaterialParamBlock128 {
    pub base_color_factor: [f32; 4],
    pub emissive_and_alpha: [f32; 4],
    pub pbr_core: [f32; 4],
    pub specular_and_coat: [f32; 4],
    pub aniso_sss_and_cel: [f32; 4],
    pub stylized_rim_sss_color: [f32; 4],
    pub transmission_and_ext: [f32; 4],
    pub control_words: [u32; 4],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct DenseFroxelLightGridBase {
    pub cells: [[[u64; 4]; 24]; 16 * 9],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct LightClusterV2State {
    pub zbin_masks: [[u64; 4]; 32],
    pub tile_masks: [[u64; 4]; 144],
    pub tile_z_range: [[u8; 2]; 144],
}

/// One packed (mean, standard deviation) pair per desktop C0 probe.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default)]
pub struct GiMoment4 {
    pub mean_std: u32,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Post17dUniforms16 {
    pub peak_ratio: f32,
    /// 0 Khronos neutral, 1 bounded sqrt-Reinhard, 2 PQ. Not the `TonemapMode` of D12.
    pub encode_mode: u32,
    pub exposure: f32,
    pub paper_white_nits: f32,
}

/// Compile-time proof of the size, the alignment and the offset of every field of each GPU struct.
macro_rules! gpu_layouts {
    ($($name:ident: $size:literal, $align:literal { $($field:ident $at:literal),* $(,)? })*) => {
        const _: () = {
            $(
                assert!(size_of::<$name>() == $size && align_of::<$name>() == $align);
                $(assert!(offset_of!($name, $field) == $at);)*
            )*
        };
        const GPU_LAYOUTS: &[(&str, &[&str])] = &[$((stringify!($name), &[$(stringify!($field)),*])),*];
    };
}

gpu_layouts! {
    HeroLightRig16: 16, 16 { w0_oct24_weight 0, w1_tint_rgb9e5 4, w2_sss_rim 8, w3_face_ctrl 12 }
    LocalLight64: 64, 16 { pos_radius 0, color_intensity 16, dir_cone 32, flags_pad 48 }
    VsmPte64: 8, 4 { static_phys_xy 0, dyn_phys_xy 2, flags_gen 4 }
    VsmPageTable2LevelUbo: 3072, 16 { l0_packed_12b 0, header_and_scales 2624 }
    VsmPageTableMeta: 2064, 16 { z_bounds_f16 0, inv_atlas_scales 2048 }
    VsmPageTable7680: 7680, 16 { level0 0, ptes 3072, z_bounds_f16 6144 }
    MeshletCullDesc32: 32, 16 { center_radius 0, cone_apex_oct 16, vtx_offset 20, idx_offset 24, counts_slot 28 }
    GroupLodDesc48: 48, 16 {
        self_sphere 0, parent_sphere 16, self_err 32, parent_err 36, chunk_origin_idx 40, child_range 44,
    }
    MeshletNode80: 80, 16 { cull 0, group 32 }
    DrawIndirectArgs16: 16, 4 { vertex_count 0, instance_count 4, first_vertex 8, first_instance 12 }
    DirtyTileBitset1024: 1024, 16 { words 0 }
    CullUniforms208: 208, 16 { planes 0, view_from_world 96, proj_scale 160, cam_pos_znear 176, viewport_hiz 192 }
    MipFeedback8: 8, 4 { min_mip 0, hits 4 }
    CullControl17936: 17_936, 16 { args 0, phase2_count 512, pad 516, dirty_tiles 528, feedback 1552 }
    QuantVtxTier0_12: 12, 4 { w0 0, w1 4, w2 8 }
    QuantVtxTier1_8: 8, 4 { w0_pos_11_10_11 0, w1_oct16_uv8x2 4 }
    TerrainNodeDesc16: 16, 4 { origin_patch_xz 0, min_y_q4 4, max_y_q4 6, lod_lock_morph 8, cutout_page_idx 12 }
    TreeClusterExact40: 40, 2 { anchor_x_q2 0, anchor_z_q2 2, alive_mask 4, species_id 6, tint_seed 7, slots 8 }
    TreeInstance16: 16, 16 { pos_xyz 0, meta_u32 12 }
    GpuVfxMeshParticle32: 32, 16 {
        pos_rel 0, scale_flags 12, quat_smallest3 16, rgb9e5 20, op_k_soft 24, aux_frame 28,
    }
    SpellImpulse64: 64, 16 {
        origin_rel 0, radius_m 12, dir_or_axis 16, radial_impulse_ns 28, swirl_impulse_ns 32, falloff_mode 36,
        flags 37, ttl_ticks 38, realm_id 40, epoch_gen 42, owner_id 44, cell_xz 48, rebase_epoch 52, _pad0 54,
        _pad1 56,
    }
    MaterialParamBlock128: 128, 16 {
        base_color_factor 0, emissive_and_alpha 16, pbr_core 32, specular_and_coat 48, aniso_sss_and_cel 64,
        stylized_rim_sss_color 80, transmission_and_ext 96, control_words 112,
    }
    DenseFroxelLightGridBase: 110_592, 16 { cells 0 }
    LightClusterV2State: 5920, 16 { zbin_masks 0, tile_masks 1024, tile_z_range 5632 }
    GiMoment4: 4, 4 { mean_std 0 }
    Post17dUniforms16: 16, 16 { peak_ratio 0, encode_mode 4, exposure 8, paper_white_nits 12 }
}

const _: () = {
    assert!(size_of::<VsmPte32>() == 4);
    assert!(size_of::<[VsmPte32; 512]>() == 2048);
    assert!(size_of::<[[u16; 2]; 512]>() == 2048);
};

// ---------------------------------------------------------------------------
// Core Math, Octahedral, RGB9E5, and IEEE-754 FP16 (FTZ / RNE) Codecs
// ---------------------------------------------------------------------------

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
fn v3_sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn v3_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
fn v3_scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
fn v3_len(a: [f32; 3]) -> f32 {
    det_sqrt_f32(v3_dot(a, a))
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
fn sign_nz(x: f32) -> f32 {
    if x >= 0.0 { 1.0 } else { -1.0 }
}

/// Safe octahedral map [-1, 1]^2 (zero div-by-zero on (0,0,0)).
#[inline]
fn oct_encode_f32(n: [f32; 3]) -> [f32; 2] {
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    if !(l1 > 1e-12) {
        return [0.0, 0.0];
    }
    let inv = 1.0 / l1;
    let mut ox = n[0] * inv;
    let mut oy = n[1] * inv;
    if n[2] < 0.0 {
        let nx = (1.0 - oy.abs()) * sign_nz(ox);
        let ny = (1.0 - ox.abs()) * sign_nz(oy);
        ox = nx;
        oy = ny;
    }
    [ox.clamp(-1.0, 1.0), oy.clamp(-1.0, 1.0)]
}

#[inline]
fn oct_unfold_f32(o: [f32; 2]) -> [f32; 3] {
    let z = 1.0 - o[0].abs() - o[1].abs();
    let (x, y) = if z < 0.0 {
        (
            (1.0 - o[1].abs()) * sign_nz(o[0]),
            (1.0 - o[0].abs()) * sign_nz(o[1]),
        )
    } else {
        (o[0], o[1])
    };
    [x, y, z]
}

#[inline]
fn oct_decode_f32(o: [f32; 2]) -> [f32; 3] {
    v3_norm(oct_unfold_f32(o))
}

/// Round a projected SNORM coordinate in [-2047,2047] to nearest, ties away.
/// Doubling is exact. An arithmetic right shift already rounds negative odd
/// integers down, so only nonnegative values need the half-step bias.
#[inline]
fn round_oct24(x: f32) -> i32 {
    let t = (x * 2.0) as i32;
    (t >> 1) + i32::from((t > 0) & (t & 1 != 0))
}

/// Same threshold and operation order as v3_norm. The binary32 square root is one instruction on
/// both targets. Tests compare the old four f64 Newton steps at every significand of both exponent parities.
#[inline]
fn rig_unit_dir(n: [f32; 3]) -> [f32; 3] {
    let len = v3_dot(n, n).sqrt();
    if len > 1e-12 { v3_scale(n, 1.0 / len) } else { [0.0, 1.0, 0.0] }
}

#[inline(always)]
fn oct24_errors(bx: i32, by: i32, unit: [f32; 3]) -> [f32; 4] {
    // Both lower codes are in [-2047,2046]. Their immediate successors are legal too.
    let [x0, x1, y0, y1] = [bx, bx + 1, by, by + 1].map(|i| i as f32 / 2047.0);
    let distance = |x: f32, y: f32| {
        let z = 1.0 - x.abs() - y.abs();
        // A zero integer code always decodes to +0, so copysign agrees with sign_nz.
        let u = (if z < 0.0 { 1.0 - y.abs() } else { x.abs() }).copysign(x);
        let v = (if z < 0.0 { 1.0 - x.abs() } else { y.abs() }).copysign(y);
        let p = [u, v, z];
        let c = v3_scale(p, 1.0 / v3_dot(p, p).sqrt());
        let d = v3_sub(unit, c);
        v3_dot(d, d)
    };
    [distance(x0, y0), distance(x1, y0), distance(x0, y1), distance(x1, y1)]
}

// Keep the four distances together until the final choice. For one edited
// rig LLVM can then normalize its four neighbours in parallel.
#[inline(never)]
fn oct24_single_errors(bx: i32, by: i32, x: f32, y: f32, z: f32) -> [f32; 4] {
    oct24_errors(bx, by, [x, y, z])
}

#[inline(always)]
fn oct24_projected<const BATCH: bool>(n: [f32; 3], fx: f32, fy: f32) -> u32 {
    let (rx, ry) = (round_oct24(fx), round_oct24(fy));
    let (ex, ey) = (fx - rx as f32, fy - ry as f32);
    let interior = (ex.abs() <= 0.34) & (ey.abs() <= 0.34);
    let bits = |x: i32, y: i32| (x as u32 & 0xfff) | ((y as u32 & 0xfff) << 12);
    if !BATCH && interior {
        return bits(rx, ry);
    }
    // Clamp the lower code at the positive pole. Each rounded coordinate is
    // now exactly the lower code or its successor, including both poles.
    let bx = (rx - i32::from(ex < 0.0)).min(2046);
    let by = (ry - i32::from(ey < 0.0)).min(2046);
    let err = if BATCH {
        // The batch guard also proves the length exceeds the tiny-vector threshold.
        oct24_errors(bx, by, v3_scale(n, 1.0 / v3_dot(n, n).sqrt()))
    } else {
        let [x, y, z] = rig_unit_dir(n);
        oct24_single_errors(bx, by, x, y, z)
    };
    // Strict comparisons preserve the first minimum in (00,10,01,11) order.
    let right_lo = err[1] < err[0];
    let right_hi = err[3] < err[2];
    let top = (if right_hi { err[3] } else { err[2] }) < (if right_lo { err[1] } else { err[0] });
    let right = if top { right_hi } else { right_lo };
    // In a batch the four rigs can take different paths. Select the original
    // nearest code in each interior lane even if a corner has a lower error.
    let x = bx + i32::from(if interior { rx > bx } else { right });
    let y = by + i32::from(if interior { ry > by } else { top });
    bits(x, y)
}

/// oct24 (2 x snorm12, interior shortcut and Cigolle-2014 best-of-four refinement).
#[inline]
fn pack_oct24(n: [f32; 3]) -> u32 {
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    if !(l1 > 1e-12) {
        return 0;
    }
    let o = oct_encode_f32(n);
    oct24_projected::<false>(n, o[0] * 2047.0, o[1] * 2047.0)
}

#[inline]
fn unpack_oct24(bits: u32) -> [f32; 3] {
    let sx = (((bits & 0xFFF) as i32) << 20) >> 20;
    let sy = ((((bits >> 12) & 0xFFF) as i32) << 20) >> 20;
    oct_decode_f32([(sx as f32 / 2047.0).clamp(-1.0, 1.0), (sy as f32 / 2047.0).clamp(-1.0, 1.0)])
}

/// `oct20` (`2 x snorm10`, Cigolle-2014 best-of-4 using cancellation-free L2^2, max angular err <= 0.19 deg).
#[inline]
fn pack_oct20(n: [f32; 3]) -> u32 {
    let o = oct_encode_f32(n);
    let n_unit = v3_norm(n);
    let fx = o[0] * 511.0;
    let fy = o[1] * 511.0;
    let bx = det_floor_f32(fx).clamp(-511.0, 510.0) as i32;
    let by = det_floor_f32(fy).clamp(-511.0, 510.0) as i32;
    let mut best_d2 = f32::MAX;
    let mut best = (bx, by);
    for dy in 0..=1 {
        for dx in 0..=1 {
            let cx = (bx + dx).clamp(-511, 511);
            let cy = (by + dy).clamp(-511, 511);
            let c = oct_decode_f32([cx as f32 / 511.0, cy as f32 / 511.0]);
            let diff = v3_sub(n_unit, c);
            let d2 = v3_dot(diff, diff);
            if d2 < best_d2 {
                best_d2 = d2;
                best = (cx, cy);
            }
        }
    }
    ((best.0 as u32) & 0x3FF) | (((best.1 as u32) & 0x3FF) << 10)
}

/// Fast branchless `oct20` decode with zero-bitcast `[1/3, 1.0]` minimax polynomial `1/sqrt(s)` + 2 NR steps (`< 2e-7` rel err).
#[inline]
fn unpack_oct20_fast(bits: u32) -> [f32; 3] {
    let sx = ((bits as i32) << 22) >> 22;
    let sy = ((bits as i32) << 12) >> 22;
    let fx = (sx as f32) * (1.0 / 511.0);
    let fy = (sy as f32) * (1.0 / 511.0);
    let fz = 1.0 - fx.abs() - fy.abs();
    let t = (-fz).max(0.0);
    let nx = fx - t.copysign(fx);
    let ny = fy - t.copysign(fy);
    let s = nx * nx + ny * ny + fz * fz;
    // Since |nx|+|ny|+|fz| == 1 on the octahedron, s is strictly in [1/3, 1.0]: pure polynomial (0 bitcasts!)
    let y0 = 2.455_197_6 + s * (-2.646_217_3 + 1.200_807_3 * s);
    let hs = 0.5 * s;
    let y1 = y0 * (1.5 - hs * y0 * y0);
    let inv = y1 * (1.5 - hs * y1 * y1);
    [nx * inv, ny * inv, fz * inv]
}

#[inline]
fn unpack_oct20(bits: u32) -> [f32; 3] {
    let sx = (((bits & 0x3FF) as i32) << 22) >> 22;
    let sy = ((((bits >> 10) & 0x3FF) as i32) << 22) >> 22;
    oct_decode_f32([(sx as f32 / 511.0).clamp(-1.0, 1.0), (sy as f32 / 511.0).clamp(-1.0, 1.0)])
}

/// `oct16` (`2 x snorm8`).
#[inline]
fn pack_oct16(n: [f32; 3]) -> u16 {
    let o = oct_encode_f32(n);
    let qx = det_round_f32(o[0] * 127.0).clamp(-127.0, 127.0) as i32;
    let qy = det_round_f32(o[1] * 127.0).clamp(-127.0, 127.0) as i32;
    (((qx as u32) & 0xFF) | (((qy as u32) & 0xFF) << 8)) as u16
}

#[inline]
fn unpack_oct16(bits: u16) -> [f32; 3] {
    let sx = (bits as u8) as i8;
    let sy = ((bits >> 8) as u8) as i8;
    oct_decode_f32([(sx as f32 / 127.0).clamp(-1.0, 1.0), (sy as f32 / 127.0).clamp(-1.0, 1.0)])
}

#[inline]
fn pow2_f32(exp: i32) -> f32 {
    f32::from_bits(((exp + 127) as u32) << 23)
}

/// Canonical `RGB9E5` linear HDR encoder/decoder (ties-to-even, clamped to 511, zero libm calls).
#[inline(always)]
fn pack_rgb9e5(rgb: [f32; 3]) -> u32 {
    // Unsigned order rejects both signs of NaN/Inf and every negative value.
    let [r, g, b] = rgb.map(|x| {
        let bits = x.to_bits();
        if bits < f32::INFINITY.to_bits() { bits.min(65408.0f32.to_bits()) } else { 0 }
    });
    // A scaled peak of 511.5 carries into the next exponent. This is exactly
    // the final 2^-9 of the significand, i.e. the last 2^14 float codes.
    // The 65408 cap prevents a carry past exponent 31.
    let peak = r.max(g).max(b);
    let e = ((peak + (1 << 14)) >> 23).saturating_sub(127 - 16);
    // In [2^(e-1), 2^e) the binary32 spacing is precisely the RGB9E5 step
    // 2^(e-24). One addition rounds to even and leaves the code in bits 0..9.
    let bias = f32::from_bits((126 + e) << 23);
    let quantize = |bits| (f32::from_bits(bits) + bias).to_bits() & 0x1ff;
    (e << 27) | (quantize(b) << 18) | (quantize(g) << 9) | quantize(r)
}

#[inline]
fn unpack_rgb9e5(word: u32) -> [f32; 3] {
    let mr = (word & 0x1FF) as f32;
    let mg = ((word >> 9) & 0x1FF) as f32;
    let mb = ((word >> 18) & 0x1FF) as f32;
    let e = (word >> 27) as i32;
    let scale = pow2_f32(e - 24);
    [mr * scale, mg * scale, mb * scale]
}

/// IEEE-754 FP16 simulator with Flush-To-Zero (Adreno/Mali `SHADER_F16` model).
#[inline]
fn f32_to_f16_ftz(x: f32) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    let sign = if x.is_sign_negative() { -1.0f32 } else { 1.0f32 };
    let ax = x.abs();
    if ax < 6.103_515_6e-5 {
        return 0.0 * sign;
    }
    if ax > 65504.0 {
        return f32::INFINITY * sign;
    }
    let bits = ax.to_bits();
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;
    // Ties to even, the rule of `f32_to_f16_bits`.
    let rounded = (mant + 0x0FFF + ((mant >> 13) & 1)) >> 13;
    let (new_exp, new_mant) = if rounded >= 1024 {
        (exp + 1, 0u32)
    } else {
        (exp, rounded)
    };
    if new_exp > 142 {
        return f32::INFINITY * sign;
    }
    let out_bits = ((new_exp as u32) << 23) | (new_mant << 13);
    f32::from_bits(out_bits) * sign
}

/// Bit-exact IEEE-754 binary32 -> binary16 RNE encoder (handles normal, subnormal, zero, Inf, NaN).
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

/// Bit-exact IEEE-754 binary16 -> binary32 decoder.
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

/// Directed outward rounding: largest finite f16 <= val (BUG-D14-23).
#[inline]
pub fn next_down_f16_bits(val: f32) -> u16 {
    if !val.is_finite() || val <= -65504.0 {
        return 0xFBFF;
    }
    let mut b = f32_to_f16_bits(val.min(65504.0));
    if (b & 0x7FFF) == 0x7C00 {
        b = if (b & 0x8000) != 0 { 0xFBFF } else { 0x7BFF };
    }
    let dec = f16_bits_to_f32(b);
    if dec == 0.0 && 0.0 <= val {
        return 0;
    }
    if dec <= val {
        return b;
    }
    if (b & 0x7FFF) == 0 {
        0x8001
    } else if (b & 0x8000) == 0 {
        b - 1
    } else {
        b + 1
    }
}

/// Directed outward rounding: smallest finite f16 >= val (BUG-D14-23).
#[inline]
pub fn next_up_f16_bits(val: f32) -> u16 {
    if !val.is_finite() || val >= 65504.0 {
        return 0x7BFF;
    }
    let mut b = f32_to_f16_bits(val.max(-65504.0));
    if (b & 0x7FFF) == 0x7C00 {
        b = if (b & 0x8000) != 0 { 0xFBFF } else { 0x7BFF };
    }
    let dec = f16_bits_to_f32(b);
    if dec == 0.0 && 0.0 >= val {
        return 0;
    }
    if dec >= val {
        return b;
    }
    if (b & 0x7FFF) == 0 {
        0x0001
    } else if (b & 0x8000) == 0 {
        b + 1
    } else if b == 0x8001 {
        0
    } else {
        b - 1
    }
}

#[inline]
fn morton3d_4x4x4(x: usize, y: usize, z: usize) -> usize {
    let px = (x & 1) | ((x & 2) << 2);
    let py = ((y & 1) << 1) | ((y & 2) << 3);
    let pz = ((z & 1) << 2) | ((z & 2) << 4);
    px | py | pz
}

// ---------------------------------------------------------------------------
// Embedded WebGPU-Core WGSL Shaders (Audited by R12 & Exported via --dump-wgsl)
// ---------------------------------------------------------------------------

struct EmbeddedWgsl {
    filename: &'static str,
    stage: &'static str,
    source: &'static str,
    expected_struct_bytes: usize,
}

const EMBEDDED_WGSL_KERNELS: &[EmbeddedWgsl] = &[
    EmbeddedWgsl {
        filename: "r2_cluster_cull_v2.wgsl",
        stage: "compute",
        expected_struct_bytes: 32,
        source: r#"// Sapphire M7 RenderCore v2 — R2 ClusterCullV2, phase 1 only: tests last frame's Hi-Z with last frame's view.
struct MeshletCullDesc32 {
    center_radius: vec4<f32>,
    cone_apex_oct: u32,
    vtx_offset: u32,
    idx_offset: u32,
    counts_slot: u32,
}
struct CullUniforms {
    planes: array<vec4<f32>, 6>,
    view_from_world: mat4x4<f32>,
    proj_scale: vec4<f32>,
    cam_pos_znear: vec4<f32>,
    viewport_hiz: vec4<f32>,
}
struct DrawArgs {
    vertex_count: u32,
    instance_count: atomic<u32>,
    first_vertex: u32,
    first_instance: u32,
}
struct Feedback {
    min_mip: atomic<u32>,
    hits: atomic<u32>,
}
struct CullControl {
    args: array<DrawArgs, 32>,
    phase2_count: atomic<u32>,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    dirty_tiles: array<atomic<u32>, 256>,
    feedback: array<Feedback, 2048>,
}
@group(0) @binding(0) var<uniform> u_cull: CullUniforms;
@group(0) @binding(1) var<storage, read> meshlets: array<MeshletCullDesc32>;
@group(0) @binding(2) var<storage, read_write> visible_ids: array<u32>;
@group(0) @binding(3) var<storage, read_write> control: CullControl;
@group(0) @binding(4) var t_hiz: texture_2d<f32>;
// Per material texture-group slot, 2,048 in 512 rows: pack2x16float(finest texels per world unit, last mip).
@group(0) @binding(5) var<uniform> u_texels: array<vec4<u32>, 512>;

var<workgroup> wg_prefix: array<u32, 128>;
var<workgroup> wg_base: u32;

fn decode_oct8_dir(packed: u32) -> vec3<f32> {
    let sx = f32((i32(packed & 0xFFu) << 24) >> 24) / 127.0;
    let sy = f32((i32((packed >> 8u) & 0xFFu) << 24) >> 24) / 127.0;
    let sz = 1.0 - abs(sx) - abs(sy);
    let x = select(sx, (1.0 - abs(sy)) * select(-1.0, 1.0, sx >= 0.0), !(sz >= 0.0));
    let y = select(sy, (1.0 - abs(sx)) * select(-1.0, 1.0, sy >= 0.0), !(sz >= 0.0));
    return normalize(vec3<f32>(clamp(x, -1.0, 1.0), clamp(y, -1.0, 1.0), sz));
}

fn cone_backface_safe(center: vec3<f32>, radius: f32, axis: vec3<f32>, cutoff: f32) -> bool {
    if !(cutoff >= 0.0 && cutoff < 1.0) {
        return false;
    }
    let d = center - u_cull.cam_pos_znear.xyz;
    let d2 = dot(d, d);
    if !(d2 > radius * radius) {
        return false;
    }
    let dist = sqrt(d2);
    return dot(d, axis) > cutoff * dist + radius * (1.0 + cutoff);
}

// Mip whose texels match the screen at the nearest point of the meshlet, floor(log2(ratio)) from the exponent bits.
fn request_mip(slot: u32, near_z: f32) {
    let t = unpack2x16float(u_texels[slot >> 2u][slot & 3u]);
    let ratio = t.x * near_z / u_cull.viewport_hiz.w;
    if !(ratio >= 2.0) {
        atomicMin(&control.feedback[slot].min_mip, 0u);
    } else {
        atomicMin(&control.feedback[slot].min_mip, min((bitcast<u32>(abs(ratio)) >> 23u) - 127u, u32(t.y)));
    }
    atomicAdd(&control.feedback[slot].hits, 1u);
}

@compute @workgroup_size(128, 1, 1)
fn cs_cluster_cull_v2(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let idx = gid.x;
    var keep = 0u;
    var near_z = 0.0;
    if idx < arrayLength(&meshlets) {
        let m = meshlets[idx];
        var inside = true;
        for (var p = 0u; p < 6u; p = p + 1u) {
            let pl = u_cull.planes[p];
            if !(dot(pl.xyz, m.center_radius.xyz) + pl.w >= -m.center_radius.w) {
                inside = false;
            }
        }
        if inside {
            let cone_axis = decode_oct8_dir(m.cone_apex_oct);
            let cutoff = f32((i32((m.cone_apex_oct >> 16u) & 0xFFu) << 24) >> 24) / 127.0;
            if cone_backface_safe(m.center_radius.xyz, m.center_radius.w, cone_axis, cutoff) {
                inside = false;
            }
        }
        if inside {
            let vc = (u_cull.view_from_world * vec4<f32>(m.center_radius.xyz, 1.0)).xyz;
            let rel_pos = vec3<f32>(vc.xy, -vc.z);
            let view_z = rel_pos.z - m.center_radius.w;
            near_z = max(view_z, u_cull.cam_pos_znear.w);
            if view_z > u_cull.cam_pos_znear.w {
                let inv_z = 1.0 / view_z;
                let r = m.center_radius.w;
                let inv_f = 1.0 / (rel_pos.z + r);
                let lo = min((rel_pos.xy - r) * inv_z, (rel_pos.xy - r) * inv_f);
                let hi = max((rel_pos.xy + r) * inv_z, (rel_pos.xy + r) * inv_f);
                let nlo = lo * u_cull.proj_scale.xy + u_cull.proj_scale.zw;
                let nhi = hi * u_cull.proj_scale.xy + u_cull.proj_scale.zw;
                let uv0 = clamp(vec2<f32>(nlo.x * 0.5 + 0.5, 0.5 - 0.5 * nhi.y), vec2<f32>(0.0), vec2<f32>(0.9999));
                let uv1 = clamp(vec2<f32>(nhi.x * 0.5 + 0.5, 0.5 - 0.5 * nlo.y), vec2<f32>(0.0), vec2<f32>(0.9999));
                let vp_dims = select(
                    vec2<f32>(textureDimensions(t_hiz, 0)),
                    u_cull.viewport_hiz.xy,
                    u_cull.viewport_hiz.x > 0.0 && u_cull.viewport_hiz.y > 0.0
                );
                let w_px = (uv1.x - uv0.x) * vp_dims.x;
                let h_px = (uv1.y - uv0.y) * vp_dims.y;
                let num_mips = i32(max(textureNumLevels(t_hiz), 1u) - 1u);
                let cap_mip = select(num_mips, min(num_mips, i32(u_cull.viewport_hiz.z)), u_cull.viewport_hiz.z > 0.0);
                let mip = clamp(i32(ceil(log2(max(max(w_px, h_px), 1.0)))), 0, max(cap_mip, 0));
                let mip_dims = vec2<i32>(textureDimensions(t_hiz, mip));
                // Mips halve with floor and fold an odd last row or column into the last texel, so shift mip 0 texels.
                let d0 = vec2<f32>(textureDimensions(t_hiz, 0));
                let p0 = vec2<i32>(floor(uv0 * d0)) >> vec2<u32>(u32(mip));
                let p1 = vec2<i32>(floor(uv1 * d0)) >> vec2<u32>(u32(mip));
                let tc0 = min(p0, mip_dims - 1);
                let tc1 = min(p1, mip_dims - 1);
                // Four reads cover the rect only when it spans at most two texels on each axis.
                let span_ok = all(p1 - p0 <= vec2<i32>(1));
                let z00 = textureLoad(t_hiz, vec2<i32>(tc0.x, tc0.y), mip).r;
                let z10 = textureLoad(t_hiz, vec2<i32>(tc1.x, tc0.y), mip).r;
                let z01 = textureLoad(t_hiz, vec2<i32>(tc0.x, tc1.y), mip).r;
                let z11 = textureLoad(t_hiz, vec2<i32>(tc1.x, tc1.y), mip).r;
                let z_occ = min(min(z00, z10), min(z01, z11));
                let z_near_sphere = u_cull.cam_pos_znear.w * inv_z;
                if span_ok && !(z_near_sphere >= z_occ) {
                    inside = false;
                }
            }
        }
        keep = select(0u, 1u, inside);
        let slot = m.counts_slot >> 16u;
        if inside && slot < 2048u {
            request_mip(slot, near_z);
        }
    }
    wg_prefix[lid.x] = keep;
    workgroupBarrier();
    var offset = 1u;
    for (var s = 64u; s > 0u; s = s >> 1u) {
        if lid.x < s {
            let ai = offset * (2u * lid.x + 1u) - 1u;
            let bi = offset * (2u * lid.x + 2u) - 1u;
            wg_prefix[bi] = wg_prefix[bi] + wg_prefix[ai];
        }
        offset = offset << 1u;
        workgroupBarrier();
    }
    if lid.x == 0u {
        let total = wg_prefix[127u];
        wg_base = atomicAdd(&control.args[0].instance_count, total);
        wg_prefix[127u] = 0u;
    }
    workgroupBarrier();
    for (var s = 1u; s < 128u; s = s << 1u) {
        offset = offset >> 1u;
        if lid.x < s {
            let ai = offset * (2u * lid.x + 1u) - 1u;
            let bi = offset * (2u * lid.x + 2u) - 1u;
            let t = wg_prefix[ai];
            wg_prefix[ai] = wg_prefix[bi];
            wg_prefix[bi] = wg_prefix[bi] + t;
        }
        workgroupBarrier();
    }
    if keep != 0u {
        visible_ids[wg_base + wg_prefix[lid.x]] = idx;
    }
}
"#,
    },
    EmbeddedWgsl {
        filename: "r4_hero_rig_bindless_v2.wgsl",
        stage: "fragment",
        expected_struct_bytes: 16,
        source: r#"// Sapphire M7 RenderCore v2 — R4 BindlessTableV2 (texture_2d_array + frame counter) & HeroLightRig16
struct HeroLightRig16 {
    w0_oct24_weight: u32,
    w1_tint_rgb9e5: u32,
    w2_sss_rim: u32,
    w3_face_ctrl: u32,
}
struct FrameUniform {
    frame_index: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}
const HISTORY_LAYERS: u32 = 4u;
@group(0) @binding(0) var<uniform> u_frame: FrameUniform;
@group(0) @binding(1) var<uniform> u_rigs: array<HeroLightRig16, 64>;
@group(0) @binding(2) var t_history_array: texture_2d_array<f32>;
@group(0) @binding(3) var s_linear: sampler;

fn unpack_oct24_dir(w0: u32) -> vec3<f32> {
    let sx = clamp(f32((i32(w0 & 0xFFFu) << 20) >> 20) / 2047.0, -1.0, 1.0);
    let sy = clamp(f32((i32((w0 >> 12u) & 0xFFFu) << 20) >> 20) / 2047.0, -1.0, 1.0);
    let z = 1.0 - abs(sx) - abs(sy);
    let x = select(sx, (1.0 - abs(sy)) * select(-1.0, 1.0, sx >= 0.0), !(z >= 0.0));
    let y = select(sy, (1.0 - abs(sx)) * select(-1.0, 1.0, sy >= 0.0), !(z >= 0.0));
    return normalize(vec3<f32>(x, y, z));
}

@fragment
// `draw_word` is the static per-draw record: [lut_layer:16 | rig_index:16].
fn fs_hero_rig_sample(@location(0) uv: vec2<f32>, @location(1) @interpolate(flat) draw_word: u32) -> @location(0) vec4<f32> {
    let rig = u_rigs[min(draw_word >> 16u, 63u)];
    let is_active = (rig.w3_face_ctrl >> 31u) & 1u;
    let key_dir = unpack_oct24_dir(rig.w0_oct24_weight);
    let hist = textureSample(t_history_array, s_linear, uv, i32(u_frame.frame_index % HISTORY_LAYERS));
    let sss_w = f32(rig.w2_sss_rim & 0xFFu) / 255.0;
    let lut_tint = 1.0 + 0.05 * f32(draw_word & 7u);
    let weight = select(0.0, f32(rig.w0_oct24_weight >> 24u) / 255.0, is_active != 0u);
    return vec4<f32>(hist.rgb * max(key_dir.y, 0.1 + sss_w * 0.25) * lut_tint * max(weight, 0.05), 1.0);
}
"#,
    },
    EmbeddedWgsl {
        filename: "r5_light_cluster_v2.wgsl",
        stage: "fragment",
        expected_struct_bytes: 64,
        source: r#"// Sapphire M7 RenderCore v2 — R5 LightClusterV2 (2.5D Z-Bin + 16x9 Bitmask Traversal)
struct LocalLight64 {
    pos_radius: vec4<f32>,
    color_intensity: vec4<f32>,
    dir_cone: vec4<f32>,
    flags_pad: vec4<u32>,
}
struct ClusterMasks {
    zbin_u32: array<vec4<u32>, 64>,
    tile_u32: array<vec4<u32>, 288>,
}
@group(0) @binding(1) var<storage, read> lights: array<LocalLight64>;
@group(0) @binding(2) var<storage, read> clusters: ClusterMasks;

fn shade_clustered_lights(pos_v: vec3<f32>, n_v: vec3<f32>, tile_idx: u32, z_bin: u32) -> vec3<f32> {
    var accum = vec3<f32>(0.0);
    let safe_tile = min(tile_idx, 143u);
    let safe_bin = min(z_bin, 31u);
    let n_lights = arrayLength(&lights);
    for (var half = 0u; half < 2u; half = half + 1u) {
        let tm = clusters.tile_u32[safe_tile * 2u + half];
        let zm = clusters.zbin_u32[safe_bin * 2u + half];
        let combined = tm & zm;
        for (var c = 0u; c < 4u; c = c + 1u) {
            var mask = combined[c];
            let base_id = ((half * 4u) + c) * 32u;
            while mask != 0u {
                let bit = countTrailingZeros(mask);
                mask = mask & (mask - 1u);
                let lid = base_id + bit;
                if lid < n_lights {
                    let l = lights[lid];
                    let d = l.pos_radius.xyz - pos_v;
                    let dist2 = dot(d, d);
                    let r2 = l.pos_radius.w * l.pos_radius.w;
                    if !(dist2 >= r2) {
                        let inv_d = inverseSqrt(max(dist2, 1e-6));
                        let ndotl = max(dot(n_v, d * inv_d), 0.0);
                        let att = 1.0 - dist2 / max(r2, 1e-6);
                        accum = accum + l.color_intensity.rgb * (l.color_intensity.w * ndotl * att * att);
                    }
                }
            }
        }
    }
    return accum;
}

@fragment
fn fs_light_cluster_v2(
    @location(0) pos_v: vec3<f32>,
    @location(1) n_v: vec3<f32>,
    @location(2) @interpolate(flat) tile_z: vec2<u32>,
) -> @location(0) vec4<f32> {
    let rad = shade_clustered_lights(pos_v, normalize(n_v), tile_z.x, tile_z.y);
    return vec4<f32>(rad, 1.0);
}
"#,
    },
    EmbeddedWgsl {
        filename: "r6_vsm_cache_v2.wgsl",
        stage: "fragment",
        expected_struct_bytes: 8,
        source: r#"// Sapphire M7 RenderCore v2 — R6 VsmCacheV2 fixture (VsmPte64 static/dyn split, f16 ZBounds, cascade layers).
// The product keeps the page entries in a uniform, see r6_vsm_page_table_v2.wgsl.
struct VsmPte64 {
    packed_phys_xy: u32, // [static_phys_xy:16 | dyn_phys_xy:16]
    flags_gen: u32,      // [valid:1 | dirty_dyn:1 | cascade:2 | res_slot:9 | fully_lit:1 | fully_shadowed:1 | gen:16]
}
struct VsmPageTableMeta {
    z_bounds_f16: array<vec4<u32>, 128>,
    inv_atlas_scales: vec4<f32>,
}
@group(0) @binding(0) var<uniform> u_vsm: VsmPageTableMeta;
@group(0) @binding(1) var<storage, read> pte_table: array<VsmPte64>;
@group(0) @binding(5) var t_shadow_static: texture_depth_2d_array;
@group(0) @binding(6) var t_shadow_dyn: texture_depth_2d;
@group(0) @binding(7) var s_cmp: sampler_comparison;

fn sample_vsm_v2(vpage: u32, local_uv: vec2<f32>, receiver_z: f32, is_character: u32) -> f32 {
    let n_pte = max(arrayLength(&pte_table), 1u);
    let pte = pte_table[min(vpage, n_pte - 1u)];
    let valid = pte.flags_gen & 1u;
    let dirty_dyn = (pte.flags_gen >> 1u) & 1u;
    let cascade = i32((pte.flags_gen >> 2u) & 3u);
    let res_slot = min((pte.flags_gen >> 4u) & 0x1FFu, 511u);
    let fully_lit = (pte.flags_gen >> 13u) & 1u;
    let fully_shadowed = (pte.flags_gen >> 14u) & 1u;
    if valid == 0u { return 1.0; }
    // The lit flag comes from the static map alone, so a page with a moving caster is still sampled.
    if fully_lit != 0u && (is_character != 0u || dirty_dyn == 0u) { return 1.0; }
    if fully_shadowed != 0u { return 0.0; }
    let static_phys_xy = pte.packed_phys_xy & 0xFFFFu;
    let dyn_phys_xy = (pte.packed_phys_xy >> 16u) & 0xFFFFu;
    let static_px = f32(static_phys_xy & 0xFFu);
    let static_py = f32((static_phys_xy >> 8u) & 0xFFu);
    let dyn_px = f32(dyn_phys_xy & 0xFFu);
    let dyn_py = f32((dyn_phys_xy >> 8u) & 0xFFu);
    let zb_packed = u_vsm.z_bounds_f16[res_slot >> 2u][res_slot & 3u];
    let zb = unpack2x16float(zb_packed);
    let norm_z = clamp((receiver_z - zb.x) / max(zb.y - zb.x, 1e-4), 0.0, 1.0);
    if is_character != 0u || dirty_dyn == 0u {
        let static_uv = (vec2<f32>(static_px, static_py) + local_uv) * u_vsm.inv_atlas_scales.xy;
        return textureSampleCompareLevel(t_shadow_static, s_cmp, static_uv, cascade, norm_z);
    }
    let dyn_uv = (vec2<f32>(dyn_px, dyn_py) + local_uv) * u_vsm.inv_atlas_scales.zw;
    return textureSampleCompareLevel(t_shadow_dyn, s_cmp, dyn_uv, norm_z);
}

@fragment
fn fs_vsm_shadow_eval(
    @location(0) local_uv: vec2<f32>,
    @location(1) receiver_z: f32,
    @location(2) @interpolate(flat) vpage_char: vec2<u32>,
) -> @location(0) vec4<f32> {
    let sh = sample_vsm_v2(vpage_char.x, local_uv, receiver_z, vpage_char.y);
    return vec4<f32>(sh, sh, sh, 1.0);
}
"#,
    },
    EmbeddedWgsl {
        filename: "r7_gi1_v3_zh2_chebyshev.wgsl",
        stage: "fragment",
        expected_struct_bytes: 4,
        source: r#"// Sapphire M7 RenderCore v2 — R7 desktop C0 indoor receiver, reference 32x36x32 volumes
struct GiMoment4 {
    mean_std: u32,
}
@group(0) @binding(2) var<storage, read> gi_words: array<GiMoment4>;
@group(0) @binding(12) var gi1_l0_rgb9e5: texture_3d<f32>;
@group(0) @binding(29) var gi1_l1_dir_vis: texture_3d<f32>;

fn eval_zh2_safe(d: vec3<f32>, n: vec3<f32>, l0_eff: vec3<f32>) -> vec3<f32> {
    let t = dot(d, n);
    let y_zh2 = max(0.05, 1.0 + 1.6 * t + 0.4 * (3.0 * t * t - dot(d, d)));
    return min(max(l0_eff, vec3<f32>(0.0)), vec3<f32>(8192.0)) * y_zh2;
}

fn chebyshev3_weight(dist: f32, mean_d: f32, std_d: f32) -> f32 {
    if !(dist > mean_d) {
        return 1.0;
    }
    let diff = dist - mean_d;
    let variance = max(std_d * std_d, 1e-4);
    let p = variance / (variance + diff * diff);
    return p * p * p;
}

// Added to p^3 below a visible share of 1e-5. `open` sums trilinear x backface (never 0), `seen` the same x p^3.
fn gi1_fill(seen: f32, open: f32) -> f32 {
    return max(1e-5 - seen / open, 0.0);
}

const C0_DIMS: vec3<u32> = vec3<u32>(32u, 12u, 32u);
const C0_COUNT: u32 = 12288u;

// The caller validates all eight world cells after normal and view bias. Only
// then map the lower corner to a ring slot. Relative distances stay unwrapped.
fn gi1_gather_c0(base: vec3<u32>, f: vec3<f32>, n: vec3<f32>, suffix: u32) -> vec3<f32> {
    var open_sum = 0.0;
    var seen_sum = 0.0;
    var open_light = vec3<f32>(0.0);
    var seen_light = vec3<f32>(0.0);
    for (var i = 0u; i < 8u; i++) {
        let bit = vec3<u32>(i & 1u, (i >> 1u) & 1u, i >> 2u);
        let texel = (base + bit) % C0_DIMS;
        let idx = texel.x + 32u * (texel.y + 12u * texel.z);
        let m = unpack2x16float(gi_words[suffix + idx].mean_std);
        let delta = 2.0 * (vec3<f32>(bit) - f);
        let dist = length(delta);
        let facing = max(0.05, 0.5 + 0.5 * dot(delta, n) / max(dist, 1e-4));
        let w = select(vec3<f32>(1.0) - f, f, bit != vec3<u32>(0u));
        let open = w.x * w.y * w.z * facing * facing;
        let seen = open * chebyshev3_weight(dist, m.x, m.y);
        let rgb = textureLoad(gi1_l0_rgb9e5, vec3<i32>(texel), 0).rgb;
        let d = textureLoad(gi1_l1_dir_vis, vec3<i32>(texel), 0).xyz;
        let light = eval_zh2_safe(d, n, rgb);
        open_sum += open;
        seen_sum += seen;
        open_light += open * light;
        seen_light += seen * light;
    }
    let fill = gi1_fill(seen_sum, open_sum);
    return (seen_light + fill * open_light) / (seen_sum + fill * open_sum);
}

@fragment
fn fs_gi1_zh2_eval(
    @location(0) fraction: vec3<f32>,
    @location(1) n_in: vec3<f32>,
    @location(2) @interpolate(flat) base: vec3<u32>,
) -> @location(0) vec4<f32> {
    let count = arrayLength(&gi_words);
    let norm = length(n_in);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), n_in / max(norm, 1e-12), norm > 1e-12);
    var result = vec4<f32>(0.0);
    if count >= C0_COUNT && all(base < C0_DIMS) {
        let f = clamp(fraction, vec3<f32>(0.0), vec3<f32>(1.0));
        result = vec4<f32>(gi1_gather_c0(base, f, n, count - C0_COUNT), 1.0);
    }
    return result;
}
"#,
    },
    EmbeddedWgsl {
        filename: "r8_atmo_tsr_17d.wgsl",
        stage: "fragment",
        expected_struct_bytes: 16,
        source: r#"// Sapphire M7 RenderCore v2 — R8 AtmoLutV2 + TSR v2 (PQ-10000 Shoulder/Bounded Sqrt-Reinhard-16k + KhronosPBRNeutral + 17D)
struct Post17dUniforms {
    peak_ratio: f32,
    encode_mode: u32, // 0 Khronos neutral, 1 bounded sqrt-Reinhard, 2 PQ; not the TonemapMode of D12
    exposure: f32,
    paper_white_nits: f32,
}
@group(0) @binding(0) var<uniform> u_post: Post17dUniforms;
@group(0) @binding(1) var t_sky_lut: texture_2d<f32>;
@group(0) @binding(2) var s_lin: sampler;

fn pq10000_tsr_encode(x: vec3<f32>, paper_white_nits: f32) -> vec3<f32> {
    let pw = max(paper_white_nits, 1.0);
    let nits_raw = max(x, vec3<f32>(0.0)) * pw;
    let ex = max(nits_raw - vec3<f32>(8000.0), vec3<f32>(0.0));
    let nits = select(nits_raw, vec3<f32>(8000.0) + 2000.0 * ex / (ex + vec3<f32>(2000.0)), nits_raw > vec3<f32>(8000.0));
    let l = clamp(nits / 10000.0, vec3<f32>(0.0), vec3<f32>(1.0));
    let lm = pow(l, vec3<f32>(0.15930176));
    return pow((vec3<f32>(0.8359375) + 18.851563 * lm) / (vec3<f32>(1.0) + 18.6875 * lm), vec3<f32>(78.84375));
}

fn sqrt_reinhard_encode(x: vec3<f32>) -> vec3<f32> {
    let sx = sqrt(clamp(x, vec3<f32>(0.0), vec3<f32>(64897.0)));
    return min(sx / (sx + vec3<f32>(1.0)), vec3<f32>(1019.0 / 1023.0));
}

fn khronos_pbr_neutral_hdr(color_in: vec3<f32>, peak_p: f32) -> vec3<f32> {
    let p = max(peak_p, 1.0);
    let color = max(color_in, vec3<f32>(0.0));
    let start_comp = 0.8 * p - 0.04;
    let x = min(color.r, min(color.g, color.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    var c = color - vec3<f32>(offset);
    let peak = max(c.r, max(c.g, c.b));
    if peak < start_comp { return c; }
    let d = p - start_comp;
    let new_peak = p - d * d / (peak + d - start_comp);
    c = c * (new_peak / max(peak, 1e-6));
    let g = 1.0 - 1.0 / (0.15 * (peak - new_peak) + 1.0);
    return mix(c, vec3<f32>(new_peak), g);
}

@fragment
fn fs_atmo_tsr_17d(
    @location(0) uv: vec2<f32>,
    @location(1) scene_rgb: vec3<f32>,
) -> @location(0) vec4<f32> {
    let sky = textureSample(t_sky_lut, s_lin, uv).rgb;
    let hdr = max((scene_rgb + sky) * max(u_post.exposure, 0.0), vec3<f32>(0.0));
    let tm = select(
        khronos_pbr_neutral_hdr(hdr, u_post.peak_ratio),
        select(sqrt_reinhard_encode(hdr), pq10000_tsr_encode(hdr, u_post.paper_white_nits), u_post.encode_mode == 2u),
        u_post.encode_mode != 0u
    );
    return vec4<f32>(tm, 1.0);
}
"#,
    },
    EmbeddedWgsl {
        filename: "r9_r10_meshlet_terrain_v2.wgsl",
        stage: "vertex",
        expected_struct_bytes: 12,
        source: r#"// Sapphire M7 RenderCore v2 — R9 MeshletDagV2 pulled vertex + R10 TerrainClipmapV2 CDLOD vertex
struct QuantVtxTier0_12 {
    w0: u32,
    w1: u32,
    w2: u32,
}
struct TerrainNodeDesc16 {
    origin_patch_xz: u32,
    min_max_y_q4: u32,
    lod_lock_morph: u32,
    cutout_page_idx: u32,
}
struct ViewUniform {
    clip_from_world: mat4x4<f32>,
    eye: vec4<f32>,
    morph_range: array<vec4<f32>, 7>, // start and end distance of each level's morph
}
struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
@group(0) @binding(0) var<uniform> u_view: ViewUniform;
@group(2) @binding(0) var<storage, read> vtx_pool: array<QuantVtxTier0_12>;
@group(2) @binding(1) var<storage, read> terrain_nodes: array<TerrainNodeDesc16>;
@group(2) @binding(2) var<storage, read> chunk_origins: array<vec4<f32>>; // xyz origin, w metres per code
@group(2) @binding(19) var t_height: texture_2d<u32>; // 1 m lattice, 1/64 m steps from -512 m

fn unpack_tier0_uv(w2: u32) -> vec2<f32> {
    let u = f32((w2 >> 4u) & 0x3FFFu) / 16383.0;
    let v = f32((w2 >> 18u) & 0x3FFFu) / 16383.0;
    return vec2<f32>(u, v);
}

// 64 vertices a meshlet, one chunk origin for each.
@vertex
fn vs_meshlet_pull(@builtin(vertex_index) vid: u32) -> VertexOut {
    let v = vtx_pool[min(vid, max(arrayLength(&vtx_pool), 1u) - 1u)];
    let chunk = chunk_origins[min(vid >> 6u, max(arrayLength(&chunk_origins), 1u) - 1u)];
    let code = vec3<f32>(
        f32((i32(v.w0 & 0xFFFFu) << 16) >> 16),
        f32(i32(v.w0) >> 16),
        f32((i32(v.w1 & 0xFFFFu) << 16) >> 16)
    );
    var out: VertexOut;
    out.clip = u_view.clip_from_world * vec4<f32>(chunk.xyz + code * chunk.w, 1.0);
    out.uv = unpack_tier0_uv(v.w2);
    return out;
}

fn height_at(lattice: vec2<i32>) -> f32 {
    let last = vec2<i32>(textureDimensions(t_height, 0)) - 1;
    let texel = clamp(lattice + (last >> vec2<u32>(1u)), vec2<i32>(0), last);
    return f32(textureLoad(t_height, texel, 0).r) / 64.0 - 512.0;
}

// Two triangles, cut from the -X -Z corner to the +X +Z one as the collision mesh is.
const QUAD: array<vec2<i32>, 6> = array<vec2<i32>, 6>(
    vec2<i32>(0, 0), vec2<i32>(0, 1), vec2<i32>(1, 1),
    vec2<i32>(0, 0), vec2<i32>(1, 1), vec2<i32>(1, 0)
);

// 16 x 16 squares a node, 1,536 vertices.
@vertex
fn vs_terrain_cdlod(@builtin(vertex_index) vid: u32) -> VertexOut {
    let node = terrain_nodes[min(vid / 1536u, max(arrayLength(&terrain_nodes), 1u) - 1u)];
    let cell = (vid % 1536u) / 6u;
    var corners = QUAD;
    let g = vec2<i32>(i32(cell & 15u), i32(cell >> 4u)) + corners[vid % 6u];
    let level = min(node.lod_lock_morph & 15u, 6u);
    let stride = 1i << level;
    let origin = vec2<i32>((i32(node.origin_patch_xz & 0xFFFFu) << 16) >> 16, i32(node.origin_patch_xz) >> 16) * 16;
    let lattice = origin + g * stride;

    let range = u_view.morph_range[level];
    let dist = length(vec2<f32>(lattice) - u_view.eye.xz);
    var morph = clamp((dist - range.x) / (range.y - range.x), 0.0, 1.0);
    // N, S, E, W, NE, NW, SE, SW
    let at = vec4<bool>(g.y == 0, g.y == 16, g.x == 16, g.x == 0);
    let edges = dot(select(vec4<u32>(0u), vec4<u32>(1u, 2u, 4u, 8u), at), vec4<u32>(1u));
    let corner = select(0u, 16u, at.x && at.z) | select(0u, 32u, at.x && at.w)
        | select(0u, 64u, at.y && at.z) | select(0u, 128u, at.y && at.w);
    if (((node.lod_lock_morph >> 4u) & 0xFFu) & select(edges, corner, corner != 0u)) != 0u { morph = 0.0; }

    // The next level's surface here: this sample on even vertices, the mean of the two even neighbours on odd ones.
    let off = (g & vec2<i32>(1)) * stride;
    let h_fine = height_at(lattice);
    let h_coarse = 0.5 * (height_at(lattice - off) + height_at(lattice + off));
    let world = vec3<f32>(f32(lattice.x), mix(h_fine, h_coarse, morph), f32(lattice.y));
    var out: VertexOut;
    out.clip = u_view.clip_from_world * vec4<f32>(world, 1.0);
    out.uv = vec2<f32>(g) / 16.0;
    return out;
}
"#,
    },
    EmbeddedWgsl {
        filename: "r11_pbr_vfx_ui_v2.wgsl",
        stage: "fragment",
        expected_struct_bytes: 128,
        source: r#"// Sapphire M7 RenderCore v2 — R11 FP16-Safe BRDF (1e-24 clamp) + MaterialParamBlock128 Sync + Bijective Zone C
struct MaterialParamBlock128 {
    base_color_factor: vec4<f32>,
    emissive_and_alpha: vec4<f32>,
    pbr_core: vec4<f32>,
    specular_and_coat: vec4<f32>,
    aniso_sss_and_cel: vec4<f32>,
    stylized_rim_sss_color: vec4<f32>,
    transmission_and_ext: vec4<f32>,
    control_words: vec4<u32>,
}
@group(2) @binding(3) var<storage, read> materials: array<MaterialParamBlock128>;
@group(3) @binding(4) var dfg_rom: texture_2d<f32>;
@group(0) @binding(16) var dfg_linear: sampler;

fn dfg_analytic_ml_v2(nov: f32, roughness: f32) -> vec2<f32> {
    let v = clamp(nov, 0.0, 1.0);
    let r = clamp(roughness, 0.045, 1.0);
    let a = r * r;
    let a2 = a * a;
    let v2 = v * v;
    let ne = v * a2 * (0.628696292 + 4.25187708 * a2);
    let de = v2 * v * (1.0 + v * (-1.41552736 + 0.94125358 * v) + a * (4.80014699 - 4.08310985 * v))
        + a2 * (v * (2.36061426 + v * (-9.76254794 + 5.00126168 * v) + 7.00964889 * a)
            + a * (2.62160206 + a * (-3.29315308 + 1.84232923 * a)));
    let e = 1.0 - ne / de;
    let x = 1.0 - v;
    let x2 = x * x;
    let nc = v2 * (1.00654361 - 0.997710497 * v)
        + a * (0.00051479184 + v * (3.30815090 + v * (-6.33318454 + 5.66634840 * v))
            + a * (5.43379139 + a * (-4.31367415 + 2.36432023 * a) + 15.8455387 * v2));
    let dc = v2 + a * (3.33479612 * v + a * (5.79895817 + 69.93591135 * a));
    let b = e * clamp(x2 * x2 * nc / dc, 0.0, 1.0);
    return vec2<f32>(e - b, b);
}

fn warped_xy(nov: f32, roughness: f32) -> vec2<f32> {
    let r = clamp(roughness, 0.045, 1.0);
    let s = sqrt(clamp(nov, 0.0, 1.0));
    let t = (r - 0.045) * (1.0 / 0.955);
    let x = 0.5 * s * (1.0 + (1.0 + r) / (s + r));
    let y = 0.5 * t * (3.0 - t);
    return vec2<f32>(x, y);
}

fn d_ggx_aniso_safe(noh: f32, toh: f32, boh: f32, at: f32, ab: f32) -> f32 {
    let at_s = max(at, 0.002);
    let ab_s = max(ab, 0.002);
    let a2 = at_s * ab_s;
    let f = vec3<f32>(ab_s * toh, at_s * boh, a2 * noh);
    let w2 = a2 / max(dot(f, f), 1e-24);
    return min(a2 * w2 * w2 * 0.318309886, 60000.0);
}

fn hud_zone_coord_v2(i: u32) -> vec2<u32> {
    if i < 131072u {
        return vec2<u32>(512u + (i & 511u), i >> 9u);
    } else if i < 196608u {
        let j = i - 131072u;
        return vec2<u32>(768u + (j & 255u), 256u + (j >> 8u));
    } else {
        let k = i - 196608u;
        return vec2<u32>(k & 511u, min(372u + (k >> 9u), 499u));
    }
}

fn d_ggx_material(mat: MaterialParamBlock128, noh: f32, toh: f32, boh: f32) -> f32 {
    let r = clamp(mat.pbr_core.y, 0.045, 1.0);
    let alpha = r * r;
    let strength = clamp(mat.specular_and_coat.w, 0.0, 1.0);
    if (mat.control_words.x & 0x00400000u) != 0u && strength > 0.0 {
        let c = mat.aniso_sss_and_cel.x;
        let s = mat.aniso_sss_and_cel.y;
        let th = c * toh + s * boh;
        let bh = c * boh - s * toh;
        return d_ggx_aniso_safe(noh, th, bh, alpha * (1.0 + strength), alpha * (1.0 - strength));
    }
    return d_ggx_aniso_safe(noh, toh, boh, alpha, alpha);
}

struct PbrProbe {
    @location(0) noh: f32,
    @location(1) toh: f32,
    @location(2) boh: f32,
    @location(3) @interpolate(flat) mat_id: u32,
    @location(4) nov: f32,
}

// Diagnostic outputs D, A, B and HUD coordinate. Tier-local entry points let
// Naga check that the analytic path has no texture or sampler dependency.
fn pbr_probe(p: PbrProbe, mat: MaterialParamBlock128, ab: vec2<f32>) -> vec4<f32> {
    let d = d_ggx_material(mat, p.noh, p.toh, p.boh);
    let zc = hud_zone_coord_v2(mat.control_words.x & 0x3FFFFu);
    return vec4<f32>(d, ab, f32(zc.x & 1023u) * (1.0 / 1024.0));
}

@fragment
fn fs_pbr_vfx_ui_v2(p: PbrProbe) -> @location(0) vec4<f32> {
    let mat = materials[min(p.mat_id, max(arrayLength(&materials), 1u) - 1u)];
    return pbr_probe(p, mat, dfg_analytic_ml_v2(p.nov, mat.pbr_core.y));
}

@fragment
fn fs_pbr_vfx_ui_lut_v2(p: PbrProbe) -> @location(0) vec4<f32> {
    let mat = materials[min(p.mat_id, max(arrayLength(&materials), 1u) - 1u)];
    let uv = (31.0 * warped_xy(p.nov, mat.pbr_core.y) + vec2<f32>(0.5)) * (1.0 / 32.0);
    let eb = textureSampleLevel(dfg_rom, dfg_linear, uv, 0.0).rg;
    return pbr_probe(p, mat, vec2<f32>(eb.x - eb.y, eb.y));
}
"#,
    },
    EmbeddedWgsl {
        filename: "r6_vsm_page_table_v2.wgsl",
        stage: "fragment",
        expected_struct_bytes: 7_680,
        source: r#"// Sapphire M7 RenderCore v2 — R6 shadow page table of the product, one 7,680 B uniform
// u_vsm in vec4 rows: 0..164 level 0 (1,744 entries of 12 bits), 164 inverse atlas sizes,
// 165..192 header, 192..384 page entries (two in a row), 384..480 z bounds (four in a row).
@group(0) @binding(34) var<uniform> u_vsm: array<vec4<u32>, 480>;
@group(0) @binding(5) var t_shadow_static: texture_depth_2d_array;
@group(0) @binding(6) var t_shadow_dyn: texture_depth_2d;
@group(0) @binding(7) var s_cmp: sampler_comparison;

const NOT_RESIDENT: u32 = 0x3FDu; // sample the next coarser cascade
const EMPTY_LIT: u32 = 0x3FEu;
const EMPTY_SHADOWED: u32 = 0x3FFu;

fn level0_entry(vpage: u32) -> u32 {
    let bit = min(vpage, 1743u) * 12u;
    let w = bit >> 5u;
    let s = bit & 31u;
    let n = w + 1u;
    let lo = u_vsm[w >> 2u][w & 3u] >> s;
    let hi = u_vsm[n >> 2u][n & 3u] << ((32u - s) & 31u);
    return select(lo | hi, lo, s <= 20u) & 0xFFFu;
}

// flags_gen: [valid:1 | dirty_dyn:1 | cascade:2 | res_slot:9 | fully_lit:1 | fully_shadowed:1 | 0:1 | gen:16]
fn sample_page(slot: u32, flags_gen: u32, phys_xy: u32, local_uv: vec2<f32>, receiver_z: f32, is_character: u32) -> f32 {
    let dirty_dyn = (flags_gen >> 1u) & 1u;
    // The lit flag comes from the static map alone, so a page with a moving caster is still sampled.
    if ((flags_gen >> 13u) & 1u) != 0u && (is_character != 0u || dirty_dyn == 0u) { return 1.0; }
    if ((flags_gen >> 14u) & 1u) != 0u { return 0.0; }
    let zb = unpack2x16float(u_vsm[384u + (slot >> 2u)][slot & 3u]);
    let norm_z = clamp((receiver_z - zb.x) / max(zb.y - zb.x, 1e-4), 0.0, 1.0);
    let inv_pages = bitcast<vec4<f32>>(u_vsm[164]);
    if is_character != 0u || dirty_dyn == 0u {
        let static_xy = vec2<f32>(f32(phys_xy & 0xFFu), f32((phys_xy >> 8u) & 0xFFu));
        let layer = i32((flags_gen >> 2u) & 3u);
        return textureSampleCompareLevel(t_shadow_static, s_cmp, (static_xy + local_uv) * inv_pages.xy, layer, norm_z);
    }
    let dyn_xy = vec2<f32>(f32((phys_xy >> 16u) & 0xFFu), f32(phys_xy >> 24u));
    return textureSampleCompareLevel(t_shadow_dyn, s_cmp, (dyn_xy + local_uv) * inv_pages.zw, norm_z);
}

// `vpages` holds the receiver's page in each cascade, `uv01` and `uv23` its place in that page.
fn sample_vsm_v2(finest: u32, vpages: vec4<u32>, uv01: vec4<f32>, uv23: vec4<f32>, receiver_z: vec4<f32>, is_character: u32) -> f32 {
    let local = array<vec2<f32>, 4>(uv01.xy, uv01.zw, uv23.xy, uv23.zw);
    for (var c = min(finest, 3u); c < 4u; c = c + 1u) {
        let slot = level0_entry(vpages[c]);
        if slot == EMPTY_LIT { return 1.0; }
        if slot == EMPTY_SHADOWED { return 0.0; }
        if slot == NOT_RESIDENT || slot >= 384u { continue; }
        let row = u_vsm[192u + (slot >> 1u)];
        let pte = select(row.xy, row.zw, (slot & 1u) != 0u);
        if (pte.y & 1u) == 0u { continue; }
        return sample_page(slot, pte.y, pte.x, local[c], receiver_z[c], is_character);
    }
    return 1.0; // not reached: every page of the coarsest cascade that a receiver needs is resident
}

@fragment
fn fs_vsm_shadow_eval(
    @location(0) uv01: vec4<f32>,
    @location(1) uv23: vec4<f32>,
    @location(2) receiver_z: vec4<f32>,
    @location(3) @interpolate(flat) vpages: vec4<u32>,
    @location(4) @interpolate(flat) finest_char: vec2<u32>,
) -> @location(0) vec4<f32> {
    let sh = sample_vsm_v2(finest_char.x, vpages, uv01, uv23, receiver_z, finest_char.y);
    return vec4<f32>(sh, sh, sh, 1.0);
}
"#,
    },
];

// ===========================================================================
// R1: frame_graph_v2_pso — Interval-Graph Aliasing + 2D Slab + 15-Field PSO Validator
// ===========================================================================

const NO_COLOR: [u8; 4] = [0; 4];
/// Color write masks: all four channels, or color without alpha.
const WRITE_ALL: u8 = 0xF;
const WRITE_RGB: u8 = 0x7;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct WebGpuPsoKey {
    bucket: u8,             // 0=Compute, 1=17A, 2=F4, 3=17B, 4=17C, 5=17D, 6=VX4 (accounting only, not part of the descriptor)
    layout_id: u8,          // 0=Compute, 1=World, 2=Char, 3=Water, 4=Post, 5=Vfx, 6=Ui, 7=Shadow, 8=Sky
    vertex_buf_count: u8,   // 0 for G2 @0 pulled
    topology: u8,           // 0=None(Compute), 1=TriangleList
    strip_index_fmt: u8,    // 0=None (strictly enforced!)
    cull_mode: u8,          // 0=None, 1=Back, 2=Front
    sample_count: u8,       // 1 or 4
    alpha_to_coverage: bool,
    depth_format: u8,       // 0=None, 1=D16Unorm, 2=D32Float
    depth_compare: u8,      // 0=None, 1=Always, 2=Greater, 3=GreaterEqual, 4=Less, 5=Equal
    depth_write: bool,
    mrt_count: u8,          // 0..=4
    target_formats: [u8; 4], // 0=None, 1=Rgba16Float, 2=Rg11b10Ufloat(needs its feature), 3=R32Uint, 4=Rg16Float, 5=Swapchain, 6=Rgba32Uint, 7=R8Unorm(house rule: none), 8=R16Unorm(not Core), 9=Rg16Unorm(not Core), 10=Rgba8Unorm, 11=Rgb10a2Unorm, 12=R16Float, 13=Rg32Uint
    target_blends: [u8; 4],  // 0=None, 1=PremultOver, 2=SoftUnder, 3=UiOver, 4=SoftCompOver(One/SrcAlpha+AlphaPreserve), 5=Add(One,One), 6=PremultOverCharShare(color One/OneMinusSrcAlpha, alpha Zero/OneMinusSrcAlpha)
    write_masks: [u8; 4],    // bit 0=R, 1=G, 2=B, 3=A
    entry_point_id: u16,
}

impl WebGpuPsoKey {
    /// Lossless packing of every descriptor field except the bucket. Two keys that differ only in the
    /// bucket build the same pipeline, so they count once.
    #[inline]
    fn descriptor_bits(self) -> u128 {
        let mut fp = 1u128
            | (u128::from(self.layout_id & 0xF) << 1)
            | (u128::from(self.vertex_buf_count & 0x7) << 5)
            | (u128::from(self.topology & 0x3) << 8)
            | (u128::from(self.strip_index_fmt & 0x3) << 10)
            | (u128::from(self.cull_mode & 0x3) << 12)
            | (u128::from(self.sample_count & 0x7) << 14)
            | (u128::from(self.alpha_to_coverage) << 17)
            | (u128::from(self.depth_format & 0x3) << 18)
            | (u128::from(self.depth_compare & 0x7) << 20)
            | (u128::from(self.depth_write) << 23)
            | (u128::from(self.mrt_count & 0x7) << 24)
            | (u128::from(self.entry_point_id) << 27);
        for i in 0..4 {
            let target = u128::from(self.target_formats[i] & 0xF)
                | (u128::from(self.target_blends[i] & 0xF) << 4)
                | (u128::from(self.write_masks[i] & 0xF) << 8);
            fp |= target << (43 + 12 * i);
        }
        fp
    }

    /// `descriptor_bits` plus the bucket: one value for each distinct key.
    #[inline]
    fn fp_128(self) -> u128 {
        self.descriptor_bits() | (u128::from(self.bucket & 0x7) << 91)
    }
}

/// WebGPU "render target pixel byte cost" of each format code and its component alignment.
const fn target_byte_cost(format: u8) -> (u32, u32) {
    match format {
        1 | 13 => (8, if format == 1 { 2 } else { 4 }),
        2 | 11 => (8, 4),
        3 => (4, 4),
        4 => (4, 2),
        5 | 10 => (8, 1),
        6 => (16, 4),
        7 => (1, 1),
        8 | 12 => (2, 2),
        9 => (4, 2),
        _ => (0, 1),
    }
}

/// `maxColorAttachmentBytesPerSample` of the WebGPU default limits.
const MAX_BYTES_PER_SAMPLE: u32 = 32;

fn color_bytes_per_sample(k: &WebGpuPsoKey) -> u32 {
    k.target_formats[..usize::from(k.mrt_count.min(4))].iter().fold(0u32, |sum, &f| {
        let (cost, align) = target_byte_cost(f);
        sum.next_multiple_of(align) + cost
    })
}

#[derive(Clone, Copy)]
struct TierPsoSummary {
    buckets: [usize; 7],
    total: usize,
    compute_count: usize,
    illegal_merges: usize,
    /// Legal in WebGPU Core but against a house rule: `R8Unorm` targets cost 3.52 MiB and a pass.
    policy_violations: usize,
}

/// `rg11b10_renderable` is the adapter feature that lets the bloom pass write `Rg11b10Ufloat`.
fn build_tier_pso_manifest(tier: u8, include_ext: bool, ml_1x: bool, rg11b10_renderable: bool) -> Vec<WebGpuPsoKey> {
    // tier: 0=DH, 1=DL, 2=MH, 3=ML
    let mut keys = Vec::with_capacity(56);
    let msaa = if tier == 3 && !ml_1x { 4u8 } else { 1u8 };

    let mut push_c = |ep: u16| {
        keys.push(WebGpuPsoKey {
            bucket: 0, layout_id: 0, vertex_buf_count: 0, topology: 0, strip_index_fmt: 0,
            cull_mode: 0, sample_count: 1, alpha_to_coverage: false, depth_format: 0,
            depth_compare: 0, depth_write: false, mrt_count: 0, target_formats: NO_COLOR,
            target_blends: [0; 4], write_masks: [0; 4], entry_point_id: ep,
        });
    };
    // Compute: DH 9(11), DL 8, MH 1, ML 1
    push_c(100); // L6_SKINNING (strictly 1 on MH/ML)
    if tier <= 1 {
        for ep in 101..=107 {
            push_c(ep); // HiZ-SPD+VSM, ClusterCullV2, C11, GI1v3, BI5+Atmo, RF1-BC6H, VX3b
        }
        if tier == 0 {
            push_c(108); // OCEAN_FFT_STOCKHAM
            if include_ext {
                push_c(109); // L34 C09/C10
                push_c(110); // HI9-RC
            }
        }
    }

    // `formats` lists the color targets of the pass; `blend` and `mask` apply to each of them.
    let mut push_g = |bucket: u8, layout: u8, cull: u8, samples: u8, a2c: bool, dfmt: u8, dcmp: u8, dw: bool, formats: &[u8], blend: u8, mask: u8, ep: u16| {
        let (mut target_formats, mut target_blends, mut write_masks) = (NO_COLOR, [0u8; 4], [0u8; 4]);
        for (i, &f) in formats.iter().enumerate() {
            (target_formats[i], target_blends[i], write_masks[i]) = (f, blend, mask);
        }
        keys.push(WebGpuPsoKey {
            bucket, layout_id: layout, vertex_buf_count: 0, topology: 1, strip_index_fmt: 0,
            cull_mode: cull, sample_count: samples, alpha_to_coverage: a2c, depth_format: dfmt,
            depth_compare: dcmp, depth_write: dw, mrt_count: formats.len() as u8, target_formats,
            target_blends, write_masks, entry_point_id: ep,
        });
    };
    let ml_4x = tier == 3 && !ml_1x;

    // `Back` keys draw grass and `FEAT_DOUBLE_SIDED` ranges too: the pulled vertex path emits each of
    // their triangles in both windings, so they need no `None` twin.

    // 17A offscreen, shadow and capture: 11 / 11 / 11 / 11 (ML 1x boot: 6, its opaque keys are the capture keys)
    push_g(1, 7, 0, 1, false, 1, 1, true, &[], 0, 0, 200); // SHADOW_VSP_SEED_OR_CLEAR
    push_g(1, 7, 1, 1, false, 1, 2, true, &[], 0, 0, 201); // SHADOW_OPAQUE
    push_g(1, 7, 0, 1, false, 1, 2, true, &[], 0, 0, 202); // SHADOW_CUTOUT
    // Scene captures (portal, planar, RF1) are 1x Rgba16Float + Depth32Float on every tier. ML uses the
    // entry points of its opaque keys, so its 4x and 1x boots share the descriptors.
    if !(tier == 3 && ml_1x) {
        let ep = if tier == 3 { [400, 401, 402, 403] } else { [203, 209, 210, 211] };
        push_g(1, 1, 1, 1, false, 2, 2, true, &[1], 0, WRITE_ALL, ep[0]); // OFFSCREEN_SCENE_CAPTURE_1X (World opaque)
        push_g(1, 2, 1, 1, false, 2, 2, true, &[1], 0, WRITE_ALL, ep[1]); // 209 capture Character opaque
        push_g(1, 1, 0, 1, false, 2, 2, true, &[1], 0, WRITE_ALL, ep[2]); // 210 capture World cutout
        push_g(1, 2, 0, 1, false, 2, 2, true, &[1], 0, WRITE_ALL, ep[3]); // 211 capture Character cutout
    }
    if ml_4x {
        push_g(1, 8, 0, 1, false, 2, 3, false, &[1], 0, WRITE_ALL, 406); // 212 OFFSCREEN_SKY_1X (17B_SKY at 1x)
    }
    // Splat height is the second target; ML leaves out the third.
    push_g(1, 1, 0, 1, false, 0, 0, false, if tier == 3 { &[10, 12] } else { &[10, 12, 10] }, 0, WRITE_ALL, 204); // WL8_HI8_SPLAT
    push_g(1, 1, 0, 1, false, 0, 0, false, &[10, 10], 0, WRITE_ALL, 205); // BI4_SPLAT_BAKE_2MRT
    if tier <= 1 {
        push_g(1, 2, 1, 1, false, 2, 2, true, &[3], 0, WRITE_ALL, 206); // C6_EYE_1MRT_R32U_D32F
        push_g(1, 4, 0, 1, false, 0, 0, false, &[1], 0, WRITE_ALL, 207); // ATMO_AND_HI6_1MRT_RGBA16F
    } else if tier == 2 {
        push_g(1, 4, 0, 1, false, 0, 0, false, &[3], 0, WRITE_ALL, 208); // RF1_O15_PACK_R32U
        push_g(1, 4, 0, 1, false, 0, 0, false, &[1], 0, WRITE_ALL, 207); // ATMO_AND_HI6_1MRT_RGBA16F
    } else {
        push_g(1, 4, 0, 1, false, 0, 0, false, &[3], 0, WRITE_ALL, 208); // RF1_O15_PACK_R32U (ML analytic atmo=0 PSOs)
    }

    // F4/G0 prepass: 2(4) / 2 / 2 / 1. Desktop writes packed R32Uint and Rg16Float velocity.
    let f4: &[u8] = if tier <= 1 { &[3, 4] } else { &[3] };
    push_g(2, 1, 1, 1, false, 2, 2, true, f4, 0, WRITE_ALL, 300);
    if tier <= 2 {
        push_g(2, 1, 0, 1, false, 2, 2, true, f4, 0, WRITE_ALL, 301);
    }
    if tier == 0 && include_ext {
        push_g(2, 1, 1, 1, false, 2, 2, true, &[13], 0, WRITE_ALL, 302); // HI9_VISBUF_OPAQUE
        push_g(2, 1, 0, 1, false, 2, 2, true, &[13], 0, WRITE_ALL, 303); // HI9_VISBUF_CUTOUT
    }

    // 17B opaque, hulls, sky and fog: 7(8) / 6 / 5 / 5
    let cmp_17b = if tier == 3 { 2 } else { 3 }; // Greater on ML, GreaterEqual on DH/DL/MH
    let dw_17b = tier == 3;
    push_g(3, 1, 1, msaa, false, 2, cmp_17b, dw_17b, &[1], 0, WRITE_ALL, 400); // 17B_WORLD_PBR
    push_g(3, 2, 1, msaa, false, 2, cmp_17b, dw_17b, &[1], 0, WRITE_ALL, 401); // 17B_CHAR_ANIME (+AN2 flipped hull)
    push_g(3, 1, 0, msaa, false, 2, cmp_17b, dw_17b, &[1], 0, WRITE_ALL, 402); // 17B_WORLD_CUTOUT (+ImpostorCrowdV2)
    // 17B_CHAR_CUTOUT; on ML 4x B14 ML_HAIR_FRINGE_A2C_DEPTH, which writes depth and no color.
    push_g(3, 2, 0, msaa, ml_4x, 2, cmp_17b, dw_17b, &[1], 0, if ml_4x { 0 } else { WRITE_ALL }, 403);
    if tier == 0 {
        push_g(3, 4, 0, 1, false, 0, 0, false, &[1], 0, WRITE_ALL, 404); // 17B_DH_AN7_KUWAHARA (one slot, compute by default; raster B12a/b/c adds 2 keys)
        if include_ext {
            push_g(3, 1, 0, 1, false, 0, 0, false, &[1], 0, WRITE_ALL, 405); // HI9_VISBUF_SHADE
        }
    }
    // The sky draws after the opaque keys on cleared depth 0, so its test is GreaterEqual.
    push_g(3, 8, 0, msaa, false, 2, 3, false, &[1], 0, WRITE_ALL, 406); // 17B_SKY
    if tier <= 1 {
        push_g(3, 4, 0, 1, false, 0, 0, false, &[1], 1, WRITE_RGB, 407); // 17B_FOG_COMPOSITE (keeps the world share in alpha)
    }

    // 17C water and transparents: 3 / 3 / 3 / 3
    push_g(4, 3, 0, msaa, false, 2, 3, false, &[1], 0, WRITE_ALL, 500); // 17C_ANIME_OCEAN_GRID
    push_g(4, 1, 0, msaa, false, 2, 3, false, &[1], 1, WRITE_ALL, 501); // 17C_PREMULT_TRANSP_AND_HI6_COMP
    if ml_4x {
        push_g(4, 2, 0, 4, false, 2, 5, false, &[1], 0, WRITE_ALL, 502); // 17B_ML_CHAR_HAIR_EQUAL (opaque shading, world share 0)
    } else {
        // 17C_CHAR_HAIR_AND_T02B_PREMULT, on ML 1x 17C_CHAR_HAIR_PREMULT: hair never raises the world share.
        push_g(4, 2, 0, 1, false, 2, 1, false, &[1], 6, WRITE_ALL, 502);
    }

    // 17D post, meter and UI: 7 / 6 / 7 / 4 (1x on both ML boots)
    let bloom = if tier == 3 || !rg11b10_renderable { 1 } else { 2 };
    push_g(5, 4, 0, 1, false, 0, 0, false, &[6], 0, WRITE_ALL, 600); // 17D_METER_RGBA32U
    push_g(5, 4, 0, 1, false, 0, 0, false, &[bloom], 0, WRITE_ALL, 601); // 17D_BLOOM_KAWASE_AND_SHAFTS (format chosen at boot)
    push_g(5, 4, 0, 1, false, 0, 0, false, &[5], 0, WRITE_ALL, 602); // 17D_FINAL_SWAPCHAIN_1MRT
    push_g(5, 6, 0, 1, false, 0, 0, false, &[5], 3, WRITE_ALL, 603); // 17D_UI_KINETIC_SDF_OVER
    if tier <= 2 {
        push_g(5, 4, 0, 1, false, 0, 0, false, &[1, 11], 0, WRITE_ALL, 604); // 17D_SPLIT_TSR_CLEAN_2MRT (linear color + Rgb10a2Unorm history)
        push_g(5, 4, 0, 1, false, 0, 0, false, if tier <= 1 { &[10, 10] } else { &[10] }, 0, WRITE_ALL, 605); // 17BPRE_XEGTAO_SSRC_2MRT (MH: AO only)
    }
    if tier == 0 {
        push_g(5, 4, 0, 1, false, 0, 0, false, &[1], 0, WRITE_ALL, 606); // 17D_AN4B_BOKEH_DOF_HDR
    }
    if tier == 2 {
        push_g(5, 4, 0, 1, false, 0, 0, false, &[12], 0, WRITE_ALL, 607); // 17BPRE_LINEAR_Z_REDUCE_R16F
    }

    // VX4 effects and escapes: 6(7) / 5 / 6 / 5
    push_g(6, 5, 0, msaa, false, 2, 2, true, &[1], 0, WRITE_ALL, 700); // VX4_CUTOUT
    push_g(6, 5, 0, msaa, false, 2, 3, false, &[1], 1, WRITE_ALL, 701); // VX4_SHARP_PREMULT_ADD
    // VX4_SOFT_UNDER_1MRT; on ML VX4_SOFT_UNDER_2MRT with sqrt(z_ndc) in R16Float, 1x on both boots.
    push_g(6, 5, 0, 1, false, 1, 3, false, if tier == 3 { &[1, 12] } else { &[1] }, 2, WRITE_ALL, 702);
    if tier == 0 || tier == 2 {
        push_g(6, 5, 0, 1, false, 2, 3, false, &[4], 5, WRITE_ALL, 703); // VX4_REFRACT_DOME_RG16F (Add blend, WebGPU-Core Rg16Float)
        if tier == 0 && include_ext {
            push_g(6, 5, 0, 1, false, 2, 3, false, &[1], 1, WRITE_ALL, 704); // VX4_DH_CUSTOM_ESCAPE
        }
    } else if tier == 3 {
        push_g(6, 5, 0, msaa, false, 2, 3, false, &[1], 4, WRITE_ALL, 705); // VX4_ML_SOFT_COMPOSITE_OVER (One/SrcAlpha + AlphaPreserve)
    }
    if tier <= 2 {
        push_g(6, 5, 0, 1, false, 1, 1, true, &[], 0, 0, 706); // VX1_D16_CHECKER_DOWN
        push_g(6, 5, 0, 1, false, 0, 0, false, &[1], 4, WRITE_ALL, 707); // VX1_BILATERAL_COMP_17C
    } else {
        push_g(6, 5, 1, 1, false, 1, 2, true, &[1, 12], 0, 0, 708); // VX1_ML_OCCLUDER_D16_2MRT (depth only, attachments of 702)
    }
    keys
}

fn validate_pso_manifest(keys: &[WebGpuPsoKey], rg11b10_renderable: bool) -> TierPsoSummary {
    let mut buckets = [0usize; 7];
    let (mut illegal, mut policy) = (0usize, 0usize);
    for (i, k) in keys.iter().enumerate() {
        buckets[usize::from(k.bucket)] += 1;
        let (used, unused) = k.target_formats.split_at(usize::from(k.mrt_count.min(4)));
        let format_illegal = |f: u8| match f {
            0 | 8 | 9 | 14.. => true, // none, R16Unorm and Rg16Unorm are not WebGPU Core
            2 => !(rg11b10_renderable && k.entry_point_id == 601), // needs `rg11b10ufloat-renderable`; only bloom asks
            _ => false,
        };
        if k.strip_index_fmt != 0
            || k.mrt_count > 4
            || used.iter().any(|&f| format_illegal(f))
            || unused.iter().any(|&f| f != 0)
            || color_bytes_per_sample(k) > MAX_BYTES_PER_SAMPLE
            || (k.topology != 0 && k.mrt_count == 0 && k.depth_format == 0)
            || (k.alpha_to_coverage && (k.sample_count == 1 || !matches!(k.target_formats[0], 1 | 5 | 10 | 11)))
        {
            illegal += 1;
        }
        policy += used.iter().filter(|&&f| f == 7).count();
        illegal += keys[i + 1..].iter().filter(|other| k.descriptor_bits() == other.descriptor_bits()).count();
    }
    TierPsoSummary {
        buckets,
        total: keys.len(),
        compute_count: buckets[0],
        illegal_merges: illegal,
        policy_violations: policy,
    }
}

/// Distinct pipelines of two boots. The bucket is accounting, so it is ignored.
fn pso_union(a: &[WebGpuPsoKey], b: &[WebGpuPsoKey]) -> Vec<WebGpuPsoKey> {
    let mut union: Vec<WebGpuPsoKey> = Vec::with_capacity(a.len() + b.len());
    for k in a.iter().chain(b) {
        if !union.iter().any(|u| u.descriptor_bits() == k.descriptor_bits()) {
            union.push(*k);
        }
    }
    union
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BindKind {
    Ssbo,
    Uniform(u32),
    View,
    Sampler,
}

#[derive(Clone, Copy, Debug)]
struct LayoutSlot {
    group: u8,
    binding: u8,
    kind: BindKind,
    vertex: bool,
    fragment: bool,
}

/// The one World pipeline layout: materials, terrain, grass, impostors, shadows and World captures.
/// It lists the slots that the World passes own. The frame uniforms and samplers kept from M6 are in
/// `WORLD_M6_FRAGMENT_UNIFORMS`.
fn world_layout(tier: u8) -> Vec<LayoutSlot> {
    use BindKind::{Sampler, Ssbo, Uniform, View};
    let mut slots = Vec::with_capacity(40);
    let mut add = |group: u8, binding: u8, kind: BindKind, vertex: bool, fragment: bool| {
        slots.push(LayoutSlot { group, binding, kind, vertex, fragment });
    };
    add(0, 1, Ssbo, false, true); // light list
    add(0, 2, Ssbo, false, true); // cluster and decal lists
    add(0, 3, Ssbo, true, true); // character and ambient data
    for global in [5, 6, 12, 15, 17, 23, 29, 32] {
        add(0, global, View, false, true);
    }
    add(0, 33, Uniform(624), true, true); // Wl8PageTableUbo624
    add(0, 34, Uniform(size_of::<VsmPageTable7680>() as u32), false, true); // shadow page table
    add(2, 0, Ssbo, true, false); // static geometry
    add(2, 1, Ssbo, true, false); // per-frame ring
    add(2, 2, Ssbo, true, false); // skinning outputs, VAT, impostors
    add(2, 3, Ssbo, false, true); // MaterialParamBlock128
    add(2, 8, Sampler, false, true); // terrain
    for detail in [12, 13, 14] {
        add(2, detail, View, false, true); // WL8 height, HI7 decals, HI8 snow
    }
    add(2, 15, Sampler, false, true); // GI
    add(2, 16, Uniform(if tier <= 1 { 4_608 } else { 512 }), false, true); // GI view, with receiver Chebyshev data on desktop
    for page in [19, 20, 21] {
        add(2, page, View, true, false); // terrain height pages, coarse view, page table
    }
    add(2, 22, Uniform(624), true, true); // terrain draw block
    add(2, 23, Uniform(832), true, false); // M6 `WindBuffer`
    for array in 0..if tier == 3 { 3 } else { 5 } {
        add(3, array, View, false, true); // four material arrays and the DFG LUT; ML has three arrays
    }
    add(3, 8, Sampler, false, true);
    add(3, 9, Sampler, false, true);
    slots
}

/// Upper bound for the frame, view, light, shadow and tone uniforms that a World fragment keeps from M6.
const WORLD_M6_FRAGMENT_UNIFORMS: u32 = 6;

/// `[storage buffers, texture views, samplers, uniforms]` of one stage.
fn layout_counts(slots: &[LayoutSlot], fragment: bool) -> [u32; 4] {
    let mut n = [0u32; 4];
    for s in slots.iter().filter(|s| if fragment { s.fragment } else { s.vertex }) {
        n[match s.kind {
            BindKind::Ssbo => 0,
            BindKind::View => 1,
            BindKind::Sampler => 2,
            BindKind::Uniform(_) => 3,
        }] += 1;
    }
    n
}

/// Limits of a default WebGPU device: 4 storage buffers here (the engine asks for no more), 16 views,
/// 16 samplers and 12 uniform buffers of at most 16,384 B in each stage, and each slot used once.
fn layout_violations(slots: &[LayoutSlot]) -> usize {
    let mut bad = 0usize;
    for fragment in [false, true] {
        let mut n = layout_counts(slots, fragment);
        if fragment {
            n[3] += WORLD_M6_FRAGMENT_UNIFORMS;
        }
        bad += n.iter().zip([4, 16, 16, 12]).filter(|(got, max)| **got > *max).count();
    }
    bad += slots.iter().filter(|s| matches!(s.kind, BindKind::Uniform(b) if b > 16_384)).count();
    for (i, s) in slots.iter().enumerate() {
        bad += slots[i + 1..].iter().filter(|o| (o.group, o.binding) == (s.group, s.binding)).count();
    }
    bad
}

#[derive(Clone, Copy)]
struct FgResource {
    id: u16,
    class_id: u8,
    bytes: u32,
    first_pass: u16,
    last_pass: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FgEdge {
    src_pass: u16,
    dst_pass: u16,
    res_id: u16,
}

fn build_dh_frame_graph() -> (Vec<FgResource>, Vec<FgEdge>) {
    // 38 DH passes in submission order, 29 transient textures and 16 transient storage buffers.
    // Desktop ordering enforces F4 -> HiZ+VSM-Mark -> WL4b VSM -> 17B -> 17C -> 17D -> Present -> acyclic!
    let mut res = Vec::with_capacity(45);
    let rt_specs: &[(u8, u32, u16, u16)] = &[
        (0, 14_745_600, 0, 4),   // Offscreen/Shadow scratch full
        (0, 14_745_600, 5, 9),   // F4 R32U+RG16F
        (0, 14_745_600, 10, 19), // Scene HDR RGBA16F
        (0, 14_745_600, 20, 29), // TSR clean resolve
        (0, 14_745_600, 30, 37), // Pre-PQ linear + Swapchain
        (1, 7_372_800, 1, 5),    // Hi-Z pyramid
        (1, 7_372_800, 6, 10),   // VSM Atlas slice
        (1, 7_372_800, 11, 15),  // Offscreen capture
        (1, 3_686_400, 16, 20),  // XeGTAO half
        (1, 3_686_400, 21, 25),  // Upscaler TSR R16Float aux (disjoint from XeGTAO)
        (1, 7_372_800, 26, 31),  // VX1 soft half
        (1, 7_372_800, 32, 37),  // DoF bokeh
        (2, 3_686_400, 0, 3),    // Water refract
        (2, 3_686_400, 4, 7),    // Bloom M0
        (2, 921_600, 8, 11),     // Bloom M1
        (2, 230_400, 12, 15),    // Bloom M2
        (2, 57_600, 16, 19),     // Bloom M3
        (2, 3_686_400, 20, 23),  // SSRC bounce
        (2, 3_686_400, 24, 27),  // HI6 cloud quarter
        (2, 1_843_200, 28, 31),  // Atmo sky-view + aerial
        (2, 3_686_400, 32, 35),  // Shafts quarter
        (3, 3_686_400, 0, 4),    // Shadow seed scratch
        (3, 3_686_400, 5, 9),    // Portal capture tmp
        (3, 3_686_400, 10, 14),  // Planar refl tmp
        (3, 3_686_400, 15, 19),  // WL8 splat tmp
        (3, 3_686_400, 20, 24),  // BI4 bake tmp
        (3, 3_686_400, 25, 29),  // AN7 tmp
        (3, 3_686_400, 30, 33),  // Meter tmp
        (3, 3_686_400, 34, 37),  // UI frost quarter
    ];
    for (i, &(cls, bytes, fp, lp)) in rt_specs.iter().enumerate() {
        res.push(FgResource { id: i as u16, class_id: cls, bytes, first_pass: fp, last_pass: lp });
    }
    // 16 transient storage buffers, 16.5 MiB when none is shared
    for b in 0..16u16 {
        let fp = (b * 2) % 32;
        let lp = (fp + 4).min(37);
        let bytes = if b % 3 == 0 { 1_572_864 } else { 786_432 };
        res.push(FgResource {
            id: (29 + b) as u16,
            class_id: 5,
            bytes,
            first_pass: fp,
            last_pass: lp,
        });
    }
    // One dependency for each resource: its last reader runs after its first writer.
    let edges = res.iter().map(|r| FgEdge { src_pass: r.first_pass, dst_pass: r.last_pass, res_id: r.id }).collect();
    (res, edges)
}

/// Visiting order of the transient pool: by first pass, then by id.
fn fg_visit_order(resources: &[FgResource]) -> Vec<u16> {
    let mut order: Vec<u16> = (0..resources.len() as u16).collect();
    order.sort_by_key(|&i| (resources[usize::from(i)].first_pass, i));
    order
}

/// A free slot can be taken when its descriptor is equal and its last pass is over. wgpu has no call to
/// place two different textures in one allocation, so a smaller texture cannot reuse a larger slot.
/// `slots` holds `(class, bytes, last_pass)`. Returns the pooled bytes and the number of slot probes.
fn assign_equal_desc_slots(resources: &[FgResource], order: &[u16], slots: &mut Vec<(u8, u32, u16)>, res_slot: &mut [u16]) -> (u64, u64) {
    slots.clear();
    let (mut bytes, mut probes) = (0u64, 0u64);
    for &ri in order {
        let r = &resources[usize::from(ri)];
        let free = slots.iter().position(|&(class, size, last)| {
            probes += 1;
            class == r.class_id && size == r.bytes && last < r.first_pass
        });
        let slot = free.unwrap_or_else(|| {
            bytes += u64::from(r.bytes);
            slots.push((r.class_id, r.bytes, 0));
            slots.len() - 1
        });
        slots[slot].2 = r.last_pass;
        res_slot[usize::from(ri)] = slot as u16;
    }
    (bytes, probes)
}

/// M6 `Plan::assign_slots`: walk the passes, give each transient a free slot with its descriptor when its
/// life starts and free the slot after its last pass.
fn m6_assign_slots(resources: &[FgResource], order: &[u16], passes: u16, slots: &mut Vec<(u8, u32, bool)>, res_slot: &mut [u16]) -> (u64, u64) {
    slots.clear();
    let (mut bytes, mut probes) = (0u64, 0u64);
    let (mut next, mut live) = (0usize, 0u64);
    for pass in 0..passes {
        while next < order.len() && resources[usize::from(order[next])].first_pass == pass {
            let ri = usize::from(order[next]);
            let r = &resources[ri];
            next += 1;
            let free = slots.iter().position(|&(class, size, free)| {
                probes += 1;
                free && class == r.class_id && size == r.bytes
            });
            let slot = free.unwrap_or_else(|| {
                bytes += u64::from(r.bytes);
                slots.push((r.class_id, r.bytes, true));
                slots.len() - 1
            });
            slots[slot].2 = false;
            res_slot[ri] = slot as u16;
            live |= 1u64 << ri;
        }
        let mut m = live;
        while m != 0 {
            let ri = m.trailing_zeros() as usize;
            m &= m - 1;
            if resources[ri].last_pass == pass {
                slots[usize::from(res_slot[ri])].2 = true;
                live &= !(1u64 << ri);
            }
        }
    }
    (bytes, probes)
}

/// Pairs that share a slot although their lifetimes overlap or their descriptors differ.
fn slot_sharing_violations(resources: &[FgResource], res_slot: &[u16]) -> u32 {
    let mut bad = 0u32;
    for i in 0..resources.len() {
        for j in (i + 1)..resources.len() {
            let (a, b) = (&resources[i], &resources[j]);
            if res_slot[i] == res_slot[j]
                && (!(a.last_pass < b.first_pass || b.last_pass < a.first_pass)
                    || (a.class_id, a.bytes) != (b.class_id, b.bytes))
            {
                bad += 1;
            }
        }
    }
    bad
}

fn bench_r1_frame_graph_v2_pso() -> KernelResult {
    let (resources, edges) = build_dh_frame_graph();
    let dh_keys = build_tier_pso_manifest(0, false, false, true);
    let dh_ext_keys = build_tier_pso_manifest(0, true, false, true);
    let dl_keys = build_tier_pso_manifest(1, false, false, true);
    let mh_keys = build_tier_pso_manifest(2, false, false, true);
    let ml_4x_keys = build_tier_pso_manifest(3, false, false, false);
    let ml_1x_keys = build_tier_pso_manifest(3, false, true, false);
    let ml_union = pso_union(&ml_4x_keys, &ml_1x_keys);

    let sums = [
        validate_pso_manifest(&dh_keys, true),
        validate_pso_manifest(&dh_ext_keys, true),
        validate_pso_manifest(&dl_keys, true),
        validate_pso_manifest(&mh_keys, true),
        validate_pso_manifest(&ml_4x_keys, false),
        validate_pso_manifest(&ml_1x_keys, false),
    ];
    assert_eq!(sums[0].buckets, [9, 11, 2, 7, 3, 7, 6]);
    assert_eq!(sums[1].buckets, [11, 11, 4, 8, 3, 7, 7]);
    assert_eq!(sums[2].buckets, [8, 11, 2, 6, 3, 6, 5]);
    assert_eq!(sums[3].buckets, [1, 11, 2, 5, 3, 7, 6]);
    assert_eq!(sums[4].buckets, [1, 11, 1, 5, 3, 4, 5]);
    assert_eq!(sums[5].buckets, [1, 6, 1, 5, 3, 4, 5]);
    let totals = sums.map(|s| s.total);
    assert_eq!(totals, [45, 51, 41, 35, 30, 25]);
    assert_eq!(ml_union.len(), 36);
    assert_eq!((sums[3].compute_count, sums[4].compute_count), (1, 1));
    let pso_bad: usize = sums.iter().map(|s| s.illegal_merges + s.policy_violations).sum();
    let layout_bad: usize = (0..4).map(|tier| layout_violations(&world_layout(tier))).sum();
    assert_eq!((pso_bad, layout_bad), (0, 0));

    const N_PASSES: usize = 38;
    const N_RT: usize = 29;
    const N_BUF: usize = 16;
    const ITERS: usize = 400;
    let (textures, buffers) = resources.split_at(N_RT);
    let (rt_order, buf_order) = (fg_visit_order(textures), fg_visit_order(buffers));
    let tiers = [&dh_keys, &dl_keys, &mh_keys, &ml_4x_keys];

    // Both arms: check that every reader follows its writer, pool the transients and look for duplicate
    // pipeline keys. The baseline uses M6's pool for textures and buffers, stops relaxing when a round
    // changes nothing and packs each key once.
    let mut base_depth = [0u8; N_PASSES];
    let mut base_slots = Vec::with_capacity(64);
    let (mut base_rt_slot, mut base_buf_slot) = ([0u16; N_RT], [0u16; N_BUF]);
    let mut base_fp = Vec::with_capacity(64);
    let mut base_bytes = (0u64, 0u64);
    let mut base_steps = 0u64;
    let mut run_base = || -> u64 {
        let mut acc = 0u64;
        for _ in 0..ITERS {
            let mut steps = 0u64;
            base_depth.fill(0);
            loop {
                let mut changed = false;
                for e in &edges {
                    steps += 1;
                    let next = base_depth[usize::from(e.src_pass)] + 1;
                    if next > base_depth[usize::from(e.dst_pass)] {
                        base_depth[usize::from(e.dst_pass)] = next;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
            let (rt, rt_probes) = m6_assign_slots(textures, &rt_order, N_PASSES as u16, &mut base_slots, &mut base_rt_slot);
            let (buf, buf_probes) = m6_assign_slots(buffers, &buf_order, N_PASSES as u16, &mut base_slots, &mut base_buf_slot);
            steps += rt_probes + buf_probes;
            let mut duplicates = 0u64;
            for keys in tiers {
                base_fp.clear();
                base_fp.extend(keys.iter().map(|k| k.descriptor_bits()));
                steps += keys.len() as u64;
                for i in 0..base_fp.len() {
                    for j in (i + 1)..base_fp.len() {
                        steps += 1;
                        duplicates += u64::from(base_fp[i] == base_fp[j]);
                    }
                }
            }
            base_bytes = (rt, buf);
            base_steps = steps;
            acc = acc.wrapping_add(rt ^ buf ^ duplicates ^ u64::from(base_depth[N_PASSES - 1]));
        }
        acc
    };

    // v2: Kahn over a CSR adjacency, the same texture pool, one slab for the storage buffers and an
    // open-addressing table of packed keys.
    let mut adj_head = [0usize; N_PASSES + 1];
    let mut adj_cur = [0usize; N_PASSES + 1];
    let mut adj_dst = vec![0u16; edges.len()];
    let mut pass_in_deg = [0u16; N_PASSES];
    let mut pass_depth = [0u8; N_PASSES];
    let mut kahn_q = [0u16; N_PASSES];
    let mut opt_slots = Vec::with_capacity(64);
    let mut rt_slot = [0u16; N_RT];
    let mut buf_offsets = [0u32; N_BUF];
    let mut pso_ht = [0u128; 128];
    let mut opt_bytes = (0u64, 0u64);
    let mut opt_steps = 0u64;
    let mut sorted_passes = 0usize;
    let mut run_opt = || -> u64 {
        let mut acc = 0u64;
        for _ in 0..ITERS {
            adj_head.fill(0);
            pass_in_deg.fill(0);
            pass_depth.fill(0);
            for e in &edges {
                adj_head[usize::from(e.src_pass) + 1] += 1;
                pass_in_deg[usize::from(e.dst_pass)] += 1;
            }
            for p in 0..N_PASSES {
                adj_head[p + 1] += adj_head[p];
            }
            adj_cur.copy_from_slice(&adj_head);
            for e in &edges {
                let s = usize::from(e.src_pass);
                adj_dst[adj_cur[s]] = e.dst_pass;
                adj_cur[s] += 1;
            }
            let mut steps = 2 * edges.len() as u64 + 2 * N_PASSES as u64;
            let (mut qh, mut qt) = (0usize, 0usize);
            for p in 0..N_PASSES {
                if pass_in_deg[p] == 0 {
                    kahn_q[qt] = p as u16;
                    qt += 1;
                }
            }
            while qh < qt {
                let u = usize::from(kahn_q[qh]);
                qh += 1;
                for ei in adj_head[u]..adj_head[u + 1] {
                    steps += 1;
                    let v = usize::from(adj_dst[ei]);
                    pass_depth[v] = pass_depth[v].max(pass_depth[u] + 1);
                    pass_in_deg[v] -= 1;
                    if pass_in_deg[v] == 0 {
                        kahn_q[qt] = v as u16;
                        qt += 1;
                    }
                }
            }
            sorted_passes = qt;

            let (rt, rt_probes) = assign_equal_desc_slots(textures, &rt_order, &mut opt_slots, &mut rt_slot);
            steps += rt_probes;

            // One slab of storage buffers, first fit on the lifetimes, 256 B alignment. Textures never share a slab.
            let mut slab_hi = 0u32;
            for (at, &bi) in buf_order.iter().enumerate() {
                let rb = &buffers[usize::from(bi)];
                let mut offset = 0u32;
                let mut placed = false;
                while !placed {
                    placed = true;
                    for &prev in &buf_order[..at] {
                        steps += 1;
                        let rp = &buffers[usize::from(prev)];
                        if !(rp.last_pass < rb.first_pass || rb.last_pass < rp.first_pass) {
                            let p0 = buf_offsets[usize::from(prev)];
                            let p1 = p0 + rp.bytes;
                            if offset < p1 && offset + rb.bytes > p0 {
                                offset = p1.next_multiple_of(256);
                                placed = false;
                                break;
                            }
                        }
                    }
                }
                buf_offsets[usize::from(bi)] = offset;
                slab_hi = slab_hi.max(offset + rb.bytes);
            }

            let mut duplicates = 0u64;
            for keys in tiers {
                pso_ht.fill(0);
                for k in keys {
                    let fp = k.descriptor_bits();
                    let folded = (fp as u64) ^ ((fp >> 64) as u64).rotate_left(32);
                    let mut slot = (folded.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 57) as usize;
                    steps += 1;
                    while pso_ht[slot] != 0 && pso_ht[slot] != fp {
                        steps += 1;
                        slot = (slot + 1) & 127;
                    }
                    duplicates += u64::from(pso_ht[slot] == fp);
                    pso_ht[slot] = fp;
                }
            }
            opt_bytes = (rt, u64::from(slab_hi));
            opt_steps = steps;
            acc = acc.wrapping_add(rt ^ u64::from(slab_hi) ^ duplicates ^ u64::from(pass_depth[N_PASSES - 1]));
        }
        acc
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);

    let mut overlaps = slot_sharing_violations(textures, &rt_slot)
        + slot_sharing_violations(textures, &base_rt_slot)
        + slot_sharing_violations(buffers, &base_buf_slot);
    for i in 0..N_BUF {
        for j in (i + 1)..N_BUF {
            let (a, b) = (&buffers[i], &buffers[j]);
            let (a0, b0) = (buf_offsets[i], buf_offsets[j]);
            if !(a.last_pass < b.first_pass || b.last_pass < a.first_pass) && a0 < b0 + b.bytes && b0 < a0 + a.bytes {
                overlaps += 1;
            }
        }
    }
    let ordered = sorted_passes == N_PASSES && edges.iter().all(|e| e.src_pass < e.dst_pass);
    assert_eq!(base_depth, pass_depth, "R1: relaxation and Kahn disagree on the dependency depth");
    assert_eq!(base_rt_slot, rt_slot, "R1: the texture pool differs from M6's");
    assert!(ordered && overlaps == 0);

    let (base_total, opt_total) = (base_bytes.0 + base_bytes.1, opt_bytes.0 + opt_bytes.1);
    let step_cut = (1.0 - opt_steps as f64 / base_steps as f64) * 100.0;
    let mem_cut = (1.0 - opt_total as f64 / base_total as f64) * 100.0;
    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;

    let digest = digest_r1(
        [opt_bytes.0, opt_bytes.1, base_bytes.1],
        &rt_slot,
        &buf_offsets,
        &[&dh_ext_keys, &dl_keys, &mh_keys, &ml_4x_keys, &ml_1x_keys],
        ml_union.len() as u32,
    );

    KernelResult {
        id: "R1",
        name: "frame_graph_v2_pso",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_steps,
        v2_work: opt_steps,
        baseline_bytes: base_total,
        v2_bytes: opt_total,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: step_cut,
        mem_reduction_pct: mem_cut,
        parity_note: format!(
            "compile steps {base_steps}->{opt_steps}, texture pool {} B = M6's, buffers {}->{} B, PSO [{}/{},{},{},{}] MLu={}, 0 overlaps",
            opt_bytes.0, base_bytes.1, opt_bytes.1, totals[0], totals[1], totals[2], totals[3], totals[4], ml_union.len()
        ),
        digest,
        invariant_ok: ordered && overlaps == 0 && pso_bad == 0 && layout_bad == 0,
    }
}

// ===========================================================================
// R2: cluster_cull_v2 — 2-Phase Multi-Mip Hi-Z (Floor Mips, Odd Edge Folded) + Exact Normal Cone + Blelloch
// ===========================================================================

#[derive(Clone, Copy)]
struct MeshletSim {
    center: [f32; 3],
    radius: f32,
    cone_axis: [f32; 3],
    cone_cutoff: f32,
    tri_offset: usize,
    disoccluded: bool,
}

/// Half-size Hi-Z level as WebGPU sizes it, `max(1, n >> 1)`. An odd last row or column of the parent
/// folds into the last texel.
fn hiz_half(src: &[f32], w: usize, h: usize) -> (Vec<f32>, usize, usize) {
    let (dw, dh) = ((w >> 1).max(1), (h >> 1).max(1));
    let mut dst = vec![f32::MAX; dw * dh];
    for y in 0..h {
        for x in 0..w {
            let d = &mut dst[(y >> 1).min(dh - 1) * dw + (x >> 1).min(dw - 1)];
            *d = d.min(src[y * w + x]);
        }
    }
    (dst, dw, dh)
}

/// Conservative multi-mip Reverse-Z Hi-Z min query: reads mip-0 for <= 2x2 spans and mip-1 when bbox > 2 tiles.
/// `dims` holds the width of mip 0 and the width and height of mip 1.
#[inline]
fn hiz_conservative_min(mip0: &[f32], mip1: &[f32], dims: [usize; 3], ix0: usize, iy0: usize, ix1: usize, iy1: usize) -> f32 {
    let [hiz_w, mip1_w, mip1_h] = dims;
    if ix1.saturating_sub(ix0) <= 1 && iy1.saturating_sub(iy0) <= 1 {
        mip0[iy0 * hiz_w + ix0]
            .min(mip0[iy0 * hiz_w + ix1])
            .min(mip0[iy1 * hiz_w + ix0])
            .min(mip0[iy1 * hiz_w + ix1])
    } else {
        let (mx0, mx1) = ((ix0 >> 1).min(mip1_w - 1), (ix1 >> 1).min(mip1_w - 1));
        let (my0, my1) = ((iy0 >> 1).min(mip1_h - 1), (iy1 >> 1).min(mip1_h - 1));
        let mut h_min = f32::MAX;
        for my in my0..=my1 {
            for mx in mx0..=mx1 {
                h_min = h_min.min(mip1[my * mip1_w + mx]);
            }
        }
        h_min
    }
}

/// Bounds of `x / z` and `y / z` over a sphere in front of the near plane (`rel` has z forward). The edge
/// nearest the view axis is reached at the far side of the sphere, the other one at the near side.
#[inline]
fn sphere_slope_bounds(rel: [f32; 3], r: f32) -> ([f32; 2], [f32; 2]) {
    let (inv_n, inv_f) = (1.0 / (rel[2] - r), 1.0 / (rel[2] + r));
    let lo = |v: f32| ((v - r) * inv_n).min((v - r) * inv_f);
    let hi = |v: f32| ((v + r) * inv_n).max((v + r) * inv_f);
    ([lo(rel[0]), lo(rel[1])], [hi(rel[0]), hi(rel[1])])
}

/// Hi-Z texel rect `(x0, y0, x1, y1)` and nearest depth of a sphere for the fixture camera: 90 degrees on
/// both axes, z forward, no flip, near plane 0.1. `None` when the sphere reaches the near plane.
fn proj_rect(c: [f32; 3], r: f32, hiz_w: usize, hiz_h: usize) -> Option<(f32, f32, f32, f32, f32)> {
    let z_near = c[2] - r;
    if z_near <= 0.1 {
        return None;
    }
    let (lo, hi) = sphere_slope_bounds(c, r);
    let texel = |v: f32, n: usize| (v * 0.5 + 0.5) * n as f32;
    Some((texel(lo[0], hiz_w), texel(lo[1], hiz_h), texel(hi[0], hiz_w), texel(hi[1], hiz_h), 0.1 / z_near))
}

/// `cs_cluster_cull_v2` for one meshlet after its cone test, on the CPU: frustum and Hi-Z. `mips` holds
/// `(texels, width, height)` for each level. Returns the nearest view depth of a kept meshlet.
#[cfg(test)]
fn r2_shader_keep(center: [f32; 3], r: f32, u: &CullUniforms208, mips: &[(Vec<f32>, usize, usize)]) -> Option<f32> {
    let dot4 = |p: &[f32; 4]| p[0] * center[0] + p[1] * center[1] + p[2] * center[2] + p[3];
    if u.planes.iter().any(|p| !(dot4(p) >= -r)) {
        return None;
    }
    let row = |i: usize| (0..3).map(|c| u.view_from_world[c][i] * center[c]).sum::<f32>() + u.view_from_world[3][i];
    let rel = [row(0), row(1), -row(2)];
    let (znear, near_z) = (u.cam_pos_znear[3], rel[2] - r);
    if !(near_z > znear) {
        return Some(near_z.max(znear));
    }
    let (lo, hi) = sphere_slope_bounds(rel, r);
    let ndc = |v: [f32; 2]| [v[0] * u.proj_scale[0] + u.proj_scale[2], v[1] * u.proj_scale[1] + u.proj_scale[3]];
    let (nlo, nhi) = (ndc(lo), ndc(hi));
    let uv0 = [nlo[0] * 0.5 + 0.5, 0.5 - 0.5 * nhi[1]].map(|v| v.clamp(0.0, 0.9999));
    let uv1 = [nhi[0] * 0.5 + 0.5, 0.5 - 0.5 * nlo[1]].map(|v| v.clamp(0.0, 0.9999));
    let dims = [mips[0].1, mips[0].2];
    let size = ((uv1[0] - uv0[0]) * dims[0] as f32).max((uv1[1] - uv0[1]) * dims[1] as f32).max(1.0);
    let cap = if u.viewport_hiz[2] > 0.0 { (mips.len() - 1).min(u.viewport_hiz[2] as usize) } else { mips.len() - 1 };
    let mip = (0..cap).find(|&m| size <= (1u32 << m) as f32).unwrap_or(cap);
    let texel = |uv: [f32; 2], a: usize| (uv[a] * dims[a] as f32) as usize >> mip;
    let (p0, p1) = ([texel(uv0, 0), texel(uv0, 1)], [texel(uv1, 0), texel(uv1, 1)]);
    let (level, w, h) = &mips[mip];
    let read = |x: usize, y: usize| level[y.min(h - 1) * w + x.min(w - 1)];
    let z_occ = read(p0[0], p0[1]).min(read(p1[0], p0[1])).min(read(p0[0], p1[1])).min(read(p1[0], p1[1]));
    let span_ok = p1[0] - p0[0] <= 1 && p1[1] - p0[1] <= 1;
    (!span_ok || znear / near_z >= z_occ).then_some(near_z)
}

/// `request_mip` of the same shader.
#[cfg(test)]
fn r2_request_mip(control: &mut CullControl17936, texels: &[u32; 2_048], slot: usize, near_z: f32, px_per_unit: f32) {
    let ratio = f16_bits_to_f32(texels[slot] as u16) * near_z / px_per_unit;
    let last = f16_bits_to_f32((texels[slot] >> 16) as u16) as u32;
    let mip = if !(ratio >= 2.0) { 0 } else { ((ratio.to_bits() >> 23) - 127).min(last) };
    let f = &mut control.feedback[slot];
    f.min_mip = f.min_mip.min(mip);
    f.hits += 1;
}

#[inline]
fn cone_backface_cull_safe(cam_to_center: [f32; 3], radius: f32, cone_axis: [f32; 3], cutoff: f32) -> bool {
    if !(cutoff >= 0.0 && cutoff < 1.0) {
        return false;
    }
    // cutoff * dist is nonnegative. If the dot product already fails the radius term,
    // no distance can make the strict cone inequality true.
    let dot = v3_dot(cam_to_center, cone_axis);
    let guard = radius * (1.0 + cutoff);
    if !(dot > guard) {
        return false;
    }
    let d2 = v3_dot(cam_to_center, cam_to_center);
    if !(d2 > radius * radius) {
        return false;
    }
    let dist = det_sqrt_f32(d2);
    dot > cutoff * dist + guard
}

/// With nonnegative upper endpoint, truncation gives the greatest candidate integer.
/// It converts back exactly (above 2^23 the f32 endpoint is already integral). Compare
/// it directly to the lower endpoint. A NaN lower endpoint cannot miss here because
/// det_ceil_i32(NaN) is zero. Keep the scalar rule for all other upper endpoints.
#[inline]
fn misses_pixel_center(lo: f32, hi: f32) -> bool {
    let (lo, hi) = (lo - 0.5, hi - 0.5);
    if hi >= 0.0 && hi < i32::MAX as f32 {
        lo > (hi as i32) as f32
    } else {
        det_ceil_i32(lo) > det_floor_i32(hi)
    }
}

/// Floor clamped to [0, last] for the Hi-Z tile grid (last <= i32::MAX).
/// Rust's saturating unsigned cast maps negative inputs and NaN to zero.
#[inline]
fn hiz_tile(x: f32, last: usize) -> usize {
    (x as usize).min(last)
}

/// One 64-bit word per row in this Hi-Z grid, inclusive endpoints.
#[inline]
fn dirty_rect_64(words: &[u64], ix0: usize, iy0: usize, ix1: usize, iy1: usize) -> bool {
    let mask = (u64::MAX << ix0) & (u64::MAX >> (63 - ix1));
    words[iy0..=iy1].iter().any(|&row| row & mask != 0)
}

fn bench_r2_cluster_cull_v2() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x2222);
    const NUM_MESHLETS: usize = 4_096;
    const TRIS_PER_M: usize = 64;
    const HIZ_W: usize = 64;
    const _: () = assert!(HIZ_W == u64::BITS as usize); // dirty_rect_64 reads one word per row
    const HIZ_H: usize = 36;
    const MIP1_W: usize = 32;
    const MIP1_H: usize = 18;

    // Verify 4-SSBO legal 16 B non-indexed DrawIndirectArgs16 (first_instance == 0) + 1,024 B 4K DirtyTileBitset1024
    let draw_args = DrawIndirectArgs16 { vertex_count: 192, instance_count: 0, first_vertex: 0, first_instance: 0 };
    assert_eq!(draw_args.first_instance, 0);
    // Test 50,000 tree instances (> 16,384 14-bit ceiling) packed cleanly in u64 (instance_id:32 | meshlet_id:24 | bucket:8)
    let big_inst: u32 = 49_999;
    let packed_vis: u64 = (u64::from(big_inst) << 32) | (u64::from(4095u32) << 8) | 3;
    assert_eq!((packed_vis >> 32) as u32, big_inst);
    assert!(120 * 68 <= 128 * 64, "DirtyTileBitset1024 must cover 4K 3840x2160 tiles");

    let mut prev_hiz = vec![0.02f32; HIZ_W * HIZ_H];
    let mut curr_hiz = vec![0.02f32; HIZ_W * HIZ_H];
    for y in 6..30 {
        for x in 10..54 {
            prev_hiz[y * HIZ_W + x] = 0.50;
            curr_hiz[y * HIZ_W + x] = 0.50;
        }
    }
    let mut dirty_bitset = DirtyTileBitset1024 { words: [0u64; 128] };
    for y in 14..18 {
        for x in 28..32 {
            let tid = y * HIZ_W + x;
            curr_hiz[tid] = 0.02;
            dirty_bitset.words[tid >> 6] |= 1u64 << (tid & 63);
        }
    }

    let (prev_mip1, mip1_w, mip1_h) = hiz_half(&prev_hiz, HIZ_W, HIZ_H);
    assert_eq!((mip1_w, mip1_h), (MIP1_W, MIP1_H));

    let mut meshlets = Vec::with_capacity(NUM_MESHLETS);
    let mut tri_verts = Vec::with_capacity(NUM_MESHLETS * TRIS_PER_M);
    for i in 0..NUM_MESHLETS {
        let cat = i % 20;
        let (center, radius, cone_axis, cone_cutoff, disocc) = match cat {
            0..=6 => (
                [rng.f32_range(-80.0, 80.0), rng.f32_range(-40.0, 40.0), rng.f32_range(-30.0, -2.0)],
                rng.f32_range(0.5, 2.0),
                [0.0, 0.0, -1.0],
                0.7,
                false,
            ),
            7..=11 => {
                let z = rng.f32_range(8.0, 40.0);
                let c = [rng.f32_range(-z * 0.4, z * 0.4), rng.f32_range(-z * 0.25, z * 0.25), z];
                let d = v3_norm(c);
                (c, 0.4, d, 0.85, false)
            }
            12..=14 => {
                let z = rng.f32_range(12.0, 40.0);
                ([rng.f32_range(-z * 0.3, z * 0.3), rng.f32_range(-z * 0.2, z * 0.2), z], 0.3, [0.0, 0.0, -1.0], 0.5, false)
            }
            15..=16 => {
                let z = rng.f32_range(140.0, 220.0);
                ([0.25 * z, 0.15 * z, z], 0.002, [0.0, 0.0, -1.0], 0.5, false)
            }
            17 => {
                let z = rng.f32_range(2.0, 4.0);
                ([0.0, 0.0, z], 0.12, [0.0, 0.0, -1.0], 0.5, true)
            }
            _ => {
                let z = rng.f32_range(1.5, 18.0);
                let x = if i & 1 == 0 { -z * 0.65 } else { z * 0.65 };
                ([x, rng.f32_range(-z * 0.2, z * 0.2), z], 0.45, [0.0, 0.0, -1.0], 0.5, false)
            }
        };
        let tri_offset = tri_verts.len();
        for t in 0..TRIS_PER_M {
            let a = (t as f32) * 0.09817477;
            let s = radius * 0.5;
            let (sa, ca) = det_sin_cos_f32(a);
            let p = [center[0] + s * ca, center[1] + s * sa, center[2]];
            tri_verts.push((p, cone_axis));
        }
        meshlets.push(MeshletSim { center, radius, cone_axis, cone_cutoff, tri_offset, disoccluded: disocc });
    }

    let mut oracle_visible = vec![false; NUM_MESHLETS];
    for (i, m) in meshlets.iter().enumerate() {
        let mut any_tri_vis = false;
        for &(p, n) in &tri_verts[m.tri_offset..m.tri_offset + TRIS_PER_M] {
            if p[2] <= 0.1 || p[0].abs() > p[2] * 1.1 || p[1].abs() > p[2] * 1.1 {
                continue;
            }
            if v3_dot(p, n) >= 0.0 {
                continue;
            }
            let sx = ((p[0] / p[2]) * 0.5 + 0.5) * HIZ_W as f32;
            let sy = ((p[1] / p[2]) * 0.5 + 0.5) * HIZ_H as f32;
            if sx < 0.0 || sx >= HIZ_W as f32 || sy < 0.0 || sy >= HIZ_H as f32 {
                continue;
            }
            let z_ndc = 0.1 / p[2];
            if z_ndc >= curr_hiz[(sy as usize) * HIZ_W + (sx as usize)] {
                any_tri_vis = true;
                break;
            }
        }
        oracle_visible[i] = any_tri_vis;
    }

    let mut base_vis_ids = vec![0u32; NUM_MESHLETS];
    let mut opt_vis_ids = vec![0u32; NUM_MESHLETS];
    let mut phase2_candidates = vec![0u32; NUM_MESHLETS];
    let mut base_hiz_scratch = vec![0.0f32; HIZ_W * HIZ_H];
    let mut opt_hiz_scratch = vec![0.0f32; HIZ_W * HIZ_H];
    let mut opt_mip1_scratch = vec![0.0f32; MIP1_W * MIP1_H];
    let mut wg_sram = [0u32; 128];

    // Symmetric Baseline: meshlet-level frustum cull + per-triangle backface/depth scan + full Hi-Z scratch copy + per-meshlet atomics.
    let mut base_tri_ops = 0u64;
    let mut base_atomics = 0u64;
    let mut base_frustum_survivors = 0usize;
    let mut run_base = || -> u64 {
        base_hiz_scratch.copy_from_slice(&curr_hiz);
        let mut out_cnt = 0usize;
        let mut frustum_ok = 0usize;
        let mut ops = 0u64;
        for (i, m) in meshlets.iter().enumerate() {
            ops += 1;
            if !(m.center[2] + m.radius > 0.1
                && m.center[0].abs() <= (m.center[2] + m.radius) * 1.1 + m.radius
                && m.center[1].abs() <= (m.center[2] + m.radius) * 1.1 + m.radius)
            {
                continue;
            }
            frustum_ok += 1;
            let mut vis = false;
            for &(p, n) in &tri_verts[m.tri_offset..m.tri_offset + TRIS_PER_M] {
                ops += 1;
                if p[2] > 0.1 && p[0].abs() <= p[2] * 1.1 && p[1].abs() <= p[2] * 1.1 {
                    if v3_dot(p, n) < 0.0 {
                        let sx = ((p[0] / p[2]) * 0.5 + 0.5) * HIZ_W as f32;
                        let sy = ((p[1] / p[2]) * 0.5 + 0.5) * HIZ_H as f32;
                        if sx >= 0.0 && sx < HIZ_W as f32 && sy >= 0.0 && sy < HIZ_H as f32 {
                            if 0.1 / p[2] >= base_hiz_scratch[(sy as usize) * HIZ_W + (sx as usize)] {
                                vis = true;
                            }
                        }
                    }
                }
            }
            if vis {
                base_vis_ids[out_cnt] = i as u32;
                out_cnt += 1;
            }
        }
        base_tri_ops = ops;
        base_atomics = out_cnt as u64;
        base_frustum_survivors = frustum_ok;
        out_cnt as u64
    };

    // SOTA: ClusterCullV2 (frustum -> exact normal cone -> subpixel -> 2-phase multi-mip Hi-Z via opt_hiz_scratch/opt_mip1_scratch + 128-lane Blelloch).
    let mut opt_cull_ops = 0u64;
    let mut opt_atomics = 0u64;
    let mut opt_visible_count = 0usize;
    let mut opt_dirty_tiles = 0u32;

    let mut run_opt = || -> u64 {
        opt_hiz_scratch.copy_from_slice(&prev_hiz);
        opt_mip1_scratch.copy_from_slice(&prev_mip1);
        let mut out_cnt = 0usize;
        let mut p2_cnt = 0usize;
        let mut ops = 0u64;
        let mut atomics = 0u64;

        for wg in 0..(NUM_MESHLETS / 128) {
            let base = wg * 128;
            for lane in 0..128 {
                let m = meshlets[base + lane];
                ops += 1;
                let mut keep = 0u32;
                if m.center[2] + m.radius > 0.1
                    && m.center[0].abs() <= (m.center[2] + m.radius) * 1.1 + m.radius
                    && m.center[1].abs() <= (m.center[2] + m.radius) * 1.1 + m.radius
                {
                    if !cone_backface_cull_safe(m.center, m.radius, m.cone_axis, m.cone_cutoff) {
                        if let Some((x0, y0, x1, y1, z_max)) = proj_rect(m.center, m.radius, HIZ_W, HIZ_H) {
                            let px0 = x0 * 20.0;
                            let px1 = x1 * 20.0;
                            let py0 = y0 * 20.0;
                            let py1 = y1 * 20.0;
                            let subpixel_miss = misses_pixel_center(px0, px1) || misses_pixel_center(py0, py1);
                            if !subpixel_miss {
                                let ix0 = hiz_tile(x0, HIZ_W - 1);
                                let ix1 = hiz_tile(x1, HIZ_W - 1);
                                let iy0 = hiz_tile(y0, HIZ_H - 1);
                                let iy1 = hiz_tile(y1, HIZ_H - 1);
                                let h_min = hiz_conservative_min(&prev_hiz, &prev_mip1, [HIZ_W, MIP1_W, MIP1_H], ix0, iy0, ix1, iy1);
                                if z_max >= h_min {
                                    keep = 1;
                                } else {
                                    phase2_candidates[p2_cnt] = (base + lane) as u32;
                                    p2_cnt += 1;
                                }
                            }
                        } else {
                            keep = 1;
                        }
                    }
                }
                wg_sram[lane] = keep;
            }
            let mut sum = 0u32;
            for lane in 0..128 {
                let v = wg_sram[lane];
                wg_sram[lane] = sum;
                sum += v;
            }
            if sum > 0 {
                let wg_out = out_cnt;
                out_cnt += sum as usize;
                atomics += 1;
                for lane in 0..128 {
                    let next = if lane + 1 < 128 { wg_sram[lane + 1] } else { sum };
                    if next > wg_sram[lane] {
                        opt_vis_ids[wg_out + wg_sram[lane] as usize] = (base + lane) as u32;
                    }
                }
            }
        }

        // Phase 2: patch dirty tiles into opt_hiz_scratch + recompute dirty opt_mip1_scratch cells, then re-test reading ONLY scratch!
        let mut dirty_cnt = 0u32;
        for (w_idx, &word) in dirty_bitset.words.iter().enumerate() {
            let mut m = word;
            while m != 0 {
                let b = m.trailing_zeros() as usize;
                m &= m - 1;
                let tid = (w_idx << 6) + b;
                if tid < HIZ_W * HIZ_H {
                    opt_hiz_scratch[tid] = curr_hiz[tid];
                    let tx = tid % HIZ_W;
                    let ty = tid / HIZ_W;
                    let mx = tx >> 1;
                    let my = ty >> 1;
                    let bx0 = (mx * 2).min(HIZ_W - 1);
                    let bx1 = (mx * 2 + 1).min(HIZ_W - 1);
                    let by0 = (my * 2).min(HIZ_H - 1);
                    let by1 = (my * 2 + 1).min(HIZ_H - 1);
                    opt_mip1_scratch[my * MIP1_W + mx] = opt_hiz_scratch[by0 * HIZ_W + bx0]
                        .min(opt_hiz_scratch[by0 * HIZ_W + bx1])
                        .min(opt_hiz_scratch[by1 * HIZ_W + bx0])
                        .min(opt_hiz_scratch[by1 * HIZ_W + bx1]);
                    dirty_cnt += 1;
                }
            }
        }
        for &cid in &phase2_candidates[..p2_cnt] {
            let m = meshlets[cid as usize];
            ops += 1;
            if let Some((x0, y0, x1, y1, z_max)) = proj_rect(m.center, m.radius, HIZ_W, HIZ_H) {
                let ix0 = hiz_tile(x0, HIZ_W - 1);
                let ix1 = hiz_tile(x1, HIZ_W - 1);
                let iy0 = hiz_tile(y0, HIZ_H - 1);
                let iy1 = hiz_tile(y1, HIZ_H - 1);
                if dirty_rect_64(&dirty_bitset.words, ix0, iy0, ix1, iy1) {
                    let h_min = hiz_conservative_min(&opt_hiz_scratch, &opt_mip1_scratch, [HIZ_W, MIP1_W, MIP1_H], ix0, iy0, ix1, iy1);
                    if z_max >= h_min {
                        opt_vis_ids[out_cnt] = cid;
                        out_cnt += 1;
                    }
                }
            }
        }
        opt_cull_ops = ops;
        opt_atomics = atomics;
        opt_visible_count = out_cnt;
        opt_dirty_tiles = dirty_cnt;
        out_cnt as u64
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);

    let mut opt_vis_mask = vec![false; NUM_MESHLETS];
    for &id in &opt_vis_ids[..opt_visible_count] {
        opt_vis_mask[id as usize] = true;
    }
    let mut false_culls = 0usize;
    let mut disocc_recovered = 0usize;
    let mut disocc_total = 0usize;
    for i in 0..NUM_MESHLETS {
        if oracle_visible[i] && !opt_vis_mask[i] {
            false_culls += 1;
        }
        if meshlets[i].disoccluded && oracle_visible[i] {
            disocc_total += 1;
            if opt_vis_mask[i] {
                disocc_recovered += 1;
            }
        }
    }
    assert_eq!(false_culls, 0, "R2 false culls detected: {false_culls}");
    assert_eq!(disocc_recovered, disocc_total);

    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let work_cut = (1.0 - opt_cull_ops as f64 / base_tri_ops as f64) * 100.0;
    let _ = opt_dirty_tiles;
    // Both sides hold the descriptors, their Hi-Z, and u8 indices plus one id for each surviving cluster.
    let base_bytes = (NUM_MESHLETS * size_of::<MeshletCullDesc32>()
        + HIZ_W * HIZ_H * size_of::<f32>()
        + base_frustum_survivors * (TRIS_PER_M * 3 + size_of::<u32>())) as u64;
    let opt_bytes = (NUM_MESHLETS * size_of::<MeshletCullDesc32>()
        + (HIZ_W * HIZ_H + MIP1_W * MIP1_H) * size_of::<f32>()
        + size_of::<DirtyTileBitset1024>()
        + opt_visible_count * (TRIS_PER_M * 3 + size_of::<u32>())) as u64;
    let mem_cut = (1.0 - opt_bytes as f64 / base_bytes as f64) * 100.0;
    let inv_ok = false_culls == 0 && disocc_recovered == disocc_total;

    let digest = digest_r2(&opt_vis_ids[..opt_visible_count]);

    KernelResult {
        id: "R2",
        name: "cluster_cull_v2",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_tri_ops as u64,
        v2_work: opt_cull_ops as u64,
        baseline_bytes: base_bytes as u64,
        v2_bytes: opt_bytes as u64,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: work_cut,
        mem_reduction_pct: mem_cut,
        parity_note: format!(
            "0.000% false culls, vis={opt_visible_count}/{NUM_MESHLETS}, disocc={disocc_recovered}/{disocc_total}, work = triangle tests vs cluster tests, atomics {base_atomics}->{opt_atomics}, mem -{mem_cut:.1}%"
        ),
        digest,
        invariant_ok: inv_ok,
    }
}

// ===========================================================================
// R3: draw_sort_v2 — DrawKey64 Skip-Uniform LSD Radix + 64-Draw Bundle Repair
// ===========================================================================

#[inline]
fn pack_draw_key64(pass: u8, pso: u8, wf_feat: u8, mat_bg: u16, depth_q14: u16, ordinal: u32) -> u64 {
    ((u64::from(pass) & 0xF) << 60)
        | ((u64::from(pso) & 0xFF) << 52)
        | ((u64::from(wf_feat) & 0x3F) << 46)
        | ((u64::from(mat_bg) & 0x3FFF) << 32)
        | ((u64::from(depth_q14) & 0x3FFF) << 18)
        | (u64::from(ordinal) & 0x3_FFFF)
}

#[derive(Clone, Copy)]
struct DrawItem {
    key: u64,
    mesh_id: u32,
    first_idx: u32,
    idx_cnt: u32,
    base_vtx: i32,
    vb_id: u32,
    ib_id: u32,
}

struct RadixScratch {
    h_ord0: [u32; 512], // bits [0..9)  (9b: ordinal lo)
    h_ord1: [u32; 512], // bits [9..18) (9b: ordinal hi)
    h0: [u32; 2048],    // bits [18..29) (11b: depth_q14 lo)
    h1: [u32; 2048],    // bits [29..40) (11b: depth_q14 hi 3b + mat_bg lo 8b)
    h2: [u32; 64],      // bits [40..46) (6b:  mat_bg hi 6b)
    h3: [u32; 1024],    // bits [46..56) (10b: workflow_feat_bkt 6b + pso lo 4b)
    h4: [u32; 256],     // bits [56..64) (8b:  pso hi 4b + pass 4b)
}

impl RadixScratch {
    fn new() -> Self {
        Self {
            h_ord0: [0; 512],
            h_ord1: [0; 512],
            h0: [0; 2048],
            h1: [0; 2048],
            h2: [0; 64],
            h3: [0; 1024],
            h4: [0; 256],
        }
    }
}

/// Full-coverage skip-uniform LSD Radix sort over ALL 64 bits [0..64) including unsorted ordinals [0..18)!
/// Returns `(in_opt_b, active_passes)`: if `in_opt_b` is true, sorted output is in `opt_b`, else `opt_a`.
fn radix_sort_draw_keys64(
    src: &[u64],
    opt_a: &mut [u64],
    opt_b: &mut [u64],
    sc: &mut RadixScratch,
) -> (bool, u32) {
    let n = src.len();
    if n == 0 {
        return (false, 0);
    }
    let first = src[0];
    let mut diff_mask = 0u64;
    for &k in src {
        diff_mask |= k ^ first;
    }
    let act_o0 = (diff_mask & 0x1FF) != 0;
    let act_o1 = ((diff_mask >> 9) & 0x1FF) != 0;
    let act0 = ((diff_mask >> 18) & 0x7FF) != 0;
    let act1 = ((diff_mask >> 29) & 0x7FF) != 0;
    let act2 = ((diff_mask >> 40) & 0x3F) != 0;
    let act3 = ((diff_mask >> 46) & 0x3FF) != 0;
    let act4 = ((diff_mask >> 56) & 0xFF) != 0;

    if act_o0 { sc.h_ord0.fill(0); }
    if act_o1 { sc.h_ord1.fill(0); }
    if act0 { sc.h0.fill(0); }
    if act1 { sc.h1.fill(0); }
    if act2 { sc.h2.fill(0); }
    if act3 { sc.h3.fill(0); }
    if act4 { sc.h4.fill(0); }

    for &k in src {
        if act_o0 { sc.h_ord0[(k & 0x1FF) as usize] += 1; }
        if act_o1 { sc.h_ord1[((k >> 9) & 0x1FF) as usize] += 1; }
        if act0 { sc.h0[((k >> 18) & 0x7FF) as usize] += 1; }
        if act1 { sc.h1[((k >> 29) & 0x7FF) as usize] += 1; }
        if act2 { sc.h2[((k >> 40) & 0x3F) as usize] += 1; }
        if act3 { sc.h3[((k >> 46) & 0x3FF) as usize] += 1; }
        if act4 { sc.h4[((k >> 56) & 0xFF) as usize] += 1; }
    }

    let prefix = |h: &mut [u32]| {
        let mut s = 0u32;
        for c in h.iter_mut() {
            let v = *c;
            *c = s;
            s += v;
        }
    };
    if act_o0 { prefix(&mut sc.h_ord0); }
    if act_o1 { prefix(&mut sc.h_ord1); }
    if act0 { prefix(&mut sc.h0); }
    if act1 { prefix(&mut sc.h1); }
    if act2 { prefix(&mut sc.h2); }
    if act3 { prefix(&mut sc.h3); }
    if act4 { prefix(&mut sc.h4); }

    let mut passes = 0u32;
    let mut in_b = false;

    macro_rules! run_stage {
        ($act:expr, $hist:expr, $shift:expr, $mask:expr) => {
            if $act {
                if passes == 0 {
                    for &k in src {
                        let b = ((k >> $shift) & $mask) as usize;
                        let pos = $hist[b] as usize;
                        $hist[b] = (pos + 1) as u32;
                        opt_b[pos] = k;
                    }
                    in_b = true;
                } else if in_b {
                    for &k in opt_b[..n].iter() {
                        let b = ((k >> $shift) & $mask) as usize;
                        let pos = $hist[b] as usize;
                        $hist[b] = (pos + 1) as u32;
                        opt_a[pos] = k;
                    }
                    in_b = false;
                } else {
                    for &k in opt_a[..n].iter() {
                        let b = ((k >> $shift) & $mask) as usize;
                        let pos = $hist[b] as usize;
                        $hist[b] = (pos + 1) as u32;
                        opt_b[pos] = k;
                    }
                    in_b = true;
                }
                passes += 1;
            }
        };
    }

    run_stage!(act_o0, sc.h_ord0, 0, 0x1FF);
    run_stage!(act_o1, sc.h_ord1, 9, 0x1FF);
    run_stage!(act0, sc.h0, 18, 0x7FF);
    run_stage!(act1, sc.h1, 29, 0x7FF);
    run_stage!(act2, sc.h2, 40, 0x3F);
    run_stage!(act3, sc.h3, 46, 0x3FF);
    run_stage!(act4, sc.h4, 56, 0xFF);

    if passes == 0 {
        opt_a[..n].copy_from_slice(src);
        return (false, 0);
    }
    (in_b, passes)
}

/// Use the two full-length radix buffers as the live draw order and scratch. Either
/// one can hold the last active pass, including when the input is uniform.
fn sort_cold_draws(src: &[u64], keys: &mut Vec<u64>, scratch: &mut Vec<u64>, sc: &mut RadixScratch) -> u32 {
    let (in_b, passes) = radix_sort_draw_keys64(src, keys, scratch, sc);
    if in_b {
        std::mem::swap(keys, scratch);
    }
    passes
}

/// Repair the full 64-bit order in one edited bundle. Insertion needs one shift per inversion,
/// usually few for depth-only edits within (pass, PSO, workflow, material) runs. After a budget
/// of one shift per key, finish the current insertion and switch to bounded O(n log n) sorting.
/// Equal keys are indistinguishable here, including the ordinal used to gather the draw.
fn repair_draw_bundle(keys: &mut [u64]) {
    let mut shifts_left = keys.len();
    for i in 1..keys.len() {
        let key = keys[i];
        if keys[i - 1] <= key {
            continue;
        }
        let mut j = i;
        while j > 0 && keys[j - 1] > key {
            keys[j] = keys[j - 1];
            j -= 1;
        }
        keys[j] = key;
        if i - j >= shifts_left {
            keys.sort_unstable();
            return;
        }
        shifts_left -= i - j;
    }
}

fn bench_r3_draw_sort_v2() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x3333);
    const N_DRAWS: usize = 16_384;
    const CHUNK: usize = 64;
    const N_CHUNKS: usize = N_DRAWS / CHUNK; // 256 chunks
    const FRAMES: usize = 16;

    // Build 16,384 draws cleanly partitioned across 256 RenderBundle buckets (bucket c stored in pass and PSO bits 2..5)
    // and shuffle globally so BOTH ordinals [0..18) and keys [0..64) start completely unsorted!
    let mut items_by_ord = Vec::with_capacity(N_DRAWS);
    let mut shuffled_items = Vec::with_capacity(N_DRAWS);
    for ord in 0..N_DRAWS as u32 {
        let c = (ord as usize) / CHUNK;
        let pass = (c >> 4) as u8; // 0..16
        let local_pso = (rng.next_u32() % 4) as u8;
        let pso = (((c & 0xF) as u8) << 2) | local_pso;
        let wf = (rng.next_u32() % 5) as u8;
        let mat_bg = (rng.next_u32() % 24) as u16;
        let depth_q14 = if ord % 7 == 0 { 1024 } else { (rng.next_u32() & 0x3FFF) as u16 };
        let key = pack_draw_key64(pass, pso, wf, mat_bg, depth_q14, ord);
        let item = DrawItem {
            key,
            mesh_id: ord & 1023,
            first_idx: (ord & 255) * 192,
            idx_cnt: 192,
            base_vtx: (ord & 511) as i32 * 64,
            vb_id: ord & 3,
            ib_id: ord & 3,
        };
        items_by_ord.push(item);
        shuffled_items.push(item);
    }
    for i in (1..N_DRAWS).rev() {
        let j = (rng.next_u32() as usize) % (i + 1);
        shuffled_items.swap(i, j);
    }
    let shuffled_keys: Vec<u64> = shuffled_items.iter().map(|d| d.key).collect();

    // Mark 16 of 256 chunks (6.25%) dirty on frames 1..FRAMES. Only the depth field of their keys changes, so
    // no draw leaves its chunk. A camera that moves changes nearly every depth: that is the all-dirty case.
    let mut few_dirty = [0u64; 4];
    for c in (0..N_CHUNKS).step_by(16) {
        few_dirty[c >> 6] |= 1u64 << (c & 63);
    }

    let mut base_items = shuffled_items.clone();
    let mut base_keys = vec![0u64; N_DRAWS];
    let mut base_cmds = vec![0u64; N_DRAWS * 6];
    let mut opt_keys = vec![0u64; N_DRAWS];
    let mut opt_b = vec![0u64; N_DRAWS];
    let mut opt_cmds = vec![0u64; N_DRAWS * 6]; // [up to 6 words/draw worst-case unmerged pso+bg+draw4]
    let mut bundle_len = vec![0u32; N_CHUNKS];
    let mut radix_scratch = RadixScratch::new();

    // Honest shadowed command encoder gathering DrawItem fields & emitting 32 B draw (incl. mesh_id|base_vtx) / 8 B state records.
    let encode_chunk_shadowed = |slice: &[u64], items: &[DrawItem], out: &mut [u64]| -> (u32, u32, u64) {
        let mut last_pso = u8::MAX;
        let mut last_bg = u16::MAX;
        let mut writes = 0usize;
        let mut binds = 0u32;
        for &k in slice {
            let pso = ((k >> 52) & 0xFF) as u8;
            let bg = ((k >> 32) & 0x3FFF) as u16;
            if pso != last_pso {
                out[writes] = 0x1000_0000 | u64::from(pso);
                writes += 1;
                binds += 1;
                last_pso = pso;
            }
            if bg != last_bg {
                out[writes] = 0x2000_0000 | u64::from(bg);
                writes += 1;
                binds += 1;
                last_bg = bg;
            }
            let ord = (k & 0x3_FFFF) as usize;
            let it = items[ord];
            out[writes] = 0x3000_0000 | (k & 0x3_FFFF);
            out[writes + 1] = u64::from(it.first_idx) | (u64::from(it.idx_cnt) << 32);
            out[writes + 2] = u64::from(it.vb_id) | (u64::from(it.ib_id) << 32);
            out[writes + 3] = u64::from(it.mesh_id) | (u64::from(it.base_vtx as u32) << 32);
            writes += 4;
        }
        let cmd_bytes = (writes as u64) * 8;
        (writes as u32, binds, cmd_bytes)
    };

    let (mut base_us, mut opt_us) = (0.0, 0.0);
    let (mut base_binds, mut base_cmd_bytes, mut base_draws_total) = (0u64, 0u64, 0u64);
    let (mut opt_binds, mut opt_cmd_bytes, mut opt_reencoded_draws, mut opt_radix_passes) = (0u64, 0u64, 0u64, 0u32);
    let (mut missed_binds, mut draw_idx) = (0usize, 0usize);
    let mut ref_sorted: Vec<u64> = Vec::new();
    let mut all_dirty_note = String::new();
    // The all-dirty case is counted and checked first; the timed case is the one the kernel reports.
    for (all_dirty, dirty_chunk_bits) in [(true, [!0u64; 4]), (false, few_dirty)] {
        // Baseline: 16 frames of full DrawItem sort + the same shadowed encoder across ALL 16,384 draws.
        let mut run_base = || -> u64 {
            base_items.copy_from_slice(&shuffled_items);
            let mut binds = 0u64;
            let mut bytes_written = 0u64;
            let mut draws_done = 0u64;
            for f in 0..FRAMES {
                if f > 0 {
                    // The same depth edits as the optimized arm
                    for item in &mut base_items {
                        let ord = (item.key & 0x3_FFFF) as usize;
                        let c = ord / CHUNK;
                        if (dirty_chunk_bits[c >> 6] >> (c & 63)) & 1 != 0 {
                            item.key ^= 0x0000_0000_0500_0000 ^ (u64::from(f as u32 & 1) << 20);
                        }
                    }
                }
                base_items.sort_unstable_by_key(|d| d.key);
                for (key, item) in base_keys.iter_mut().zip(&base_items) {
                    *key = item.key;
                }
                let (_, b_cnt, bw) = encode_chunk_shadowed(&base_keys, &items_by_ord, &mut base_cmds);
                binds += u64::from(b_cnt);
                bytes_written += bw;
                draws_done += N_DRAWS as u64;
            }
            base_binds = binds;
            base_cmd_bytes = bytes_written;
            base_draws_total = draws_done;
            base_cmds[3] ^ bytes_written
        };

        // SOTA: Zero pre-timer pre-population! Frame 0 starts cold (full 64b radix sort + gather + encode all 256 chunks);
        // Frames 1..FRAMES repair the 64-bit order, gather and shadow-encode only dirty chunks.
        let mut run_opt = || -> u64 {
            let mut reenc = 0u64;
            let mut binds = 0u64;
            let mut bytes_written = 0u64;

            // Frame 0: completely cold start!
            let passes = sort_cold_draws(&shuffled_keys, &mut opt_keys, &mut opt_b, &mut radix_scratch);
            for c in 0..N_CHUNKS {
                let (len, b_cnt, bw) = encode_chunk_shadowed(
                    &opt_keys[c * CHUNK..(c + 1) * CHUNK],
                    &items_by_ord,
                    &mut opt_cmds[c * CHUNK * 6..(c + 1) * CHUNK * 6],
                );
                bundle_len[c] = len;
                reenc += CHUNK as u64;
                binds += u64::from(b_cnt);
                bytes_written += bw;
            }
            opt_radix_passes = passes;

            // No key can cross a chunk boundary under these depth edits. A change of bucket
            // would require repartitioning the draw list before repairing individual chunks.
            for f in 1..FRAMES {
                for w_idx in 0..4usize {
                    let mut m = dirty_chunk_bits[w_idx];
                    while m != 0 {
                        let bit = m.trailing_zeros() as usize;
                        m &= m - 1;
                        let c = (w_idx << 6) + bit;
                        let dst_slice = &mut opt_keys[c * CHUNK..(c + 1) * CHUNK];
                        for key in dst_slice.iter_mut() {
                            *key ^= 0x0000_0000_0500_0000 ^ (u64::from(f as u32 & 1) << 20);
                        }
                        repair_draw_bundle(dst_slice);
                        let (len, b_cnt, bw) = encode_chunk_shadowed(
                            dst_slice,
                            &items_by_ord,
                            &mut opt_cmds[c * CHUNK * 6..(c + 1) * CHUNK * 6],
                        );
                        bundle_len[c] = len;
                        reenc += CHUNK as u64;
                        binds += u64::from(b_cnt);
                        bytes_written += bw;
                    }
                }
            }
            opt_reencoded_draws = reenc;
            opt_binds = binds;
            opt_cmd_bytes = bytes_written;
            opt_keys[N_DRAWS - 1] ^ u64::from(bundle_len[0])
        };

        if all_dirty {
            run_base();
            run_opt();
        } else {
            (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);
        }

        // Verify Frame 15 final sorted order & every emitted command/bind matches reference std sort bit-for-bit!
        ref_sorted = base_items.iter().map(|d| d.key).collect();
        ref_sorted.sort();
        assert_eq!(opt_keys, ref_sorted, "R3 full 64-bit draw order diverged from reference sort!");
        missed_binds = 0;
        draw_idx = 0;
        for c in 0..N_CHUNKS {
            let mut cur_pso = u64::MAX;
            let mut cur_bg = u64::MAX;
            let base_off = c * CHUNK * 6;
            let mut i = 0usize;
            while i < bundle_len[c] as usize {
                let cmd = opt_cmds[base_off + i];
                match cmd >> 28 {
                    1 => { cur_pso = cmd & 0xFF; i += 1; }
                    2 => { cur_bg = cmd & 0x3FFF; i += 1; }
                    3 => {
                        let expected = ref_sorted[draw_idx];
                        let ord = (cmd & 0x3_FFFF) as usize;
                        if cur_pso != ((expected >> 52) & 0xFF)
                            || cur_bg != ((expected >> 32) & 0x3FFF)
                            || (cmd & 0x3_FFFF) != (expected & 0x3_FFFF)
                            || opt_cmds[base_off + i + 1] != (u64::from(items_by_ord[ord].first_idx) | (u64::from(items_by_ord[ord].idx_cnt) << 32))
                            || opt_cmds[base_off + i + 2] != (u64::from(items_by_ord[ord].vb_id) | (u64::from(items_by_ord[ord].ib_id) << 32))
                            || opt_cmds[base_off + i + 3] != (u64::from(items_by_ord[ord].mesh_id) | (u64::from(items_by_ord[ord].base_vtx as u32) << 32))
                        {
                            missed_binds += 1;
                        }
                        draw_idx += 1;
                        i += 4;
                    }
                    _ => { missed_binds += 1; i += 1; }
                }
            }
        }
        assert_eq!(draw_idx, N_DRAWS);
        assert_eq!(missed_binds, 0);
        if all_dirty {
            assert_eq!(opt_reencoded_draws, base_draws_total, "R3: a frame that dirties every chunk saves no draw");
            let byte_cut = (1.0 - opt_cmd_bytes as f64 / base_cmd_bytes as f64) * 100.0;
            all_dirty_note = format!("all chunks dirty: draws {base_draws_total}->{opt_reencoded_draws} (0.0%), cmd_bytes {byte_cut:.1}% less");
        }
    }

    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let draw_cut = (1.0 - opt_reencoded_draws as f64 / base_draws_total as f64) * 100.0;
    let byte_cut = (1.0 - opt_cmd_bytes as f64 / base_cmd_bytes as f64) * 100.0;
    let inv_ok = missed_binds == 0 && draw_idx == N_DRAWS && opt_keys == ref_sorted;

    let digest = digest_r3(&opt_keys, &opt_cmds, &bundle_len, opt_radix_passes);

    KernelResult {
        id: "R3",
        name: "draw_sort_v2",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_draws_total as u64,
        v2_work: opt_reencoded_draws as u64,
        baseline_bytes: base_cmd_bytes as u64,
        v2_bytes: opt_cmd_bytes as u64,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: draw_cut,
        mem_reduction_pct: byte_cut,
        parity_note: format!(
            "6.25% dirty chunks, depth-only edits: cold 64b shuffled radix ({opt_radix_passes}/7 stg, 0 pre-pop) + in-place bundle repair, draws {base_draws_total}->{opt_reencoded_draws} (-{draw_cut:.1}%), cmd_bytes -{byte_cut:.1}%, binds {base_binds}->{opt_binds}; {all_dirty_note}"
        ),
        digest,
        invariant_ok: inv_ok,
    }
}

// ===========================================================================
// R4: bindless_table_v2_hero_rig — WebGPU-Core texture_2d_array + 2-Way Cache + HeroLightRig16
// ===========================================================================

/// 256-entry ROM Rim/Shadow Tint LUT (BUG-D12-07: eliminates 0.03333 u4x2 rim tint quantization error!).
#[inline]
fn rim_tint_lut_entry(lut_id: u8) -> [f32; 3] {
    let idx = lut_id as f32;
    [
        0.5 + 0.5 * det_sin_f32(idx * 0.17),
        0.5 + 0.5 * det_cos_f32(idx * 0.23),
        0.5 + 0.5 * det_sin_f32(idx * 0.31 + 1.0),
    ]
}

#[derive(Clone, Copy)]
struct HeroRigUnpacked {
    key_dir: [f32; 3],
    weight: f32,
    key_tint: [f32; 3],
    sss: f32,
    warm_rim: f32,
    cool_rim: f32,
    rim_tint_lut_id: u8,
    rim_tint_rgb: [f32; 3],
    yaw_clamp: f32, // radians in [0, PI]
    angel: f32,
    bangs_shadow: f32,
    catchlight: f32,
    active: bool,
}

#[inline]
fn valid_rig_direction(n: [f32; 3]) -> bool {
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    // Finite components can still overflow the sum. Preserve that case.
    l1 > 1e-12 && (l1.is_finite() || n.iter().all(|x| x.is_finite()))
}

#[inline]
fn rig_direction(r: &HeroRigUnpacked) -> ([f32; 3], bool) {
    if valid_rig_direction(r.key_dir) { (r.key_dir, r.active) } else { ([0.0, 1.0, 0.0], false) }
}

/// Quantize an unsigned field to nearest, with half steps rounded up. The
/// saturating float cast maps NaN and negatives to zero. Cap before adding
/// the half step, so even +Inf safely maps to the largest code.
#[inline]
fn rig_unorm(x: f32, top: u8) -> u32 {
    let limit = 2 * u32::from(top);
    (((x * limit as f32) as u32).min(limit) + 1) >> 1
}

#[inline]
fn rig_key(r: &HeroRigUnpacked) -> (u32, u32) {
    let valid = valid_rig_direction(r.key_dir);
    let oct = if valid { pack_oct24(r.key_dir) } else { 2047 << 12 }; // +Y, inactive
    (oct | (rig_unorm(r.weight, 255) << 24), u32::from(valid && r.active) << 31)
}

#[inline(always)]
fn rig_fields(r: &HeroRigUnpacked, active: u32) -> [u32; 3] {
    let w1 = pack_rgb9e5(r.key_tint);
    let sss = rig_unorm(r.sss, 255);
    let wr = rig_unorm(r.warm_rim, 255);
    let cr = rig_unorm(r.cool_rim, 255);
    let w2 = sss | (wr << 8) | (cr << 16) | (u32::from(r.rim_tint_lut_id) << 24);
    let yc = rig_unorm(r.yaw_clamp / PI, 255);
    let ang = rig_unorm(r.angel, 255);
    let bs = rig_unorm(r.bangs_shadow, 255);
    let cl = rig_unorm(r.catchlight, 127);
    let w3 = yc | (ang << 8) | (bs << 16) | (cl << 24) | active;
    [w1, w2, w3]
}

#[inline]
fn rig_words(w0: u32, [w1, w2, w3]: [u32; 3]) -> HeroLightRig16 {
    HeroLightRig16 {
        w0_oct24_weight: w0,
        w1_tint_rgb9e5: w1,
        w2_sss_rim: w2,
        w3_face_ctrl: w3,
    }
}

#[inline]
fn pack_hero_rig16(r: &HeroRigUnpacked) -> HeroLightRig16 {
    let (w0, active) = rig_key(r);
    rig_words(w0, rig_fields(r, active))
}

#[inline]
fn store_rig_key(out: &mut HeroLightRig16, key: u32, active: u32) {
    out.w0_oct24_weight = key;
    out.w3_face_ctrl = (out.w3_face_ctrl & 0x7fff_ffff) | active;
}

/// Key-only events also rewrite the high bit: a direction becoming invalid must
/// disable the old rig. Unknown event types and the first upload always use a full refresh.
#[inline]
fn update_hero_rig16(out: &mut HeroLightRig16, input: &HeroRigUnpacked, full: bool) {
    if full {
        *out = pack_hero_rig16(input);
    } else {
        let (key, active) = rig_key(input);
        store_rig_key(out, key, active);
    }
}

// Split the sign choice from the hemisphere fold so four projections
// can run together. Preserve sign_nz(-0.0) == +1 for the lower hemisphere.
#[inline(always)]
fn batch_rig_key(r: &HeroRigUnpacked) -> u32 {
    let n = r.key_dir;
    let inv = 1.0 / (n[0].abs() + n[1].abs() + n[2].abs());
    let (x, y) = (n[0] * inv, n[1] * inv);
    let u = if n[2] < 0.0 { 1.0 - y.abs() } else { x.abs() };
    let v = if n[2] < 0.0 { 1.0 - x.abs() } else { y.abs() };
    let fx = u.clamp(-1.0, 1.0) * sign_nz(x) * 2047.0;
    let fy = v.clamp(-1.0, 1.0) * sign_nz(y) * 2047.0;
    oct24_projected::<true>(n, fx, fy) | (rig_unorm(r.weight, 255) << 24)
}

#[inline(never)]
fn batch_rig_keys(r: &[HeroRigUnpacked; 4]) -> [u32; 4] {
    [batch_rig_key(&r[0]), batch_rig_key(&r[1]), batch_rig_key(&r[2]), batch_rig_key(&r[3])]
}

// Keep fields in separate columns for quantization. Only the final 16 B
// rows enter the persistent mirror and the upload spans.
#[inline(never)]
fn batch_fields(rows: &[HeroRigUnpacked; 4]) -> [[u32; 4]; 3] {
    let row = |i: usize| rig_fields(&rows[i], u32::from(rows[i].active) << 31);
    let [a, b, c, d] = [row(0), row(1), row(2), row(3)];
    std::array::from_fn(|i| [a[i], b[i], c[i], d[i]])
}

#[inline]
fn update_hero_batch(out: &mut [HeroLightRig16; 4], rows: &[HeroRigUnpacked; 4], full: bool) {
    let keys = batch_rig_keys(rows);
    if full {
        let [tint, rim, face] = batch_fields(rows);
        for i in 0..4 {
            out[i] = rig_words(keys[i], [tint[i], rim[i], face[i]]);
        }
    } else {
        for i in 0..4 {
            store_rig_key(&mut out[i], keys[i], u32::from(rows[i].active) << 31);
        }
    }
}

#[inline]
fn store_legacy_rig(out: &mut [f32; 16], r: &HeroRigUnpacked, dir: [f32; 3], active: bool, full: bool) {
    let flag = u32::from(active) as f32;
    if !full {
        out[..4].copy_from_slice(&[dir[0], dir[1], dir[2], r.weight]);
        out[11] = flag;
        return;
    }
    // The LUT index identifies all three rim channels.
    *out = [
        dir[0], dir[1], dir[2], r.weight,
        r.key_tint[0], r.key_tint[1], r.key_tint[2], r.sss,
        r.warm_rim, r.cool_rim, f32::from(r.rim_tint_lut_id), flag,
        r.yaw_clamp, r.angel, r.bangs_shadow, r.catchlight,
    ];
}

#[inline]
fn update_legacy_rig(out: &mut [f32; 16], r: &HeroRigUnpacked, full: bool) {
    let (dir, active) = rig_direction(r);
    store_legacy_rig(out, r, rig_unit_dir(dir), active, full);
}

#[inline]
fn update_legacy_batch(out: &mut [[f32; 16]; 4], rows: &[HeroRigUnpacked; 4], full: bool) {
    let units = rows.each_ref().map(|r| {
        let n = r.key_dir;
        v3_scale(n, 1.0 / v3_dot(n, n).sqrt())
    });
    for i in 0..4 {
        store_legacy_rig(&mut out[i], &rows[i], units[i], rows[i].active, full);
    }
}

// Keep the exceptional-input path out of the vectorized common case.
#[inline(never)]
fn scalar_rig_group<T>(
    out: &mut [T; 4], rows: &[HeroRigUnpacked; 4], full: bool,
    one: impl Fn(&mut T, &HeroRigUnpacked, bool),
) {
    for i in 0..4 {
        one(&mut out[i], &rows[i], full);
    }
}

/// Both arms use the same mask, eligibility and iteration order. A batch
/// covers only four adjacent dirty rows with the same field provenance.
/// Small, nonfinite, overflowed and mixed groups retain the scalar guards.
#[inline(always)]
fn update_rig_rows<T>(
    out: &mut [T; 64],
    inputs: &[HeroRigUnpacked],
    mut dirty: u64,
    full: u64,
    one: impl Fn(&mut T, &HeroRigUnpacked, bool),
    batch: impl Fn(&mut [T; 4], &[HeroRigUnpacked; 4], bool),
) {
    while dirty != 0 {
        let h = dirty.trailing_zeros() as usize;
        let fields = (full >> h) & 15;
        if (dirty >> h) & 15 == 15 && (fields == 0 || fields == 15) {
            let rows = inputs[h..].first_chunk::<4>().unwrap();
            let group = out[h..].first_chunk_mut().unwrap();
            // Use the unguarded normalization only well clear of the 1e-12
            // length cutoff. A nonfinite weight goes through a scalar copy
            // to keep a signaling NaN intact in the float control.
            let eligible = rows.iter().fold(true, |ok, r| {
                let len2 = v3_dot(r.key_dir, r.key_dir);
                ok & (len2 > 1e-23) & len2.is_finite() & r.weight.is_finite()
            });
            if eligible {
                batch(group, rows, fields == 15);
            } else {
                scalar_rig_group(group, rows, fields == 15, &one);
            }
            dirty ^= 15 << h;
            continue;
        }
        one(&mut out[h], &inputs[h], fields & 1 != 0);
        dirty &= dirty - 1;
    }
}

#[inline]
fn unpack_hero_rig16(p: HeroLightRig16) -> HeroRigUnpacked {
    let lut_id = (p.w2_sss_rim >> 24) as u8;
    HeroRigUnpacked {
        key_dir: unpack_oct24(p.w0_oct24_weight),
        weight: ((p.w0_oct24_weight >> 24) as f32) / 255.0,
        key_tint: unpack_rgb9e5(p.w1_tint_rgb9e5),
        sss: ((p.w2_sss_rim & 0xFF) as f32) / 255.0,
        warm_rim: (((p.w2_sss_rim >> 8) & 0xFF) as f32) / 255.0,
        cool_rim: (((p.w2_sss_rim >> 16) & 0xFF) as f32) / 255.0,
        rim_tint_lut_id: lut_id,
        rim_tint_rgb: rim_tint_lut_entry(lut_id),
        yaw_clamp: (((p.w3_face_ctrl & 0xFF) as f32) / 255.0) * PI,
        angel: (((p.w3_face_ctrl >> 8) & 0xFF) as f32) / 255.0,
        bangs_shadow: (((p.w3_face_ctrl >> 16) & 0xFF) as f32) / 255.0,
        catchlight: (((p.w3_face_ctrl >> 24) & 0x7F) as f32) / 127.0,
        active: (p.w3_face_ctrl >> 31) != 0,
    }
}

/// 2-way set-associative 16-slot cache with 1-bit per-set MRU/LRU eviction (8 sets x 2 ways).
struct DirectMappedEpochCache {
    keys: [u64; 16],
    generations: [u32; 16],
    occupancy_mask: u32,
    mru_mask: u8, // bit `set`: 0 => way 0 MRU (evict way 1); 1 => way 1 MRU (evict way 0)
    creations: u32,
}

impl DirectMappedEpochCache {
    const SETS: usize = 8;

    fn new() -> Self {
        Self { keys: [0; 16], generations: [0; 16], occupancy_mask: 0, mru_mask: 0, creations: 0 }
    }

    #[inline]
    fn lookup_or_create(&mut self, key: u64, epoch: u32) -> usize {
        let set = (key as usize) & (Self::SETS - 1);
        let base = set * 2;
        for way in 0..2 {
            let slot = base + way;
            if ((self.occupancy_mask >> slot) & 1) != 0
                && self.keys[slot] == key
                && self.generations[slot] == epoch
            {
                if way == 0 {
                    self.mru_mask &= !(1u8 << set);
                } else {
                    self.mru_mask |= 1u8 << set;
                }
                return slot;
            }
        }
        let target_way = if ((self.occupancy_mask >> base) & 1) == 0 {
            0
        } else if ((self.occupancy_mask >> (base + 1)) & 1) == 0 {
            1
        } else if ((self.mru_mask >> set) & 1) == 0 {
            1
        } else {
            0
        };
        let target = base + target_way;
        self.keys[target] = key;
        self.generations[target] = epoch;
        self.occupancy_mask |= 1u32 << target;
        if target_way == 0 {
            self.mru_mask &= !(1u8 << set);
        } else {
            self.mru_mask |= 1u8 << set;
        }
        self.creations += 1;
        target
    }

    #[inline]
    fn retire_epoch(&mut self) {
        self.occupancy_mask = 0;
        self.mru_mask = 0;
    }
}

/// Real ring-fence / in-flight slot hazard check: ensures slot's pending GPU fence has retired before overwrite.
#[inline]
fn acquire_ring_slot_checked(
    slot_fences: &mut [u64],
    slot: usize,
    submit_fence: u64,
    completed_fence: u64,
) -> bool {
    let prev = slot_fences[slot];
    let safe = prev == 0 || prev <= completed_fence;
    if safe {
        slot_fences[slot] = submit_fence;
    }
    safe
}

/// Layers of the history texture array, one written each frame. The shader takes `frame_index % HISTORY_LAYERS`.
const HISTORY_LAYERS: usize = 4;

/// Both encoders prepare the two material handles once per frame, in a private epoch cache.
/// These keys have disjoint sets, so resolving the second cannot evict the first. No handles
/// survive a frame, much less a resource replacement. All draws select the layer in FrameUniform.
#[inline]
fn r4_history_handles<const ARRAY: bool>(cache: &mut DirectMappedEpochCache, frame: usize, epoch: u32) -> [usize; 2] {
    let view = if ARRAY { 0x57A7_1C00 } else { 0x1E6A_C000 | (((frame % HISTORY_LAYERS) as u64) << 1) };
    [cache.lookup_or_create(view, epoch), cache.lookup_or_create(view | 1, epoch)]
}

/// Static part of a draw, written when the draw is created or its material changes.
#[inline]
fn r4_draw_record(lut_layer: u16, rig_index: u16) -> u32 {
    u32::from(lut_layer) | (u32::from(rig_index) << 16)
}

/// Bit `i` is set when record `i` has to be written again.
fn r4_changed_records(old: &[u32; 64], new: &[u32; 64]) -> u64 {
    (0..64).fold(0, |mask, i| mask | (u64::from(old[i] != new[i]) << i))
}

/// Frames that would overwrite a ring slot the GPU may still read, with three frames in flight.
#[cfg(test)]
fn r4_ring_hazards(slots: usize, frames: usize) -> u32 {
    let mut fences = vec![0u64; slots];
    let safe = |f: &usize| acquire_ring_slot_checked(&mut fences, f % slots, (*f as u64) + 1, ((*f as u64) + 1).saturating_sub(3));
    frames as u32 - (0..frames).filter(safe).count() as u32
}

/// Coalesces a u64 slot dirty mask into 1 or 2 disjoint contiguous `(start, len)` DMA spans (D12 OPT-4).
#[inline]
fn coalesce_two_spans(dirty_mask: u64) -> [(u32, u32); 2] {
    if dirty_mask == 0 {
        return [(0, 0), (0, 0)];
    }
    let first = dirty_mask.trailing_zeros();
    let last = 63 - dirty_mask.leading_zeros();
    // A single run has no gap. This includes all 64 rows on a cold upload.
    let run = dirty_mask >> first;
    if run & run.wrapping_add(1) == 0 {
        return [(first, last - first + 1), (0, 0)];
    }
    // Scan zeros between set bits in O(popcnt) using ctz!
    let mut m = dirty_mask;
    let mut prev = m.trailing_zeros();
    m &= m - 1;
    let mut best_gap_start = 0u32;
    let mut best_gap_len = 0u32;
    while m != 0 {
        let cur = m.trailing_zeros();
        m &= m - 1;
        let gap = cur - prev - 1;
        if gap > best_gap_len {
            best_gap_len = gap;
            best_gap_start = prev + 1;
        }
        prev = cur;
    }
    if best_gap_len >= 2 {
        let s0_len = best_gap_start - first;
        let s1_start = best_gap_start + best_gap_len;
        let s1_len = last - s1_start + 1;
        [(first, s0_len), (s1_start, s1_len)]
    } else {
        [(first, last - first + 1), (0, 0)]
    }
}

fn verify_hero_rig16_50k() -> (f32, f32, f32, f32) {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x4444);
    let mut max_dir_err = 0.0f32;
    let mut max_scalar_err = 0.0f32;
    let mut max_tint_rel = 0.0f32;
    let mut max_rim_rgb_err = 0.0f32;

    // Zero direction (0,0,0) must force active=false & finite direction!
    let zero_rig = HeroRigUnpacked {
        key_dir: [0.0, 0.0, 0.0], weight: 0.5, key_tint: [1.2, 0.9, 0.7],
        sss: 0.25, warm_rim: 0.5, cool_rim: 0.3, rim_tint_lut_id: 7, rim_tint_rgb: rim_tint_lut_entry(7),
        yaw_clamp: 1.5, angel: 0.2, bangs_shadow: 0.4, catchlight: 0.6, active: true,
    };
    let z_unp = unpack_hero_rig16(pack_hero_rig16(&zero_rig));
    assert!(z_unp.key_dir.iter().all(|v| v.is_finite()));
    assert!(!z_unp.active, "zero key_dir must force active=false");

    for i in 0..50_000u32 {
        let dir = rng.unit_vec3();
        let tint = [rng.f32_range(0.05, 2.0), rng.f32_range(0.05, 2.0), rng.f32_range(0.05, 2.0)];
        let lut_id = (i & 255) as u8;
        let inp = HeroRigUnpacked {
            key_dir: dir,
            weight: rng.f32_01(),
            key_tint: tint,
            sss: rng.f32_01(),
            warm_rim: rng.f32_01(),
            cool_rim: rng.f32_01(),
            rim_tint_lut_id: lut_id,
            rim_tint_rgb: rim_tint_lut_entry(lut_id),
            yaw_clamp: rng.f32_range(0.0, PI),
            angel: rng.f32_01(),
            bangs_shadow: rng.f32_01(),
            catchlight: rng.f32_01(),
            active: (rng.next_u32() & 1) != 0,
        };
        let out = unpack_hero_rig16(pack_hero_rig16(&inp));
        let peak = inp.key_tint[0].max(inp.key_tint[1]).max(inp.key_tint[2]).max(1e-6);
        for c in 0..3 {
            max_dir_err = max_dir_err.max((inp.key_dir[c] - out.key_dir[c]).abs());
            max_tint_rel = max_tint_rel.max((inp.key_tint[c] - out.key_tint[c]).abs() / peak);
            max_rim_rgb_err = max_rim_rgb_err.max((inp.rim_tint_rgb[c] - out.rim_tint_rgb[c]).abs());
        }
        max_scalar_err = max_scalar_err
            .max((inp.weight - out.weight).abs())
            .max((inp.sss - out.sss).abs())
            .max((inp.warm_rim - out.warm_rim).abs())
            .max((inp.cool_rim - out.cool_rim).abs())
            .max((inp.yaw_clamp - out.yaw_clamp).abs() / PI)
            .max((inp.angel - out.angel).abs())
            .max((inp.bangs_shadow - out.bangs_shadow).abs())
            .max((inp.catchlight - out.catchlight).abs());
        assert_eq!(inp.active, out.active);
        assert_eq!(inp.rim_tint_lut_id, out.rim_tint_lut_id);
    }
    assert!(max_rim_rgb_err < 1e-6, "rim_tint LUT error {max_rim_rgb_err}");
    (max_dir_err, max_scalar_err, max_tint_rel, max_rim_rgb_err)
}

fn bench_r4_bindless_table_v2_hero_rig() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x4004);
    const FRAMES: usize = 64;
    const HEROES: usize = 64;
    const ITERS: usize = 200;

    let mut hero_inputs = Vec::with_capacity(HEROES);
    for h in 0..HEROES {
        let lut_id = ((h * 11) & 255) as u8;
        hero_inputs.push(HeroRigUnpacked {
            key_dir: rng.unit_vec3(),
            weight: rng.f32_01(),
            key_tint: [rng.f32_range(0.2, 2.0), rng.f32_range(0.2, 2.0), rng.f32_range(0.2, 2.0)],
            sss: rng.f32_01(),
            warm_rim: rng.f32_01(),
            cool_rim: rng.f32_01(),
            rim_tint_lut_id: lut_id,
            rim_tint_rgb: rim_tint_lut_entry(lut_id),
            yaw_clamp: rng.f32_range(0.2, 2.2),
            angel: rng.f32_01(),
            bangs_shadow: rng.f32_01(),
            catchlight: rng.f32_01(),
            active: h < 4 || h == 55,
        });
    }

    // Build IDENTICAL per-frame hero schedule & bind-group request stream shared by BOTH run_base and run_opt!
    let mut frame_heroes = Vec::with_capacity(FRAMES);
    let mut frame_dirty_masks = [0u64; FRAMES];
    // The authoring change event specifies whether to refresh a whole rig or only
    // its direction, effective active bit and weight. First upload always sets every field.
    let mut full_rigs = [0u64; FRAMES];
    full_rigs[0] = !0;
    frame_heroes.push(hero_inputs.clone());
    frame_dirty_masks[0] = !0u64;
    for f in 1..FRAMES {
        let mut cur = frame_heroes[f - 1].clone();
        let mut dm = 0u64;
        if (f & 3) == 0 {
            let ang = (f as f32) * 0.025;
            let (sa, ca) = det_sin_cos_f32(ang);
            for h in 0..4 {
                let d = hero_inputs[h].key_dir;
                cur[h].key_dir = v3_norm([d[0] * ca - d[2] * sa, d[1], d[0] * sa + d[2] * ca]);
                cur[h].weight = (0.25 + ((f + h * 7) as f32) * 0.01).min(1.0);
                dm |= 1u64 << h;
            }
        }
        if f == 36 {
            // Scattered frame-36 slot-0 & slot-55 update testing 2-span coalescer (80 B vs 896 B!)
            cur[0].sss = (cur[0].sss + 0.15).min(1.0);
            cur[55].warm_rim = (cur[55].warm_rim + 0.20).min(1.0);
            full_rigs[f] = (1u64 << 0) | (1u64 << 55);
            dm |= full_rigs[f];
        }
        frame_dirty_masks[f] = dm;
        frame_heroes.push(cur);
    }

    // Replay every dirty event against full repacking outside the timed arms. The final
    // digest alone would miss stale fields that were corrected in a later frame.
    let mut replay = [HeroLightRig16::default(); HEROES];
    for (f, inputs) in frame_heroes.iter().enumerate() {
        update_rig_rows(&mut replay, inputs, frame_dirty_masks[f], full_rigs[f], update_hero_rig16, update_hero_batch);
        for (h, input) in inputs.iter().enumerate() {
            assert_eq!(replay[h], pack_hero_rig16(input), "frame {f}, hero {h}");
        }
    }

    // Static draw records. One material changes at frame 20.
    let first_records: [u32; HEROES] = std::array::from_fn(|h| r4_draw_record((h % 8) as u16, h as u16));
    let mut later_records = first_records;
    later_records[9] = r4_draw_record(5, 9);
    let record_writes: [u64; FRAMES] = std::array::from_fn(|f| match f {
        0 => !0,
        20 => r4_changed_records(&first_records, &later_records),
        _ => 0,
    });
    // Bytes that both arms write: the frame counter in the per-frame uniform and the draw records.
    let shared_bytes = (FRAMES * size_of::<u32>()) as u64
        + record_writes.iter().map(|m| u64::from(m.count_ones()) * size_of::<u32>() as u64).sum::<u64>();

    let mut legacy_rigs = [[0.0f32; 16]; HEROES];
    let mut base_staging = [[0.0f32; 16]; HEROES];
    let mut base_records = [0u32; HEROES];
    let mut packed_rigs = [HeroLightRig16::default(); HEROES];
    let mut upload_staging = [HeroLightRig16::default(); HEROES];
    let mut opt_records = [0u32; HEROES];

    let write_records = |f: usize, staging: &mut [u32; HEROES]| {
        let now = if f < 20 { &first_records } else { &later_records };
        let mut m = record_writes[f];
        if m == u64::MAX {
            staging.copy_from_slice(now);
            return;
        }
        while m != 0 {
            let h = m.trailing_zeros() as usize;
            m &= m - 1;
            staging[h] = now[h];
        }
    };

    // Baseline: the same 16-entry cache and dirty spans, with 64 B rigs and one bind group for each history
    // view (4) of each texture array (2).
    let mut base_hazards = 0u32;
    let mut base_bg_creates = 0u32;
    let mut base_upload_bytes = 0u64;
    let mut run_base = || -> u64 {
        let mut acc = 0u64;
        for iter in 0..ITERS {
            let mut cache = DirectMappedEpochCache::new();
            let mut up_bytes = shared_bytes;
            let mut fences = [0; HISTORY_LAYERS];
            let mut hazards = 0;
            for f in 0..FRAMES {
                let submit = f as u64 + 1;
                if !acquire_ring_slot_checked(&mut fences, f % HISTORY_LAYERS, submit, submit.saturating_sub(3)) {
                    hazards += 1;
                    continue;
                }
                let handles = r4_history_handles::<false>(&mut cache, f, 1);
                for h in 0..HEROES {
                    acc = acc.wrapping_add(handles[h & 1] as u64);
                }
                update_rig_rows(
                    &mut legacy_rigs, &frame_heroes[f], frame_dirty_masks[f], full_rigs[f],
                    update_legacy_rig, update_legacy_batch,
                );
                for &(start, len) in &coalesce_two_spans(frame_dirty_masks[f]) {
                    if len == 0 { break; }
                    let (s, e) = (start as usize, (start + len) as usize);
                    base_staging[s..e].copy_from_slice(&legacy_rigs[s..e]);
                    up_bytes += ((e - s) * size_of::<[f32; 16]>()) as u64;
                }
                write_records(f, &mut base_records);
                black_box((&base_staging, &base_records, f));
                acc = acc.wrapping_add(u64::from(base_staging[f & 3][0].to_bits()));
            }
            if iter == 0 {
                base_hazards = hazards;
                base_bg_creates = cache.creations;
                base_upload_bytes = up_bytes;
            }
            cache.retire_epoch();
        }
        acc
    };

    // SOTA: one bind group for each texture array; the shader picks the history layer from the frame counter. 16 B rigs.
    let mut opt_bg_creates = 0u32;
    let mut opt_upload_bytes = 0u64;
    let mut hazard_violations = 0u32;
    let mut run_opt = || -> u64 {
        let mut acc = 0u64;
        for iter in 0..ITERS {
            let mut cache = DirectMappedEpochCache::new();
            let mut up_bytes = shared_bytes;
            let mut fences = [0; HISTORY_LAYERS];
            let mut hazards = 0;
            for f in 0..FRAMES {
                let submit = f as u64 + 1;
                if !acquire_ring_slot_checked(&mut fences, f % HISTORY_LAYERS, submit, submit.saturating_sub(3)) {
                    hazards += 1;
                    continue;
                }
                let handles = r4_history_handles::<true>(&mut cache, f, 1);
                for h in 0..HEROES {
                    acc = acc.wrapping_add(handles[h & 1] as u64);
                }
                update_rig_rows(
                    &mut packed_rigs, &frame_heroes[f], frame_dirty_masks[f], full_rigs[f],
                    update_hero_rig16, update_hero_batch,
                );
                for &(start, len) in &coalesce_two_spans(frame_dirty_masks[f]) {
                    if len == 0 { break; }
                    let (s, e) = (start as usize, (start + len) as usize);
                    upload_staging[s..e].copy_from_slice(&packed_rigs[s..e]);
                    up_bytes += ((e - s) * size_of::<HeroLightRig16>()) as u64;
                }
                write_records(f, &mut opt_records);
                black_box((&upload_staging, &opt_records, f));
                acc = acc.wrapping_add(u64::from(upload_staging[f & 3].w0_oct24_weight));
            }
            if iter == 0 {
                opt_bg_creates = cache.creations;
                opt_upload_bytes = up_bytes;
                hazard_violations = hazards;
            }
            cache.retire_epoch();
        }
        acc
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);
    let (max_dir, max_scalar, max_tint, max_rim) = verify_hero_rig16_50k();

    // Unpacked parity assertion across all 64 live heroes between legacy_rigs and packed_rigs!
    let mut parity_dir_err = 0.0f32;
    let mut parity_scalar_err = 0.0f32;
    let mut parity_tint_err = 0.0f32;
    let mut parity_rim_err = 0.0f32;
    for h in 0..HEROES {
        let leg = legacy_rigs[h];
        let unp = unpack_hero_rig16(packed_rigs[h]);
        for c in 0..3 {
            parity_dir_err = parity_dir_err.max((leg[c] - unp.key_dir[c]).abs());
        }
        let peak = leg[4].max(leg[5]).max(leg[6]).max(1e-6);
        for c in 0..3 {
            parity_tint_err = parity_tint_err.max((leg[4 + c] - unp.key_tint[c]).abs() / peak);
        }
        assert_eq!((leg[10] as u8, leg[11] != 0.0), (unp.rim_tint_lut_id, unp.active));
        for (a, b) in rim_tint_lut_entry(leg[10] as u8).into_iter().zip(unp.rim_tint_rgb) {
            parity_rim_err = parity_rim_err.max((a - b).abs());
        }
        parity_scalar_err = parity_scalar_err
            .max((leg[3] - unp.weight).abs())
            .max((leg[7] - unp.sss).abs())
            .max((leg[8] - unp.warm_rim).abs())
            .max((leg[9] - unp.cool_rim).abs())
            .max((leg[12] - unp.yaw_clamp).abs() / PI)
            .max((leg[13] - unp.angel).abs())
            .max((leg[14] - unp.bangs_shadow).abs())
            .max((leg[15] - unp.catchlight).abs());
    }
    assert!(
        parity_dir_err <= 0.0007 && parity_scalar_err <= 0.004 && parity_tint_err <= 0.004 && parity_rim_err < 1e-6,
        "R4 unpacked legacy vs packed_rigs parity failed: dir={parity_dir_err} scalar={parity_scalar_err} tint={parity_tint_err} rim={parity_rim_err}"
    );
    assert!(
        max_dir <= 0.0007 && max_scalar <= 0.004 && max_tint <= 0.004 && max_rim < 1e-6,
        "R4 HeroLightRig16 err: dir={max_dir:.6} scalar={max_scalar:.6} tint={max_tint:.6} rim={max_rim:.6}"
    );
    assert_eq!((base_hazards, hazard_violations), (0, 0));
    // What reached the GPU is what the last frame asked for.
    assert_eq!(base_staging, legacy_rigs);
    assert_eq!(upload_staging, packed_rigs);
    assert_eq!(packed_rigs, replay);
    assert_eq!((base_records, opt_records), (later_records, later_records));

    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let bg_cut = (1.0 - opt_bg_creates as f64 / base_bg_creates as f64) * 100.0;
    let upload_cut = (1.0 - opt_upload_bytes as f64 / base_upload_bytes as f64) * 100.0;
    let inv_ok = max_dir <= 0.0007
        && max_scalar <= 0.004
        && max_tint <= 0.004
        && parity_dir_err <= 0.0007
        && parity_scalar_err <= 0.004
        && parity_tint_err <= 0.004
        && hazard_violations == 0;

    let digest = digest_r4(&packed_rigs, opt_upload_bytes);

    KernelResult {
        id: "R4",
        name: "bindless_table_v2_hero_rig",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_bg_creates as u64,
        v2_work: opt_bg_creates as u64,
        baseline_bytes: base_upload_bytes as u64,
        v2_bytes: opt_upload_bytes as u64,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: bg_cut,
        mem_reduction_pct: upload_cut,
        parity_note: format!(
            "two prepared handles/frame, BGs {base_bg_creates}->{opt_bg_creates} (-{bg_cut:.1}%), upload {base_upload_bytes}->{opt_upload_bytes}B (-{upload_cut:.1}%), oct24={max_dir:.5}, rim_lut={max_rim:.3}, {hazard_violations} hazards"
        ),
        digest,
        invariant_ok: inv_ok,
    }
}

// ===========================================================================
// R5: light_cluster_v2 — Active-Tile 2.5D Z-Bin + 16x9 u64x4 Unified Bitmasks
// ===========================================================================

#[inline]
fn z_to_bin32_fast(z: f32, z_edges: &[f32; 32]) -> usize {
    let mut b = 0usize;
    if z >= z_edges[16] { b += 16; }
    if z >= z_edges[b + 8] { b += 8; }
    if z >= z_edges[b + 4] { b += 4; }
    if z >= z_edges[b + 2] { b += 2; }
    if z >= z_edges[b + 1] { b += 1; }
    b
}

#[inline]
fn push_bucket_light_capped(bucket: &mut [u16; 128], count: &mut u32, light_id: u32) -> bool {
    if *count < 128 && light_id < 256 {
        bucket[*count as usize] = light_id as u16;
        *count += 1;
        true
    } else {
        false
    }
}

#[inline]
fn set_cluster_light_bit(masks: &mut [u64; 4], light_id: usize) -> bool {
    if light_id < 256 {
        masks[light_id >> 6] |= 1u64 << (light_id & 63);
        true
    } else {
        false
    }
}

fn bench_r5_light_cluster_v2() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x5555);
    const N_LIGHTS: usize = 256;
    const TILES_X: usize = 16;
    const TILES_Y: usize = 9;
    const N_TILES: usize = TILES_X * TILES_Y; // 144
    const SAMPLES_PER_TILE: usize = 32; // 4,608 samples/frame
    const Z_NEAR: f32 = 0.5;
    const Z_FAR: f32 = 180.0;
    let inv_log_range = 1.0 / det_ln_f32(Z_FAR / Z_NEAR);
    let mut z_edges = [0.0f32; 32];
    for b in 0..32 {
        z_edges[b] = Z_NEAR * det_exp_f32((b as f32 / 32.0) / inv_log_range);
    }

    let mut lights = Vec::with_capacity(N_LIGHTS);
    for i in 0..N_LIGHTS {
        let z = rng.f32_range(2.0, 140.0);
        let x = rng.f32_range(-z * 0.85, z * 0.85);
        let y = rng.f32_range(-z * 0.48, z * 0.48);
        let r = rng.f32_range(2.0, 12.0);
        lights.push(LocalLight64 {
            pos_radius: [x, y, z, r],
            color_intensity: [rng.f32_range(0.3, 1.0), rng.f32_range(0.3, 1.0), rng.f32_range(0.3, 1.0), rng.f32_range(1.0, 4.0)],
            dir_cone: [0.0, -1.0, 0.0, 1.0],
            flags_pad: [i as u32 % 3, 0, 0, 0],
        });
    }

    let mut samples_pos = Vec::with_capacity(N_TILES * SAMPLES_PER_TILE);
    let mut samples_n = Vec::with_capacity(N_TILES * SAMPLES_PER_TILE);
    for ty in 0..TILES_Y {
        for tx in 0..TILES_X {
            let is_sky = ty < 2 || (ty == 2 && tx < 8);
            let base_z = rng.f32_range(3.0, 110.0);
            for _ in 0..SAMPLES_PER_TILE {
                if is_sky {
                    samples_pos.push([0.0, 0.0, 0.0]);
                    samples_n.push([0.0, 1.0, 0.0]);
                } else {
                    let z = (base_z + rng.f32_range(-1.5, 1.5)).clamp(1.0, 170.0);
                    let u = (tx as f32 + rng.f32_01()) / TILES_X as f32;
                    let v = (ty as f32 + rng.f32_01()) / TILES_Y as f32;
                    let x = (u * 2.0 - 1.0) * z * 0.9;
                    let y = (v * 2.0 - 1.0) * z * 0.5;
                    samples_pos.push([x, y, z]);
                    samples_n.push(rng.unit_vec3());
                }
            }
        }
    }

    let mut base_rad = vec![[0.0f32; 3]; N_TILES * SAMPLES_PER_TILE];
    let mut opt_rad = vec![[0.0f32; 3]; N_TILES * SAMPLES_PER_TILE];
    let mut base_froxel_grid = DenseFroxelLightGridBase { cells: [[[0u64; 4]; 24]; N_TILES] };
    let mut state = LightClusterV2State {
        zbin_masks: [[0; 4]; 32],
        tile_masks: [[0; 4]; N_TILES],
        tile_z_range: [[255, 0]; N_TILES],
    };

    #[inline]
    fn eval_light(l: &LocalLight64, p: [f32; 3], n: [f32; 3]) -> [f32; 3] {
        let dx = l.pos_radius[0] - p[0];
        let dy = l.pos_radius[1] - p[1];
        let dz = l.pos_radius[2] - p[2];
        let d2 = dx * dx + dy * dy + dz * dz;
        let r2 = l.pos_radius[3] * l.pos_radius[3];
        if d2 >= r2 {
            return [0.0; 3];
        }
        let inv_d = 1.0 / det_sqrt_f32(d2.max(1e-6));
        let ndotl = (n[0] * dx + n[1] * dy + n[2] * dz) * inv_d;
        if ndotl <= 0.0 {
            return [0.0; 3];
        }
        let att = 1.0 - d2 / r2;
        let s = l.color_intensity[3] * ndotl * att * att;
        [l.color_intensity[0] * s, l.color_intensity[1] * s, l.color_intensity[2] * s]
    }

    // Honest Dense 3D Froxel Baseline (16x9x24): injects lights into all 3,456 froxel AABBs,
    // THEN reads base_froxel_grid.cells[tid][zb] per sample to evaluate ONLY matching cell lights!
    let mut base_work_ops = 0u64;
    let mut base_shade_evals = 0u64;
    let mut run_base = || -> u64 {
        const FROXEL_Z: usize = 24;
        let dz = Z_FAR / FROXEL_Z as f32;
        for cell in &mut base_froxel_grid.cells {
            *cell = [[0; 4]; FROXEL_Z];
        }
        let mut ops = 0u64;
        for ty in 0..TILES_Y {
            let sy0 = ((ty as f32 / TILES_Y as f32) * 2.0 - 1.0) * 0.5;
            let sy1 = (((ty + 1) as f32 / TILES_Y as f32) * 2.0 - 1.0) * 0.5;
            for tx in 0..TILES_X {
                let tid = ty * TILES_X + tx;
                let sx0 = ((tx as f32 / TILES_X as f32) * 2.0 - 1.0) * 0.9;
                let sx1 = (((tx + 1) as f32 / TILES_X as f32) * 2.0 - 1.0) * 0.9;
                for zb in 0..FROXEL_Z {
                    let z_lo = zb as f32 * dz;
                    let z_hi = (zb + 1) as f32 * dz;
                    let x_min = (sx0 * z_lo).min(sx0 * z_hi);
                    let x_max = (sx1 * z_lo).max(sx1 * z_hi);
                    let y_min = (sy0 * z_lo).min(sy0 * z_hi);
                    let y_max = (sy1 * z_lo).max(sy1 * z_hi);
                    for (id, l) in lights.iter().enumerate() {
                        ops += 1;
                        let (cx, cy, cz, r) = (l.pos_radius[0], l.pos_radius[1], l.pos_radius[2], l.pos_radius[3]);
                        let dx = if cx < x_min { x_min - cx } else if cx > x_max { cx - x_max } else { 0.0 };
                        let dy = if cy < y_min { y_min - cy } else if cy > y_max { cy - y_max } else { 0.0 };
                        let ddz = if cz < z_lo { z_lo - cz } else if cz > z_hi { cz - z_hi } else { 0.0 };
                        if dx * dx + dy * dy + ddz * ddz <= r * r {
                            base_froxel_grid.cells[tid][zb][id >> 6] |= 1u64 << (id & 63);
                        }
                    }
                }
            }
        }
        let mut shade_evals = 0u64;
        for tid in 0..N_TILES {
            let base = tid * SAMPLES_PER_TILE;
            for s in 0..SAMPLES_PER_TILE {
                let idx = base + s;
                let p = samples_pos[idx];
                if p[2] == 0.0 {
                    base_rad[idx] = [0.0; 3];
                    continue;
                }
                let n = samples_n[idx];
                let zb = det_floor_i32(p[2] * (FROXEL_Z as f32 / Z_FAR)).clamp(0, (FROXEL_Z - 1) as i32) as usize;
                let fmask = base_froxel_grid.cells[tid][zb];
                let mut acc = [0.0f32; 3];
                for w in 0..4usize {
                    let mut m = fmask[w];
                    let w_base = w << 6;
                    while m != 0 {
                        let b = m.trailing_zeros() as usize;
                        m &= m - 1;
                        shade_evals += 1;
                        let c = eval_light(&lights[w_base + b], p, n);
                        acc[0] += c[0];
                        acc[1] += c[1];
                        acc[2] += c[2];
                    }
                }
                base_rad[idx] = acc;
            }
        }
        base_shade_evals = shade_evals;
        base_work_ops = ops + shade_evals;
        base_rad[N_TILES * SAMPLES_PER_TILE - 1][0].to_bits() as u64 ^ base_froxel_grid.cells[0][0][0]
    };

    // SOTA: Active-tile 2.5D Z-bin + 16x9 u64x4 bitmask build + trailing_zeros() traversal.
    let mut opt_work_ops = 0u64;
    let mut opt_shade_evals = 0u64;
    let mut run_opt = || -> u64 {
        for z in &mut state.zbin_masks {
            *z = [0; 4];
        }
        for t in &mut state.tile_masks {
            *t = [0; 4];
        }
        let mut build_ops = 0u64;
        // Depth range of each tile: one depth read a sample.
        for (range, tile) in state.tile_z_range.iter_mut().zip(samples_pos.chunks_exact(SAMPLES_PER_TILE)) {
            *range = [255, 0];
            for p in tile {
                build_ops += 1;
                if p[2] != 0.0 {
                    let zb = z_to_bin32_fast(p[2], &z_edges) as u8;
                    *range = [range[0].min(zb), range[1].max(zb)];
                }
            }
        }
        for (id, l) in lights.iter().enumerate() {
            let (cx, cy, cz, r) = (l.pos_radius[0], l.pos_radius[1], l.pos_radius[2], l.pos_radius[3]);
            let z0 = (cz - r).max(Z_NEAR);
            let z1 = (cz + r).min(Z_FAR);
            if z1 < Z_NEAR || z0 > Z_FAR {
                continue;
            }
            let b0 = z_to_bin32_fast(z0, &z_edges);
            let b1 = z_to_bin32_fast(z1, &z_edges);
            let word = id >> 6;
            let bit = 1u64 << (id & 63);
            for zb in b0..=b1 {
                build_ops += 1;
                state.zbin_masks[zb][word] |= bit;
            }
            let (tx0, tx1, ty0, ty1) = if cz - r <= Z_NEAR {
                (0, TILES_X - 1, 0, TILES_Y - 1)
            } else {
                let z_min_p = cz - r;
                let u_min = (((cx - r) / (z_min_p * 0.9)) * 0.5 + 0.5).min(((cx - r) / ((cz + r) * 0.9)) * 0.5 + 0.5);
                let u_max = (((cx + r) / (z_min_p * 0.9)) * 0.5 + 0.5).max(((cx + r) / ((cz + r) * 0.9)) * 0.5 + 0.5);
                let v_min = (((cy - r) / (z_min_p * 0.5)) * 0.5 + 0.5).min(((cy - r) / ((cz + r) * 0.5)) * 0.5 + 0.5);
                let v_max = (((cy + r) / (z_min_p * 0.5)) * 0.5 + 0.5).max(((cy + r) / ((cz + r) * 0.5)) * 0.5 + 0.5);
                if u_max < 0.0 || u_min > 1.0 || v_max < 0.0 || v_min > 1.0 {
                    continue;
                }
                (
                    det_floor_i32(u_min * TILES_X as f32).clamp(0, (TILES_X - 1) as i32) as usize,
                    det_floor_i32(u_max * TILES_X as f32).clamp(0, (TILES_X - 1) as i32) as usize,
                    det_floor_i32(v_min * TILES_Y as f32).clamp(0, (TILES_Y - 1) as i32) as usize,
                    det_floor_i32(v_max * TILES_Y as f32).clamp(0, (TILES_Y - 1) as i32) as usize,
                )
            };
            for ty in ty0..=ty1 {
                let sy0 = ((ty as f32 / TILES_Y as f32) * 2.0 - 1.0) * 0.5;
                let sy1 = (((ty + 1) as f32 / TILES_Y as f32) * 2.0 - 1.0) * 0.5;
                for tx in tx0..=tx1 {
                    build_ops += 1;
                    let tid = ty * TILES_X + tx;
                    let [tz0, tz1] = state.tile_z_range[tid];
                    if tz0 > tz1 || (b1 as u8) < tz0 || (b0 as u8) > tz1 {
                        continue;
                    }
                    let o_b0 = b0.max(tz0 as usize);
                    let o_b1 = b1.min(tz1 as usize);
                    let z_lo = z_edges[o_b0];
                    let z_hi = if o_b1 + 1 < 32 { z_edges[o_b1 + 1] } else { Z_FAR };
                    let sx0 = ((tx as f32 / TILES_X as f32) * 2.0 - 1.0) * 0.9;
                    let sx1 = (((tx + 1) as f32 / TILES_X as f32) * 2.0 - 1.0) * 0.9;
                    let x_min = (sx0 * z_lo).min(sx0 * z_hi);
                    let x_max = (sx1 * z_lo).max(sx1 * z_hi);
                    let y_min = (sy0 * z_lo).min(sy0 * z_hi);
                    let y_max = (sy1 * z_lo).max(sy1 * z_hi);
                    let dx = if cx < x_min { x_min - cx } else if cx > x_max { cx - x_max } else { 0.0 };
                    let dy = if cy < y_min { y_min - cy } else if cy > y_max { cy - y_max } else { 0.0 };
                    let ddz = if cz < z_lo { z_lo - cz } else if cz > z_hi { cz - z_hi } else { 0.0 };
                    if dx * dx + dy * dy + ddz * ddz <= r * r {
                        state.tile_masks[tid][word] |= bit;
                    }
                }
            }
        }

        let mut shade_evals = 0u64;
        for tid in 0..N_TILES {
            let [tz0, tz1] = state.tile_z_range[tid];
            let base = tid * SAMPLES_PER_TILE;
            if tz0 > tz1 {
                for s in 0..SAMPLES_PER_TILE {
                    opt_rad[base + s] = [0.0; 3];
                }
                continue;
            }
            let tmask = state.tile_masks[tid];
            for s in 0..SAMPLES_PER_TILE {
                let idx = base + s;
                let p = samples_pos[idx];
                let n = samples_n[idx];
                let zb = z_to_bin32_fast(p[2], &z_edges);
                let zmask = state.zbin_masks[zb];
                let mut acc = [0.0f32; 3];
                for w in 0..4usize {
                    let mut m = tmask[w] & zmask[w];
                    let w_base = w << 6;
                    while m != 0 {
                        let b = m.trailing_zeros() as usize;
                        m &= m - 1;
                        shade_evals += 1;
                        let c = eval_light(&lights[w_base + b], p, n);
                        acc[0] += c[0];
                        acc[1] += c[1];
                        acc[2] += c[2];
                    }
                }
                opt_rad[idx] = acc;
            }
        }
        opt_shade_evals = shade_evals;
        opt_work_ops = build_ops + shade_evals;
        opt_rad[N_TILES * SAMPLES_PER_TILE - 1][0].to_bits() as u64
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);

    let mut max_err = 0.0f32;
    for i in 0..base_rad.len() {
        for c in 0..3 {
            max_err = max_err.max((base_rad[i][c] - opt_rad[i][c]).abs());
        }
    }
    assert!(max_err <= 1e-5, "R5 radiance mismatch: {max_err}");

    // Verify exact light-set parity: every contributing light (d2 < r2) at any sample is in BOTH froxel & Z-bin masks!
    let mut light_set_mismatches = 0usize;
    let dz = Z_FAR / 24.0;
    for tid in 0..N_TILES {
        for s in 0..SAMPLES_PER_TILE {
            let p = samples_pos[tid * SAMPLES_PER_TILE + s];
            if p[2] == 0.0 {
                continue;
            }
            let zb_f = det_floor_i32(p[2] / dz).clamp(0, 23) as usize;
            let zb_v2 = z_to_bin32_fast(p[2], &z_edges);
            for w in 0..4usize {
                let bmask = base_froxel_grid.cells[tid][zb_f][w];
                let omask = state.tile_masks[tid][w] & state.zbin_masks[zb_v2][w];
                let mut diff = bmask ^ omask;
                while diff != 0 {
                    let b = diff.trailing_zeros() as usize;
                    diff &= diff - 1;
                    let lid = (w << 6) + b;
                    let l = &lights[lid];
                    let dx = l.pos_radius[0] - p[0];
                    let dy = l.pos_radius[1] - p[1];
                    let ddz = l.pos_radius[2] - p[2];
                    if dx * dx + dy * dy + ddz * ddz < l.pos_radius[3] * l.pos_radius[3] {
                        light_set_mismatches += 1;
                    }
                }
            }
        }
    }
    assert_eq!(light_set_mismatches, 0, "R5 contributing light-set parity mismatch!");
    let mut overflow_bucket = [0u16; 128];
    let mut overflow_cnt = 0u32;
    let mut cap_masks = [0u64; 4];
    for id in 0..200u32 {
        assert_eq!(push_bucket_light_capped(&mut overflow_bucket, &mut overflow_cnt, id), id < 128);
        assert!(set_cluster_light_bit(&mut cap_masks, id as usize));
    }
    assert_eq!(overflow_cnt, 128);
    assert!(!set_cluster_light_bit(&mut cap_masks, 256));

    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let eval_cut = (1.0 - opt_work_ops as f64 / base_work_ops as f64) * 100.0;
    let shade_cut = (1.0 - opt_shade_evals as f64 / base_shade_evals as f64) * 100.0;
    let base_bytes = size_of::<DenseFroxelLightGridBase>();
    let opt_bytes = size_of::<LightClusterV2State>();
    let ram_cut = (1.0 - opt_bytes as f64 / base_bytes as f64) * 100.0;
    let inv_ok = max_err <= 1e-5 && light_set_mismatches == 0 && opt_shade_evals <= base_shade_evals;

    let digest = digest_r5(&opt_rad, &state);

    KernelResult {
        id: "R5",
        name: "light_cluster_v2",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_work_ops as u64,
        v2_work: opt_work_ops as u64,
        baseline_bytes: base_bytes as u64,
        v2_bytes: opt_bytes as u64,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: eval_cut,
        mem_reduction_pct: ram_cut,
        parity_note: format!(
            "max_err={max_err:.2e}<=1e-5, ops {base_work_ops}->{opt_work_ops} (-{eval_cut:.1}%), of which shade {base_shade_evals}->{opt_shade_evals} (-{shade_cut:.1}%), RAM {base_bytes}->{opt_bytes}B (-{ram_cut:.1}%)"
        ),
        digest,
        invariant_ok: inv_ok,
    }
}

// ===========================================================================
// R6: vsm_cache_v2 — 7,680 B Page Table (1,744 Pages, 384 Slots) + VsmPte64 + Toroidal Scroll + Outward f16
// ===========================================================================

impl VsmPte32 {
    #[inline]
    fn pack(phys_x: u8, phys_y: u8, valid: bool, fully_lit: bool, fully_shadowed: bool, static_cached: bool, dirty_dyn: bool, cascade: u8, gen: u16) -> Self {
        let v = u32::from(phys_x)
            | (u32::from(phys_y) << 8)
            | (u32::from(valid) << 16)
            | (u32::from(fully_lit) << 17)
            | (u32::from(fully_shadowed) << 18)
            | (u32::from(static_cached) << 19)
            | (u32::from(dirty_dyn) << 20)
            | ((u32::from(cascade) & 3) << 21)
            | ((u32::from(gen) & 0x1FF) << 23);
        Self(v)
    }

    #[inline]
    fn phys_x(self) -> u8 { (self.0 & 0xFF) as u8 }
    #[inline]
    fn valid(self) -> bool { ((self.0 >> 16) & 1) != 0 }
}

impl VsmPte64 {
    #[inline]
    fn pack_full(
        static_xy: (u8, u8),
        dyn_xy: (u8, u8),
        valid: bool,
        dirty_dyn: bool,
        cascade: u8,
        res_slot: u16,
        fully_lit: bool,
        fully_shadowed: bool,
        gen: u16,
    ) -> Self {
        let sxy = u16::from(static_xy.0) | (u16::from(static_xy.1) << 8);
        let dxy = u16::from(dyn_xy.0) | (u16::from(dyn_xy.1) << 8);
        let flags_gen = u32::from(valid)
            | (u32::from(dirty_dyn) << 1)
            | ((u32::from(cascade) & 3) << 2)
            | ((u32::from(res_slot) & 0x1FF) << 4)
            | (u32::from(fully_lit) << 13)
            | (u32::from(fully_shadowed) << 14)
            | (u32::from(gen) << 16);
        Self { static_phys_xy: sxy, dyn_phys_xy: dxy, flags_gen }
    }

    #[inline]
    fn pack(static_xy: (u8, u8), dyn_xy: (u8, u8), valid: bool, dirty_dyn: bool, cascade: u8, res_slot: u16, gen: u16) -> Self {
        Self::pack_full(static_xy, dyn_xy, valid, dirty_dyn, cascade, res_slot, false, false, gen)
    }
}

/// Bidirectional 2D toroidal scroll invalidation (fixes negative-scroll stale shadow bug for sx and sy).
#[inline]
fn vsm_toroidal_scroll_invalidation_2d(
    sx: i32,
    prev_sx: i32,
    sy: i32,
    prev_sy: i32,
    cols: usize,
    rows: usize,
    valid_pages: usize,
    l1_static: &mut [u64; 8],
) {
    if sx != prev_sx {
        let delta_x = (sx - prev_sx).unsigned_abs() as usize;
        let start_col = if sx > prev_sx { prev_sx } else { sx };
        for s in 0..delta_x.min(cols) {
            let col = (start_col + s as i32).rem_euclid(cols as i32) as usize;
            for row in 0..rows {
                let p = row * cols + col;
                if p < valid_pages {
                    l1_static[p >> 6] |= 1u64 << (p & 63);
                }
            }
        }
    }
    if sy != prev_sy {
        let delta_y = (sy - prev_sy).unsigned_abs() as usize;
        let start_row = if sy > prev_sy { prev_sy } else { sy };
        for s in 0..delta_y.min(rows) {
            let row = (start_row + s as i32).rem_euclid(rows as i32) as usize;
            for col in 0..cols {
                let p = row * cols + col;
                if p < valid_pages {
                    l1_static[p >> 6] |= 1u64 << (p & 63);
                }
            }
        }
    }
}

impl VsmPageTable2LevelUbo {
    #[inline]
    fn set_entry(&mut self, vpage: usize, val12: u16) {
        let bit_off = vpage * 12;
        let word_idx = bit_off >> 5;
        let bit_in_w = bit_off & 31;
        let vec_idx = word_idx >> 2;
        let comp = word_idx & 3;
        let v = u32::from(val12 & 0xFFF);
        if bit_in_w <= 20 {
            self.l0_packed_12b[vec_idx][comp] &= !(0xFFFu32 << bit_in_w);
            self.l0_packed_12b[vec_idx][comp] |= v << bit_in_w;
        } else {
            let lo_bits = 32 - bit_in_w;
            let nw = word_idx + 1;
            self.l0_packed_12b[vec_idx][comp] &= !(((1u32 << lo_bits) - 1) << bit_in_w);
            self.l0_packed_12b[vec_idx][comp] |= (v & ((1u32 << lo_bits) - 1)) << bit_in_w;
            self.l0_packed_12b[nw >> 2][nw & 3] &= !((1u32 << (12 - lo_bits)) - 1);
            self.l0_packed_12b[nw >> 2][nw & 3] |= v >> lo_bits;
        }
    }

    #[inline]
    fn get_entry(&self, vpage: usize) -> u16 {
        let bit_off = vpage * 12;
        let word_idx = bit_off >> 5;
        let bit_in_w = bit_off & 31;
        let lo = self.l0_packed_12b[word_idx >> 2][word_idx & 3] >> bit_in_w;
        if bit_in_w <= 20 {
            (lo & 0xFFF) as u16
        } else {
            let lo_bits = 32 - bit_in_w;
            let nw = word_idx + 1;
            let hi = self.l0_packed_12b[nw >> 2][nw & 3] << lo_bits;
            ((lo | hi) & 0xFFF) as u16
        }
    }
}

/// Level 0 entry codes: 0..=383 is a slot, the rest say why the page has none.
const VSM_NOT_RESIDENT: u16 = 0x3FD;
const VSM_EMPTY_LIT: u16 = 0x3FE;
const VSM_EMPTY_SHADOWED: u16 = 0x3FF;
const VSM_SLOTS: usize = 384;
/// Pages along one side of each Desktop-High cascade, and the first page of each in the 1,744-bit map.
const VSM_CASCADE_PAGES: [i32; 4] = [32, 20, 16, 8];
const VSM_CASCADE_FIRST: [usize; 4] = [0, 1_024, 1_424, 1_680];
const VSM_DH_PAGES: usize = 1_744;
type VsmPageBits = [u64; VSM_DH_PAGES.div_ceil(64)];

impl VsmPageTable7680 {
    fn new(inv_atlas_scales: [f32; 4]) -> Self {
        let mut level0 = VsmPageTable2LevelUbo { l0_packed_12b: [[0; 4]; 164], header_and_scales: [[0; 4]; 28] };
        level0.header_and_scales[0] = inv_atlas_scales.map(f32::to_bits);
        for page in 0..VSM_DH_PAGES {
            level0.set_entry(page, VSM_NOT_RESIDENT);
        }
        Self { level0, ptes: [VsmPte64::default(); VSM_SLOTS], z_bounds_f16: [[0; 2]; VSM_SLOTS] }
    }

    /// The 1,920 words in the order of the uniform.
    #[cfg(test)]
    fn words(&self) -> Vec<u32> {
        let halves = |lo: u16, hi: u16| u32::from(lo) | (u32::from(hi) << 16);
        let mut out: Vec<u32> = self.level0.l0_packed_12b.iter().chain(&self.level0.header_and_scales).flatten().copied().collect();
        out.extend(self.ptes.iter().flat_map(|p| [halves(p.static_phys_xy, p.dyn_phys_xy), p.flags_gen]));
        out.extend(self.z_bounds_f16.iter().map(|z| halves(z[0], z[1])));
        out
    }
}

/// `sample_vsm_v2` up to the texture fetch: `Err(shadow)` for a page that needs none, else the atlas page
/// and `norm_z`. `words` is the uniform, `vpages` the receiver's page in each cascade.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct VsmFetch {
    cascade: usize,
    dynamic: bool,
    atlas_page: [u32; 2],
    norm_z: f32,
}

#[cfg(test)]
fn vsm_shader_lookup(words: &[u32], finest: usize, vpages: [usize; 4], receiver_z: [f32; 4], is_character: bool) -> Result<VsmFetch, f32> {
    let at = |row: usize, comp: usize| words[row * 4 + comp];
    for c in finest..4 {
        let bit = vpages[c] * 12;
        let (w, s) = (bit >> 5, (bit & 31) as u32);
        let lo = at(w >> 2, w & 3) >> s;
        let hi = at((w + 1) >> 2, (w + 1) & 3) << ((32 - s) & 31);
        let slot = (if s <= 20 { lo } else { lo | hi }) & 0xFFF;
        match slot as u16 {
            VSM_EMPTY_LIT => return Err(1.0),
            VSM_EMPTY_SHADOWED => return Err(0.0),
            _ if slot as usize >= VSM_SLOTS => continue,
            _ => {}
        }
        let slot = slot as usize;
        let (xy, flags) = (at(192 + (slot >> 1), (slot & 1) * 2), at(192 + (slot >> 1), (slot & 1) * 2 + 1));
        if flags & 1 == 0 {
            continue;
        }
        let from_static = is_character || flags & 2 == 0;
        if (flags >> 13) & 1 != 0 && from_static {
            return Err(1.0);
        }
        if (flags >> 14) & 1 != 0 {
            return Err(0.0);
        }
        let zb = at(384 + (slot >> 2), slot & 3);
        let (z0, z1) = (f16_bits_to_f32(zb as u16), f16_bits_to_f32((zb >> 16) as u16));
        let norm_z = ((receiver_z[c] - z0) / (z1 - z0).max(1e-4)).clamp(0.0, 1.0);
        let half = if from_static { xy & 0xFFFF } else { xy >> 16 };
        return Ok(VsmFetch { cascade: c, dynamic: !from_static, atlas_page: [half & 0xFF, half >> 8], norm_z });
    }
    Err(1.0)
}

/// What the CPU knows of one copy of the page marks: the frame that wrote them and its page origins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VsmMarkRecord {
    frame: u64,
    device_epoch: u32,
    view_epoch: u32,
    origin_page: [[i32; 2]; 4],
}

/// Three `MAP_READ | COPY_DST` buffers for one GPU result. A map finishes when the device says so; nothing
/// waits for it. A slot holds `(frame, (device epoch, view epoch), contents, frame in which its map finishes)`.
struct ReadbackRing<T> {
    slots: [Option<(u64, (u32, u32), T, u64)>; 3],
    skipped_copies: u32,
}

impl<T: Copy> ReadbackRing<T> {
    fn new() -> Self {
        Self { slots: [None; 3], skipped_copies: 0 }
    }

    /// With all three buffers in flight the frame skips its copy.
    fn copy(&mut self, frame: u64, epochs: (u32, u32), contents: T, ready_frame: u64) {
        match self.slots.iter_mut().find(|s| s.is_none()) {
            Some(free) => *free = Some((frame, epochs, contents, ready_frame)),
            None => self.skipped_copies += 1,
        }
    }

    /// Frees every finished buffer and returns the newest contents of these epochs. Older epochs are dropped.
    fn newest_finished(&mut self, frame: u64, epochs: (u32, u32)) -> Option<T> {
        let mut newest: Option<(u64, T)> = None;
        for slot in &mut self.slots {
            if slot.as_ref().is_some_and(|s| s.3 <= frame) {
                let (written, its_epochs, contents, _) = slot.take().expect("checked above");
                if its_epochs == epochs && newest.as_ref().is_none_or(|n| n.0 < written) {
                    newest = Some((written, contents));
                }
            }
        }
        newest.map(|n| n.1)
    }
}

fn vsm_page_bit(bits: &VsmPageBits, page: usize) -> bool {
    (bits[page >> 6] >> (page & 63)) & 1 != 0
}

/// Page `(cascade, absolute column, absolute row)` in the window at `origin`, or `None` outside it.
fn vsm_page_index(origin: &[[i32; 2]; 4], (c, x, y): (usize, i32, i32)) -> Option<usize> {
    let (col, row, n) = (x - origin[c][0], y - origin[c][1], VSM_CASCADE_PAGES[c]);
    ((0..n).contains(&col) && (0..n).contains(&row)).then(|| VSM_CASCADE_FIRST[c] + (row * n + col) as usize)
}

fn vsm_page_key(origin: &[[i32; 2]; 4], page: usize) -> (usize, i32, i32) {
    let c = (0..4).rev().find(|&c| page >= VSM_CASCADE_FIRST[c]).expect("page 0 is in cascade 0");
    let (at, n) = ((page - VSM_CASCADE_FIRST[c]) as i32, VSM_CASCADE_PAGES[c]);
    (c, origin[c][0] + at % n, origin[c][1] + at / n)
}

/// The pages to keep resident this frame, most important first. `bound` is the conservative receiver bound
/// of the current view. Without valid marks every bound page counts as marked.
fn vsm_wanted_pages(origin: &[[i32; 2]; 4], bound: &VsmPageBits, marks: Option<&(VsmMarkRecord, VsmPageBits)>, marked_bound: &VsmPageBits) -> Vec<(usize, i32, i32)> {
    let mut ranked = [Vec::new(), Vec::new(), Vec::new()];
    for c in (0..4).rev() {
        let first = VSM_CASCADE_FIRST[c];
        for page in first..first + (VSM_CASCADE_PAGES[c] * VSM_CASCADE_PAGES[c]) as usize {
            if !vsm_page_bit(bound, page) {
                continue;
            }
            let key = vsm_page_key(origin, page);
            let rank = match marks {
                _ if c == 3 => 0,
                None => 1,
                Some((record, bits)) => match vsm_page_index(&record.origin_page, key) {
                    Some(old) if vsm_page_bit(bits, old) => 1,
                    // Seen by the marked view and not marked: no receiver reads it.
                    Some(old) if vsm_page_bit(marked_bound, old) => continue,
                    _ => 2,
                },
            };
            ranked[rank].push(key);
        }
    }
    let mut wanted = ranked.concat();
    wanted.truncate(VSM_SLOTS);
    wanted
}

/// Physical slots with the absolute page each one holds and the frame that last wanted it.
struct VsmSlotCache {
    slots: Vec<(Option<(usize, i32, i32)>, u64)>,
}

impl VsmSlotCache {
    fn new() -> Self {
        Self { slots: vec![(None, 0); VSM_SLOTS] }
    }

    /// Places `wanted` and returns the slots to draw. A slot that is not wanted keeps its page until it is
    /// the least recently used one.
    fn place(&mut self, frame: u64, wanted: &[(usize, i32, i32)]) -> Vec<usize> {
        let mut missing = Vec::new();
        for &key in wanted {
            match self.slots.iter_mut().find(|s| s.0 == Some(key)) {
                Some(hit) => hit.1 = frame,
                None => missing.push(key),
            }
        }
        let mut free: Vec<usize> = (0..self.slots.len()).filter(|&i| self.slots[i].1 != frame || self.slots[i].0.is_none()).collect();
        free.sort_by_key(|&i| (self.slots[i].0.is_some(), self.slots[i].1, i));
        let drawn: Vec<usize> = free.into_iter().take(missing.len()).collect();
        for (&slot, &key) in drawn.iter().zip(&missing) {
            self.slots[slot] = (Some(key), frame);
        }
        drawn
    }
}

/// One camera path through the page-mark readback: marks finish `latency` frames after they are copied.
/// Returns `(receivers without any resident page, receivers that used a coarser cascade, most slots in use, copies skipped)`.
fn vsm_readback_run(path: &[([i32; 2], i32, u32, u32)], latency: u64) -> (usize, usize, usize, u32) {
    // Page side of each cascade in units of the finest page.
    const UNITS: [i32; 4] = [1, 3, 9, 27];
    let bit = |bits: &mut VsmPageBits, page: usize| bits[page >> 6] |= 1u64 << (page & 63);
    let (mut ring, mut cache) = (ReadbackRing::<(VsmMarkRecord, VsmPageBits)>::new(), VsmSlotCache::new());
    let mut history: Vec<(VsmPageBits, [[i32; 2]; 4])> = Vec::new();
    let mut last_marks: Option<(VsmMarkRecord, VsmPageBits)> = None;
    let (mut unshadowed, mut coarser, mut most_used) = (0usize, 0usize, 0usize);
    for (f, &(cam, facing, device_epoch, view_epoch)) in path.iter().enumerate() {
        let frame = f as u64;
        let mut origin = [[0i32; 2]; 4];
        for c in 0..4 {
            origin[c] = cam.map(|v| v.div_euclid(UNITS[c]) - VSM_CASCADE_PAGES[c] / 2);
        }
        // Receivers are the ground cells in front of the camera; some are hidden, so they are bound but never marked.
        let (mut bound, mut marks) = ([0u64; 28], [0u64; 28]);
        let mut receivers = Vec::new();
        for ahead in 0..=90i32 {
            for side in -90..=90i32 {
                let cell = [cam[0] + side, cam[1] + facing * ahead];
                let reach = side.abs().max(ahead);
                let c = [14, 27, 63, 91].iter().position(|&r| reach < r).expect("inside the coarsest cascade");
                for (coarse, &unit) in UNITS.iter().enumerate().skip(c) {
                    let page = cell.map(|v| v.div_euclid(unit));
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            if let Some(p) = vsm_page_index(&origin, (coarse, page[0] + dx, page[1] + dy)) {
                                bit(&mut bound, p);
                            }
                        }
                    }
                }
                if (cell[0].div_euclid(5) + cell[1].div_euclid(7)).rem_euclid(3) != 0 {
                    let page = cell.map(|v| v.div_euclid(UNITS[c]));
                    bit(&mut marks, vsm_page_index(&origin, (c, page[0], page[1])).expect("receiver inside its cascade"));
                    receivers.push((c, cell));
                }
            }
        }
        if let Some(new) = ring.newest_finished(frame, (device_epoch, view_epoch)) {
            last_marks = Some(new);
        }
        if last_marks.as_ref().is_some_and(|(r, _)| (r.device_epoch, r.view_epoch) != (device_epoch, view_epoch)) {
            last_marks = None;
        }
        let marked_bound = last_marks.as_ref().map_or([0u64; 28], |(r, _)| history[r.frame as usize].0);
        let wanted = vsm_wanted_pages(&origin, &bound, last_marks.as_ref(), &marked_bound);
        most_used = most_used.max(wanted.len());
        cache.place(frame, &wanted);
        // `place` keeps the coarsest cascade whole even when all 384 slots are taken.
        let resident = |key: (usize, i32, i32)| cache.slots.iter().any(|s| s.0 == Some(key) && s.1 == frame);
        let on_device: std::collections::HashSet<(usize, i32, i32)> = wanted.iter().copied().filter(|&k| resident(k)).collect();
        for &(c, cell) in &receivers {
            let found = (c..4).find(|&at| {
                let page = cell.map(|v| v.div_euclid(UNITS[at]));
                on_device.contains(&(at, page[0], page[1]))
            });
            match found {
                None => unshadowed += 1,
                Some(at) if at != c => coarser += 1,
                Some(_) => {}
            }
        }
        let record = VsmMarkRecord { frame, device_epoch, view_epoch, origin_page: origin };
        ring.copy(frame, (device_epoch, view_epoch), (record, marks), frame + latency);
        history.push((bound, origin));
    }
    (unshadowed, coarser, most_used, ring.skipped_copies)
}

/// Page marks reach the CPU late or not at all, so the coarsest cascade has to cover every receiver.
fn verify_vsm_page_marks() {
    let walk: Vec<_> = (0..12).map(|f| ([f / 3, 0], 1, 0, 0)).collect();
    // Two 1.75 m pages a frame are 210 m/s at 60 Hz (B2 asks for 150), a half turn, then a jump of 3,000 pages.
    let fast: Vec<_> = (0..12).map(|f| (if f < 9 { [f * 2, 0] } else { [3_000 + f, -800] }, if f < 5 { 1 } else { -1 }, 0, u32::from(f >= 9))).collect();
    // The device is lost while maps are pending.
    let lost: Vec<_> = (0..12).map(|f| ([0, f], 1, u32::from(f >= 6), 0)).collect();
    for (path, latency, skips) in [(&walk, 2, 0), (&walk, 5, 4), (&fast, 2, 0), (&fast, 5, 4), (&lost, 2, 0), (&lost, 5, 4)] {
        let (unshadowed, _, most_used, skipped) = vsm_readback_run(path, latency);
        assert_eq!(unshadowed, 0, "R6: a receiver has no resident shadow page");
        assert!(most_used <= VSM_SLOTS);
        assert_eq!(skipped, skips, "R6: copies skipped at latency {latency}");
    }
}

#[derive(Clone, Copy)]
struct ShadowCaster {
    z_depth: f32,
}

/// Forward-Z prototype encoding (0 = nearest to the light); the renderer stores the reverse-Z complement,
/// in which a caster in front of the page interval clamps to 65,535.
#[inline]
fn quant_d16(z: f32, z_min: f32, z_max: f32) -> u16 {
    let u = ((z - z_min) / (z_max - z_min).max(1e-4)).clamp(0.0, 1.0);
    det_round_f32(u * 65535.0) as u16
}

fn bench_r6_vsm_cache_v2() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x6666);
    const VALID_PAGES: usize = 436;
    const TOTAL_PAGES: usize = 512;
    const DH_VIRTUAL_PAGES: usize = VSM_DH_PAGES; // C0=32^2 + C1=20^2 + C2=16^2 + C3=8^2
    const WORLD_COLS: usize = 64;
    const ROWS: usize = 14;
    const FRAMES: usize = 120;
    const N_STATIC: usize = 4_096;
    const N_DYN: usize = 48;
    const N_ROOFS: usize = 4;

    // 1. Verify 0xFE collision absence, the page table over all 1,744 Desktop-High pages and the mark readback
    let pte_254 = VsmPte32::pack(0xFE, 0x01, true, false, false, true, false, 0, 7);
    assert_eq!(pte_254.phys_x(), 0xFE);
    assert!(pte_254.valid());

    let mut dh_table = VsmPageTable7680::new([1.0 / 32.0, 1.0 / 16.0, 1.0 / 24.0, 1.0 / 8.0]);
    let l0_code = |vp: usize| if vp < VSM_SLOTS { vp as u16 } else { [VSM_NOT_RESIDENT, VSM_EMPTY_LIT, VSM_EMPTY_SHADOWED][vp % 3] };
    for vp in 0..DH_VIRTUAL_PAGES {
        dh_table.level0.set_entry(vp, l0_code(vp));
    }
    for vp in 0..DH_VIRTUAL_PAGES {
        assert_eq!(dh_table.level0.get_entry(vp), l0_code(vp));
    }
    let pte64_char = VsmPte64::pack((12, 3), (24, 9), true, true, 0, 17, 5);
    assert_ne!(pte64_char.static_phys_xy, pte64_char.dyn_phys_xy);
    verify_vsm_page_marks();

    // 2. Build toroidal world grid (ROWS x WORLD_COLS = 896 world pages) with realistic ~20 m local Z relief per page
    let mut world_casters = Vec::with_capacity(N_STATIC);
    let mut world_static_list: Vec<Vec<usize>> = vec![Vec::new(); ROWS * WORLD_COLS];
    let mut world_z_bounds_f16 = [[0u16; 2]; ROWS * WORLD_COLS];
    let mut world_base_z = vec![0.0f32; ROWS * WORLD_COLS];
    for wp in 0..(ROWS * WORLD_COLS) {
        world_base_z[wp] = rng.f32_range(20.0, 460.0);
    }
    for i in 0..N_STATIC {
        let wp = (rng.next_u32() as usize) % (ROWS * WORLD_COLS);
        let z = world_base_z[wp] + rng.f32_range(0.0, 19.5);
        world_casters.push(ShadowCaster { z_depth: z });
        world_static_list[wp].push(i);
    }
    for wp in 0..(ROWS * WORLD_COLS) {
        let mut lo = 500.0f32;
        let mut hi = 0.0f32;
        for &ci in &world_static_list[wp] {
            let z = world_casters[ci].z_depth;
            lo = lo.min(z);
            hi = hi.max(z);
        }
        if lo > hi {
            lo = world_base_z[wp];
            hi = lo + 10.0;
        }
        // Outward-rounded f16 Z bounds per world page
        world_z_bounds_f16[wp] = [next_down_f16_bits(lo - 0.5), next_up_f16_bits(hi + 0.5)];
    }

    // 3. Dynamic actors, moving roofs, and f64 texel-snapped cam_scroll_x
    let mut dyn_pages = vec![[0usize; N_DYN]; FRAMES];
    let mut dyn_z = vec![[0.0f32; N_DYN]; FRAMES];
    let mut roof_pages = vec![[0usize; N_ROOFS]; FRAMES];
    let mut roof_z = vec![[0.0f32; N_ROOFS]; FRAMES];
    let mut cam_scroll_x = vec![0i32; FRAMES];
    let mut cam_texel_x = vec![0i64; FRAMES];
    let mut cam_x_f64 = 0.0f64;
    let texel_size = 0.0137f64;
    let page_world = texel_size * 128.0;
    for f in 0..FRAMES {
        let speed = if f < 30 { 0.0 } else if f < 65 { 0.45 } else if f < 95 { -0.55 } else { 0.85 };
        cam_x_f64 += speed;
        let snapped = det_floor_f64(cam_x_f64 / texel_size) * texel_size;
        cam_scroll_x[f] = det_floor_f64(snapped / page_world) as i32;
        cam_texel_x[f] = det_floor_f64(cam_x_f64 / texel_size) as i64;
        for a in 0..N_DYN {
            dyn_pages[f][a] = (a * 7 + (f / 8)) % VALID_PAGES;
            dyn_z[f][a] = 20.0 + ((a * 13 + f) % 200) as f32;
        }
        for r in 0..N_ROOFS {
            roof_pages[f][r] = (r * 37 + (f / 20)) % VALID_PAGES;
            roof_z[f][r] = 15.0 + (r as f32) * 8.0;
        }
    }

    // Map physical slot p (row * 32 + phys_col) -> current toroidal world page under scroll S
    #[inline]
    fn toroidal_world_page(p: usize, scroll_x: i32) -> usize {
        let row = p / 32;
        let phys_col = (p & 31) as i32;
        let w_col = (scroll_x + (phys_col - scroll_x).rem_euclid(32)).rem_euclid(64) as usize;
        row * 64 + w_col
    }

    let mut base_d16 = vec![65535u16; VALID_PAGES];
    let mut opt_static_d16 = vec![65535u16; VALID_PAGES];
    let mut opt_dyn_d16 = vec![65535u16; VALID_PAGES];
    let mut ptes = [VsmPte64::default(); TOTAL_PAGES];
    let mut z_bounds_f16 = [[0u16; 2]; TOTAL_PAGES];

    // The M6 cascade: one map, drawn whole when its fit moved by a texel or a caster in it changed, else kept.
    let mut base_page_draws = 0u64;
    let mut base_page_writes = 0u64;
    let mut base_redraws = 0usize;
    let mut run_base = || -> u64 {
        let mut draws = 0u64;
        let mut writes = 0u64;
        let mut redraws = 0usize;
        for f in 0..FRAMES {
            let same_casters = f > 0 && dyn_pages[f] == dyn_pages[f - 1] && dyn_z[f] == dyn_z[f - 1] && roof_pages[f] == roof_pages[f - 1];
            if same_casters && cam_texel_x[f] == cam_texel_x[f - 1] {
                continue;
            }
            redraws += 1;
            let sx = cam_scroll_x[f];
            for p in 0..VALID_PAGES {
                let wp = toroidal_world_page(p, sx);
                let zb = world_z_bounds_f16[wp];
                let z_lo = f16_bits_to_f32(zb[0]);
                let z_hi = f16_bits_to_f32(zb[1]);
                let mut z_best = z_hi;
                for &ci in &world_static_list[wp] {
                    z_best = z_best.min(world_casters[ci].z_depth);
                    draws += 1;
                }
                base_d16[p] = quant_d16(z_best, z_lo, z_hi);
                writes += 1;
            }
            let movers = roof_pages[f].iter().zip(&roof_z[f]).chain(dyn_pages[f].iter().zip(&dyn_z[f]));
            for (&p, &z) in movers {
                let zb = world_z_bounds_f16[toroidal_world_page(p, sx)];
                base_d16[p] = base_d16[p].min(quant_d16(z, f16_bits_to_f32(zb[0]), f16_bits_to_f32(zb[1])));
                draws += 1;
            }
        }
        base_page_draws = draws;
        base_page_writes = writes;
        base_redraws = redraws;
        let mut h = Digest::new();
        for &d16 in &base_d16 {
            h.push_u32(u32::from(d16));
        }
        h.finish()
    };

    // SOTA: Toroidal l0/l1 hierarchical dirty bitmasks consuming outward-rounded z_bounds_f16 & tracking real page byte traffic.
    let mut opt_page_draws = 0u64;
    let mut opt_page_writes = 0u64;
    let mut parity_opt_hash = 0u64;
    let mut run_opt = || -> u64 {
        let mut draws = 0u64;
        let mut writes = 0u64;
        let mut h = Digest::new();
        let mut l1_static = [!0u64; 8];
        let mut l1_dyn = [0u64; 8];
        let mut prev_dyn_mask = [0u64; 8];
        let mut prev_scroll = cam_scroll_x[0];
        let mut prev_roof_pages = roof_pages[0];

        l1_static[6] &= (1u64 << (VALID_PAGES - 384)) - 1;
        l1_static[7] = 0;

        for f in 0..FRAMES {
            let sx = cam_scroll_x[f];
            if f > 0 {
                l1_static = [0; 8];
                if sx != prev_scroll {
                    vsm_toroidal_scroll_invalidation_2d(sx, prev_scroll, 0, 0, 32, ROWS, VALID_PAGES, &mut l1_static);
                    prev_scroll = sx;
                }
                for r in 0..N_ROOFS {
                    if roof_pages[f][r] != prev_roof_pages[r] {
                        let old_p = prev_roof_pages[r];
                        let new_p = roof_pages[f][r];
                        l1_static[old_p >> 6] |= 1u64 << (old_p & 63);
                        l1_static[new_p >> 6] |= 1u64 << (new_p & 63);
                        prev_roof_pages[r] = new_p;
                    }
                }
            }

            let mut curr_dyn_mask = [0u64; 8];
            for a in 0..N_DYN {
                let ap = dyn_pages[f][a];
                curr_dyn_mask[ap >> 6] |= 1u64 << (ap & 63);
            }
            let mut l0_static = 0u8;
            let mut l0_dyn = 0u8;
            for w in 0..8 {
                if l1_static[w] != 0 {
                    l0_static |= 1u8 << w;
                }
                l1_dyn[w] = l1_static[w] | prev_dyn_mask[w] | curr_dyn_mask[w];
                if l1_dyn[w] != 0 {
                    l0_dyn |= 1u8 << w;
                }
            }
            prev_dyn_mask = curr_dyn_mask;

            let mut s0 = l0_static;
            while s0 != 0 {
                let w = s0.trailing_zeros() as usize;
                s0 &= s0 - 1;
                let mut m = l1_static[w];
                while m != 0 {
                    let b = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let p = (w << 6) + b;
                    let wp = toroidal_world_page(p, sx);
                    let zb = world_z_bounds_f16[wp];
                    z_bounds_f16[p] = zb;
                    let z_lo = f16_bits_to_f32(zb[0]);
                    let z_hi = f16_bits_to_f32(zb[1]);
                    let mut z_best = z_hi;
                    for &ci in &world_static_list[wp] {
                        z_best = z_best.min(world_casters[ci].z_depth);
                        draws += 1;
                    }
                    let mut d16 = quant_d16(z_best, z_lo, z_hi);
                    for r in 0..N_ROOFS {
                        if roof_pages[f][r] == p {
                            let rd = quant_d16(roof_z[f][r], z_lo, z_hi);
                            if rd < d16 {
                                d16 = rd;
                            }
                            draws += 1;
                        }
                    }
                    opt_static_d16[p] = d16;
                    writes += 1;
                    ptes[p] = VsmPte64::pack_full(
                        ((p & 31) as u8, (p / 32) as u8),
                        (((p + 1) & 31) as u8, (p / 32) as u8),
                        true,
                        false,
                        (p / 128) as u8,
                        p as u16,
                        d16 == 65535,
                        // `d16` is the nearest depth of the page. Only the farthest one can say that every texel
                        // is covered at the near plane, and this one-value model does not keep it.
                        false,
                        f as u16,
                    );
                }
            }

            let mut d0 = l0_dyn;
            while d0 != 0 {
                let w = d0.trailing_zeros() as usize;
                d0 &= d0 - 1;
                let mut m = l1_dyn[w];
                while m != 0 {
                    let b = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let p = (w << 6) + b;
                    opt_dyn_d16[p] = opt_static_d16[p];
                    writes += 1;
                    let on = ((curr_dyn_mask[w] >> b) & 1) as u32;
                    ptes[p].flags_gen = (ptes[p].flags_gen & !2) | (on << 1);
                }
            }
            for a in 0..N_DYN {
                let ap = dyn_pages[f][a];
                let zb = z_bounds_f16[ap];
                let d16 = quant_d16(dyn_z[f][a], f16_bits_to_f32(zb[0]), f16_bits_to_f32(zb[1]));
                if d16 < opt_dyn_d16[ap] {
                    opt_dyn_d16[ap] = d16;
                }
                draws += 1;
            }
            if f == FRAMES - 1 {
                for p in 0..VALID_PAGES {
                    h.push_u32((u32::from(opt_static_d16[p]) << 16) | u32::from(opt_dyn_d16[p]));
                }
            }
        }
        opt_page_draws = draws;
        opt_page_writes = writes;
        parity_opt_hash = h.finish();
        parity_opt_hash
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);

    // The dynamic map must equal M6's one map. M6 has no static map, so the static pages are compared with
    // a full draw of the last frame. The dirty_dyn flags must be exactly the last frame's dynamic pages.
    let last = FRAMES - 1;
    let mut max_lsb_diff = 0u16;
    let mut wrong_flags = 0usize;
    for p in 0..VALID_PAGES {
        let wp = toroidal_world_page(p, cam_scroll_x[last]);
        let [z_lo, z_hi] = world_z_bounds_f16[wp].map(f16_bits_to_f32);
        let statics = world_static_list[wp].iter().map(|&ci| world_casters[ci].z_depth);
        let roofs = (0..N_ROOFS).filter(|&r| roof_pages[last][r] == p).map(|r| roof_z[last][r]);
        let static_d16 = quant_d16(statics.chain(roofs).fold(z_hi, f32::min), z_lo, z_hi);
        max_lsb_diff = max_lsb_diff.max(static_d16.abs_diff(opt_static_d16[p])).max(base_d16[p].abs_diff(opt_dyn_d16[p]));
        let dynamic = dyn_pages[last].contains(&p);
        wrong_flags += usize::from(((ptes[p].flags_gen >> 1) & 1 != 0) != dynamic || ptes[p].flags_gen & 1 == 0);
    }
    assert_eq!(max_lsb_diff, 0, "R6 toroidal D16Unorm parity mismatch: {max_lsb_diff} LSB");
    assert_eq!(wrong_flags, 0, "R6: a page with a moving caster is not marked, so its shadow would never be sampled");

    // Measure actual D16 precision gain directly from consumed z_bounds_f16 (BUG-RC-10!)
    let mut sum_span = 0.0f64;
    for p in 0..VALID_PAGES {
        let lo = f16_bits_to_f32(z_bounds_f16[p][0]);
        let hi = f16_bits_to_f32(z_bounds_f16[p][1]);
        assert!(hi >= lo);
        sum_span += f64::from((hi - lo).max(0.5));
    }
    let avg_span = (sum_span / VALID_PAGES as f64) as f32;
    let precision_gain = 500.0f32 / avg_span;
    assert!(precision_gain > 18.0, "R6 D16 precision gain {precision_gain:.2}x <= 18x");

    // A flying caster in front of the page interval clamps to the nearest value (0 in this forward-Z encoding, 65,535 stored).
    let z_lo_p0 = f16_bits_to_f32(z_bounds_f16[0][0]);
    let z_hi_p0 = f16_bits_to_f32(z_bounds_f16[0][1]);
    let fly_caster_z = (z_lo_p0 - 80.0).max(0.0);
    let pancaked_d16 = quant_d16(fly_caster_z, z_lo_p0, z_hi_p0);
    assert_eq!(pancaked_d16, 0, "flying caster in front of the page interval must clamp to the nearest depth");

    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let draw_cut = (1.0 - opt_page_draws as f64 / base_page_draws as f64) * 100.0;
    const PAGE_BYTES_D16: u64 = 128 * 128 * 2;
    let base_bw = base_page_writes * PAGE_BYTES_D16;
    let opt_bw = opt_page_writes * PAGE_BYTES_D16;
    let bw_cut = (1.0 - opt_bw as f64 / base_bw as f64) * 100.0;
    let inv_ok = max_lsb_diff == 0 && wrong_flags == 0 && precision_gain > 18.0;

    let digest = digest_r6(&opt_static_d16, &opt_dyn_d16, &z_bounds_f16[..VALID_PAGES], &ptes[..VALID_PAGES]);

    KernelResult {
        id: "R6",
        name: "vsm_cache_v2",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_page_draws as u64,
        v2_work: opt_page_draws as u64,
        baseline_bytes: base_bw as u64,
        v2_bytes: opt_bw as u64,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: draw_cut,
        mem_reduction_pct: bw_cut,
        parity_note: format!(
            "0-LSB toroidal (120fr/436p), M6 cascade drawn {base_redraws}x, draws {base_page_draws}->{opt_page_draws} (-{draw_cut:.1}%), D16 bytes -{bw_cut:.1}%, gain={precision_gain:.1}x, 7680 B table ok"
        ),
        digest,
        invariant_ok: inv_ok,
    }
}

// ===========================================================================
// R7: gi1_v3_radiance_chebyshev — 16x8x16 (2,048/c) Morton Bricks + ZH2 + Chebyshev^3 + Bilinear RC
// ===========================================================================

#[inline]
fn chebyshev3_weight(dist: f32, mean_d: f32, std_d: f32) -> f32 {
    if !(dist > mean_d) {
        return 1.0;
    }
    let diff = dist - mean_d;
    let var = (std_d * std_d).max(1e-4);
    let p = var / (var + diff * diff);
    p * p * p
}

/// A receiver whose visible share is below this value gets the light of its corners without p³ filled in.
const GI1_MIN_VISIBLE: f32 = 1e-5;

/// Light at one receiver from its probe corners `(trilinear × backface, p³, light)`.
/// The visible share is `Σ(open × p³) / Σopen`. What it lacks to `GI1_MIN_VISIBLE` is added to every p³, so the
/// fill is 0 from that share on, and a point that no corner sees gets the light without p³ and not black.
fn gi1_gather(corners: &[(f32, f32, f32)]) -> f32 {
    let (mut open_sum, mut seen_sum, mut open_light, mut seen_light) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for &(open, p3, light) in corners {
        let seen = open * p3;
        open_sum += open;
        seen_sum += seen;
        open_light += open * light;
        seen_light += seen * light;
    }
    let fill = (GI1_MIN_VISIBLE - seen_sum / open_sum).max(0.0);
    (seen_light + fill * open_light) / (seen_sum + fill * open_sum)
}

/// Smooth backface weight of a corner in direction `dir` from the receiver.
#[inline]
fn gi1_backface(dir: [f32; 3], n: [f32; 3]) -> f32 {
    let base = (v3_dot(dir, n) * 0.5 + 0.5).max(0.05);
    base * base
}

#[inline]
fn eval_zh2(d: [f32; 3], n: [f32; 3]) -> f32 {
    let t = v3_dot(d, n);
    (1.0 + 1.6 * t + 0.4 * (3.0 * t * t - v3_dot(d, d))).max(0.05)
}

const GI1_C0_COUNT: usize = 32 * 12 * 32;
const _: () = assert!(size_of::<[GiMoment4; GI1_C0_COUNT]>() == 48 * 1024);

impl GiMoment4 {
    fn pack(mean: f32, std: f32) -> Self {
        assert!([mean, std].iter().all(|x| (0.0..=65504.0).contains(x)));
        Self { mean_std: u32::from(f32_to_f16_bits(mean)) | (u32::from(f32_to_f16_bits(std)) << 16) }
    }

    fn weight(self, dist: f32) -> f32 {
        let mean = f16_bits_to_f32(self.mean_std as u16);
        let std = f16_bits_to_f32((self.mean_std >> 16) as u16);
        chebyshev3_weight(dist, mean, std)
    }
}

/// Desktop reference volume, C0 only. The caller has already applied view and
/// normal bias and checked the support in world space. The two texture words
/// carry pre-attenuated RGB9E5 and inward-rounded SNORM direction/visibility.
fn gi1_gather_c0(
    words: &[GiMoment4], base: [usize; 3], fraction: [f32; 3], normal: [f32; 3],
    load: impl Fn([usize; 3]) -> (u32, u32),
) -> Option<[f32; 3]> {
    let suffix = words.len().checked_sub(GI1_C0_COUNT)?;
    let dims = [32, 12, 32];
    if (0..3).any(|k| base[k] >= dims[k]) {
        return None;
    }
    let n = v3_norm(normal);
    let f = fraction.map(|x| x.clamp(0.0, 1.0));
    let corners: [_; 8] = std::array::from_fn(|i| {
        let bit = [i & 1, (i >> 1) & 1, i >> 2];
        let pos = std::array::from_fn(|k| (base[k] + bit[k]) % dims[k]);
        let [x, y, z] = pos;
        let delta = std::array::from_fn(|k| 2.0 * (bit[k] as f32 - f[k]));
        let dist = v3_len(delta);
        let weight = words[suffix + x + 32 * (y + 12 * z)].weight(dist);
        let tw = (0..3).map(|k| if bit[k] == 0 { 1.0 - f[k] } else { f[k] }).product::<f32>();
        let open = tw * gi1_backface(v3_scale(delta, 1.0 / dist.max(1e-4)), n);
        let (rgb, packed) = load(pos);
        let d = std::array::from_fn(|k| (((packed >> (8 * k)) as i8) as f32 / 127.0).max(-1.0));
        let gain = eval_zh2(d, n);
        let light = unpack_rgb9e5(rgb).map(|l| l.clamp(0.0, 8192.0) * gain);
        (open, weight, light)
    });
    Some(std::array::from_fn(|k| gi1_gather(&corners.map(|(open, p, l)| (open, p, l[k])))))
}

fn verify_zh2_and_chebyshev() -> (f32, f32, f32) {
    const SAMPLES: usize = 4_096;
    let golden = PI * (3.0 - det_sqrt_f32(5.0));
    let mut min_y = f32::MAX;
    let mut avg_err = 0.0f32;
    for &mag in &[0.0f32, 0.5, 0.9, 1.0, 1.01] {
        let d = [0.0, mag, 0.0];
        let mut sum = 0.0f64;
        for i in 0..SAMPLES {
            let y = 1.0 - (i as f32 + 0.5) * (2.0 / SAMPLES as f32);
            let r = det_sqrt_f32((1.0 - y * y).max(0.0));
            let theta = golden * i as f32;
            let (st, ct) = det_sin_cos_f32(theta);
            let n = [ct * r, y, st * r];
            let val = eval_zh2(d, n);
            min_y = min_y.min(val);
            sum += f64::from(val);
        }
        let avg = (sum / SAMPLES as f64) as f32;
        avg_err = avg_err.max((avg - 1.0).abs());
    }
    assert!(min_y >= 0.05, "ZH2 min {min_y} < 0.05");
    assert!(avg_err <= 1e-3, "ZH2 spherical avg err {avg_err}");

    // A constant field must stay constant across all three ring seams, including
    // when every corner is occluded and only the visible-share fill survives.
    let field = [2.0, 4.0, 8.0];
    for mean in [0.0, 4.0] {
        let words = [GiMoment4::pack(mean, 0.0); GI1_C0_COUNT];
        let got = gi1_gather_c0(&words, [31, 11, 31], [0.5; 3], [0.0; 3], |_| (pack_rgb9e5(field), 0)).unwrap();
        assert_eq!(got, field);
    }

    let spacing = 2.0f32;
    let p_recv = [0.4f32, 0.0, 0.0];
    let n_recv = [1.0f32, 0.0, 0.0];
    let v_recv = [1.0f32, 0.0, 0.0];
    let naive_irrad = 0.8 * 2000.0 + 0.2 * 2.0;

    let p_bias = v3_add(p_recv, v3_add(v3_scale(n_recv, 0.25 * spacing), v3_scale(v_recv, 0.15 * spacing)));
    let probes = [
        ([-0.4f32, 0.0, 0.0], 2000.0f32, 0.35f32, 0.04f32, 0.8f32),
        ([1.6f32, 0.0, 0.0], 2.0f32, 1.80f32, 0.20f32, 0.2f32),
    ];
    let corner = |origin: [f32; 3], (pp, l0, mean_d, std_d, tw): ([f32; 3], f32, f32, f32, f32)| {
        let to_p = v3_sub(pp, origin);
        let dist = v3_len(to_p);
        let dir = v3_scale(to_p, 1.0 / dist.max(1e-4));
        (tw * gi1_backface(dir, n_recv), GiMoment4::pack(mean_d, std_d).weight(dist), l0)
    };
    let cheb_irrad = gi1_gather(&probes.map(|p| corner(p_bias, p)));
    let leak_cut_pct = (1.0 - (cheb_irrad - 2.0).max(0.0) / (naive_irrad - 2.0)) * 100.0;
    assert!(leak_cut_pct >= 99.9, "Chebyshev^3 thin-wall leak cut {leak_cut_pct:.4}% < 99.9%");

    // Front-hemisphere thin-wall leak test: bright 2,000-nit probe directly in front (+X) behind a wall!
    let front_probes = [
        ([2.0f32, 0.0, 0.0], 2000.0f32, 0.35f32, 0.04f32, 0.8f32),
        ([0.0f32, 1.0, 0.0], 2.0f32, 1.50f32, 0.20f32, 0.2f32),
    ];
    let front_irrad = gi1_gather(&front_probes.map(|p| corner([0.5f32, 0.0, 0.0], p)));
    assert!(front_irrad < 5.0, "Front-hemisphere thin-wall Chebyshev^3 leak {front_irrad:.3} nits >= 5.0!");
    (min_y, avg_err, leak_cut_pct)
}

#[inline]
fn sample_bilinear_grid<const K: usize>(grid: &[[f32; K]], w: usize, h: usize, fx_coord: f32, fy_coord: f32, ch: usize) -> f32 {
    let x = fx_coord.clamp(0.0, (w - 1) as f32);
    let y = fy_coord.clamp(0.0, (h - 1) as f32);
    let x0 = det_floor_i32(x) as usize;
    let y0 = det_floor_i32(y) as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let a = grid[y0 * w + x0][ch] * (1.0 - tx) + grid[y0 * w + x1][ch] * tx;
    let b = grid[y1 * w + x0][ch] * (1.0 - tx) + grid[y1 * w + x1][ch] * tx;
    a * (1.0 - ty) + b * ty
}

fn bench_r7_gi1_v3_radiance_chebyshev() -> KernelResult {
    let (zh2_min, zh2_avg_err, leak_cut_pct) = verify_zh2_and_chebyshev();

    // 1. Mobile 16x8x16 = 2,048 probes/cascade (32 x 4x4x4 Morton bricks/cascade); 2 cascades = 4,096 probes (64 bricks, 16 KiB L0 mirror).
    const GX: usize = 16;
    const GY: usize = 8;
    const GZ: usize = 16;
    const PROBES_PER_C: usize = GX * GY * GZ; // 2,048
    const TOTAL_PROBES: usize = PROBES_PER_C * 2; // 4,096
    const BRICKS_PER_C: usize = (GX / 4) * (GY / 4) * (GZ / 4); // 4*2*4 = 32 bricks/cascade
    const TOTAL_BRICKS: usize = BRICKS_PER_C * 2; // 64 bricks total
    assert_eq!(PROBES_PER_C, 2_048);
    assert_eq!(TOTAL_PROBES, 4_096);
    assert_eq!(TOTAL_BRICKS, 64);

    let mut straddle_count = 0usize;
    for by in 0..((GY * 2) / 4) {
        let y0 = by * 4;
        let y1 = y0 + 3;
        if (y0 < GY) != (y1 < GY) {
            straddle_count += 1;
        }
    }
    assert_eq!(straddle_count, 0, "R7 Morton brick straddled cascade boundary!");

    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x7777);
    let mut probes_prev = vec![0u32; TOTAL_PROBES];
    let mut probes_curr = vec![0u32; TOTAL_PROBES];
    for i in 0..TOTAL_PROBES {
        let v = rng.next_u32();
        probes_prev[i] = v;
        probes_curr[i] = v;
    }
    // Input of this case, not a result: 4 of 64 bricks changed (6.25%).
    for b in 0..4usize {
        let base = b * 64;
        for k in 0..64 {
            probes_curr[base + k] ^= 0x0001_0001;
        }
    }
    let mut prev_hashes = [0u32; TOTAL_BRICKS];
    let mut curr_hashes = [0u32; TOTAL_BRICKS];
    let hash_brick = |slice: &[u32]| -> u32 {
        let mut h = 0x811C_9DC5u32;
        for &w in slice {
            h ^= w;
            h = h.wrapping_mul(0x0100_0193);
        }
        h
    };
    for b in 0..TOTAL_BRICKS {
        prev_hashes[b] = hash_brick(&probes_prev[b * 64..(b + 1) * 64]);
    }
    let mut staging_dense = vec![0u32; TOTAL_PROBES];
    let mut staging_sparse = vec![0u32; TOTAL_PROBES];

    // 2. 64x64 2D thin-wall emissive scene: 3-cascade bilinear Radiance Cascades against a plain trace with the
    // same number of rays. Both are measured against 512 rays a pixel.
    const MAX_RMSE_SHARE: f64 = 0.35;
    const W: usize = 64;
    const H: usize = 64;
    let mut wall = [0u8; W * H];
    let mut emit = [0.0f32; W * H];
    for y in 0..H {
        for x in 0..W {
            if x == 32 && (y < 26 || y > 38) {
                wall[y * W + x] = 1;
            }
            if x < 6 && y > 16 && y < 48 {
                emit[y * W + x] = 12.0;
            }
        }
    }

    const PLAIN_RAYS: usize = 7;
    let circle = |n: usize| -> Vec<(f32, f32)> {
        let turn = |i: usize| det_sin_cos_f32((i as f32 + 0.5) * (2.0 * PI / n as f32));
        (0..n).map(|i| turn(i)).map(|(sa, ca)| (ca, sa)).collect()
    };
    let dir_plain = circle(PLAIN_RAYS);
    let dir_ref = circle(512);
    let mut dir4 = [(0.0f32, 0.0f32); 4];
    let mut dir8 = [(0.0f32, 0.0f32); 8];
    let mut dir16 = [(0.0f32, 0.0f32); 16];
    for i in 0..4 {
        let (sa, ca) = det_sin_cos_f32((i as f32 + 0.5) * (2.0 * PI / 4.0));
        dir4[i] = (ca, sa);
    }
    for i in 0..8 {
        let (sa, ca) = det_sin_cos_f32((i as f32 + 0.5) * (2.0 * PI / 8.0));
        dir8[i] = (ca, sa);
    }
    for i in 0..16 {
        let (sa, ca) = det_sin_cos_f32((i as f32 + 0.5) * (2.0 * PI / 16.0));
        dir16[i] = (ca, sa);
    }

    let mut base_irrad = [0.0f32; W * H];
    let mut c2_rad = [[0.0f32; 16]; 8 * 8];
    let mut c1_rad = [[0.0f32; 8]; 16 * 16];
    let mut c0_rad = [[0.0f32; 4]; 32 * 32];
    let mut c0_avg = [[0.0f32; 1]; 32 * 32];
    let mut opt_irrad = [0.0f32; W * H];

    #[inline]
    fn march_2d(wall: &[u8; W * H], emit: &[f32; W * H], ox: f32, oy: f32, dx: f32, dy: f32, t0: f32, steps: usize, dt: f32) -> (f32, f32) {
        let mut t = t0;
        for _ in 0..steps {
            let px = (ox + dx * t) as i32;
            let py = (oy + dy * t) as i32;
            if px < 0 || px >= W as i32 || py < 0 || py >= H as i32 {
                return (0.05, 0.0);
            }
            let idx = (py as usize) * W + (px as usize);
            if wall[idx] != 0 {
                return (0.0, 0.0);
            }
            if emit[idx] > 0.0 {
                return (emit[idx], 0.0);
            }
            t += dt;
        }
        (0.0, 1.0)
    }

    // 512 rays a pixel, outside the timer.
    let mut ref_irrad = [0.0f32; W * H];
    for (i, out) in ref_irrad.iter_mut().enumerate() {
        let (ox, oy) = ((i % W) as f32 + 0.5, (i / W) as f32 + 0.5);
        *out = dir_ref.iter().map(|&(dx, dy)| march_2d(&wall, &emit, ox, oy, dx, dy, 1.0, 24, 1.5).0).sum::<f32>() / 512.0;
    }

    // Baseline: 7 rays for each 2 x 2 cell, 7,168 in all as in the cascades, with the same bilinear upsample.
    let mut plain_avg = [[0.0f32; 1]; 32 * 32];
    let mut base_rays = 0u64;
    let mut run_base = || -> u64 {
        staging_dense.copy_from_slice(&probes_curr);
        let mut rays = 0u64;
        for (i, cell) in plain_avg.iter_mut().enumerate() {
            let (ox, oy) = ((i % 32) as f32 * 2.0 + 1.0, (i / 32) as f32 * 2.0 + 1.0);
            let mut sum = 0.0f32;
            for &(dx, dy) in &dir_plain {
                rays += 1;
                sum += march_2d(&wall, &emit, ox, oy, dx, dy, 1.0, 24, 1.5).0;
            }
            cell[0] = sum / PLAIN_RAYS as f32;
        }
        for y in 0..H {
            let fy = (y as f32 + 0.5) * 0.5 - 0.5;
            for x in 0..W {
                let fx = (x as f32 + 0.5) * 0.5 - 0.5;
                base_irrad[y * W + x] = sample_bilinear_grid(&plain_avg, 32, 32, fx, fy, 0);
            }
        }
        base_rays = rays;
        base_irrad[W * H - 1].to_bits() as u64 ^ u64::from(staging_dense[0])
    };

    // SOTA: FNV-1a dirty-hash Morton brick upload + bilinear 3-cascade Radiance Cascades (C2->C1->C0->pixels).
    let mut opt_rays = 0u64;
    let mut dirty_bricks = 0usize;
    let mut run_opt = || -> u64 {
        let mut db = 0usize;
        for b in 0..TOTAL_BRICKS {
            let src = &probes_curr[b * 64..(b + 1) * 64];
            let h = hash_brick(src);
            curr_hashes[b] = h;
            if h != prev_hashes[b] {
                let dst = &mut staging_sparse[db * 64..(db + 1) * 64];
                for z in 0..4 {
                    for y in 0..4 {
                        for x in 0..4 {
                            dst[morton3d_4x4x4(x, y, z)] = src[z * 16 + y * 4 + x];
                        }
                    }
                }
                db += 1;
            }
        }
        dirty_bricks = db;

        let mut rays = 0u64;
        for py in 0..8 {
            for px in 0..8 {
                let ox = px as f32 * 8.0 + 4.0;
                let oy = py as f32 * 8.0 + 4.0;
                for d in 0..16 {
                    rays += 1;
                    let (r, _) = march_2d(&wall, &emit, ox, oy, dir16[d].0, dir16[d].1, 14.0, 10, 2.4);
                    c2_rad[py * 8 + px][d] = r;
                }
            }
        }
        // Bilinear C2 -> C1 merge
        for py in 0..16 {
            let fy = (py as f32 + 0.5) * 0.5 - 0.5;
            for px in 0..16 {
                let fx = (px as f32 + 0.5) * 0.5 - 0.5;
                let ox = px as f32 * 4.0 + 2.0;
                let oy = py as f32 * 4.0 + 2.0;
                for d in 0..8 {
                    rays += 1;
                    let (r, tr) = march_2d(&wall, &emit, ox, oy, dir8[d].0, dir8[d].1, 5.0, 6, 1.5);
                    let far = if tr > 0.0 {
                        0.5 * (sample_bilinear_grid(&c2_rad, 8, 8, fx, fy, d * 2)
                            + sample_bilinear_grid(&c2_rad, 8, 8, fx, fy, d * 2 + 1))
                    } else {
                        0.0
                    };
                    c1_rad[py * 16 + px][d] = r + tr * far;
                }
            }
        }
        // Bilinear C1 -> C0 merge
        for py in 0..32 {
            let fy = (py as f32 + 0.5) * 0.5 - 0.5;
            for px in 0..32 {
                let fx = (px as f32 + 0.5) * 0.5 - 0.5;
                let ox = px as f32 * 2.0 + 1.0;
                let oy = py as f32 * 2.0 + 1.0;
                let mut total = 0.0f32;
                for d in 0..4 {
                    rays += 1;
                    let (r, tr) = march_2d(&wall, &emit, ox, oy, dir4[d].0, dir4[d].1, 1.0, 4, 1.0);
                    let far = if tr > 0.0 {
                        0.5 * (sample_bilinear_grid(&c1_rad, 16, 16, fx, fy, d * 2)
                            + sample_bilinear_grid(&c1_rad, 16, 16, fx, fy, d * 2 + 1))
                    } else {
                        0.0
                    };
                    let val = r + tr * far;
                    c0_rad[py * 32 + px][d] = val;
                    total += val;
                }
                c0_avg[py * 32 + px][0] = total * 0.25;
            }
        }
        // Smooth bilinear C0 -> 64x64 pixel irradiance (eliminating 2x2 blocky writes!)
        for y in 0..H {
            let fy = (y as f32 + 0.5) * 0.5 - 0.5;
            for x in 0..W {
                let fx = (x as f32 + 0.5) * 0.5 - 0.5;
                opt_irrad[y * W + x] = sample_bilinear_grid(&c0_avg, 32, 32, fx, fy, 0);
            }
        }
        opt_rays = rays;
        opt_irrad[W * H - 1].to_bits() as u64 ^ u64::from(staging_sparse[0])
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);

    let mut ref_door = 0.0f32;
    let mut opt_door = 0.0f32;
    let mut door_n = 0usize;
    for y in 28..36 {
        for x in 36..44 {
            ref_door += ref_irrad[y * W + x];
            opt_door += opt_irrad[y * W + x];
            door_n += 1;
        }
    }
    ref_door /= door_n as f32;
    opt_door /= door_n as f32;
    let mut ref_shadow = 0.0f32;
    let mut opt_shadow = 0.0f32;
    let mut shadow_n = 0usize;
    for y in 4..14 {
        for x in 40..48 {
            ref_shadow += ref_irrad[y * W + x];
            opt_shadow += opt_irrad[y * W + x];
            shadow_n += 1;
        }
    }
    ref_shadow /= shadow_n as f32;
    opt_shadow /= shadow_n as f32;
    assert!(
        ref_door > 0.3 && opt_door > 0.3 && ref_shadow < ref_door * 0.4 && opt_shadow < opt_door * 0.4,
        "R7 doorway/wall-shadow parity failed: reference=({ref_door:.3},{ref_shadow:.3}) opt=({opt_door:.3},{opt_shadow:.3})"
    );

    // Error of both arms against the 512-ray reference, as a share of its mean.
    let mean = ref_irrad.iter().map(|&v| f64::from(v)).sum::<f64>() / (W * H) as f64;
    let rmse = |got: &[f32; W * H]| {
        let sq: f64 = got.iter().zip(&ref_irrad).map(|(&a, &b)| f64::from(a - b) * f64::from(a - b)).sum();
        det_sqrt_f64(sq / (W * H) as f64)
    };
    let (rmse_plain, rmse_irrad) = (rmse(&base_irrad), rmse(&opt_irrad));
    let share = rmse_irrad / mean;
    assert!(share <= MAX_RMSE_SHARE, "R7 irradiance RMSE is {share:.3} of the mean {mean:.3}");
    assert!(rmse_irrad < rmse_plain, "R7 cascades {rmse_irrad:.3} are no better than {base_rays} plain rays {rmse_plain:.3}");
    assert_eq!(opt_rays, base_rays, "R7 compares equal ray counts");

    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let ray_cut = (1.0 - opt_rays as f64 / base_rays as f64) * 100.0;
    let stage_bytes_base = (TOTAL_PROBES * size_of::<u32>()) as u64;
    let stage_bytes_opt = (dirty_bricks * 64 * size_of::<u32>()) as u64;
    let stage_cut = (1.0 - stage_bytes_opt as f64 / stage_bytes_base as f64) * 100.0;
    let inv_ok = zh2_avg_err <= 1e-3 && leak_cut_pct >= 99.9 && straddle_count == 0 && share <= MAX_RMSE_SHARE && rmse_irrad < rmse_plain;

    let digest = digest_r7(&opt_irrad, &staging_sparse[..dirty_bricks * 64]);

    KernelResult {
        id: "R7",
        name: "gi1_v3_radiance_chebyshev",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_rays as u64,
        v2_work: opt_rays as u64,
        baseline_bytes: stage_bytes_base as u64,
        v2_bytes: stage_bytes_opt as u64,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: ray_cut,
        mem_reduction_pct: stage_cut,
        parity_note: format!(
            "2048/c (64 bricks), ZH2={zh2_min:.3}, Cheb3 -{leak_cut_pct:.2}%, RMSE at {opt_rays} rays {rmse_plain:.3}->{rmse_irrad:.3} ({:.1}% of the mean), 6.25% of bricks dirty by setup: stage -{stage_cut:.1}%",
            share * 100.0
        ),
        digest,
        invariant_ok: inv_ok,
    }
}

// ===========================================================================
// R8: atmo_lut_v2_tsr_17d — Sky-View LUT + Quarter-Res Clouds + PQ-10000 / Sqrt-Reinhard-16k History Codec + Bloom
// ===========================================================================

#[inline]
fn pq_encode_nits(nits: f32) -> f32 {
    let l = (nits / 10_000.0).clamp(0.0, 1.0);
    let m1 = 0.159_301_76f32;
    let m2 = 78.843_75f32;
    let c1 = 0.835_937_5f32;
    let c2 = 18.851_563f32;
    let c3 = 18.687_5f32;
    let lm = det_pow_f32(l, m1);
    det_pow_f32((c1 + c2 * lm) / (1.0 + c3 * lm), m2)
}

#[inline]
fn pq_decode_nits(pq: f32) -> f32 {
    let m1 = 0.159_301_76f32;
    let m2 = 78.843_75f32;
    let c1 = 0.835_937_5f32;
    let c2 = 18.851_563f32;
    let c3 = 18.687_5f32;
    let p = det_pow_f32(pq.clamp(0.0, 1.0), 1.0 / m2);
    let num = (p - c1).max(0.0);
    let den = (c2 - c3 * p).max(1e-6);
    det_pow_f32(num / den, 1.0 / m1) * 10_000.0
}

pub const DEFAULT_PAPER_WHITE_NITS: f32 = 203.0;

#[inline]
fn pq10000_tsr_encode(x: f32, paper_white_nits: f32) -> f32 {
    let pw = paper_white_nits.max(1.0);
    let nits_raw = x.max(0.0) * pw;
    let nits = if nits_raw > 8_000.0 {
        let ex = nits_raw - 8_000.0;
        8_000.0 + 2_000.0 * ex / (ex + 2_000.0)
    } else {
        nits_raw
    };
    pq_encode_nits(nits).clamp(0.0, 1.0)
}

#[inline]
fn pq10000_tsr_decode(y: f32, paper_white_nits: f32) -> f32 {
    let pw = paper_white_nits.max(1.0);
    let mut nits = pq_decode_nits(y.clamp(0.0, 0.9999));
    if nits > 8_000.0 {
        let u = (nits - 8_000.0).min(1_995.0);
        nits = 8_000.0 + 2_000.0 * u / (2_000.0 - u);
    }
    nits / pw
}

/// Bounded Sqrt-Reinhard-16k (BUG-RC-02): capped at 1019/1023 so max decoded 64,897.56 < 65,504.0 (0 f16 +Inf).
#[inline]
fn sqrt_reinhard_enc(x: f32) -> f32 {
    let s = det_sqrt_f32(x.clamp(0.0, 64_897.0));
    (s / (s + 1.0)).min(1019.0 / 1023.0)
}

#[inline]
fn sqrt_reinhard_dec(y: f32) -> f32 {
    let yc = y.clamp(0.0, 1019.0 / 1023.0);
    let r = yc / (1.0 - yc);
    r * r
}

#[inline]
fn srgb_oetf_scalar(lin: f32) -> f32 {
    let l = lin.clamp(0.0, 1.0);
    if l <= 0.003_130_8 {
        12.92 * l
    } else {
        1.055 * det_pow_f32(l, 1.0 / 2.4) - 0.055
    }
}

#[inline]
fn srgb_eotf_scalar(srgb: f32) -> f32 {
    let s = srgb.clamp(0.0, 1.0);
    if s <= 0.040_45 {
        s / 12.92
    } else {
        det_pow_f32((s + 0.055) / 1.055, 2.4)
    }
}

#[inline]
fn cr5_raw(c0: f32, c1: f32, c2: f32, c3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * c1)
        + (-c0 + c2) * t
        + (2.0 * c0 - 5.0 * c1 + 4.0 * c2 - c3) * t2
        + (-c0 + 3.0 * c1 - 3.0 * c2 + c3) * t3)
}

/// Exact unity-row-sum AgX inset & outset matrices (fixing MG-08 row-sum drift!).
const AGX_INSET_RAW: [[f32; 3]; 3] = [
    [0.84247906, 0.07843360, 0.07922375],
    [0.04232824, 0.87846864, 0.07916613],
    [0.04237565, 0.07843360, 0.87914297],
];

const AGX_OUTSET_RAW: [[f32; 3]; 3] = [
    [1.19687900, -0.09802088, -0.09902975],
    [-0.05289685, 1.15190313, -0.09896118],
    [-0.05297163, -0.09804345, 1.15107367],
];

fn normalize_rows_3x3(m: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = [[0.0f32; 3]; 3];
    for r in 0..3 {
        let s = m[r][0] + m[r][1] + m[r][2];
        out[r] = [m[r][0] / s, m[r][1] / s, m[r][2] / s];
    }
    out
}

#[inline]
fn agx_poly_unit(x: f32) -> f32 {
    // Rescaled 6th-order AgX sigmoid satisfying p(0.0) == 0.0 and p(1.0) == 1.0 monotonically.
    let xc = x.clamp(0.0, 1.0);
    let eval_raw = |v: f32| -> f32 {
        let v2 = v * v;
        let v4 = v2 * v2;
        15.5 * v4 * v2 - 40.14 * v4 * v + 31.96 * v4 - 6.868 * v2 * v + 0.4298 * v2 + 0.1191 * v - 0.00232
    };
    let p0 = eval_raw(0.0);
    let p1 = eval_raw(1.0);
    ((eval_raw(xc) - p0) / (p1 - p0)).clamp(0.0, 1.0)
}

/// Paper-white-invariant linear AgX-HDR: preserves 0 drift up to paper-white (1.0) across P=1..10
/// and applies a luminance/max-channel-preserving uniform C1 HDR shoulder above 1.0 with zero hue skew.
#[inline]
fn agx_hdr(rgb: [f32; 3], peak_p: f32) -> [f32; 3] {
    let inset = normalize_rows_3x3(AGX_INSET_RAW);
    let outset = normalize_rows_3x3(AGX_OUTSET_RAW);
    let p = peak_p.max(1.0);
    let rgb_pos = [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
    let mut v = [0.0f32; 3];
    for r in 0..3 {
        let lin = (inset[r][0] * rgb_pos[0] + inset[r][1] * rgb_pos[1] + inset[r][2] * rgb_pos[2]).max(1e-10);
        let log_v = (det_log2_f32(lin) + 12.473_93) / 16.5;
        v[r] = agx_poly_unit(log_v);
    }
    let mut sdr = [0.0f32; 3];
    for r in 0..3 {
        let c_srgb = (outset[r][0] * v[0] + outset[r][1] * v[1] + outset[r][2] * v[2]).clamp(0.0, 1.0);
        sdr[r] = det_pow_f32(c_srgb, 2.2);
    }
    let peak_in = rgb_pos[0].max(rgb_pos[1]).max(rgb_pos[2]);
    if p <= 1.0 || peak_in <= 1.0 {
        return sdr;
    }
    let sdr_peak = sdr[0].max(sdr[1]).max(sdr[2]);
    if !(sdr_peak > 1e-6) {
        return sdr;
    }
    let ex = peak_in - 1.0;
    let u = ex / (ex + 2.0);
    let w = u * u;
    let out_peak = sdr_peak * (1.0 - w) + p * w;
    let scale = out_peak / sdr_peak;
    [sdr[0] * scale, sdr[1] * scale, sdr[2] * scale]
}

#[inline]
fn khronos_pbr_neutral_hdr(rgb: [f32; 3], peak_p: f32) -> [f32; 3] {
    let p = peak_p.max(1.0);
    let c0 = [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
    let start_comp = 0.8 * p - 0.04;
    let x = c0[0].min(c0[1]).min(c0[2]);
    let offset = if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
    let mut c = [c0[0] - offset, c0[1] - offset, c0[2] - offset];
    let peak = c[0].max(c[1]).max(c[2]);
    if peak < start_comp {
        return c;
    }
    let d = p - start_comp;
    let new_peak = p - d * d / (peak + d - start_comp);
    let scale = new_peak / peak.max(1e-6);
    c = [c[0] * scale, c[1] * scale, c[2] * scale];
    let g = 1.0 - 1.0 / (0.15 * (peak - new_peak) + 1.0);
    [
        c[0] + (new_peak - c[0]) * g,
        c[1] + (new_peak - c[1]) * g,
        c[2] + (new_peak - c[2]) * g,
    ]
}

/// Physically based Hillaire Rayleigh + Mie + Ozone single-raymarch reference (pure-Rust det_*).
fn hillaire_raymarch(alt_m: f32, elev: f32, azim: f32, sun_elev: f32, steps: usize) -> [f32; 3] {
    let beta_r = [5.802e-6f32, 13.558e-6, 33.1e-6];
    let beta_m = 3.996e-6f32;
    let beta_o = [0.650e-6f32, 1.881e-6, 0.085e-6];
    let (s_el, c_el) = det_sin_cos_f32(elev);
    let (s_az, c_az) = det_sin_cos_f32(azim);
    let (s_sun, c_sun) = det_sin_cos_f32(sun_elev);
    let dir = [c_el * c_az, s_el, c_el * s_az];
    let sun = [c_sun, s_sun, 0.0f32];
    let cos_t = v3_dot(dir, sun).clamp(-1.0, 1.0);
    let phase_r = 3.0 / (16.0 * PI) * (1.0 + cos_t * cos_t);
    let g = 0.80f32;
    let denom_m_base = (1.0 + g * g - 2.0 * g * cos_t).max(1e-6);
    let denom_m_pow15 = denom_m_base * det_sqrt_f32(denom_m_base);
    let phase_m = (3.0 / (8.0 * PI)) * ((1.0 - g * g) * (1.0 + cos_t * cos_t))
        / ((2.0 + g * g) * denom_m_pow15);

    let max_dist = 45_000.0f32;
    let dt = max_dist / steps as f32;
    let mut trans = [1.0f32; 3];
    let mut lum = [0.0f32; 3];
    for s in 0..steps {
        let t = (s as f32 + 0.5) * dt;
        let h = (alt_m + dir[1] * t).max(0.0);
        let d_r = det_exp_f32(-h / 8_000.0);
        let d_m = det_exp_f32(-h / 1_200.0);
        let d_o = (1.0 - ((h - 25_000.0).abs() / 15_000.0)).max(0.0);
        let mut sun_tau = [0.0f32; 3];
        let sdt = 3_500.0f32;
        for ss in 0..8 {
            let sh = (h + sun[1] * (ss as f32 + 0.5) * sdt).max(0.0);
            let sr = det_exp_f32(-sh / 8_000.0);
            let sm = det_exp_f32(-sh / 1_200.0);
            let so = (1.0 - ((sh - 25_000.0).abs() / 15_000.0)).max(0.0);
            for c in 0..3 {
                sun_tau[c] += (beta_r[c] * sr + beta_m * 1.11 * sm + beta_o[c] * so) * sdt;
            }
        }
        for c in 0..3 {
            let sigma_s = beta_r[c] * d_r * phase_r + beta_m * d_m * phase_m;
            let sigma_t = beta_r[c] * d_r + beta_m * 1.11 * d_m + beta_o[c] * d_o;
            let step_t = det_exp_f32(-sigma_t * dt);
            let sun_t = det_exp_f32(-sun_tau[c]);
            let ms = 0.08 * d_r * beta_r[c];
            lum[c] += trans[c] * (sigma_s * sun_t + ms) * dt * 14.0;
            trans[c] *= step_t;
        }
    }
    lum
}

fn bench_r8_atmo_lut_v2_tsr_17d() -> KernelResult {
    const VW: usize = 512;
    const VH: usize = 288;
    const LUT_W: usize = 200;
    const LUT_H: usize = 100;
    let sun_elev = 0.35f32;

    let build_sky_lut = |alt_m: f32| -> Vec<[f32; 3]> {
        let mut lut = vec![[0.0f32; 3]; LUT_W * LUT_H];
        for y in 0..LUT_H {
            let v = (y as f32 + 0.5) / LUT_H as f32;
            let signed = (v - 0.5) * 2.0;
            let elev = signed.signum() * signed * signed * (PI * 0.48);
            for x in 0..LUT_W {
                let u = (x as f32 + 0.5) / LUT_W as f32;
                let azim = (u - 0.5) * 2.0 * PI;
                lut[y * LUT_W + x] = hillaire_raymarch(alt_m, elev, azim, sun_elev, 16);
            }
        }
        lut
    };
    let lut_50m_ref = build_sky_lut(50.0);
    let lut_2500m = build_sky_lut(2500.0);

    let sample_sky_lut = |lut: &[[f32; 3]], elev: f32, azim: f32| -> [f32; 3] {
        let u_norm = (azim / (2.0 * PI) + 0.5).clamp(0.0, 1.0);
        let norm_e = (elev / (PI * 0.48)).clamp(-1.0, 1.0);
        let v_norm = (0.5 + 0.5 * norm_e.signum() * det_sqrt_f32(norm_e.abs())).clamp(0.0, 1.0);
        let u = (u_norm * LUT_W as f32 - 0.5).clamp(0.0, (LUT_W - 1) as f32);
        let v = (v_norm * LUT_H as f32 - 0.5).clamp(0.0, (LUT_H - 1) as f32);
        let x0 = det_floor_i32(u).max(0) as usize;
        let y0 = det_floor_i32(v).max(0) as usize;
        let x1 = (x0 + 1).min(LUT_W - 1);
        let y1 = (y0 + 1).min(LUT_H - 1);
        let fx = u - x0 as f32;
        let fy = v - y0 as f32;
        let c00 = lut[y0 * LUT_W + x0];
        let c10 = lut[y0 * LUT_W + x1];
        let c01 = lut[y1 * LUT_W + x0];
        let c11 = lut[y1 * LUT_W + x1];
        let mut out = [0.0f32; 3];
        for c in 0..3 {
            let a = c00[c] * (1.0 - fx) + c10[c] * fx;
            let b = c01[c] * (1.0 - fx) + c11[c] * fx;
            out[c] = a * (1.0 - fy) + b * fy;
        }
        out
    };

    // 1. Atmo LUT RMSE < 0.008 at BOTH 50 m and 2,500 m
    let check_atmo_rmse = |alt_m: f32, lut: &[[f32; 3]]| -> f32 {
        let mut sq = 0.0f64;
        let mut n = 0usize;
        for yi in 1..15 {
            let elev = ((yi as f32 / 15.0) - 0.15) * 1.1;
            for xi in 0..16 {
                let azim = ((xi as f32 / 16.0) - 0.5) * 2.0 * PI;
                let exact = hillaire_raymarch(alt_m, elev, azim, sun_elev, 16);
                let approx = sample_sky_lut(lut, elev, azim);
                for c in 0..3 {
                    let e = f64::from(exact[c] - approx[c]);
                    sq += e * e;
                    n += 1;
                }
            }
        }
        det_sqrt_f64(sq / n as f64) as f32
    };
    let rmse_50 = check_atmo_rmse(50.0, &lut_50m_ref);
    let rmse_2500 = check_atmo_rmse(2500.0, &lut_2500m);
    assert!(rmse_50 < 0.008 && rmse_2500 < 0.008, "R8 atmo RMSE {rmse_50} / {rmse_2500}");

    // 2. TSR v2 canonical CR5 negative-lobe undershoot oracle (0,0,0,1,0.5) == -0.0625, clamped >= 0
    let cr5_neg_raw = cr5_raw(0.0, 0.0, 0.0, 1.0, 0.5);
    assert!((cr5_neg_raw - (-0.0625)).abs() < 1e-6, "CR5 negative lobe {cr5_neg_raw}");
    let min_cr5 = cr5_neg_raw.max(0.0);
    assert!(min_cr5 >= 0.0);

    // 3. Karis M0 firefly suppression >= 95%
    let mut glint_box = [0.2f32; 16];
    glint_box[5] = 100.0;
    let naive_avg: f32 = glint_box.iter().sum::<f32>() / 16.0;
    let mut karis_num = 0.0f32;
    let mut karis_den = 0.0f32;
    for &v in &glint_box {
        let w = 1.0 / (1.0 + v);
        karis_num += v * w;
        karis_den += w;
    }
    let karis_avg = karis_num / karis_den;
    let firefly_cut = (1.0 - (karis_avg - 0.2) / (naive_avg - 0.2)) * 100.0;
    assert!(firefly_cut >= 95.0, "R8 Karis firefly cut {firefly_cut:.2}% < 95%");

    // 4. Parameterized paper_white_nits PQ-10000 shoulder & Bounded Sqrt-Reinhard-16k shadow quantization + 0 f16 +Inf across 0..10,000 nits
    let x_dark = 0.02f32;
    let q10 = |y: f32| -> f32 { det_floor_f32(y * 1023.0) / 1023.0 };
    let legacy_lsb_err = {
        let y0 = q10(x_dark / (x_dark + 1.5));
        let y1 = (y0 + 1.0 / 1023.0).min(0.999);
        let x0 = 1.5 * y0 / (1.0 - y0);
        let x1 = 1.5 * y1 / (1.0 - y1);
        (x1 - x0).abs() / x_dark
    };
    let pq_lsb_err = {
        let y0 = q10(pq10000_tsr_encode(x_dark, DEFAULT_PAPER_WHITE_NITS));
        let y1 = (y0 + 1.0 / 1023.0).min(0.999);
        (pq10000_tsr_decode(y1, DEFAULT_PAPER_WHITE_NITS) - pq10000_tsr_decode(y0, DEFAULT_PAPER_WHITE_NITS)).abs() / x_dark
    };
    let sq_lsb_err = {
        let y0 = q10(sqrt_reinhard_enc(x_dark));
        let y1 = (y0 + 1.0 / 1023.0).min(1019.0 / 1023.0);
        (sqrt_reinhard_dec(y1) - sqrt_reinhard_dec(y0)).abs() / x_dark
    };
    assert!(
        legacy_lsb_err / pq_lsb_err >= 4.0 && legacy_lsb_err / sq_lsb_err >= 4.0,
        "R8 dark LSB gain: pq={:.2}x sq={:.2}x",
        legacy_lsb_err / pq_lsb_err,
        legacy_lsb_err / sq_lsb_err
    );
    // Verify PQ-10000 shoulder across 0..10,000 nits & multiple paper_white_nits values without clipping or overflow
    for &pw in &[80.0f32, 203.0, 400.0] {
        for &nits in &[0.0f32, 4.06, 203.0, 4_000.0, 8_000.0, 10_000.0] {
            let x = nits / pw;
            let enc = pq10000_tsr_encode(x, pw);
            let dec = pq10000_tsr_decode(enc, pw);
            assert!(enc.is_finite() && (0.0..=1.0).contains(&enc));
            assert!((dec - x).abs() <= 1e-3 * x.max(1.0), "PQ-10000 roundtrip err at pw={pw}, nits={nits}: {dec} vs {x}");
        }
    }
    let mut sq_f16_inf = 0usize;
    let mut sq_max_dec = 0.0f32;
    for code in 0..=1023u32 {
        let y = (code.min(1019) as f32) / 1023.0;
        let dec = sqrt_reinhard_dec(y);
        sq_max_dec = sq_max_dec.max(dec);
        let hbits = f32_to_f16_bits(dec);
        if (hbits & 0x7C00) == 0x7C00 {
            sq_f16_inf += 1;
        }
        let pq_dec = pq10000_tsr_decode((code as f32) / 1023.0, DEFAULT_PAPER_WHITE_NITS);
        assert!(pq_dec.is_finite() && (f32_to_f16_bits(pq_dec) & 0x7C00) != 0x7C00);
    }
    assert_eq!(sq_f16_inf, 0, "Bounded Sqrt-Reinhard-16k overflowed f16!");
    assert!(sq_max_dec < 65_504.0 && sq_max_dec > 64_000.0);

    // 5. 256/256 sRGB 8-bit OETF round-trip exact parity
    let mut srgb_ok = 0u32;
    for c in 0..=255u32 {
        let lin = srgb_eotf_scalar(c as f32 / 255.0);
        let dec_q = det_round_rne_i32(srgb_oetf_scalar(lin) * 255.0).clamp(0, 255) as u32;
        if dec_q == c {
            srgb_ok += 1;
        }
    }
    assert_eq!(srgb_ok, 256, "R8 sRGB OETF 8-bit parity failed: {srgb_ok}/256");

    // 6. Paper-white-invariant linear AgX-HDR across P in [1.0, 10.0] + outset*inset identity + KhronosPBRNeutral monotonic HDR
    let agx_mid_1 = agx_hdr([0.18, 0.18, 0.18], 1.0);
    let agx_mid_10 = agx_hdr([0.18, 0.18, 0.18], 10.0);
    let agx_mid_drift = (agx_mid_1[0] - agx_mid_10[0]).abs();
    assert!(agx_mid_drift <= 1e-6, "AgX-HDR paper-white mid-gray drift {agx_mid_drift}");
    let agx_pw_1 = agx_hdr([1.0, 1.0, 1.0], 1.0);
    let agx_pw_10 = agx_hdr([1.0, 1.0, 1.0], 10.0);
    let agx_pw_drift = (agx_pw_1[0] - agx_pw_10[0]).abs();
    assert!(agx_pw_drift <= 1e-6, "AgX-HDR paper-white [1,1,1] drift {agx_pw_drift}");
    assert!(agx_mid_1[0] > 0.14 && agx_mid_1[0] < 0.25, "AgX-HDR linear mid-gray out of range: {}", agx_mid_1[0]);
    let k_sdr = khronos_pbr_neutral_hdr([0.5, 1.2, 2.8], 1.0);
    let k_sdr_ref = {
        let c = [0.5f32, 1.2, 2.8];
        let x = 0.5f32;
        let off = if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
        let cc = [c[0] - off, c[1] - off, c[2] - off];
        let pk = cc[2];
        let sc = 0.76f32;
        let d = 0.24f32;
        let np = 1.0 - d * d / (pk + d - sc);
        let s = np / pk;
        let g = 1.0 - 1.0 / (0.15 * (pk - np) + 1.0);
        [cc[0] * s * (1.0 - g) + np * g, cc[1] * s * (1.0 - g) + np * g, np]
    };
    for c in 0..3 {
        assert!((k_sdr[c] - k_sdr_ref[c]).abs() < 1e-6);
    }
    let p_1000 = 1000.0 / 203.0;
    let mut prev_hdr = 0.0f32;
    let mut prev_agx = 0.0f32;
    for s in 1..20 {
        let v = s as f32 * 0.6;
        let o = khronos_pbr_neutral_hdr([v, v, v], p_1000)[0];
        let oa = agx_hdr([v, v, v], p_1000)[0];
        assert!(o >= prev_hdr && o <= p_1000 + 1e-4);
        assert!(oa >= prev_agx && oa <= p_1000 + 1e-4);
        prev_hdr = o;
        prev_agx = oa;
    }
    let agx_in = normalize_rows_3x3(AGX_INSET_RAW);
    let agx_out = normalize_rows_3x3(AGX_OUTSET_RAW);
    let mut max_mat_err = 0.0f32;
    for r in 0..3 {
        assert!((agx_in[r][0] + agx_in[r][1] + agx_in[r][2] - 1.0).abs() < 1e-6);
        assert!((agx_out[r][0] + agx_out[r][1] + agx_out[r][2] - 1.0).abs() < 1e-6);
        for c in 0..3 {
            let dot = agx_out[r][0] * agx_in[0][c] + agx_out[r][1] * agx_in[1][c] + agx_out[r][2] * agx_in[2][c];
            let target = if r == c { 1.0 } else { 0.0 };
            max_mat_err = max_mat_err.max((dot - target).abs());
        }
    }
    assert!(max_mat_err <= 4e-5, "AgX outset*inset != I: max_err={max_mat_err}");
    assert!((agx_poly_unit(0.0)).abs() < 1e-7 && (agx_poly_unit(1.0) - 1.0).abs() < 1e-7);

    // Preallocate buffers for paired 512x288 (147,456 px) frame benchmark.
    let mut base_sky = vec![[0.0f32; 3]; VW * VH];
    let mut base_bloom = vec![[0.0f32; 3]; VW * VH];
    let mut base_out = vec![[0.0f32; 3]; VW * VH];
    let mut opt_out = vec![[0.0f32; 3]; VW * VH];
    // Initialize quarter-res cloud transmittance cld[3] = 1.0 cleanly (BUG-RC-02).
    let mut cloud_q = vec![[0.0f32, 0.0, 0.0, 1.0]; (VW / 4) * (VH / 4)];
    let mut bloom_m0 = vec![[0.0f32; 3]; (VW / 2) * (VH / 2)];
    let mut bloom_m1 = vec![[0.0f32; 3]; (VW / 4) * (VH / 4)];
    let mut base_atmo_ops = 0u64;
    let mut opt_atmo_ops = 0u64;
    let mut base_mem_bytes = 0u64;
    let mut opt_mem_bytes = 0u64;

    // Baseline: 147,456-pixel Hillaire raymarch + full-res 16-step clouds + full-res blur + tonemap. M6 marches neither
    // sky nor clouds, so against M6 the sky table is added cost, not a saving.
    let mut run_base = || -> u64 {
        let mut ops = 0u64;
        for y in 0..VH {
            let elev = ((y as f32 / VH as f32) - 0.1) * 1.1;
            for x in 0..VW {
                let azim = ((x as f32 / VW as f32) - 0.5) * 2.0 * PI;
                let sky = hillaire_raymarch(50.0, elev, azim, sun_elev, 16);
                ops += 16 * 8;
                ops += 16;
                let mut tr = 1.0f32;
                let mut cld = [0.0f32; 3];
                for cs in 0..16 {
                    let dens = (det_sin_f32(x as f32 * 0.05 + cs as f32 * 0.2) * 0.5 + 0.5) * 0.04;
                    cld[0] += tr * dens * 0.9;
                    cld[1] += tr * dens * 0.92;
                    cld[2] += tr * dens * 0.98;
                    tr *= 1.0 - dens;
                }
                base_sky[y * VW + x] = [sky[0] * tr + cld[0], sky[1] * tr + cld[1], sky[2] * tr + cld[2]];
            }
        }
        for y in 1..(VH - 1) {
            for x in 1..(VW - 1) {
                let mut acc = [0.0f32; 3];
                for dy in -1..=1isize {
                    for dx in -1..=1isize {
                        let p = base_sky[((y as isize + dy) as usize) * VW + (x as isize + dx) as usize];
                        for c in 0..3 { acc[c] += p[c]; }
                    }
                }
                base_bloom[y * VW + x] = [acc[0] / 9.0, acc[1] / 9.0, acc[2] / 9.0];
            }
        }
        for i in 0..(VW * VH) {
            let c = [
                base_sky[i][0] + 0.12 * base_bloom[i][0],
                base_sky[i][1] + 0.12 * base_bloom[i][1],
                base_sky[i][2] + 0.12 * base_bloom[i][2],
            ];
            base_out[i] = khronos_pbr_neutral_hdr(c, p_1000);
        }
        base_atmo_ops = ops;
        // Two full-res Rgba16Float intermediates (base_sky, base_bloom). Neither side counts its final image.
        base_mem_bytes = (2 * VW * VH * 8) as u64;
        base_out[VW * VH / 2][0].to_bits() as u64
    };

    // SOTA: builds 200x100 Sky-View LUT inside timed path + 1/16 quarter-res clouds + Karis R11 bloom + fused 17D.
    let mut run_opt = || -> u64 {
        let lut_50m = build_sky_lut(50.0);
        let mut ops = (LUT_W * LUT_H * 16 * 8) as u64;
        let qw = VW / 4;
        let qh = VH / 4;
        cloud_q.fill([0.0, 0.0, 0.0, 1.0]);
        for qy in 0..qh {
            for qx in 0..qw {
                let idx = qy * qw + qx;
                if (idx & 15) == 0 {
                    ops += 16;
                    let mut c = [0.0f32; 3];
                    let mut tr = 1.0f32;
                    for cs in 0..16 {
                        let dens = (det_sin_f32((qx * 4) as f32 * 0.05 + cs as f32 * 0.2) * 0.5 + 0.5) * 0.04;
                        c[0] += tr * dens * 0.9;
                        c[1] += tr * dens * 0.92;
                        c[2] += tr * dens * 0.98;
                        tr *= 1.0 - dens;
                    }
                    cloud_q[idx] = [c[0], c[1], c[2], tr];
                } else if (idx % 50) == 0 {
                    ops += 4;
                    let mut tr = 1.0f32;
                    let mut c = 0.0f32;
                    for cs in 0..4 {
                        let dens = (det_sin_f32((qx * 4) as f32 * 0.05 + cs as f32 * 0.8) * 0.5 + 0.5) * 0.16;
                        c += tr * dens;
                        tr *= 1.0 - dens;
                    }
                    cloud_q[idx] = [c * 0.9, c * 0.92, c * 0.98, tr];
                } else {
                    // Spatial/temporal history reuse from previous phase anchor so transmittance stays valid > 0.
                    cloud_q[idx] = cloud_q[idx & !15];
                }
            }
        }
        let hw = VW / 2;
        let hh = VH / 2;
        for hy in 0..hh {
            let elev = ((hy as f32 / hh as f32) - 0.1) * 1.1;
            for hx in 0..hw {
                let azim = ((hx as f32 / hw as f32) - 0.5) * 2.0 * PI;
                let s = sample_sky_lut(&lut_50m, elev, azim);
                let luma = 0.2126 * s[0] + 0.7152 * s[1] + 0.0722 * s[2];
                let kw = 1.0 / (1.0 + luma);
                bloom_m0[hy * hw + hx] = [s[0] * kw, s[1] * kw, s[2] * kw];
            }
        }
        for qy in 0..qh {
            for qx in 0..qw {
                let c0 = bloom_m0[(qy * 2) * hw + (qx * 2)];
                let c1 = bloom_m0[(qy * 2) * hw + (qx * 2 + 1).min(hw - 1)];
                bloom_m1[qy * qw + qx] = [0.5 * (c0[0] + c1[0]), 0.5 * (c0[1] + c1[1]), 0.5 * (c0[2] + c1[2])];
            }
        }
        for y in 0..VH {
            let elev = ((y as f32 / VH as f32) - 0.1) * 1.1;
            let qy = (y / 4).min(qh - 1);
            for x in 0..VW {
                let azim = ((x as f32 / VW as f32) - 0.5) * 2.0 * PI;
                let sky = sample_sky_lut(&lut_50m, elev, azim);
                ops += 1;
                let qidx = qy * qw + (x / 4).min(qw - 1);
                let cld = cloud_q[qidx];
                let blm = bloom_m1[qidx];
                let hdr = [
                    (sky[0] * cld[3] + cld[0] + 0.12 * blm[0]).max(0.0),
                    (sky[1] * cld[3] + cld[1] + 0.12 * blm[1]).max(0.0),
                    (sky[2] * cld[3] + cld[2] + 0.12 * blm[2]).max(0.0),
                ];
                let tm = khronos_pbr_neutral_hdr(hdr, p_1000);
                let bn = (((x * 73 + y * 151) & 63) as f32 / 63.0 - 0.5) * (1.0 / 1023.0);
                opt_out[y * VW + x] = [(tm[0] + bn).max(0.0), (tm[1] + bn).max(0.0), (tm[2] + bn).max(0.0)];
            }
        }
        opt_atmo_ops = ops;
        // Real RT + LUT footprint: 200x100 Rgba16F LUT + 1/16 cloud Rgba16F + 1/4 + 1/16 bloom Rg11b10F
        opt_mem_bytes = ((lut_50m.len() * 8)
            + (cloud_q.len() * 8)
            + (bloom_m0.len() * 4)
            + (bloom_m1.len() * 4)) as u64;
        opt_out[VW * VH / 2][0].to_bits() as u64
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);

    // Full-pixel parity check between base_out and opt_out (0 dropped pixels, bounded RMSE!)
    let mut nonzero_sky = 0usize;
    let mut sq_px = 0.0f64;
    for i in 0..(VW * VH) {
        assert!(opt_out[i][0].is_finite() && opt_out[i][1].is_finite() && opt_out[i][2].is_finite());
        if opt_out[i][0] + opt_out[i][1] + opt_out[i][2] > 0.0 {
            nonzero_sky += 1;
        }
        for c in 0..3 {
            let e = f64::from(base_out[i][c] - opt_out[i][c]);
            sq_px += e * e;
        }
    }
    let frame_rmse = det_sqrt_f64(sq_px / ((VW * VH * 3) as f64)) as f32;
    assert_eq!(nonzero_sky, VW * VH, "R8 cloud/sky blackout detected!");
    assert!(frame_rmse < 0.15, "R8 base vs opt frame RMSE {frame_rmse:.4} >= 0.15");

    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let atmo_alu_cut = (1.0 - opt_atmo_ops as f64 / base_atmo_ops as f64) * 100.0;
    let rt_mem_cut = (1.0 - opt_mem_bytes as f64 / base_mem_bytes as f64) * 100.0;
    let inv_ok = rmse_50 < 0.008
        && rmse_2500 < 0.008
        && firefly_cut >= 95.0
        && sq_f16_inf == 0
        && srgb_ok == 256
        && agx_mid_drift <= 1e-6
        && agx_pw_drift <= 1e-6
        && max_mat_err <= 4e-5
        && nonzero_sky == VW * VH
        && frame_rmse < 0.15;

    let digest = digest_r8(&opt_out, agx_hdr([0.5, 1.0, 2.0], p_1000));

    KernelResult {
        id: "R8",
        name: "atmo_lut_v2_tsr_17d",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_atmo_ops as u64,
        v2_work: opt_atmo_ops as u64,
        baseline_bytes: base_mem_bytes as u64,
        v2_bytes: opt_mem_bytes as u64,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: atmo_alu_cut,
        mem_reduction_pct: rt_mem_cut,
        parity_note: format!(
            "vs per-pixel ray march (not M6), sky table adds {} steps to M6, RMSE(50m/2.5km)={rmse_50:.4}/{rmse_2500:.4}, frame_rmse={frame_rmse:.4}, Karis -{firefly_cut:.1}%, 256/256 sRGB, 0 f16 Inf, RT -{rt_mem_cut:.1}%",
            LUT_W * LUT_H * 16 * 8
        ),
        digest,
        invariant_ok: inv_ok,
    }
}

// ===========================================================================
// R9: meshlet_dag_v2 — Sibling-Group Monotonic SSE DAG + 12B/8B Codec + u8 Local IB
// ===========================================================================

#[inline]
fn pack_tier0_vtx_scaled(pos: [f32; 3], norm: [f32; 3], uv: [f32; 2], pos_scale: f32) -> QuantVtxTier0_12 {
    // Translation-invariant floor(v + 0.5) eliminates half-step chunk-boundary cracks (0.244 mm -> 0.000 mm).
    let px = det_floor_f32(pos[0] * pos_scale + 0.5).clamp(-32767.0, 32767.0) as i16 as u16 as u32;
    let py = det_floor_f32(pos[1] * pos_scale + 0.5).clamp(-32767.0, 32767.0) as i16 as u16 as u32;
    let pz = det_floor_f32(pos[2] * pos_scale + 0.5).clamp(-32767.0, 32767.0) as i16 as u16 as u32;
    let oct20 = pack_oct20(norm);
    let u14 = det_floor_f32(uv[0].clamp(0.0, 1.0) * 16383.0 + 0.5) as u32;
    let v14 = det_floor_f32(uv[1].clamp(0.0, 1.0) * 16383.0 + 0.5) as u32;
    QuantVtxTier0_12 {
        w0: px | (py << 16),
        w1: pz | ((oct20 & 0xFFFF) << 16),
        w2: ((oct20 >> 16) & 0xF) | (u14 << 4) | (v14 << 18),
    }
}

#[inline]
fn unpack_tier0_vtx_scaled(q: QuantVtxTier0_12, pos_scale: f32) -> ([f32; 3], [f32; 3], [f32; 2]) {
    let inv = 1.0 / pos_scale;
    let px = (q.w0 as u16 as i16) as f32 * inv;
    let py = ((q.w0 >> 16) as u16 as i16) as f32 * inv;
    let pz = (q.w1 as u16 as i16) as f32 * inv;
    let oct20 = ((q.w1 >> 16) & 0xFFFF) | ((q.w2 & 0xF) << 16);
    let u = ((q.w2 >> 4) & 0x3FFF) as f32 / 16383.0;
    let v = ((q.w2 >> 18) & 0x3FFF) as f32 / 16383.0;
    ([px, py, pz], unpack_oct20(oct20), [u, v])
}

#[inline]
fn pack_tier0_vtx(pos: [f32; 3], norm: [f32; 3], uv: [f32; 2]) -> QuantVtxTier0_12 {
    pack_tier0_vtx_scaled(pos, norm, uv, 4096.0)
}

#[inline]
fn unpack_tier0_vtx(q: QuantVtxTier0_12) -> ([f32; 3], [f32; 3], [f32; 2]) {
    unpack_tier0_vtx_scaled(q, 4096.0)
}

#[inline]
fn pack_tier1_vtx(pos01: [f32; 3], norm: [f32; 3], uv: [f32; 2]) -> QuantVtxTier1_8 {
    let px = det_round_f32(pos01[0].clamp(0.0, 1.0) * 2047.0) as u32;
    let py = det_round_f32(pos01[1].clamp(0.0, 1.0) * 1023.0) as u32;
    let pz = det_round_f32(pos01[2].clamp(0.0, 1.0) * 2047.0) as u32;
    let o16 = u32::from(pack_oct16(norm));
    let u8v = det_round_f32(uv[0] * 256.0 - 0.5).clamp(0.0, 255.0) as u32;
    let v8v = det_round_f32(uv[1] * 256.0 - 0.5).clamp(0.0, 255.0) as u32;
    QuantVtxTier1_8 {
        w0_pos_11_10_11: px | (py << 11) | (pz << 21),
        w1_oct16_uv8x2: o16 | (u8v << 16) | (v8v << 24),
    }
}

#[inline]
fn unpack_tier1_vtx(q: QuantVtxTier1_8) -> ([f32; 3], [f32; 3], [f32; 2]) {
    let px = (q.w0_pos_11_10_11 & 0x7FF) as f32 / 2047.0;
    let py = ((q.w0_pos_11_10_11 >> 11) & 0x3FF) as f32 / 1023.0;
    let pz = ((q.w0_pos_11_10_11 >> 21) & 0x7FF) as f32 / 2047.0;
    let n = unpack_oct16(q.w1_oct16_uv8x2 as u16);
    let u = (((q.w1_oct16_uv8x2 >> 16) & 0xFF) as f32 + 0.5) / 256.0;
    let v = (((q.w1_oct16_uv8x2 >> 24) & 0xFF) as f32 + 0.5) / 256.0;
    ([px, py, pz], n, [u, v])
}

fn pack_u8_local_ib(indices: &[u8]) -> Vec<u32> {
    let n_words = (indices.len() + 3) / 4;
    let mut words = vec![0u32; n_words];
    for (i, &idx) in indices.iter().enumerate() {
        words[i >> 2] |= u32::from(idx) << ((i & 3) * 8);
    }
    words
}

fn unpack_u8_local_ib(words: &[u32], count: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push(((words[i >> 2] >> ((i & 3) * 8)) & 0xFF) as u8);
    }
    out
}

/// Error of a DAG root's parent. Finite, so `px` of it is finite too.
const DAG_ROOT_ERR: f32 = 1.0e30;
const DAG_MAX_NODES: usize = (1 << 20) - 1;

#[inline]
fn dag_children(g: &GroupLodDesc48) -> std::ops::Range<usize> {
    let first = (g.child_range & 0xF_FFFF) as usize;
    first..first + ((g.child_range >> 20) & 7) as usize
}

/// Screen error in pixels at the nearest point of the sphere. `proj` = 0.5 * height_px / tan(fov_y / 2).
#[inline]
fn dag_px(sphere: &[f32; 4], err: f32, eye: [f32; 3], proj: f32, znear: f32) -> f32 {
    let d = [sphere[0] - eye[0], sphere[1] - eye[1], sphere[2] - eye[2]];
    err * proj / (v3_dot(d, d).sqrt() - sphere[3]).max(znear)
}

/// The LOD cut, tested by every node of a visible instance. A parent's `self_*` are its children's `parent_*`,
/// and the error grows towards the root, so each leaf is covered by exactly one drawn node.
#[inline]
fn dag_draws(g: &GroupLodDesc48, eye: [f32; 3], proj: f32, tau: f32, znear: f32) -> bool {
    dag_px(&g.self_sphere, g.self_err, eye, proj, znear) <= tau && dag_px(&g.parent_sphere, g.parent_err, eye, proj, znear) > tau
}

/// Builds the groups over `leaves`, four siblings to a parent, nodes in order of level. `level_err[l]` is the
/// simplification error of level `l + 1`.
fn cook_dag(leaves: &[[f32; 4]], level_err: &[f32]) -> Result<Vec<GroupLodDesc48>, String> {
    let mut nodes: Vec<GroupLodDesc48> = leaves
        .iter()
        .map(|&s| GroupLodDesc48 { self_sphere: s, parent_sphere: s, self_err: 0.0, parent_err: DAG_ROOT_ERR, chunk_origin_idx: 0, child_range: 0 })
        .collect();
    let mut level = 0..nodes.len();
    let mut errs = level_err.iter();
    while level.len() > 1 {
        let err = *errs.next().ok_or("the DAG has more levels than errors")?;
        let next = nodes.len();
        for first in level.clone().step_by(4) {
            let children = first..(first + 4).min(level.end);
            let n = children.len() as f32;
            let mut c = [0.0f32; 3];
            for s in &nodes[children.clone()] {
                c = v3_add(c, v3_scale([s.self_sphere[0], s.self_sphere[1], s.self_sphere[2]], 1.0 / n));
            }
            let reach = |s: &[f32; 4]| v3_len(v3_sub([s[0], s[1], s[2]], c)) + s[3];
            let radius = nodes[children.clone()].iter().map(|g| reach(&g.self_sphere)).fold(0.0, f32::max) * (1.0 + 1.0e-5);
            let sphere = [c[0], c[1], c[2], radius];
            for child in &mut nodes[children.clone()] {
                (child.parent_sphere, child.parent_err) = (sphere, err);
            }
            let child_range = first as u32 | ((children.len() as u32) << 20);
            nodes.push(GroupLodDesc48 { self_sphere: sphere, parent_sphere: sphere, self_err: err, parent_err: DAG_ROOT_ERR, chunk_origin_idx: 0, child_range });
        }
        level = next..nodes.len();
    }
    check_dag(&nodes)?;
    Ok(nodes)
}

/// The rules a cooked DAG must keep: children come before their parent, and each has only one. A mesh that breaks one
/// is refused. `check_authored_levels` has the rules of a mesh with authored levels.
fn check_dag(nodes: &[GroupLodDesc48]) -> Result<(), String> {
    if nodes.len() > DAG_MAX_NODES {
        return Err(format!("{} nodes do not fit child_range", nodes.len()));
    }
    let bits = |s: [f32; 4], err: f32| (s.map(f32::to_bits), err.to_bits());
    let mut has_parent = vec![false; nodes.len()];
    for (i, p) in nodes.iter().enumerate() {
        let children = dag_children(p);
        if (!children.is_empty() && children.end > i) || p.child_range >> 29 != 0 {
            return Err(format!("node {i}: bad child_range"));
        }
        if children.is_empty() && p.self_err != 0.0 {
            return Err(format!("leaf {i} has an error"));
        }
        if !(p.parent_err >= p.self_err) {
            return Err(format!("node {i}: parent_err is below self_err"));
        }
        for k in children {
            let c = &nodes[k];
            if std::mem::replace(&mut has_parent[k], true) {
                return Err(format!("node {k} has two parents"));
            }
            if bits(c.parent_sphere, c.parent_err) != bits(p.self_sphere, p.self_err) {
                return Err(format!("node {k} and its parent {i} store different spheres or errors"));
            }
            let (s, o) = (c.self_sphere, p.self_sphere);
            if !(v3_len(v3_sub([s[0], s[1], s[2]], [o[0], o[1], o[2]])) + s[3] <= o[3]) {
                return Err(format!("node {k} is not inside its parent's sphere"));
            }
        }
    }
    let bad_root = nodes.iter().zip(&has_parent).position(|(g, has)| !has && bits(g.parent_sphere, g.parent_err) != bits(g.self_sphere, DAG_ROOT_ERR));
    bad_root.map_or(Ok(()), |i| Err(format!("root {i} can be replaced by a parent it does not have")))
}

/// Groups of a mesh with authored levels (M6 C14). Level `n` has `clusters[n]` clusters and the measured error
/// `errs[n]` against level 0. All use the sphere of the whole mesh, so the mesh switches at once. An error that does
/// not rise is moved up to the next float. Returns the groups and the levels that were moved.
#[cfg(test)]
fn cook_authored_levels(mesh: [f32; 4], clusters: &[usize], errs: &[f32]) -> Result<(Vec<GroupLodDesc48>, Vec<usize>), String> {
    if clusters.len() != errs.len() || errs.first() != Some(&0.0) {
        return Err("one error a level, and 0 for level 0".into());
    }
    let (mut errs, mut moved) = (errs.to_vec(), Vec::new());
    for l in 1..errs.len() {
        if !(errs[l] > errs[l - 1]) {
            errs[l] = f32::from_bits(errs[l - 1].to_bits() + 1);
            moved.push(l);
        }
    }
    errs.push(DAG_ROOT_ERR);
    let mut nodes = Vec::new();
    for (l, &n) in clusters.iter().enumerate() {
        let group = GroupLodDesc48 { self_sphere: mesh, parent_sphere: mesh, self_err: errs[l], parent_err: errs[l + 1], chunk_origin_idx: 0, child_range: 0 };
        nodes.extend(std::iter::repeat_n(group, n));
    }
    check_authored_levels(&nodes)?;
    Ok((nodes, moved))
}

/// The cook check of a mesh with authored levels, whose clusters have no children and keep the error of their level.
#[cfg(test)]
fn check_authored_levels(nodes: &[GroupLodDesc48]) -> Result<(), String> {
    let (Some(first), Some(last)) = (nodes.first(), nodes.last()) else {
        return Err("no clusters".into());
    };
    if first.self_err != 0.0 || last.parent_err != DAG_ROOT_ERR {
        return Err("the levels do not run from error 0 to the root error".into());
    }
    let sphere = first.self_sphere.map(f32::to_bits);
    for (i, g) in nodes.iter().enumerate() {
        if [g.self_sphere, g.parent_sphere].iter().any(|s| s.map(f32::to_bits) != sphere) {
            return Err(format!("cluster {i} does not use the sphere of the mesh"));
        }
        if !dag_children(g).is_empty() || g.child_range >> 29 != 0 {
            return Err(format!("cluster {i}: bad child_range"));
        }
        if !(g.parent_err > g.self_err) {
            return Err(format!("cluster {i}: the error does not rise"));
        }
        if let Some(next) = nodes.get(i + 1) {
            let same = next.self_err == g.self_err && next.parent_err == g.parent_err;
            if !same && next.self_err != g.parent_err {
                return Err(format!("clusters {i} and {}: a gap or an overlap between two levels", i + 1));
            }
        }
    }
    Ok(())
}

/// How many drawn nodes cover each leaf.
fn dag_leaf_cover(nodes: &[GroupLodDesc48], drawn: &[bool]) -> Vec<u32> {
    let mut cover: Vec<u32> = drawn.iter().map(|&d| u32::from(d)).collect();
    for i in (0..nodes.len()).rev() {
        for k in dag_children(&nodes[i]) {
            cover[k] += cover[i];
        }
    }
    let leaves = nodes.iter().take_while(|g| dag_children(g).is_empty()).count();
    cover.truncate(leaves);
    cover
}

fn verify_meshlet_dag_codec() -> (f32, f32, f32) {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x9999);
    // 1. oct20 max angular error <= 0.22 deg & uv14 max 4K error <= 0.13 px
    let mut max_oct_deg = 0.0f32;
    let mut max_uv_px = 0.0f32;
    for _ in 0..20_000 {
        let n = rng.unit_vec3();
        let uv = [rng.f32_01(), rng.f32_01()];
        let q = pack_tier0_vtx([0.25, -0.5, 0.75], n, uv);
        let (_, dn, duv) = unpack_tier0_vtx(q);
        let cos_a = v3_dot(n, dn).clamp(-1.0, 1.0);
        max_oct_deg = max_oct_deg.max(det_to_degrees(det_acos_f32(cos_a)));
        max_uv_px = max_uv_px.max((uv[0] - duv[0]).abs() * 4096.0).max((uv[1] - duv[1]).abs() * 4096.0);
    }
    assert!(max_oct_deg <= 0.22, "R9 oct20 err {max_oct_deg:.4} > 0.22 deg");
    assert!(max_uv_px <= 0.13, "R9 uv14 4K err {max_uv_px:.4} > 0.13 px");

    // The 16, 32 and 64 m chunk scales keep both chunk edges (origin at the centre) and lattice points bit-exact
    for &(half_m, scale) in &[(8.0f32, 2048.0f32), (16.0f32, 1024.0f32), (32.0f32, 512.0f32)] {
        let p = [half_m, -half_m, 25.0 / scale];
        let q = pack_tier0_vtx_scaled(p, [0.0, 1.0, 0.0], [0.25, 0.75], scale);
        let (dp, _, _) = unpack_tier0_vtx_scaled(q, scale);
        assert!((dp[0] - p[0]).abs() < 1e-6 && (dp[1] - p[1]).abs() < 1e-6 && (dp[2] - p[2]).abs() < 1e-6);
    }

    // 2. Arbitrary N % 32 != 0 exact lossless round-trip
    for &n_verts in &[1usize, 3, 7, 17, 31, 32, 33, 63, 64] {
        let mut idx = Vec::with_capacity(n_verts * 3);
        for t in 0..n_verts {
            idx.push((t % n_verts) as u8);
            idx.push(((t + 1) % n_verts) as u8);
            idx.push(((t + 2) % n_verts) as u8);
        }
        let packed = pack_u8_local_ib(&idx);
        let unpacked = unpack_u8_local_ib(&packed, idx.len());
        assert_eq!(idx, unpacked, "R9 u8 local IB round-trip failed for N={n_verts}");
        let tc_uv = [((n_verts as f32) + 0.5) / 256.0, 127.5 / 256.0];
        let q1 = pack_tier1_vtx([0.5, 0.5, 0.5], [0.0, 1.0, 0.0], tc_uv);
        let (_, _, duv1) = unpack_tier1_vtx(q1);
        assert!((duv1[0] - tc_uv[0]).abs() < 1e-6 && (duv1[1] - tc_uv[1]).abs() < 1e-6);
    }

    // 3. Non-tautological Sibling-Group Monotonic SSE DAG cut across distinct chunk origins & child errors!
    let chunk_origins = [[0.0f32, 0.0, 0.0], [4.0f32, 0.0, 0.0]];
    let sib_a = GroupLodDesc48 {
        self_sphere: [3.0, 0.0, 50.0, 2.0],
        parent_sphere: [4.0, 0.0, 50.0, 4.0],
        self_err: 0.032,
        parent_err: 0.18,
        chunk_origin_idx: 0,
        child_range: 0,
    };
    let sib_b = GroupLodDesc48 { self_sphere: [5.0, 0.0, 50.0, 2.0], self_err: 0.048, chunk_origin_idx: 1, ..sib_a };
    let group_self_err = sib_a.self_err.max(sib_b.self_err);
    let shared_fine_world = [2.0f32 + 0.5 / 4096.0, 0.5 - 0.5 / 4096.0, 0.0];
    let shared_coarse_world = [2.0f32, 0.5 - 0.025, 0.0]; // 25 mm coarse simplified offset when asymmetric cut occurs!
    let local_a = v3_sub(shared_fine_world, chunk_origins[sib_a.chunk_origin_idx as usize]);
    let local_b = v3_sub(shared_fine_world, chunk_origins[sib_b.chunk_origin_idx as usize]);
    let qa = pack_tier0_vtx_scaled(local_a, [0.0, 0.0, 1.0], [0.5, 0.5], 4096.0);
    let qb = pack_tier0_vtx_scaled(local_b, [0.0, 0.0, 1.0], [0.5, 0.5], 4096.0);
    assert_ne!(qa.w0, qb.w0, "distinct chunk origins must produce distinct local encodings");
    // Translation-invariant seam parity check across half-step chunk boundary (0.244141 mm crack regression!)
    let (seam_la, _, _) = unpack_tier0_vtx_scaled(qa, 4096.0);
    let (seam_lb, _, _) = unpack_tier0_vtx_scaled(qb, 4096.0);
    let seam_wa = v3_add(seam_la, chunk_origins[0]);
    let seam_wb = v3_add(seam_lb, chunk_origins[1]);
    let boundary_crack_mm = v3_len(v3_sub(seam_wa, seam_wb)) * 1000.0;
    assert_eq!(boundary_crack_mm, 0.0, "chunk boundary half-step crack: {boundary_crack_mm} mm");

    // Negative control: ungrouped per-meshlet self_err causes A/B split at dist=42m -> 25 mm T-junction crack!
    let ungrouped_split_crack_mm = {
        let dist = 42.0f32;
        let cut_a = (sib_a.self_err / dist) * 1080.0 <= 1.0;
        let cut_b = (sib_b.self_err / dist) * 1080.0 <= 1.0;
        assert_ne!(cut_a, cut_b, "expected ungrouped asymmetric split at 42 m");
        v3_len(v3_sub(shared_fine_world, shared_coarse_world)) * 1000.0
    };
    assert!(ungrouped_split_crack_mm > 20.0);

    // Sibling-group monotonic cut shares group (group_self_err, parent_err) -> 0.000 mm crack across all distances!
    let mut max_crack_mm = 0.0f32;
    for dist_step in 1..60 {
        let dist = dist_step as f32 * 2.5;
        let cut_a = ((group_self_err / dist) * 1080.0) <= 1.0 && ((sib_a.parent_err / dist) * 1080.0) > 1.0;
        let cut_b = ((group_self_err / dist) * 1080.0) <= 1.0 && ((sib_b.parent_err / dist) * 1080.0) > 1.0;
        assert_eq!(cut_a, cut_b);
        if cut_a {
            let (la, _, _) = unpack_tier0_vtx_scaled(qa, 4096.0);
            let (lb, _, _) = unpack_tier0_vtx_scaled(qb, 4096.0);
            let wa = v3_add(la, chunk_origins[sib_a.chunk_origin_idx as usize]);
            let wb = v3_add(lb, chunk_origins[sib_b.chunk_origin_idx as usize]);
            max_crack_mm = max_crack_mm.max(v3_len(v3_sub(wa, wb)) * 1000.0);
        }
    }
    assert_eq!(max_crack_mm, 0.0);
    (max_oct_deg, max_uv_px, max_crack_mm)
}

/// One 64-triangle local index buffer. Validate every index before use. In particular, a
/// packed index of 64 must not silently alias vertex zero. Both representations share the
/// checked, byte-sized indices for the duration of one draw list.
fn r9_indices(words: &[u32], packed: bool) -> Option<[u8; 192]> {
    let expected = if packed { 48 } else { 192 };
    if words.len() != expected {
        return None;
    }
    let mut out = [0; 192];
    if packed {
        for (dst, word) in out.chunks_exact_mut(4).zip(words) {
            dst.copy_from_slice(&word.to_le_bytes());
        }
    } else {
        for (dst, &word) in out.iter_mut().zip(words) {
            *dst = u8::try_from(word).ok()?;
        }
    }
    out.iter().all(|&i| i < 64).then_some(out)
}

/// Ordered contributions from one vertex block. Never pre-sum this array: regrouping
/// binary32 adds changes the result across instance boundaries.
#[derive(Clone, Copy)]
struct MeshletTerms {
    values: [f32; 64],
    count: usize,
}

fn r9_terms(v: &[[f32; 6]; 64], indices: &[u8; 192], nz_min: f32) -> MeshletTerms {
    let mut result = MeshletTerms { values: [0.0; 64], count: 0 };
    for t in indices.chunks_exact(3) {
        let [a, b, c] = [v[t[0] as usize], v[t[1] as usize], v[t[2] as usize]];
        let nz = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if nz >= nz_min {
            result.values[result.count] = a[3] + b[4] + c[5];
            result.count += 1;
        }
    }
    result
}

fn r9_decode(v: &[QuantVtxTier0_12; 64]) -> [[f32; 6]; 64] {
    std::array::from_fn(|i| {
        let q = v[i];
        let px = (q.w0 as i16) as f32 / 4096.0;
        let py = ((q.w0 >> 16) as i16) as f32 / 4096.0;
        let pz = (q.w1 as i16) as f32 / 4096.0;
        let [nx, ny, nz] = unpack_oct20_fast((q.w1 >> 16) | ((q.w2 & 0xF) << 16));
        [px, py, pz, nx, ny, nz]
    })
}

/// This fixture reuses one immutable object-space vertex pool, index buffer and area
/// threshold within a draw list. Keep at most 32 blocks of its object-space results, cold
/// each round. A new source, skinning, transform-dependent test or index stream requires
/// a new list. Instance culling, every node's LOD test and all additions still run.
fn r9_reduce(bases: impl IntoIterator<Item = usize>, mut evaluate: impl FnMut(usize) -> MeshletTerms) -> (u64, f32) {
    const SLOTS: usize = 32;
    let mut blocks = [None; SLOTS];
    let mut tris = 0u64;
    let mut acc = 0.0f32;
    for base in bases {
        let slot = &mut blocks[(base / 64) % SLOTS];
        let terms = match slot {
            Some((key, terms)) if *key == base => terms,
            _ => &slot.insert((base, evaluate(base))).1,
        };
        tris += terms.count as u64;
        for &v in &terms.values[..terms.count] {
            acc += v;
        }
    }
    (tris, acc)
}

fn bench_r9_meshlet_dag_v2() -> KernelResult {
    let (max_oct_deg, max_uv_px, max_crack_mm) = verify_meshlet_dag_codec();
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x9009);

    const N_INSTANCES: usize = 64;
    const M_PER_INST: usize = 64;
    const TOTAL_MESHLETS: usize = N_INSTANCES * M_PER_INST;

    let mut inst_dist = [0.0f32; N_INSTANCES];
    for i in 0..N_INSTANCES {
        inst_dist[i] = 8.0 + 230.0 * det_sqrt_f32(rng.f32_01());
    }

    // One asset of 48 leaves in a 4 m cube, cooked once: levels of 48, 12, 3 and 1 meshlets. Every fourth instance
    // stands outside the view.
    let leaves: Vec<[f32; 4]> = (0..48)
        .map(|_| [rng.f32_range(-2.0, 2.0), rng.f32_range(-2.0, 2.0), rng.f32_range(-2.0, 2.0), rng.f32_range(0.4, 0.8)])
        .collect();
    let asset = cook_dag(&leaves, &[0.032, 0.128, 0.512]).expect("the asset keeps the cook rules");
    assert_eq!(asset.len(), M_PER_INST);
    let mut groups = Vec::with_capacity(TOTAL_MESHLETS);
    for (inst, &base_d) in inst_dist.iter().enumerate() {
        let cx = if (inst & 3) == 3 { base_d * 1.35 } else { 0.0 };
        let place = |s: [f32; 4]| [s[0] + cx, s[1], s[2] + base_d, s[3]];
        groups.extend(asset.iter().map(|g| GroupLodDesc48 {
            self_sphere: place(g.self_sphere),
            parent_sphere: place(g.parent_sphere),
            chunk_origin_idx: inst as u32,
            ..*g
        }));
    }
    const TAU: f32 = 1.2;
    const PROJ: f32 = 1080.0;
    const ZNEAR: f32 = 0.1;
    // Triangles whose area term is above this are kept, in both arms.
    const NZ_MIN: f32 = -1.0;
    // Both arms cull whole instances by the root sphere and then test every node.
    let in_view = |root: &GroupLodDesc48| {
        let s = root.self_sphere;
        s[0].abs() <= s[2].max(1.0) * 1.1 + s[3]
    };
    // Bytes that both arms read: the cut data of each tested node and the cull data of each drawn one.
    let node_bytes = |visited: u64, drawn: u64| visited * size_of::<GroupLodDesc48>() as u64 + drawn * size_of::<MeshletCullDesc32>() as u64;

    // Build shared 64-vertex / 64-triangle pulled meshlet asset + compressed u8 local IB (48 u32 words = 192 indices).
    let mut legacy_vtx = vec![[0.0f32; 6]; 2048];
    let mut tier0_vtx = vec![QuantVtxTier0_12::default(); 2048];
    for i in 0..2048 {
        let p = [rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.0)];
        let n = rng.unit_vec3();
        let uv = [rng.f32_01(), rng.f32_01()];
        legacy_vtx[i] = [p[0], p[1], p[2], n[0], n[1], n[2]];
        tier0_vtx[i] = pack_tier0_vtx(p, n, uv);
    }
    let mut raw_local_ib = Vec::with_capacity(64 * 3);
    let mut legacy_u32_ib = Vec::with_capacity(64 * 3);
    for t in 0..64u8 {
        raw_local_ib.push(t & 63);
        raw_local_ib.push((t + 1) & 63);
        raw_local_ib.push((t + 2) & 63);
        legacy_u32_ib.push(u32::from(t & 63));
        legacy_u32_ib.push(u32::from((t + 1) & 63));
        legacy_u32_ib.push(u32::from((t + 2) & 63));
    }
    let packed_u8_ib = pack_u8_local_ib(&raw_local_ib);
    // Both arms pay for the same cut, validation, cold cache and ordered reduction. Byte
    // counts remain logical per-draw payloads at that cut, not host reads or measured DRAM.
    let cut = |drawn: &mut Vec<u32>| {
        let mut visited = 0u64;
        drawn.clear();
        for (inst, nodes) in groups.chunks_exact(M_PER_INST).enumerate() {
            if !in_view(&nodes[M_PER_INST - 1]) {
                continue;
            }
            visited += nodes.len() as u64;
            for (m, g) in nodes.iter().enumerate() {
                if dag_draws(g, [0.0; 3], PROJ, TAU, ZNEAR) {
                    let gi = inst * M_PER_INST + m;
                    drawn.push(gi as u32);
                }
            }
        }
        node_bytes(visited, drawn.len() as u64)
    };
    let vertex_base = |&gi: &u32| (gi as usize * 31) & 1920;
    let mut base_tris = 0u64;
    let mut base_drawn = Vec::with_capacity(TOTAL_MESHLETS);
    let mut base_bw_bytes = 0u64;
    let mut run_base = || -> u64 {
        let bytes = cut(&mut base_drawn);
        let indices = r9_indices(&legacy_u32_ib, false).expect("valid float meshlet indices");
        let (tris, acc) = r9_reduce(base_drawn.iter().map(vertex_base), |base| {
            r9_terms(legacy_vtx[base..base + 64].try_into().unwrap(), &indices, NZ_MIN)
        });
        base_tris = tris;
        base_bw_bytes = bytes + base_drawn.len() as u64 * (64 * 24 + 64 * 12);
        acc.to_bits() as u64 ^ tris
    };

    let mut opt_tris = 0u64;
    let mut opt_drawn = Vec::with_capacity(TOTAL_MESHLETS);
    let mut opt_bw_bytes = 0u64;
    let mut run_opt = || -> u64 {
        let bytes = cut(&mut opt_drawn);
        let indices = r9_indices(&packed_u8_ib, true).expect("valid packed meshlet indices");
        let (tris, acc) = r9_reduce(opt_drawn.iter().map(vertex_base), |base| {
            let vertices = r9_decode(tier0_vtx[base..base + 64].try_into().unwrap());
            r9_terms(&vertices, &indices, NZ_MIN)
        });
        opt_tris = tris;
        opt_bw_bytes = bytes + opt_drawn.len() as u64 * (64 * size_of::<QuantVtxTier0_12>() as u64 + 64 * 3);
        acc.to_bits() as u64 ^ tris
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);
    // The public digest covers the cut and count. Also check both ordered sums
    // (XOR triangle count) from the original uncached loops.
    #[cfg(test)]
    assert_eq!((run_base(), run_opt()), (0xc41b_d6dd, 0xc41b_99e9));
    assert_eq!(base_drawn, opt_drawn, "R9 both arms draw the same meshlets");
    let mut drawn = vec![false; TOTAL_MESHLETS];
    for &gi in &opt_drawn {
        drawn[gi as usize] = true;
    }
    let mut miscovered_leaves = 0usize;
    for (nodes, drawn) in groups.chunks_exact(M_PER_INST).zip(drawn.chunks_exact(M_PER_INST)) {
        let want = u32::from(in_view(&nodes[M_PER_INST - 1]));
        // `asset` has the child ranges relative to its own first node.
        miscovered_leaves += dag_leaf_cover(&asset, drawn).iter().filter(|&&n| n != want).count();
    }
    assert_eq!(miscovered_leaves, 0, "R9: a leaf of a visible instance is not covered exactly once");

    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let tri_cut = (1.0 - opt_tris as f64 / base_tris as f64) * 100.0;
    let bw_cut = (1.0 - opt_bw_bytes as f64 / base_bw_bytes as f64) * 100.0;
    let inv_ok = max_oct_deg <= 0.22 && max_uv_px <= 0.13 && max_crack_mm == 0.0 && miscovered_leaves == 0 && !opt_drawn.is_empty();

    let digest = digest_r9(&opt_drawn, opt_tris, [max_oct_deg, max_uv_px]);

    KernelResult {
        id: "R9",
        name: "meshlet_dag_v2",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_tris as u64,
        v2_work: opt_tris as u64,
        baseline_bytes: base_bw_bytes as u64,
        v2_bytes: opt_bw_bytes as u64,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: tri_cut,
        mem_reduction_pct: bw_cut,
        parity_note: format!(
            "oct20={max_oct_deg:.3}deg<=0.22, uv14={max_uv_px:.3}px<=0.13, cracks={max_crack_mm:.3}mm, {} meshlets, tris {base_tris}->{opt_tris}, logical draw bytes -{bw_cut:.1}% with 32 cold cache slots per arm",
            opt_drawn.len()
        ),
        digest,
        invariant_ok: inv_ok,
    }
}

// ===========================================================================
// R10: terrain_clipmap_v2_impostor — Fixed-Stack CDLOD + Virtual Splat + 16-Tree BI4 + Impostors
// ===========================================================================

#[inline]
fn bi4_height(x: f32, z: f32) -> f32 {
    det_sin_f32(x * 0.035) * 14.0 + det_cos_f32(z * 0.028) * 11.0 + 0.82 * det_sin_f32((x + z) * 0.015) * 20.0
}

/// Same reduction and polynomial as det_sin_cos_f32, selecting a single component.
/// A finite angle below 2^23 has a quadrant index that fits i32. Select the sign with
/// its low bits instead of a four-way branch on every tree.
#[inline(always)]
fn bi4_wave(x: f32, cosine: bool) -> f32 {
    debug_assert!(x.abs() < 8_388_608.0);
    let xd = x as f64;
    let turns = xd * INV_FRAC_PI_2;
    let q = (turns + 0.5f64.copysign(turns)) as i32;
    let qf = q as f64;
    let r = (xd - qf * PI_2_HI) - qf * PI_2_LO;
    let (s, c) = trig_pair(r);
    let quadrant = q + i32::from(cosine);
    let value = if quadrant & 1 == 0 { s } else { c };
    canon_zero_f32(if quadrant & 2 == 0 { value } else { -value } as f32)
}

/// Evaluate all 16 X terms together, then the Z and diagonal terms. This bound covers every TreeClusterExact40 world
/// coordinate and keeps all three reduced angles below 2^23. A legacy plant outside
/// the bound gets the full range reducer, including non-finite handling.
fn bi4_heights(xz: [[f32; 2]; 16]) -> [f32; 16] {
    if !xz.iter().all(|[x, z]| x.abs() <= 65_536.0 && z.abs() <= 65_536.0) {
        return xz.map(|[x, z]| bi4_height(x, z) * 1e-3);
    }
    let mut heights = [0.0f32; 16];
    let xwaves = xz.map(|[x, _]| bi4_wave(x * 0.035, false));
    let zwaves = xz.map(|[_, z]| bi4_wave(z * 0.028, true));
    let xzwaves = xz.map(|[x, z]| bi4_wave((x + z) * 0.015, false));
    for i in 0..16 {
        heights[i] = (xwaves[i] * 14.0 + zwaves[i] * 11.0 + 0.82 * xzwaves[i] * 20.0) * 1e-3;
    }
    heights
}

/// A full cluster uses all 16 lanes. An arbitrary occupancy mask always goes through
/// the canonical P9 slot decoder and skips every dead tree.
fn accumulate_cluster(cluster: &TreeClusterExact40, acc: &mut f32) -> u64 {
    if cluster.alive_mask == u16::MAX {
        let heights = bi4_heights(std::array::from_fn(|slot| {
            let (x, z, _, _) = cluster.unpack_slot_q8(slot).unwrap();
            [x as f32 / 256.0 - 640.0, z as f32 / 256.0 - 640.0]
        }));
        for h in heights {
            *acc += h;
        }
        return 16;
    }
    let mut trees = 0;
    for slot in 0..16 {
        if let Some((x, z, _, _)) = cluster.unpack_slot_q8(slot) {
            *acc += bi4_height(x as f32 / 256.0 - 640.0, z as f32 / 256.0 - 640.0) * 1e-3;
            trees += 1;
        }
    }
    trees
}

#[inline]
fn oct_barycentric_lookup(view_dir: [f32; 3], grid_n: usize) -> ([usize; 3], [f32; 3]) {
    let o = oct_encode_f32(view_dir);
    let u = (o[0] * 0.5 + 0.5).clamp(0.0, 0.99999) * (grid_n - 1) as f32;
    let v = (o[1] * 0.5 + 0.5).clamp(0.0, 0.99999) * (grid_n - 1) as f32;
    let ix = u as usize;
    let iy = v as usize;
    let fx = u - ix as f32;
    let fy = v - iy as f32;
    let i00 = iy * grid_n + ix;
    let i10 = iy * grid_n + (ix + 1).min(grid_n - 1);
    let i01 = (iy + 1).min(grid_n - 1) * grid_n + ix;
    let i11 = (iy + 1).min(grid_n - 1) * grid_n + (ix + 1).min(grid_n - 1);
    if fx + fy <= 1.0 {
        ([i00, i10, i01], [1.0 - fx - fy, fx, fy])
    } else {
        ([i11, i01, i10], [fx + fy - 1.0, 1.0 - fx, 1.0 - fy])
    }
}

/// Terrain fixture: 64 x 64 patches of 16 m around the origin, seven levels, 16 x 16 squares a node.
const TERRAIN_PATCHES: usize = 64;
const TERRAIN_NODES: usize = 512;
/// Range of a level in sides of its nodes, and the share of it that morphs. Borders stay whole while
/// `near >= 2 * sqrt(2) / (1 - 2 * morph)`, as in M6.
const TERRAIN_NEAR: f32 = 4.75;
const TERRAIN_MORPH: f32 = 0.2;

#[inline]
fn hm_encode(y: f32) -> u16 {
    det_round_f32((y + 512.0) * 64.0).clamp(0.0, 65535.0) as u16
}

#[inline]
fn hm_decode(u: u16) -> f32 {
    f32::from(u) / 64.0 - 512.0
}

/// Decoded height at the 1 m lattice, as `height_at` in the shader reads it.
#[inline]
fn terrain_height(x: i32, z: i32) -> f32 {
    hm_decode(hm_encode(bi4_height(x as f32, z as f32)))
}

#[inline]
fn terrain_range(near: f32, level: u8) -> f32 {
    near * 16.0 * (1u32 << level) as f32
}

/// Morph of a vertex towards the next level. It depends on the level and the place only, so two nodes of one
/// level agree on a shared vertex.
#[inline]
fn terrain_morph(near: f32, level: u8, x: i32, z: i32, eye: [f32; 2]) -> f32 {
    let end = terrain_range(near, level);
    let start = end * (1.0 - TERRAIN_MORPH);
    let (dx, dz) = (x as f32 - eye[0], z as f32 - eye[1]);
    (((dx * dx + dz * dz).sqrt() - start) / (end - start)).clamp(0.0, 1.0)
}

/// Bit of `edge_corner_lock` that holds for vertex `(gx, gz)` of a node, 0 inside it. A corner vertex obeys its
/// corner bit alone, because two of the four nodes that share it do not share the edge.
#[inline]
fn terrain_touch_mask(gx: i32, gz: i32) -> u8 {
    let (n, s, e, w) = (gz == 0, gz == 16, gx == 16, gx == 0);
    let edge = (n || s) != (e || w);
    [n && edge, s && edge, e && edge, w && edge, n && e, n && w, s && e, s && w].iter().enumerate().fold(0, |m, (bit, &on)| m | (u8::from(on) << bit))
}

/// Height that `vs_terrain_cdlod` gives vertex `(gx, gz)` of a node.
fn terrain_vertex_height(near: f32, node: &TerrainNodeDesc16, gx: i32, gz: i32, eye: [f32; 2]) -> f32 {
    let level = (node.lod_lock_morph & 15) as u8;
    let step = 1i32 << level;
    let (x, z) = (i32::from(node.origin_patch_xz[0]) * 16 + gx * step, i32::from(node.origin_patch_xz[1]) * 16 + gz * step);
    let lock = (node.lod_lock_morph >> 4) as u8;
    let morph = if lock & terrain_touch_mask(gx, gz) != 0 { 0.0 } else { terrain_morph(near, level, x, z, eye) };
    let (ox, oz) = ((gx & 1) * step, (gz & 1) * step);
    let h_fine = terrain_height(x, z);
    let h_coarse = 0.5 * (terrain_height(x - ox, z - oz) + terrain_height(x + ox, z + oz));
    h_fine * (1.0 - morph) + h_coarse * morph
}

/// Lowest and highest height and the steepness of every node, level 0 first, row by row.
struct TerrainBounds(Vec<Vec<(f32, f32, bool)>>);

impl TerrainBounds {
    fn new() -> Self {
        let side = TERRAIN_PATCHES as i32 * 16 + 1;
        let heights: Vec<f32> = (0..side * side).map(|i| terrain_height(i % side - 512, i / side - 512)).collect();
        let h = |x: usize, z: usize| heights[z * side as usize + x];
        let patch = |i: usize| {
            let (px, pz) = (i % TERRAIN_PATCHES * 16, i / TERRAIN_PATCHES * 16);
            let mut b = (f32::MAX, f32::MIN, false);
            for z in pz..=pz + 16 {
                for x in px..=px + 16 {
                    b = (b.0.min(h(x, z)), b.1.max(h(x, z)), b.2);
                    if x < px + 16 && z < pz + 16 {
                        let (gx, gz) = (h(x + 1, z) - h(x, z), h(x, z + 1) - h(x, z));
                        b.2 |= 1.0 < CLIFF_NY * CLIFF_NY * (1.0 + gx * gx + gz * gz);
                    }
                }
            }
            b
        };
        let mut levels = vec![(0..TERRAIN_PATCHES * TERRAIN_PATCHES).map(patch).collect::<Vec<_>>()];
        let mut n = TERRAIN_PATCHES;
        while n > 1 {
            let fine = levels.last().expect("not empty");
            let merge = |i: usize| {
                let at = i / (n / 2) * 2 * n + i % (n / 2) * 2;
                [at, at + 1, at + n, at + n + 1].iter().map(|&k| fine[k]).fold((f32::MAX, f32::MIN, false), |a, b| (a.0.min(b.0), a.1.max(b.1), a.2 || b.2))
            };
            levels.push((0..(n / 2) * (n / 2)).map(merge).collect());
            n /= 2;
        }
        Self(levels)
    }

    fn node(&self, gx: u16, gz: u16, level: u8) -> (f32, f32, bool) {
        self.0[level as usize][(gz as usize >> level) * (TERRAIN_PATCHES >> level) + (gx as usize >> level)]
    }
}

/// CDLOD nodes of one view. A node splits when the next finer level's range reaches it. When 512 nodes would not
/// hold the four children and everything still waiting, the node is drawn as it is, which fills its area but may
/// leave gaps at its border. `cutouts` are lattice rects `[x0, z0, x1, z1]`. Returns `(nodes, nodes drawn coarser
/// than asked, nodes that found no room)`.
fn select_terrain(near: f32, eye: [f32; 2], cutouts: &[[i32; 4]], bounds: &TerrainBounds, out: &mut [TerrainNodeDesc16; TERRAIN_NODES]) -> (usize, usize, usize) {
    let mut stack = [(0u16, 0u16, 6u8); 32];
    let (mut waiting, mut n, mut coarse, mut dropped) = (1usize, 0usize, 0usize, 0usize);
    let mut level_of = [[0u8; TERRAIN_PATCHES]; TERRAIN_PATCHES];
    while waiting > 0 {
        waiting -= 1;
        let (gx, gz, level) = stack[waiting];
        let size = 1u16 << level;
        let away = |g: u16, eye: f32| {
            let lo = f32::from(g) * 16.0 - 512.0;
            (lo - eye).max(eye - (lo + f32::from(size) * 16.0)).max(0.0)
        };
        let (dx, dz) = (away(gx, eye[0]), away(gz, eye[1]));
        let reached = level > 0 && det_sqrt_f32(dx * dx + dz * dz) < terrain_range(near, level - 1);
        if reached && n + waiting + 3 < TERRAIN_NODES {
            let half = size / 2;
            for (x, z) in [(half, half), (0, half), (half, 0), (0, 0)] {
                stack[waiting] = (gx + x, gz + z, level - 1);
                waiting += 1;
            }
            continue;
        }
        coarse += usize::from(reached);
        if n == TERRAIN_NODES {
            dropped += 1;
            continue;
        }
        let (lo, hi, steep) = bounds.node(gx, gz, level);
        let side = 16i32 << level;
        let (x0, z0) = (i32::from(gx) * 16 - 512, i32::from(gz) * 16 - 512);
        // Squared distance and the morph are monotone. The two farthest endpoints
        // give the farthest corner, including when the camera is inside the patch.
        let far = |start: i32, eye: f32| {
            if (start as f32 - eye).abs() > ((start + side) as f32 - eye).abs() { start } else { start + side }
        };
        let morph = terrain_morph(near, level, far(x0, eye[0]), far(z0, eye[1]), eye);
        let cutout = cutouts.iter().position(|c| c[0] <= x0 + side && c[2] >= x0 && c[1] <= z0 + side && c[3] >= z0);
        out[n] = TerrainNodeDesc16 {
            origin_patch_xz: [gx as i16 - 32, gz as i16 - 32],
            min_y_q4: det_floor_i32(lo * 16.0) as i16,
            max_y_q4: det_ceil_i32(hi * 16.0) as i16,
            lod_lock_morph: u32::from(level) | (u32::from(steep) << 12) | ((det_ceil_i32(morph * 127.0) as u32) << 13) | ((n as u32 & 0xFF) << 20),
            cutout_page_idx: cutout.map_or(0, |c| c as u32 + 1) | (u32::from(gz >> 3) * 8 + u32::from(gx >> 3)) << 16,
        };
        for row in &mut level_of[gz as usize..(gz + size) as usize] {
            row[gx as usize..(gx + size) as usize].fill(level);
        }
        n += 1;
    }
    // Edge locks. A cutout locks the edges and corners it touches, on every node that shares them, if all of those
    // nodes have only neighbours of their own level. Elsewhere the lock stays 0 and the edge morphs.
    let level_at = |x: i32, z: i32| {
        let inside = (0..TERRAIN_PATCHES as i32).contains(&x) && (0..TERRAIN_PATCHES as i32).contains(&z);
        inside.then(|| level_of[z as usize][x as usize])
    };
    let even_ring = |px: i32, pz: i32| {
        let Some(level) = level_at(px, pz) else { return true };
        let size = 1i32 << level;
        let (x0, z0) = (px & !(size - 1), pz & !(size - 1));
        (-1..=size).all(|k| [(x0 + k, z0 - 1), (x0 + k, z0 + size), (x0 - 1, z0 + k), (x0 + size, z0 + k)].iter().all(|&(x, z)| level_at(x, z).is_none_or(|l| l == level)))
    };
    for node in &mut out[..n] {
        if node.cutout_page_idx & 0xFFFF == 0 {
            continue;
        }
        let size = 1i32 << (node.lod_lock_morph & 15);
        let (gx, gz) = (i32::from(node.origin_patch_xz[0]) + 32, i32::from(node.origin_patch_xz[1]) + 32);
        let (x0, z0) = (gx * 16 - 512, gz * 16 - 512);
        let (x1, z1) = (x0 + size * 16, z0 + size * 16);
        let (n_z, s_z, e_x, w_x) = (gz - 1, gz + size, gx + size, gx - 1);
        // Each edge or corner as a rect, with one patch of every other node that shares it.
        let parts: [([i32; 4], [(i32, i32); 3]); 8] = [
            ([x0, z0, x1, z0], [(gx, n_z); 3]),
            ([x0, z1, x1, z1], [(gx, s_z); 3]),
            ([x1, z0, x1, z1], [(e_x, gz); 3]),
            ([x0, z0, x0, z1], [(w_x, gz); 3]),
            ([x1, z0, x1, z0], [(gx, n_z), (e_x, gz), (e_x, n_z)]),
            ([x0, z0, x0, z0], [(gx, n_z), (w_x, gz), (w_x, n_z)]),
            ([x1, z1, x1, z1], [(gx, s_z), (e_x, gz), (e_x, s_z)]),
            ([x0, z1, x0, z1], [(gx, s_z), (w_x, gz), (w_x, s_z)]),
        ];
        for (bit, (r, shared)) in parts.iter().enumerate() {
            let touched = cutouts.iter().any(|c| c[0] <= r[2] && c[2] >= r[0] && c[1] <= r[3] && c[3] >= r[1]);
            if touched && even_ring(gx, gz) && shared.iter().all(|&(x, z)| even_ring(x, z)) {
                node.lod_lock_morph |= 1 << (4 + bit);
            }
        }
    }
    (n, coarse, dropped)
}

/// Largest gap in mm between two nodes along the borders they share, and for each cutout the largest one between
/// its collar, which has the fine heights, and the node edges it crosses. A cutout beside a change of level gets no
/// lock, so there the collar may stand apart.
fn terrain_gaps_mm(near: f32, nodes: &[TerrainNodeDesc16], eye: [f32; 2], cutouts: &[[i32; 4]]) -> (f32, Vec<f32>) {
    let place = |n: &TerrainNodeDesc16| {
        let step = 1i32 << (n.lod_lock_morph & 15);
        (i32::from(n.origin_patch_xz[0]) * 16, i32::from(n.origin_patch_xz[1]) * 16, step)
    };
    let mut owner = vec![usize::MAX; TERRAIN_PATCHES * TERRAIN_PATCHES];
    for (i, n) in nodes.iter().enumerate() {
        let (x, z, step) = place(n);
        for p in 0..(step * step) {
            owner[(((z >> 4) + 32 + p / step) * TERRAIN_PATCHES as i32 + (x >> 4) + 32 + p % step) as usize] = i;
        }
    }
    // Surface of a node on its border: its own vertex, or the line between the two next to the point.
    let border = |n: &TerrainNodeDesc16, x: i32, z: i32| {
        let (x0, z0, step) = place(n);
        let (fx, fz) = (x - x0, z - z0);
        let (ax, az) = (fx / step, fz / step);
        let rest = (fx % step).max(fz % step);
        let a = terrain_vertex_height(near, n, ax, az, eye);
        if rest == 0 {
            return a;
        }
        let b = terrain_vertex_height(near, n, ax + i32::from(fx % step != 0), az + i32::from(fz % step != 0), eye);
        a + (b - a) * (rest as f32 / step as f32)
    };
    let (mut gap, mut collar) = (0.0f32, vec![0.0f32; cutouts.len()]);
    for n in nodes {
        let (x0, z0, step) = place(n);
        for k in 0..=16 {
            for (gx, gz) in [(k, 0), (k, 16), (0, k), (16, k)] {
                let (x, z) = (x0 + gx * step, z0 + gz * step);
                let own = terrain_vertex_height(near, n, gx, gz, eye);
                for (px, pz) in [(x, z), (x - 1, z), (x, z - 1), (x - 1, z - 1)] {
                    if (-512..512).contains(&px) && (-512..512).contains(&pz) {
                        let other = owner[(((pz >> 4) + 32) * TERRAIN_PATCHES as i32 + (px >> 4) + 32) as usize];
                        gap = gap.max((own - border(&nodes[other], x, z)).abs() * 1000.0);
                    }
                }
                for (c, out) in cutouts.iter().zip(&mut collar) {
                    if (c[0]..=c[2]).contains(&x) && (c[1]..=c[3]).contains(&z) {
                        *out = out.max((own - terrain_height(x, z)).abs() * 1000.0);
                    }
                }
            }
        }
    }
    (gap, collar)
}

/// Below this `n.y` a texel blends into the cliff projections.
const CLIFF_NY: f32 = 0.85;
/// A projection whose axis component is below this is not sampled.
const CLIFF_CUT: f32 = 0.55;

/// Weights of the XY, ZY and top-down XZ projections for a unit normal. The largest component of a unit vector is
/// at least 0.577, so the sum is never 0.
#[inline]
fn cliff_weights(n: [f32; 3]) -> [f32; 3] {
    let w = [n[2], n[0], n[1]].map(|c| (c.abs() - CLIFF_CUT).max(0.0));
    let sum = w[0] + w[1] + w[2];
    w.map(|v| v / sum)
}

/// Encodes up to 16 trees `(x_q8, z_q8, yaw_u2, scale_u2)` as P9 does. `None` when they do not fit one cluster.
fn pack_tree_cluster(trees: &[(u32, u32, u8, u8)], species_id: u8, tint_seed: u8) -> Option<TreeClusterExact40> {
    let anchor_x_q2 = trees.iter().map(|t| t.0).min()? >> 6;
    let anchor_z_q2 = trees.iter().map(|t| t.1).min()? >> 6;
    let (ax_q8, az_q8) = (anchor_x_q2 << 6, anchor_z_q2 << 6);
    if trees.len() > 16 || anchor_x_q2.max(anchor_z_q2) > 0xFFFF || trees.iter().any(|t| t.0 - ax_q8 > 4064 || t.1 - az_q8 > 4064) {
        return None;
    }
    let mut cluster = TreeClusterExact40 {
        anchor_x_q2: anchor_x_q2 as u16,
        anchor_z_q2: anchor_z_q2 as u16,
        alive_mask: 0,
        species_id,
        tint_seed,
        slots: [0u16; 16],
    };
    for (slot_i, &(x_q8, z_q8, yaw_u2, scale_u2)) in trees.iter().enumerate() {
        let dx_u6 = (((x_q8 - ax_q8) + 32) >> 6).min(63) as u8;
        let dz_u6 = (((z_q8 - az_q8) + 32) >> 6).min(63) as u8;
        cluster.slots[slot_i] = TreeClusterExact40::pack_slot(dx_u6, dz_u6, yaw_u2, scale_u2);
        cluster.alive_mask |= 1u16 << slot_i;
    }
    Some(cluster)
}

/// Tree budget of a Mobile-Low zone: 9 pages for clusters and 8 B overflow records.
#[cfg(test)]
const ML_TREE_BYTES: usize = 135_168;

/// Cook gate of a Mobile-Low zone. `clusters` holds `(trees, distance)`; clusters under 16 trees are sparse. A zone
/// over the budget turns sparse clusters into canopy cards, farthest first. Returns the clusters that stay.
#[cfg(test)]
fn fit_ml_tree_zone(zone: &str, clusters: &[(u32, f32)], overflow_trees: usize) -> Result<Vec<usize>, String> {
    let bytes = |n: usize| 40 * n + 8 * overflow_trees;
    let mut sparse: Vec<usize> = (0..clusters.len()).filter(|&i| clusters[i].0 < 16).collect();
    sparse.sort_by(|&a, &b| clusters[a].1.total_cmp(&clusters[b].1).then(a.cmp(&b)));
    let mut keep = vec![true; clusters.len()];
    let mut left = clusters.len();
    while bytes(left) > ML_TREE_BYTES {
        let Some(farthest) = sparse.pop() else {
            return Err(format!("zone {zone}: {} B of trees, the limit is {ML_TREE_BYTES} B", bytes(left)));
        };
        keep[farthest] = false;
        left -= 1;
    }
    Ok((0..clusters.len()).filter(|&i| keep[i]).collect())
}

/// Returns the largest stretch of a sampled cliff projection and of the strongest one, the trunk snap error in mm,
/// the barycentric sum error, the motion vector error in pixels and the bytes of 3,125 full tree clusters.
fn verify_terrain_and_impostor_invariants() -> (f32, f32, f32, f32, f32, usize) {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xA0A0);

    // 1. Cliff projections: stretch 1 / |n_k| over every azimuth and slope up to 89 deg
    let mut max_sampled = 1.0f32;
    let mut max_dominant = 1.0f32;
    for azimuth in (0..360).step_by(5) {
        let (sa, ca) = det_sin_cos_f32(det_to_radians(azimuth as f32));
        let mut slope = det_to_degrees(det_acos_f32(CLIFF_NY));
        while slope <= 89.0 {
            let (s, ny) = det_sin_cos_f32(det_to_radians(slope));
            let n = [s * ca, ny, s * sa];
            let w = cliff_weights(n);
            assert!((w[0] + w[1] + w[2] - 1.0).abs() <= 1e-6);
            for (weight, axis) in w.iter().zip([n[2], n[0], n[1]]) {
                if *weight > 0.0 {
                    max_sampled = max_sampled.max(1.0 / axis.abs());
                }
            }
            max_dominant = max_dominant.max(1.0 / n[0].abs().max(n[1].abs()).max(n[2].abs()));
            slope += 1.0;
        }
    }
    assert!(max_sampled <= 1.82 && max_dominant <= 1.74, "R10 cliff stretch {max_sampled:.4} / {max_dominant:.4}");

    // 2. Real quantized u16 discrete heightmap (256x256 @ 2m spacing, 1/64 m vertical step):
    // prove 1-tap textureLoad floats > 1,000 mm on 40 deg slopes while W13 3-tap barycentric snap <= 20 mm!
    const HM_N: usize = 256;
    const HM_STEP: f32 = 2.0;
    let mut heightmap = vec![0u16; HM_N * HM_N];
    for gz in 0..HM_N {
        let wz = gz as f32 * HM_STEP - 256.0;
        for gx in 0..HM_N {
            let wx = gx as f32 * HM_STEP - 256.0;
            heightmap[gz * HM_N + gx] = hm_encode(bi4_height(wx, wz) + 0.839 * wx);
        }
    }

    let mut max_1tap_float_mm = 0.0f32;
    let mut max_trunk_float_mm = 0.0f32;
    for _ in 0..1_000 {
        let wx = rng.f32_range(-200.0, 200.0);
        let wz = rng.f32_range(-200.0, 200.0);
        let true_ground_y = bi4_height(wx, wz) + 0.839 * wx;
        let gx_f = ((wx + 256.0) / HM_STEP).clamp(0.0, (HM_N - 2) as f32);
        let gz_f = ((wz + 256.0) / HM_STEP).clamp(0.0, (HM_N - 2) as f32);
        let ix = det_floor_i32(gx_f) as usize;
        let iz = det_floor_i32(gz_f) as usize;
        let fx = gx_f - ix as f32;
        let fz = gz_f - iz as f32;
        let h00 = hm_decode(heightmap[iz * HM_N + ix]);
        let h10 = hm_decode(heightmap[iz * HM_N + ix + 1]);
        let h01 = hm_decode(heightmap[(iz + 1) * HM_N + ix]);
        let h11 = hm_decode(heightmap[(iz + 1) * HM_N + ix + 1]);
        max_1tap_float_mm = max_1tap_float_mm.max((h00 - true_ground_y).abs() * 1000.0);
        // W13 diagonal triangle barycentric snap matching clipmap grid split
        let snap_y = if fx >= fz {
            (1.0 - fx) * h00 + (fx - fz) * h10 + fz * h11
        } else {
            (1.0 - fz) * h00 + fx * h11 + (fz - fx) * h01
        };
        max_trunk_float_mm = max_trunk_float_mm.max((snap_y - true_ground_y).abs() * 1000.0);
    }
    assert!(
        max_1tap_float_mm > 1_000.0,
        "expected legacy 1-tap float >1,000 mm on steep slopes, got {max_1tap_float_mm:.1} mm"
    );
    assert!(
        max_trunk_float_mm <= 20.0,
        "3-tap W13 barycentric trunk float {max_trunk_float_mm:.2} mm > 20.0 mm"
    );

    // 3. TreeClusterExact40 (40 B / 16 trees at full fill = 125,000 B vs 800,000 B = -84.38%, <= 12.5 cm on each axis)
    let mut alive_bits_ok = 0usize;
    for c in 0..3_125u32 {
        let corner = [rng.next_u32() % 327_680, rng.next_u32() % 327_680];
        let trees: [(u32, u32, u8, u8); 16] = std::array::from_fn(|_| {
            let v = rng.next_u32();
            (corner[0] + v % 4_000, corner[1] + (v >> 12) % 4_000, (v >> 24) as u8 & 3, (v >> 26) as u8 & 3)
        });
        let mut cl = pack_tree_cluster(&trees, c as u8, (c >> 8) as u8).expect("the trees fit one cluster");
        let killed = (c & 15) as usize;
        cl.kill_slot(killed);
        assert_eq!((cl.species_id, cl.tint_seed), (c as u8, (c >> 8) as u8));
        for (t, tree) in trees.iter().enumerate() {
            let Some((x, z, yaw, scale)) = cl.unpack_slot_q8(t) else {
                assert_eq!(t, killed);
                continue;
            };
            alive_bits_ok += 1;
            assert!(x.abs_diff(tree.0) <= 32 && z.abs_diff(tree.1) <= 32 && (yaw, scale) == (tree.2, tree.3), "tree {t} of cluster {c}");
        }
    }
    assert_eq!(alive_bits_ok, 3_125 * 15);

    // 4. O(1) octahedral barycentric weights sum == 1.0 +/- 1e-6
    let mut max_bary_err = 0.0f32;
    for _ in 0..10_000 {
        let v = rng.unit_vec3();
        let (_, w) = oct_barycentric_lookup(v, 16);
        assert!(w[0] >= -1e-6 && w[1] >= -1e-6 && w[2] >= -1e-6);
        max_bary_err = max_bary_err.max((w[0] + w[1] + w[2] - 1.0).abs());
    }
    assert!(max_bary_err <= 1e-6);

    // 5. Parallax-displaced TSR MV error <= 0.05 px
    let mut max_mv_err_px = 0.0f32;
    let focal_px = 900.0f32;
    for _ in 0..2_000 {
        let z = rng.f32_range(40.0, 200.0);
        let depth_off = rng.f32_range(-1.5, 1.5);
        let vx = rng.f32_range(-0.3, 0.3);
        let exact_x_prev = vx / (z + depth_off) * focal_px;
        let exact_mv = -exact_x_prev;
        let q_depth = (det_round_f32((depth_off + 2.0) / 4.0 * 255.0) / 255.0) * 4.0 - 2.0;
        let est_mv = -vx / (z + q_depth) * focal_px;
        max_mv_err_px = max_mv_err_px.max((exact_mv - est_mv).abs());
    }
    assert!(max_mv_err_px <= 0.05, "R10 parallax MV err {max_mv_err_px:.4} > 0.05 px");

    let cluster_bytes = 3_125 * size_of::<TreeClusterExact40>();
    (max_sampled, max_dominant, max_trunk_float_mm, max_bary_err, max_mv_err_px, cluster_bytes)
}

/// Compact only surviving crowd members, then evaluate independent lanes in batches of
/// eight. Always consume the values in input order, including a final partial batch.
fn r10_crowd<const IMPOSTOR: bool>(positions: &[[f32; 2]], acc: &mut f32) -> usize {
    let sample = |[cx, cz]: [f32; 2]| {
        if IMPOSTOR {
            // The cull requires 0 < cz < 350 and |cx| < 0.9 cz. On this positive-Z
            // octahedron face neither coordinate can touch the UV clamp.
            let x = cx / cz;
            let inv = 1.0 / (x.abs() + 0.2 + 1.0);
            let uv = |v: f32| (v * inv * 0.5 + 0.5) * 15.0;
            let (u, v) = (uv(x), uv(0.2));
            let (fx, fy) = (u - u as u32 as f32, v - v as u32 as f32);
            if fx + fy <= 1.0 { 1.0 - fx - fy } else { fx + fy - 1.0 }
        } else {
            1.0 / cz
        }
    };
    let mut block = [[0.0; 2]; 8];
    let (mut n, mut visible) = (0, 0);
    for &[cx, cz] in positions {
        block[n] = [cx, cz];
        n += usize::from(cx.abs() < cz * 0.9 && cz < 350.0);
        if n == 8 {
            for v in block.map(sample) {
                *acc += v;
            }
            visible += n;
            n = 0;
        }
    }
    for &p in &block[..n] {
        *acc += sample(p);
    }
    visible + n
}

fn bench_r10_terrain_clipmap_v2_impostor() -> KernelResult {
    bench_r10_fixture::<false>()
}

/// The published pair keeps M6's cheaper reciprocal-distance crowd. Tests additionally
/// give the plant arm the exact same impostor work to isolate the cost of cluster decode.
fn bench_r10_fixture<const MATCH_CROWD: bool>() -> KernelResult {
    let (stretch, dominant, float_mm, bary_err, mv_err, cluster_bytes) = verify_terrain_and_impostor_invariants();
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xA1A1);

    const N_TREES: usize = 50_000;
    const N_CLUSTERS: usize = N_TREES / 16;
    const N_CROWD: usize = 6_024;

    let mut raw_clusters = Vec::with_capacity(N_CLUSTERS);
    for _ in 0..N_CLUSTERS {
        let ax = rng.f32_range(-580.0, 580.0);
        let az = rng.f32_range(-580.0, 580.0);
        let mut offs = [[0.0f32; 2]; 16];
        for k in 0..16 {
            offs[k] = [rng.f32_range(-7.8, 7.8), rng.f32_range(-7.8, 7.8)];
        }
        let mx = (((ax + 640.0) / 1280.0) * 255.0).clamp(0.0, 255.0) as u32;
        let mz = (((az + 640.0) / 1280.0) * 255.0).clamp(0.0, 255.0) as u32;
        let mut morton = 0u32;
        for b in 0..8 {
            morton |= ((mx >> b) & 1) << (2 * b);
            morton |= ((mz >> b) & 1) << (2 * b + 1);
        }
        raw_clusters.push((morton, ax, az, offs));
    }
    raw_clusters.sort_by_key(|c| c.0);

    let mut cluster_anchors = Vec::with_capacity(N_CLUSTERS);
    let mut tree_pos = Vec::with_capacity(N_TREES);
    // The same trees as M6 plants of 16 B and as P9 clusters. World zero is at 640 m in cluster space.
    let mut plants = Vec::with_capacity(N_TREES);
    let mut tree_clusters = Vec::with_capacity(N_CLUSTERS);
    let to_q8 = |v: f32| det_round_f32((v + 640.0) * 256.0) as u32;
    for &(_, ax, az, ref offs) in &raw_clusters {
        cluster_anchors.push([ax, az]);
        for &[dx, dz] in offs {
            tree_pos.push([ax + dx, az + dz]);
            plants.push(TreeInstance16 { pos_xyz: [ax + dx, 0.0, az + dz], meta_u32: 0 });
        }
        let trees = offs.map(|[dx, dz]| (to_q8(ax + dx), to_q8(az + dz), 0, 0));
        tree_clusters.push(pack_tree_cluster(&trees, 1, 0).expect("16 trees within 15.6 m fit one cluster"));
    }
    const BLOCK_SIZE: usize = 16;
    let n_blocks = (N_CLUSTERS + BLOCK_SIZE - 1) / BLOCK_SIZE;
    let mut morton_blocks = Vec::with_capacity(n_blocks);
    for b in 0..n_blocks {
        let s = b * BLOCK_SIZE;
        let e = (s + BLOCK_SIZE).min(N_CLUSTERS);
        let mut min_x = f32::MAX;
        let mut max_x = f32::MIN;
        let mut min_z = f32::MAX;
        let mut max_z = f32::MIN;
        for &[ax, az] in &cluster_anchors[s..e] {
            min_x = min_x.min(ax - 10.0);
            max_x = max_x.max(ax + 10.0);
            min_z = min_z.min(az - 10.0);
            max_z = max_z.max(az + 10.0);
        }
        morton_blocks.push((min_x, max_x, min_z, max_z, s, e));
    }
    let mut crowd_pos = Vec::with_capacity(N_CROWD);
    for _ in 0..N_CROWD {
        crowd_pos.push([rng.f32_range(-300.0, 300.0), rng.f32_range(5.0, 350.0)]);
    }

    // Cutouts on a node border, on a corner of four nodes and where level 0 (62 m) and level 1 (140 m) morph.
    const EYE: [f32; 2] = [5.0, 3.0];
    let cutouts = [[10, 12, 22, 20], [-32, -40, -32, -36], [-20, -20, -16, -16], [62, -9, 68, -2], [-50, 28, -44, 36], [-4, 140, 2, 146]];
    let bounds = TerrainBounds::new();
    let mut base_nodes = [TerrainNodeDesc16::default(); TERRAIN_NODES];
    let mut out_nodes = [TerrainNodeDesc16::default(); TERRAIN_NODES];
    let mut cluster_vis = vec![false; N_CLUSTERS];

    // Work of both arms: one unit for each node, block, cluster, tree and crowd member that is looked at.
    // Both cull clusters by Morton block, then by their own square.
    let visible_clusters = |work: &mut u64, visit: &mut dyn FnMut(usize)| {
        for &(min_x, max_x, min_z, max_z, s, e) in &morton_blocks {
            *work += 1;
            if max_z <= 0.0 || min_z >= 400.0 {
                continue;
            }
            let min_abs_x = if min_x <= 0.0 && max_x >= 0.0 { 0.0 } else { min_x.abs().min(max_x.abs()) };
            if min_abs_x >= max_z * 0.8 + 4.0 {
                continue;
            }
            for (c, &[cx, cz]) in cluster_anchors.iter().enumerate().take(e).skip(s) {
                *work += 1;
                if cz > -15.0 && cx.abs() < cz * 0.8 + 22.0 && cz < 415.0 {
                    visit(c);
                }
            }
        }
    };

    // Baseline: the M6 quadtree and chunk cull, 16 B a plant, far crowd without impostors.
    let mut base_work = 0u64;
    let mut base_crowd_vis = 0usize;
    let mut run_base = || -> u64 {
        let mut acc = 0.0f32;
        let (n, ..) = select_terrain(TERRAIN_NEAR, EYE, &cutouts, &bounds, &mut base_nodes);
        let mut work = n as u64;
        let mut trees = 0u64;
        visible_clusters(&mut work, &mut |c| {
            let chunk: &[TreeInstance16; 16] = plants[c * 16..(c + 1) * 16].try_into().unwrap();
            let heights = bi4_heights(chunk.map(|p| [p.pos_xyz[0], p.pos_xyz[2]]));
            for h in heights {
                acc += h;
            }
            trees += 16;
        });
        work += crowd_pos.len() as u64;
        let c_vis = r10_crowd::<MATCH_CROWD>(&crowd_pos, &mut acc);
        base_work = work + trees;
        base_crowd_vis = c_vis;
        acc.to_bits() as u64 ^ base_work
    };

    // SOTA: the same quadtree and cull, TreeClusterExact40 decode and 350 m impostors for the crowd.
    let mut opt_work = 0u64;
    let mut opt_crowd_vis = 0usize;
    let mut opt_vis_clusters = 0usize;
    let (mut emitted_nodes, mut coarse_nodes, mut dropped_nodes) = (0usize, 0usize, 0usize);
    let mut run_opt = || -> u64 {
        let mut acc = 0.0f32;
        (emitted_nodes, coarse_nodes, dropped_nodes) = select_terrain(TERRAIN_NEAR, EYE, &cutouts, &bounds, &mut out_nodes);
        let mut work = emitted_nodes as u64;
        let mut trees = 0u64;
        let mut vis_cl = 0usize;
        cluster_vis.fill(false);
        visible_clusters(&mut work, &mut |c| {
            cluster_vis[c] = true;
            vis_cl += 1;
            trees += accumulate_cluster(&tree_clusters[c], &mut acc);
        });
        opt_vis_clusters = vis_cl;
        work += crowd_pos.len() as u64;
        let crowd_vis = r10_crowd::<true>(&crowd_pos, &mut acc);
        opt_work = work + trees;
        opt_crowd_vis = crowd_vis;
        acc.to_bits() as u64 ^ (crowd_vis as u64) ^ (emitted_nodes as u64) ^ (vis_cl as u64)
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);

    // The original scalar loops include heights and crowd contributions that the
    // public geometry digest does not see. Keep the old bit patterns as extra oracles.
    #[cfg(test)]
    if !MATCH_CROWD {
        assert_eq!((run_base(), run_opt()), (0x41e1_d633, 0x445e_1210));
    }

    let in_view = |t: &[f32; 2]| t[1] > 0.0 && t[0].abs() < t[1] * 0.8 + 4.0 && t[1] < 400.0;
    let uncovered_trees = tree_pos.iter().enumerate().filter(|(i, t)| in_view(t) && !cluster_vis[i >> 4]).count();
    assert_eq!(uncovered_trees, 0, "R10 Morton/cluster cull dropped {uncovered_trees} visible trees!");
    assert!(opt_vis_clusters > 0);
    assert_eq!(opt_crowd_vis, base_crowd_vis, "R10 asymmetric crowd range parity mismatch!");
    assert_eq!(base_nodes, out_nodes);
    assert_eq!((coarse_nodes, dropped_nodes), (0, 0), "R10: {emitted_nodes} terrain nodes leave no room for the rest");
    let nodes = &out_nodes[..emitted_nodes];
    let (seam_mm, collars) = terrain_gaps_mm(TERRAIN_NEAR, nodes, EYE, &cutouts);
    let collar_mm = collars.iter().copied().fold(0.0, f32::max);
    assert!(seam_mm <= 0.001 && collar_mm <= 0.001, "R10 gap {seam_mm} mm between nodes, {collar_mm} mm at a cutout");
    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let work_cut = (1.0 - opt_work as f64 / base_work as f64) * 100.0;
    let base_tree_bytes = N_TREES * size_of::<TreeInstance16>();
    let ml_upload_cut = (1.0 - cluster_bytes as f64 / base_tree_bytes as f64) * 100.0;
    let inv_ok = seam_mm <= 0.001
        && collar_mm <= 0.001
        && dropped_nodes == 0
        && stretch <= 1.82
        && dominant <= 1.74
        && float_mm <= 20.0
        && bary_err <= 1e-6
        && mv_err <= 0.05
        && uncovered_trees == 0
        && opt_crowd_vis == base_crowd_vis;

    let visible: Vec<(u32, TreeClusterExact40)> =
        cluster_vis.iter().zip(&tree_clusters).enumerate().filter(|(_, (vis, _))| **vis).map(|(c, (_, tree))| (c as u32, *tree)).collect();
    let digest = digest_r10(nodes, &visible, opt_crowd_vis as u32);
    let crowd_work = if MATCH_CROWD { "impostor weights on both arms" } else { "M6 reciprocal vs impostor weight" };

    KernelResult {
        id: "R10",
        name: "terrain_clipmap_v2_impostor",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_work as u64,
        v2_work: opt_work as u64,
        baseline_bytes: base_tree_bytes as u64,
        v2_bytes: cluster_bytes as u64,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: work_cut,
        mem_reduction_pct: ml_upload_cut,
        parity_note: format!(
            "{emitted_nodes} nodes, border gap={seam_mm:.3}mm, cutout gap={collar_mm:.3}mm, cliff stretch={stretch:.2} (strongest {dominant:.2}), W13-snap={float_mm:.1}mm, crowd={opt_crowd_vis}, equal visits ({crowd_work}), ML trees {cluster_bytes}B at full fill (-{ml_upload_cut:.1}%)"
        ),
        digest,
        invariant_ok: inv_ok,
    }
}

// ===========================================================================
// R11: mat_stream_vfx_ui_safety_v2 — LRU + Decals/VX-TBOC + UiAtlasBatchV2 + CountSAT + FP16 FTZ
// ===========================================================================

#[inline]
fn d_ggx_aniso_naive_f16_ftz(noh: f32, toh: f32, boh: f32, at: f32, ab: f32) -> f32 {
    let at2 = f32_to_f16_ftz(at * at);
    let ab2 = f32_to_f16_ftz(ab * ab);
    let d = f32_to_f16_ftz(
        f32_to_f16_ftz((toh * toh) / at2)
            + f32_to_f16_ftz((boh * boh) / ab2)
            + f32_to_f16_ftz(noh * noh),
    );
    f32_to_f16_ftz(1.0 / f32_to_f16_ftz(PI * f32_to_f16_ftz(at * ab) * f32_to_f16_ftz(d * d)))
}

#[inline]
fn d_ggx_aniso_safe_f32(noh: f32, toh: f32, boh: f32, at: f32, ab: f32) -> f32 {
    let at_s = at.max(0.002);
    let ab_s = ab.max(0.002);
    let a2 = at_s * ab_s;
    let fx = ab_s * toh;
    let fy = at_s * boh;
    let fz = a2 * noh;
    let w2 = a2 / (fx * fx + fy * fy + fz * fz).max(1e-24);
    (a2 * w2 * w2 * (1.0 / PI)).min(60_000.0)
}

#[inline]
fn d_ggx_iso_safe_f32(n: [f32; 3], h: [f32; 3], noh: f32, alpha: f32) -> f32 {
    let nxh = v3_cross(n, h);
    let a = noh * alpha.max(0.002);
    let k = alpha.max(0.002) / (v3_dot(nxh, nxh) + a * a).max(1e-24);
    (k * k * (1.0 / PI)).min(60_000.0)
}

#[inline]
fn burley_lagarde_2014(nol: f32, nov: f32, loh: f32, roughness: f32) -> f32 {
    let energy_bias = 0.5 * roughness;
    let energy_factor = 1.0 + (1.0 / 1.51 - 1.0) * roughness;
    let fd90 = energy_bias + 2.0 * loh * loh * roughness;
    let pow5 = |x: f32| {
        let x2 = x * x;
        x2 * x2 * x
    };
    let fl = 1.0 + (fd90 - 1.0) * pow5(1.0 - nol);
    let fv = 1.0 + (fd90 - 1.0) * pow5(1.0 - nov);
    (fl * fv * energy_factor) * (1.0 / PI)
}

// Material constants after cook-time feature pruning. The tangent frame already
// includes UV handedness. Change basis into the rotated frame before evaluating D.
#[inline]
fn d_ggx_material(mat: &MaterialParamBlock128, noh: f32, toh: f32, boh: f32) -> f32 {
    let r = mat.pbr_core[1].clamp(0.045, 1.0);
    let alpha = r * r;
    let strength = mat.specular_and_coat[3].clamp(0.0, 1.0);
    if (mat.control_words[0] & 0x00400000) != 0 && strength > 0.0 {
        let c = mat.aniso_sss_and_cel[0];
        let s = mat.aniso_sss_and_cel[1];
        let th = c * toh + s * boh;
        let bh = c * boh - s * toh;
        return d_ggx_aniso_safe_f32(noh, th, bh, alpha * (1.0 + strength), alpha * (1.0 - strength));
    }
    return d_ggx_aniso_safe_f32(noh, toh, boh, alpha, alpha);
}

/// Exact WebGPU-Core HUD atlas Zone A/B/C bijection matching `r11_pbr_vfx_ui_v2.wgsl` (Zone C `768 +`).
#[inline]
pub fn hud_zone_coord_v2_rs(i: u32) -> (u32, u32) {
    if i < 131_072 {
        (512 + (i & 511), i >> 9)
    } else if i < 196_608 {
        let j = i - 131_072;
        (768 + (j & 255), 256 + (j >> 8))
    } else {
        let k = i - 196_608;
        (k & 511, (372 + (k >> 9)).min(499))
    }
}

/// Cluster-Level Analytic MaterialStreamingV2 slot (0 fragment SSBOs!).
#[derive(Clone, Copy, Debug)]
struct MatStreamSlot {
    resident_mip: u8,
    requested_mip: u8,
    last_used_frame: u32,
    benefit_q: u32,
}

#[inline]
fn stream_mip_bytes(m: u8) -> u64 {
    65_536u64 >> (2 * u32::from(m.min(4)))
}

/// Texture ids in the order they may take room: those in use this frame first, then the higher benefit, then the id.
fn stream_order(slots: &[MatStreamSlot], frame: u32) -> Vec<u16> {
    let mut order: Vec<u16> = (0..slots.len() as u16).collect();
    order.sort_unstable_by_key(|&i| {
        let s = &slots[usize::from(i)];
        (s.last_used_frame != frame, std::cmp::Reverse(s.benefit_q), i)
    });
    order
}

/// Fills an empty pool up to `cap_bytes`. Returns its bytes, the requests that stay coarser than asked, and how
/// many of those are in use this frame.
fn stream_fill(slots: &mut [MatStreamSlot], frame: u32, cap_bytes: u64) -> (u64, usize, usize) {
    let mut pool_bytes = slots.len() as u64 * stream_mip_bytes(4);
    for s in slots.iter_mut() {
        s.resident_mip = 4;
    }
    for i in stream_order(slots, frame) {
        let s = &mut slots[usize::from(i)];
        if frame - s.last_used_frame <= 12 && s.requested_mip < 4 {
            let delta = stream_mip_bytes(s.requested_mip) - stream_mip_bytes(4);
            if pool_bytes + delta <= cap_bytes {
                pool_bytes += delta;
                s.resident_mip = s.requested_mip;
            }
        }
    }
    let unmet = |s: &&MatStreamSlot| s.resident_mip > s.requested_mip;
    let in_use = slots.iter().filter(unmet).filter(|s| s.last_used_frame == frame).count();
    (pool_bytes, slots.iter().filter(unmet).count(), in_use)
}

fn verify_r11_material_streaming_lru_with_cap(cap_bytes: u64) -> (u64, usize, usize) {
    const N_TEX: usize = 1_024;
    let mip_bytes = stream_mip_bytes;

    let mut slots = vec![
        MatStreamSlot {
            resident_mip: 4,
            requested_mip: 4,
            last_used_frame: 0,
            benefit_q: 1,
        };
        N_TEX
    ];
    let mut pool_bytes = (N_TEX as u64) * mip_bytes(4);
    let mut hot_evictions = 0usize;
    let mut stale_demotions = 0usize;
    let mut prev_frame_max_stamp = 0u32;

    // 60-frame cluster-level analytic feedback + monotonic aging + Demote-Before-Promote LRU
    for frame in 1..=60u32 {
        let mut requested_bytes = 0u64;
        for (i, s) in slots.iter_mut().enumerate() {
            // Shifting hot camera clusters across frames so old clusters go stale (age > 12)
            let phase = (i + (frame as usize / 20) * 180) % N_TEX;
            let (req, visible) = if (i % 13) == 0 {
                (0u8, true) // Consistently hot foreground hero textures (age == 0)
            } else if phase < 260 {
                (0u8, true) // Moving mid-close cluster (~16 MiB total demand -> triggers pressure!)
            } else if phase < 380 {
                (1u8, true)
            } else {
                (4u8, false)
            };
            s.requested_mip = req;
            if visible {
                s.last_used_frame = frame;
                s.benefit_q = if (i % 13) == 0 {
                    2000
                } else if req == 0 {
                    1000
                } else if req == 1 {
                    400
                } else {
                    10
                };
            }
            assert!(s.last_used_frame <= frame);
            requested_bytes += mip_bytes(req);
        }
        assert!(requested_bytes > cap_bytes, "expected cluster demand > cap");
        assert!(frame >= prev_frame_max_stamp);
        prev_frame_max_stamp = frame;

        // First demote over-detailed targets & stale entries (age > 12 frames) BEFORE promoting!
        for s in &mut slots {
            let age = frame - s.last_used_frame;
            if age > 12 && s.resident_mip < 4 {
                pool_bytes -= mip_bytes(s.resident_mip) - mip_bytes(4);
                s.resident_mip = 4;
                stale_demotions += 1;
            } else if s.requested_mip > s.resident_mip {
                let reclaim = mip_bytes(s.resident_mip) - mip_bytes(s.requested_mip);
                pool_bytes -= reclaim;
                s.resident_mip = s.requested_mip;
                stale_demotions += 1;
            }
        }
        // Promote under cap, evicting strictly by lowest (benefit / ((age + 1) * cost)) score (no tautological hot skip!)
        for i in stream_order(&slots, frame).into_iter().map(usize::from) {
            let want = slots[i].requested_mip;
            if want < slots[i].resident_mip {
                let delta = mip_bytes(want) - mip_bytes(slots[i].resident_mip);
                while pool_bytes + delta > cap_bytes {
                    let mut best_idx = None;
                    let mut best_score = u64::MAX;
                    for (vi, vs) in slots.iter().enumerate() {
                        if vs.resident_mip < 4
                            && (vs.last_used_frame < frame || vs.benefit_q < slots[i].benefit_q)
                        {
                            let age = u64::from(frame - vs.last_used_frame);
                            let cost = mip_bytes(vs.resident_mip).max(1);
                            let score = (u64::from(vs.benefit_q) * 1024) / ((age + 1) * (cost >> 10).max(1));
                            if score < best_score {
                                best_score = score;
                                best_idx = Some(vi);
                            }
                        }
                    }
                    if let Some(vi) = best_idx {
                        pool_bytes -= mip_bytes(slots[vi].resident_mip) - mip_bytes(4);
                        slots[vi].resident_mip = 4;
                        stale_demotions += 1;
                    } else {
                        break;
                    }
                }
                if pool_bytes + delta <= cap_bytes {
                    pool_bytes += delta;
                    slots[i].resident_mip = want;
                }
            }
        }
        // Independent non-tautological check: count any consistently hot foreground hero slot NOT resident at mip-0!
        if frame >= 2 {
            for i in (0..N_TEX).step_by(13) {
                if slots[i].resident_mip != 0 {
                    hot_evictions += 1;
                }
            }
        }
        assert!(pool_bytes <= cap_bytes, "frame {frame} exceeded cap: {pool_bytes}");
    }
    (pool_bytes, hot_evictions, stale_demotions)
}

fn verify_r11_material_streaming_lru() -> (u64, usize, usize) {
    const CAP_BYTES: u64 = 12 * 1024 * 1024;
    let (pool_bytes, hot_evictions, stale_demotions) = verify_r11_material_streaming_lru_with_cap(CAP_BYTES);
    assert_eq!(hot_evictions, 0, "LRU evicted a currently hot mip-0 hero slot under 12 MiB cap!");
    assert!(stale_demotions > 0, "expected stale >12 frame demotions across 60-frame scroll");
    (pool_bytes, hot_evictions, stale_demotions)
}

fn verify_r11_safety_and_pbr_oracle() -> (usize, usize, f32, f32, [f64; 2]) {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB1B1);

    // 1. 100,000-sample FP16 FTZ BRDF oracle + Tokuyoshi Specular AA bounded variance
    let mut naive_bad = 0usize;
    let mut safe_bad = 0usize;
    for _ in 0..100_000 {
        let r = rng.f32_range(0.045, 0.35);
        let aniso = rng.f32_range(0.0, 0.95);
        let alpha = r * r;
        let at = (alpha * (1.0 + aniso)).max(0.002);
        let ab = (alpha * (1.0 - aniso)).max(0.002);
        let h = rng.unit_vec3();
        let n = [0.0, 0.0, 1.0];
        let noh = h[2].abs();
        let toh = h[0];
        let boh = h[1];
        let vn = d_ggx_aniso_naive_f16_ftz(noh, toh, boh, at, ab);
        if !vn.is_finite() {
            naive_bad += 1;
        }
        let mut mat = MaterialParamBlock128::default();
        mat.control_words[0] = 1 << (16 + 6);
        mat.pbr_core[1] = r;
        mat.specular_and_coat[3] = aniso;
        mat.aniso_sss_and_cel[0] = 1.0;
        let vs = d_ggx_material(&mat, noh, toh, boh);
        assert_eq!(vs, d_ggx_aniso_safe_f32(noh, toh, boh, at, ab));
        let vi = d_ggx_iso_safe_f32(n, h, noh, alpha);
        if !vs.is_finite() || !vi.is_finite() || vs < 0.0 || vi < 0.0 {
            safe_bad += 1;
        }
    }
    assert!(naive_bad > 10_000, "expected >10k naive FP16 FTZ failures, got {naive_bad}");
    assert_eq!(safe_bad, 0, "safe GGX produced {safe_bad} non-finite values!");
    // Tokuyoshi Specular AA (r^4 + min(2*sigma2, 0.18) -> r_aa >= r && <= 1.0)
    let r_base = 0.05f32;
    let alpha2 = r_base * r_base * r_base * r_base;
    let alpha_aa2 = (alpha2 + (2.0f32 * 0.08).min(0.18)).clamp(4.100625e-6, 1.0);
    let r_aa = det_sqrt_f32(det_sqrt_f32(alpha_aa2));
    assert!(r_aa > 0.3 && r_aa <= 1.0, "Tokuyoshi specular AA failed: r_aa={r_aa}");

    // 2. Lagarde (2014) Burley diffuse white-furnace hemisphere integral <= 1.0005
    let mut max_furnace = 0.0f32;
    for &r in &[0.045f32, 0.25, 0.5, 0.85, 1.0] {
        for &nov in &[0.1f32, 0.3, 0.6, 1.0] {
            let v = [det_sqrt_f32(1.0 - nov * nov), 0.0, nov];
            let mut sum = 0.0f64;
            let n_theta = 32;
            let n_phi = 32;
            for it in 0..n_theta {
                let cos_t = (it as f32 + 0.5) / n_theta as f32;
                let sin_t = det_sqrt_f32((1.0 - cos_t * cos_t).max(0.0));
                for ip in 0..n_phi {
                    let phi = (ip as f32 + 0.5) * (2.0 * PI / n_phi as f32);
                    let (sp, cp) = det_sin_cos_f32(phi);
                    let l = [sin_t * cp, sin_t * sp, cos_t];
                    let h = v3_norm(v3_add(l, v));
                    let loh = v3_dot(l, h).clamp(0.0, 1.0);
                    sum += f64::from(burley_lagarde_2014(cos_t, nov, loh, r) * cos_t);
                }
            }
            let integral = (sum * (2.0 * PI as f64) / (n_theta * n_phi) as f64) as f32;
            max_furnace = max_furnace.max(integral);
        }
    }
    assert!(max_furnace <= 1.0005, "Lagarde Burley furnace {max_furnace:.5} > 1.0005");

    // 3. The probe checks both f32 paths against an independent correlated-Smith integral.
    let dfg_rms = dfg::audit(None).expect("in-memory R11 DFG check");

    // 4. WebGPU-Core R16Float sqrt(z_ndc)*(1 - 2^-10) outward floor: normal f16 (>= 0x0400) up to 13,390 km & 0 wall leaks!
    let mut wall_leaks = 0usize;
    let z_far_13390km = 0.05f32 / 13_390_000.0;
    let z_far_enc = next_down_f16_bits(det_sqrt_f32(z_far_13390km) * (1.0 - 1.0 / 1024.0));
    assert!((z_far_enc & 0x7FFF) >= 0x0400, "R16Float outward floor underflowed to FTZ at 13,390 km: 0x{z_far_enc:04x}");
    let z_far_13350km = 0.05f32 / 13_350_000.0;
    let z_far_norm = next_down_f16_bits(det_sqrt_f32(z_far_13350km) * (1.0 - 1.0 / 1024.0));
    assert!((z_far_norm & 0x7FFF) > 0x0400, "R16Float outward floor should be > 0x0400 at 13,350 km");
    for _ in 0..10_000 {
        let z_wall = rng.f32_range(0.0001, 0.99);
        let z_part = z_wall * rng.f32_range(0.5, 0.9999);
        let enc = next_down_f16_bits(det_sqrt_f32(z_part) * (1.0 - 1.0 / 1024.0));
        let s_dec = f16_bits_to_f32(enc);
        let z_dec = s_dec * s_dec;
        if z_dec > z_wall {
            wall_leaks += 1;
        }
    }
    assert_eq!(wall_leaks, 0);

    // 5. O16 fluid strand ref_axis_oct16 + 2D phasor twist (0 +/-pi pinch!)
    let mut min_ortho = 1.0f32;
    for dir in [[0.0f32, -1.0, 0.0], [0.0, 1.0, 0.0], [0.001, -0.9999, 0.001], [0.6, 0.6, 0.53]] {
        let t = v3_norm(dir);
        let ref_axis = if t[0].abs() <= t[1].abs() && t[0].abs() <= t[2].abs() {
            [1.0, 0.0, 0.0]
        } else if t[1].abs() <= t[2].abs() {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        assert!(v3_dot(t, ref_axis).abs() <= 0.58);
        let b = v3_norm(v3_cross(t, ref_axis));
        let n = v3_cross(b, t);
        min_ortho = min_ortho.min(v3_len(b).min(v3_len(n)));
    }
    assert!(min_ortho >= 0.9999);
    let th0 = det_to_radians(175.0);
    let th1 = det_to_radians(-175.0);
    let (s0, c0) = det_sin_cos_f32(th0);
    let (s1, c1) = det_sin_cos_f32(th1);
    let mid_deg = det_to_degrees(det_atan2_f32(0.5 * (s0 + s1), 0.5 * (c0 + c1))).abs();
    assert!((mid_deg - 180.0).abs() < 0.05, "2D phasor midpoint {mid_deg}");

    // 6. Exhaustive 262,144-index injectivity/bijectivity bitset test across Zone B + Zone C (768+) + Zone A_overflow!
    let mut visited = vec![0u64; (1024 * 512) / 64];
    for i in 0..262_144u32 {
        let (x, y) = hud_zone_coord_v2_rs(i);
        assert!(x < 1024 && y < 512, "HUD atlas OOB at i={i}: ({x},{y})");
        if i >= 196_608 {
            assert!(x < 512 && (372..500).contains(&y), "Zone A_overflow violated folded gutter!");
        }
        let bit_idx = (y as usize) * 1024 + (x as usize);
        let word = &mut visited[bit_idx >> 6];
        let mask = 1u64 << (bit_idx & 63);
        assert_eq!(*word & mask, 0, "HUD atlas collision at i={i}: ({x},{y})!");
        *word |= mask;
    }

    // 7. Verify 60-frame Cluster-Level Analytic MaterialStreamingV2 LRU invariants
    let (lru_bytes, lru_hot_ev, lru_stale_dem) = verify_r11_material_streaming_lru();
    assert!(lru_bytes <= 12 * 1024 * 1024 && lru_hot_ev == 0 && lru_stale_dem > 0);

    (naive_bad, safe_bad, max_furnace, min_ortho, dfg_rms)
}

fn bench_r11_mat_stream_vfx_ui_safety_v2() -> KernelResult {
    let (naive_f16_bad, safe_f16_bad, max_furnace, min_ortho, [ml_rms, lut_rms]) = verify_r11_safety_and_pbr_oracle();
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB2B2);

    const N_TEX: usize = 1_024;
    const CAP_BYTES: u64 = 12 * 1024 * 1024;
    let mut tex_dist = [0.0f32; N_TEX];
    let mut tex_slots = [MatStreamSlot {
        resident_mip: 4,
        requested_mip: 4,
        last_used_frame: 0,
        benefit_q: 1,
    }; N_TEX];
    // Both arms get the same requests. The baseline keeps all of them, the other arm fills a pool of 12 MiB, a cap
    // of this case: the M6 tiers have pools of 400 to 2,560 MiB.
    for i in 0..N_TEX {
        tex_dist[i] = rng.f32_range(2.0, 120.0);
        let req = if tex_dist[i] < 72.0 { 0 } else if tex_dist[i] < 105.0 { 1 } else { 2 };
        tex_slots[i].requested_mip = req;
        tex_slots[i].last_used_frame = if (i & 7) == 0 { 60 } else { 40 + (i % 18) as u32 };
        tex_slots[i].benefit_q = if (i & 7) == 0 { 2000 } else if req == 0 { 1000 } else if req == 1 { 400 } else { 20 };
    }
    let mut opt_slots = tex_slots;
    let mip_bytes = stream_mip_bytes;

    // B. DecalVfxBinV2: 64 decals over 32x18 (576 tiles) + 256 GpuVfxMeshParticle32 (32 B vs 64 B)
    const N_DECALS: usize = 64;
    const DT_W: usize = 32;
    const DT_H: usize = 18;
    let mut decal_boxes = [(0usize, 0usize, 0usize, 0usize); N_DECALS];
    for d in 0..N_DECALS {
        let cx = (rng.next_u32() as usize) % DT_W;
        let cy = (rng.next_u32() as usize) % DT_H;
        decal_boxes[d] = (cx.saturating_sub(1), (cx + 1).min(DT_W - 1), cy.saturating_sub(1), (cy + 1).min(DT_H - 1));
    }
    let mut decal_tile_masks = [0u64; DT_W * DT_H];

    // C. UiAtlasBatchV2: 512 scattered 8x16 glyphs coalesced into 4 contiguous 1024x16 shelf row staging bands
    const N_GLYPHS: usize = 512;
    let mut glyph_coords = [(0u16, 0u16); N_GLYPHS];
    let mut glyph_src = vec![0u32; N_GLYPHS * 2 * 16]; // 8x16 rgba8/4u8 rows -> 2 u32 words per row
    for g in 0..N_GLYPHS {
        let shelf = (g / 128) as u16;
        let x = ((g % 128) * 8) as u16;
        glyph_coords[g] = (x, shelf * 16);
        for w in 0..32 {
            glyph_src[g * 32 + w] = (g as u32).wrapping_mul(0x0101_0001) ^ (w as u32);
        }
    }
    let mut ui_base_staging = vec![0u32; N_GLYPHS * 2 * 16]; // tight rows, as write_texture takes them
    let mut ui_opt_staging = vec![0u32; 4 * 256 * 16];       // 4 contiguous 1024 B/row x 16 rows

    // D. CountSatFlashV2: 256x144 frame with adversarial 2 px AN5 checkerboard
    const FW: usize = 256;
    const FH: usize = 144;
    const CW: usize = 64;
    const CH: usize = 36;
    let mut frame_prev = vec![0.1f32; FW * FH];
    let mut frame_curr = vec![0.1f32; FW * FH];
    for y in 20..124 {
        for x in 40..216 {
            let phase = ((x >> 1) ^ (y >> 1)) & 1;
            frame_prev[y * FW + x] = if phase == 0 { 0.92 } else { 0.08 };
            frame_curr[y * FW + x] = if phase == 0 { 0.08 } else { 0.92 };
        }
    }
    let mut box_flashes = 0usize;
    for by in 0..(FH / 4) {
        for bx in 0..(FW / 4) {
            let mut s0 = 0.0f32;
            let mut s1 = 0.0f32;
            for dy in 0..4 {
                for dx in 0..4 {
                    s0 += frame_prev[(by * 4 + dy) * FW + (bx * 4 + dx)];
                    s1 += frame_curr[(by * 4 + dy) * FW + (bx * 4 + dx)];
                }
            }
            if ((s1 - s0) / 16.0).abs() >= 0.2 {
                box_flashes += 1;
            }
        }
    }
    assert_eq!(box_flashes, 0, "control check: 4x4 box downsample misses 2px checkerboard");

    let mut sat = vec![0u32; (CW + 1) * (CH + 1)];
    let mut base_decal_hits = [0u64; DT_W * DT_H];
    let mut opt_decal_hits = [0u64; DT_W * DT_H];
    let mut base_flash_max = 0u32;
    let mut opt_flash_max = 0u32;
    let mut opt_pool_bytes = 0u64;
    let mut base_pool_bytes = 0u64;
    let mut opt_unmet = (0usize, 0usize);
    let mut opt_ui_copies = 0u32;
    let mut base_ui_copies = 0u32;
    let mut base_decal_evals = 0u64;
    let mut opt_decal_evals = 0u64;

    let mut run_base = || -> u64 {
        let mut p_bytes = 0u64;
        for s in &tex_slots {
            p_bytes += mip_bytes(s.requested_mip);
        }
        base_pool_bytes = p_bytes;

        let mut d_evals = 0u64;
        for ty in 0..DT_H {
            for tx in 0..DT_W {
                let mut hit = 0u64;
                for d in 0..N_DECALS {
                    d_evals += 1;
                    let (x0, x1, y0, y1) = decal_boxes[d];
                    if tx >= x0 && tx <= x1 && ty >= y0 && ty <= y1 {
                        hit |= 1u64 << d;
                    }
                }
                base_decal_hits[ty * DT_W + tx] = hit;
            }
        }
        base_decal_evals = d_evals;

        // M6's `page_bands`: glyphs side by side at one y join into one upload of tight rows.
        let (mut first, mut offset, mut copies) = (0usize, 0usize, 0u32);
        while first < N_GLYPHS {
            let (x, y) = glyph_coords[first];
            let mut end = first + 1;
            while end < N_GLYPHS && glyph_coords[end] == (x + 8 * (end - first) as u16, y) {
                end += 1;
            }
            let width = (end - first) * 2;
            for g in first..end {
                for row in 0..16 {
                    let dst = offset + row * width + (g - first) * 2;
                    ui_base_staging[dst..dst + 2].copy_from_slice(&glyph_src[g * 32 + row * 2..g * 32 + row * 2 + 2]);
                }
            }
            offset += width * 16;
            copies += 1;
            first = end;
        }
        base_ui_copies = copies;

        let win_w = 32usize;
        let win_h = 24usize;
        let mut max_cnt = 0u32;
        for wy in (0..=(FH - win_h)).step_by(4) {
            for wx in (0..=(FW - win_w)).step_by(4) {
                let mut cnt = 0u32;
                for y in wy..(wy + win_h) {
                    let row = y * FW;
                    for x in wx..(wx + win_w) {
                        if (frame_curr[row + x] - frame_prev[row + x]).abs() >= 0.2 {
                            cnt += 1;
                        }
                    }
                }
                if cnt > max_cnt {
                    max_cnt = cnt;
                }
            }
        }
        base_flash_max = max_cnt;
        p_bytes ^ u64::from(copies) ^ u64::from(max_cnt)
    };

    let mut run_opt = || -> u64 {
        // 1. Cluster-Level Analytic MaterialStreamingV2 feedback + LRU aging (0 fragment SSBOs!)
        let (p_bytes, unmet, unmet_in_use) = stream_fill(&mut opt_slots, 60, CAP_BYTES);
        opt_unmet = (unmet, unmet_in_use);
        opt_pool_bytes = p_bytes;

        // 2. 32x18 64-bit decal bitmask build + trailing_zeros() traversal
        decal_tile_masks.fill(0);
        let mut d_evals = 0u64;
        for d in 0..N_DECALS {
            let (x0, x1, y0, y1) = decal_boxes[d];
            let bit = 1u64 << d;
            for ty in y0..=y1 {
                for tx in x0..=x1 {
                    decal_tile_masks[ty * DT_W + tx] |= bit;
                    d_evals += 1;
                }
            }
        }
        for tid in 0..(DT_W * DT_H) {
            let mut m = decal_tile_masks[tid];
            let mut hit = 0u64;
            while m != 0 {
                let b = m.trailing_zeros();
                m &= m - 1;
                d_evals += 1;
                hit |= 1u64 << b;
            }
            opt_decal_hits[tid] = hit;
        }
        opt_decal_evals = d_evals;

        // 3. UiAtlasBatchV2 coalesced 4 shelf-band memcpy
        let mut shelf_mask = 0u32;
        for (g, &(gx, gy)) in glyph_coords.iter().enumerate() {
            let shelf = usize::from(gy / 16);
            shelf_mask |= 1u32 << shelf;
            let x_w = usize::from(gx / 4);
            let s_base = shelf * 256 * 16;
            for row in 0..16 {
                let dst = s_base + row * 256 + x_w;
                ui_opt_staging[dst] = glyph_src[g * 32 + row * 2];
                ui_opt_staging[dst + 1] = glyph_src[g * 32 + row * 2 + 1];
            }
        }
        let copies = shelf_mask.count_ones();
        opt_ui_copies = copies;

        // 4. Per-Pixel-First 64x36 Count-SAT
        sat.fill(0);
        for cy in 0..CH {
            let mut row_acc = 0u32;
            let py0 = cy * 4;
            for cx in 0..CW {
                let px0 = cx * 4;
                let mut c = 0u32;
                for dy in 0..4 {
                    let row = (py0 + dy) * FW + px0;
                    for dx in 0..4 {
                        if (frame_curr[row + dx] - frame_prev[row + dx]).abs() >= 0.2 {
                            c += 1;
                        }
                    }
                }
                row_acc += c;
                let idx = (cy + 1) * (CW + 1) + (cx + 1);
                sat[idx] = sat[idx - (CW + 1)] + row_acc;
            }
        }
        let cw_win = 8usize;
        let ch_win = 6usize;
        let mut max_cnt = 0u32;
        for cy in 0..=(CH - ch_win) {
            let r0 = cy * (CW + 1);
            let r1 = (cy + ch_win) * (CW + 1);
            for cx in 0..=(CW - cw_win) {
                let sum = sat[r1 + cx + cw_win] + sat[r0 + cx] - sat[r0 + cx + cw_win] - sat[r1 + cx];
                if sum > max_cnt {
                    max_cnt = sum;
                }
            }
        }
        opt_flash_max = max_cnt;
        p_bytes ^ u64::from(copies) ^ u64::from(max_cnt)
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);

    assert_eq!(base_decal_hits, opt_decal_hits, "R11 decal bitmask mismatch!");
    assert_eq!(opt_flash_max, base_flash_max, "R11 Count-SAT flash mismatch!");
    assert_eq!(opt_flash_max, 32 * 24, "R11 Count-SAT missed 2px checkerboard flashes!");
    assert!(opt_pool_bytes <= CAP_BYTES);
    assert_eq!(ui_base_staging, ui_opt_staging, "R11 glyph bands differ");
    assert_eq!(opt_unmet.1, 0, "R11: textures in use this frame stay too coarse");

    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let decal_cut = (1.0 - opt_decal_evals as f64 / base_decal_evals as f64) * 100.0;
    let mip_vram_cut = (1.0 - opt_pool_bytes as f64 / base_pool_bytes as f64) * 100.0;
    let inv_ok = safe_f16_bad == 0
        && max_furnace <= 1.0005
        && min_ortho >= 0.9999
        && opt_pool_bytes <= CAP_BYTES
        && opt_unmet.1 == 0
        && ui_base_staging == ui_opt_staging
        && opt_flash_max == 32 * 24
        && base_decal_hits == opt_decal_hits;

    let digest = digest_r11(opt_pool_bytes, opt_ui_copies, opt_flash_max, &opt_slots, &opt_decal_hits, &ui_opt_staging);

    KernelResult {
        id: "R11",
        name: "mat_stream_vfx_ui_safety_v2",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_decal_evals as u64,
        v2_work: opt_decal_evals as u64,
        baseline_bytes: base_pool_bytes,
        v2_bytes: opt_pool_bytes,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: decal_cut,
        mem_reduction_pct: mip_vram_cut,
        parity_note: format!(
            "FP16 NaNs {naive_f16_bad}->{safe_f16_bad}, Burley furnace={max_furnace:.4}, DFG RMS ML={ml_rms:.6} LUT={lut_rms:.6}, UI copies {base_ui_copies}->{opt_ui_copies} (M6 joins rows too), 0% flash FN, 12 MiB budget cap (no tier has it): {} of {N_TEX} textures coarser than asked, {} in use",
            opt_unmet.0,
            opt_unmet.1
        ),
        digest,
        invariant_ok: inv_ok,
    }
}

// ===========================================================================
// R12: wgsl_contract_gate — Nested-Comment Lexer + WebGPU-Core Verifier
// ===========================================================================
//
// `wgsl_rules.rs` holds the lexer, the refused names and the limits of memory, nesting and reads, which the gate of
// custom shaders (`P6`) shares. The limits of memory and of open braces are those of the WGSL specification, section
// 2.4 "Limits". This gate alone has the rules of uniform layout, NaN and -0.0. It does not check the index of a bind
// group, the number of samplers, the size of a uniform buffer or the number of storage textures: the cook reads these
// from Naga reflection and compares them with the tier limits. It also has no rule for workgroup size, workgroup
// memory, loops or exits: `test_m7_wgsl_naga.py` compares workgroup size and workgroup memory of every engine shader
// with the device floor. The rules take one pass over the tokens and look ahead. A look ahead to the end of a bracket repeats
// for each open bracket, `MAX_BRACKETS` at most, and all reads together stop at `MAX_READ_BYTES`.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WgslMetrics {
    bytes: usize,
    lines: usize,
    textures: u32,
    ssbos: u32,
    ubos: u32,
    banned_hits: u32,
    uniform_stride_violations: u32,
    nested_comment_unclosed: bool,
    memory_refused: bool, // private or function variables over their limit or of an unknown type, or too many reads
    nesting_refused: bool, // more than 127 open braces or brackets
    neg_zero_bitcast_hazards: u32,
    nan_leaky_lt_zero_hazards: u32,
    core_passed: bool,
}

#[derive(Clone, Debug)]
struct WgslAuditReport {
    name: String,
    m: WgslMetrics,
}

/// Digits of a decimal literal before its exponent or suffix. `None` for a name or a hexadecimal number.
fn wgsl_mantissa(tok: &[u8]) -> Option<&[u8]> {
    if !(tok[0].is_ascii_digit() || tok[0] == b'.' && tok.len() > 1) || matches!(tok.get(1), Some(b'x' | b'X')) {
        return None;
    }
    let end = tok.iter().position(|c| !(c.is_ascii_digit() || *c == b'.')).unwrap_or(tok.len());
    Some(&tok[..end])
}

fn is_wgsl_nonzero(tok: &[u8]) -> bool {
    wgsl_mantissa(tok).is_some_and(|m| m.iter().any(|c| (b'1'..=b'9').contains(c)))
}

/// `0.0`, `0.`, `.0`, `0f`, `0e0`. A bare `0` may be an integer, so it is left to Naga, which knows the type.
fn is_wgsl_zero_float(tok: &[u8]) -> bool {
    if tok.len() < 2 || !matches!(tok[0], b'0' | b'.') {
        return false;
    }
    wgsl_mantissa(tok).is_some_and(|m| {
        let float = m.contains(&b'.') || matches!(tok.get(m.len()), Some(b'f' | b'h' | b'e' | b'E'));
        float && !m.iter().any(|c| (b'1'..=b'9').contains(c))
    })
}

/// Reads up to the end of a bracket that is already open.
fn skip_wgsl_brackets<'a, T: WgslTokens<'a>>(t: &mut T) -> Option<()> {
    let mut depth = 1u32;
    while depth > 0 {
        match t.token()? {
            b"(" | b"[" | b"{" => depth += 1,
            b")" | b"]" | b"}" => depth -= 1,
            _ => {}
        }
    }
    Some(())
}

/// Reads `0.0`, `-0.0` or a vector that starts with one.
fn is_wgsl_zero_operand<'a, T: WgslTokens<'a>>(t: &mut T) -> Option<bool> {
    let mut tok = t.token()?;
    if tok == b"-" {
        tok = t.token()?;
    }
    if !matches!(tok, b"vec2" | b"vec3" | b"vec4" | b"vec2f" | b"vec3f" | b"vec4f") {
        return Some(is_wgsl_zero_float(tok));
    }
    tok = t.token()?;
    if tok == b"<" {
        t.token()?;
        t.token()?;
        tok = t.token()?;
    }
    if tok != b"(" || !is_wgsl_zero_float(t.token()?) {
        return Some(false);
    }
    skip_wgsl_brackets(t)?;
    Some(true)
}

/// A name that a function declared, with the brace depth of its scope. `safe`: its value is never -0.0.
#[derive(Clone, Copy, Default)]
struct WgslName<'a> {
    name: &'a [u8],
    depth: u32,
    safe: bool,
}

/// The safe names in scope and the declarations that hide one of them.
#[derive(Default)]
struct WgslNames<'a> {
    names: [WgslName<'a>; 16],
    len: usize,
}

impl<'a> WgslNames<'a> {
    fn find(&self, name: &[u8]) -> Option<usize> {
        self.names[..self.len].iter().rposition(|n| n.name == name)
    }

    /// The innermost declaration decides.
    fn is_safe(&self, name: &[u8]) -> bool {
        self.find(name).is_some_and(|at| self.names[at].safe)
    }

    fn declare(&mut self, name: &'a [u8], depth: u32, safe: bool) {
        if !safe && !self.is_safe(name) {
            return;
        }
        if self.len < self.names.len() {
            self.names[self.len] = WgslName { name, depth, safe };
            self.len += 1;
        } else if let (false, Some(at)) = (safe, self.find(name)) {
            // No room to hide the outer name, so it is not trusted any more.
            self.names[at].safe = false;
        }
    }

    /// Drops what was declared deeper than `depth`.
    fn leave(&mut self, depth: u32) {
        while self.len > 0 && self.names[self.len - 1].depth > depth {
            self.len -= 1;
        }
    }
}

/// True if the expression up to `end` can not be -0.0: a literal above 0, `abs()`, an integer, a name that holds
/// such a value, or a `max` or `clamp` with a literal lower bound above 0. `x + 0.0` is no cure, because Metal's
/// fast math removes it.
fn is_wgsl_never_neg_zero<'a, T: WgslTokens<'a>>(t: &mut T, end: &[u8], known: &WgslNames<'a>) -> Option<bool> {
    let tok = t.token()?;
    let safe = match tok {
        b"abs" | b"u32" | b"i32" => {
            let call = t.token()? == b"(";
            skip_wgsl_brackets(t)?;
            call
        }
        b"max" | b"clamp" => {
            if t.token()? != b"(" {
                return Some(false);
            }
            let (mut arg, mut words, mut bound, mut safe) = (0u32, 0u32, false, false);
            loop {
                let part = t.token()?;
                if matches!(part, b"," | b")") {
                    safe |= words == 1 && bound && (tok == b"max" || arg == 1);
                    (arg, words) = (arg + 1, 0);
                    if part == b")" {
                        break;
                    }
                    continue;
                }
                if part == b"(" {
                    skip_wgsl_brackets(t)?;
                }
                words += 1;
                bound = is_wgsl_nonzero(part);
            }
            safe
        }
        _ => is_wgsl_nonzero(tok) || known.is_safe(tok),
    };
    Some(safe && t.token()? == end)
}

fn is_wgsl_sign_mask(tok: &[u8]) -> bool {
    tok.len() >= 10 && tok[..10].eq_ignore_ascii_case(b"0x7fffffff") && matches!(&tok[10..], b"" | b"u")
}

/// Levels of a composite type that every WGSL compiler accepts (specification, section 2.4 "Limits"). This check
/// counts an array, a struct and a vector as one level, a matrix as two and a scalar as none. Naga has no such limit.
const MAX_WGSL_TYPE_LEVELS: u32 = 15;

/// Layout of a type in a uniform buffer. An array counts as one element, which keeps every offset right modulo 16.
#[derive(Clone, Copy)]
struct UniformLayout {
    size: u32,
    align: u32,
    aggregate: bool, // must start at a multiple of 16
    is_struct: bool, // must also end at one
}

/// Reads a type. `None` if a uniform buffer can not hold it, or if this check does not know it: an alias, a runtime
/// array, a stride that is no multiple of 16. Naga stays the authority on layout. `depth` counts the arrays and
/// structs around the type.
fn uniform_layout<'a, T: WgslTokens<'a>>(t: &mut T, structs: &[Option<(&'a [u8], T)>], depth: u32) -> Option<UniformLayout> {
    let round_up = |v: u32, to: u32| v.div_ceil(to) * to;
    let plain = |size, align| Some(UniformLayout { size, align, aggregate: false, is_struct: false });
    let ty = t.token()?;
    // Size of a component, from the suffix or the template of a vector or matrix.
    let component = |t: &mut T, suffix: Option<&u8>| match suffix {
        Some(b'h') => Some(2),
        Some(b'f' | b'i' | b'u') => Some(4),
        Some(_) => None,
        None => {
            (t.token()? == b"<").then_some(())?;
            let size = if t.token()? == b"f16" { 2 } else { 4 };
            (t.token()? == b">").then_some(size)
        }
    };
    let digit = |c: u8| u32::from(c - b'0');
    match ty {
        b"u32" | b"i32" | b"f32" => plain(4, 4),
        b"f16" => plain(2, 2),
        [b'v', b'e', b'c', n @ b'2'..=b'4', suffix @ ..] if suffix.len() < 2 && depth < MAX_WGSL_TYPE_LEVELS => {
            let c = component(t, suffix.first())?;
            plain(digit(*n) * c, if *n == b'2' { 2 * c } else { 4 * c })
        }
        [b'm', b'a', b't', cols @ b'2'..=b'4', b'x', rows @ b'2'..=b'4', suffix @ ..] if suffix.len() < 2 && depth + 1 < MAX_WGSL_TYPE_LEVELS => {
            let c = component(t, suffix.first())?;
            let align = if *rows == b'2' { 2 * c } else { 4 * c };
            plain(digit(*cols) * align, align)
        }
        b"array" => {
            (depth < MAX_WGSL_TYPE_LEVELS && t.token()? == b"<").then_some(())?;
            let elem = uniform_layout(t, structs, depth + 1)?;
            let stride = round_up(elem.size, elem.align);
            (stride % 16 == 0 && t.token()? == b",").then_some(())?;
            loop {
                match t.token()? {
                    b">" => return Some(UniformLayout { size: stride, align: elem.align, aggregate: true, is_struct: false }),
                    b"(" => skip_wgsl_brackets(t)?,
                    _ => {}
                }
            }
        }
        _ => {
            let mut body = structs.iter().flatten().find(|(name, _)| *name == ty)?.1.clone();
            let (mut end, mut align, mut struct_end) = (0u32, 1u32, 0u32);
            let (mut size_attr, mut align_attr) = (None, None);
            (depth < MAX_WGSL_TYPE_LEVELS).then_some(())?;
            loop {
                match body.token()? {
                    b"}" => return Some(UniformLayout { size: round_up(end, align), align, aggregate: true, is_struct: true }),
                    b"," => {}
                    b"@" => {
                        let name = body.token()?;
                        let mut ahead = body.clone();
                        if ahead.token()? == b"(" {
                            if matches!(name, b"size" | b"align") {
                                let text = std::str::from_utf8(ahead.token()?).ok()?;
                                let value = text.trim_end_matches(['u', 'i']).parse::<u32>().ok().filter(|v| (1..=1 << 20).contains(v));
                                *(if name == b"size" { &mut size_attr } else { &mut align_attr }) = Some(value?);
                            }
                            skip_wgsl_brackets(&mut ahead)?;
                            body = ahead;
                        }
                    }
                    _ => {
                        (body.token()? == b":").then_some(())?;
                        let member = uniform_layout(&mut body, structs, depth + 1)?;
                        let member_align = align_attr.take().unwrap_or(member.align);
                        let offset = round_up(end, member_align);
                        // The member after a struct may not start inside the last 16 bytes of that struct.
                        (offset >= struct_end && (!member.aggregate || offset % 16 == 0)).then_some(())?;
                        struct_end = if member.is_struct { round_up(offset + member.size, 16) } else { 0 };
                        end = offset + size_attr.take().unwrap_or(member.size);
                        align = align.max(member_align);
                    }
                }
            }
        }
    }
}

/// What the rules remember of one source: 16 structs, 12 uniforms and 16 names for the -0.0 rule.
struct WgslTables<'a, T> {
    structs: [Option<(&'a [u8], T)>; 16],
    uniforms: [Option<T>; 12],
    never_neg_zero: WgslNames<'a>,
    memory: WgslMemory<T>,
}

/// All rules in one pass over the tokens, with looks ahead. What does not fit the tables is a violation.
fn check_wgsl_rules<'a, T: WgslTokens<'a>>(t: &mut T) -> WgslMetrics {
    let mut m = WgslMetrics::default();
    let mut tables: WgslTables<'a, T> = WgslTables { structs: std::array::from_fn(|_| None), uniforms: std::array::from_fn(|_| None), never_neg_zero: WgslNames::default(), memory: WgslMemory::new(t) };
    let (mut structs, mut uniforms) = (0usize, 0usize);
    let (mut nesting, mut for_header) = (WgslNesting::default(), false);
    let (mut prev, mut prev2): (&[u8], &[u8]) = (&[], &[]);
    while let Some(tok) = t.token() {
        if !nesting.see(tok) {
            m.nesting_refused = true;
            while t.token().is_some() {} // to the end, for the count of lines
            break;
        }
        // ASCII one-byte tokens cannot be a banned name or float literal. Braces
        // change scope and '<' starts a comparison. Keep the previous two tokens for '&'.
        if tok.len() == 1 && tok[0].is_ascii() && !matches!(tok[0], b'{' | b'}' | b'<') {
            (prev2, prev) = (prev, tok);
            continue;
        }
        let depth = nesting.braces;
        let mut ahead = t.clone();
        tables.memory.see(tok, t);
        match tok {
            b"fn" => {
                tables.never_neg_zero.leave(0);
                m.banned_hits += u32::from(ahead.token().is_some_and(is_wgsl_type_name));
            }
            b"{" => for_header = false,
            b"}" => tables.never_neg_zero.leave(depth),
            // What the header of a loop declares belongs to the block that follows.
            b"for" => for_header = true,
            b"let" | b"const" if depth > 0 => {
                let name = ahead.token().unwrap_or_default();
                while ahead.token().is_some_and(|tok| tok != b"=" && tok != b";") {}
                let safe = is_wgsl_never_neg_zero(&mut ahead, b";", &tables.never_neg_zero).unwrap_or(false);
                tables.never_neg_zero.declare(name, depth + u32::from(for_header), safe);
            }
            b"bitcast" => {
                let to_u32 = [b"<".as_slice(), b"u32", b">", b"("].iter().all(|want| ahead.token() == Some(want));
                if to_u32 {
                    let mut after = ahead.clone();
                    let masked = (prev == b"&" && is_wgsl_sign_mask(prev2))
                        || (skip_wgsl_brackets(&mut after).is_some() && after.token() == Some(b"&") && after.token().is_some_and(is_wgsl_sign_mask));
                    if !masked && is_wgsl_never_neg_zero(&mut ahead, b")", &tables.never_neg_zero) != Some(true) {
                        m.neg_zero_bitcast_hazards += 1;
                    }
                }
            }
            b"struct" => {
                let name = ahead.token().unwrap_or_default();
                // The layout below would read the built-in type of that name.
                m.banned_hits += u32::from(is_wgsl_type_name(name));
                if ahead.token() == Some(b"{") && structs < 16 {
                    tables.structs[structs] = Some((name, ahead));
                    structs += 1;
                } else {
                    m.uniform_stride_violations += 1;
                }
            }
            b"var" => {
                let mut name = ahead.token().unwrap_or_default();
                if depth > 0 {
                    if name == b"<" {
                        while ahead.token().is_some_and(|tok| tok != b">") {}
                        name = ahead.token().unwrap_or_default();
                    }
                    // A variable can change later, so its value is never safe.
                    tables.never_neg_zero.declare(name, depth + u32::from(for_header), false);
                } else if name == b"<" {
                    match ahead.token().unwrap_or_default() {
                        b"storage" => m.ssbos += 1,
                        b"uniform" => {
                            m.ubos += 1;
                            let colon = loop {
                                match ahead.token() {
                                    Some(b":") => break true,
                                    Some(b";") | None => break false,
                                    Some(_) => {}
                                }
                            };
                            if colon && uniforms < 12 {
                                tables.uniforms[uniforms] = Some(ahead);
                                uniforms += 1;
                            } else {
                                m.uniform_stride_violations += 1;
                            }
                        }
                        _ => {}
                    }
                } else if ahead.token() == Some(b":") {
                    // A binding. The texture parameter of a function names one that is counted already.
                    m.textures += u32::from(ahead.token().is_some_and(is_wgsl_texture_type));
                }
            }
            b"<" => {
                // `x < 0.0` and `x <= 0.0` are false for a NaN, so it passes the test that should stop it.
                let mut at = ahead.clone();
                if at.token() == Some(b"=") {
                    ahead = at;
                }
                m.nan_leaky_lt_zero_hazards += u32::from(is_wgsl_zero_operand(&mut ahead) == Some(true));
            }
            // The same tests written as `0.0 > x` and `0.0 >= x`.
            _ if tok[0].is_ascii_digit() || tok[0] == b'.' => {
                m.nan_leaky_lt_zero_hazards += u32::from(is_wgsl_zero_float(tok) && ahead.token() == Some(b">"));
                m.banned_hits += u32::from(is_banned_wgsl_name(tok));
            }
            _ if tok.starts_with(b"vec") => {
                let mut at = t.clone();
                let zero = match at.token() {
                    Some(b"(") => at.token().is_some_and(is_wgsl_zero_float),
                    Some(b"<") => at.token().is_some() && at.token() == Some(b">") && at.token() == Some(b"(") && at.token().is_some_and(is_wgsl_zero_float),
                    _ => false,
                };
                m.nan_leaky_lt_zero_hazards += u32::from(zero && skip_wgsl_brackets(&mut at).is_some() && at.token() == Some(b">"));
                m.banned_hits += u32::from(is_banned_wgsl_name(tok));
            }
            _ => m.banned_hits += u32::from(is_banned_wgsl_name(tok)),
        }
        (prev2, prev) = (prev, tok);
    }
    for ty in tables.uniforms.iter_mut().flatten() {
        m.uniform_stride_violations += u32::from(uniform_layout(ty, &tables.structs, 0).is_none());
    }
    m.memory_refused = !tables.memory.finish();
    m
}

fn finish_wgsl_metrics(mut m: WgslMetrics, bytes: usize, lines: usize, unclosed: bool) -> WgslMetrics {
    (m.bytes, m.lines, m.nested_comment_unclosed) = (bytes, lines, unclosed);
    m.core_passed = !unclosed && !m.memory_refused && !m.nesting_refused && m.banned_hits == 0 && m.uniform_stride_violations == 0 && m.textures <= 16 && m.ssbos <= 4 && m.ubos <= 12;
    m
}

/// The gate: rules straight over the source. Returns the bytes it read, looking ahead included.
fn scan_wgsl_counted(src: &str) -> (WgslMetrics, u64) {
    let lexed = Cell::new(0u64);
    let mut t = WgslLexer::new(src.as_bytes(), &lexed);
    let m = check_wgsl_rules(&mut t);
    (finish_wgsl_metrics(m, src.len(), t.lines, t.unclosed), lexed.get())
}

fn scan_wgsl_fast(src: &str) -> WgslMetrics {
    scan_wgsl_counted(src).0
}

fn scan_wgsl_single_pass(name: &str, src: &str) -> WgslAuditReport {
    WgslAuditReport { name: name.to_string(), m: scan_wgsl_fast(src) }
}

/// Tokens of a source that is already split.
#[derive(Clone)]
struct WgslTokenList<'a> {
    text: &'a [u8],
    spans: std::slice::Iter<'a, (u32, u32)>,
    read: &'a Cell<u64>, // bytes of the tokens read, looking ahead included
}

impl<'a> WgslTokens<'a> for WgslTokenList<'a> {
    fn token(&mut self) -> Option<&'a [u8]> {
        if !self.charge(0) {
            return None;
        }
        let &(from, to) = self.spans.next()?;
        self.charge(u64::from(to - from));
        Some(&self.text[from as usize..to as usize])
    }

    fn at(&self) -> usize {
        self.spans.as_slice().first().map_or(self.text.len(), |&(from, _)| from as usize)
    }

    #[inline]
    fn charge(&self, bytes: u64) -> bool {
        self.read.set(self.read.get() + bytes);
        self.read.get() <= wgsl_rules::MAX_READ_BYTES
    }
}

/// Baseline: copies the source with each comment as a space, splits the copy into a list of tokens, then runs the
/// same rules. Returns the bytes it read: the source, the copy and the tokens that the rules take from the list.
fn scan_wgsl_token_list(src: &str, text: &mut Vec<u8>, spans: &mut Vec<(u32, u32)>) -> (WgslMetrics, u64) {
    text.clear();
    spans.clear();
    let b = src.as_bytes();
    let (mut i, mut depth, mut lines) = (0usize, 0u32, 1usize);
    while i < b.len() {
        lines += usize::from(b[i] == b'\n');
        let pair = &b[i..(i + 2).min(b.len())];
        if pair == b"/*" {
            (depth, i) = (depth + 1, i + 2);
        } else if depth > 0 && pair == b"*/" {
            (depth, i) = (depth - 1, i + 2);
            text.push(b' ');
        } else if depth > 0 {
            i += 1;
        } else if pair == b"//" {
            i = (i..b.len()).find(|&at| is_wgsl_line_break(&b[at..])).unwrap_or(b.len());
        } else {
            text.push(b[i]);
            i += 1;
        }
    }
    let mut at = 0usize;
    while at < text.len() {
        let from = at;
        let first = text[at];
        at += 1;
        if first.is_ascii_whitespace() || first == 0x0B {
            continue;
        }
        let number = first.is_ascii_digit() || (first == b'.' && text.get(at).is_some_and(u8::is_ascii_digit));
        if number || WGSL_IS_IDENT[first as usize] {
            while at < text.len() {
                let c = text[at];
                let in_number = number && (c == b'.' || (matches!(c, b'+' | b'-') && is_wgsl_exponent(&text[from..at])));
                if !WGSL_IS_IDENT[c as usize] && !in_number {
                    break;
                }
                at += 1;
            }
        }
        spans.push((from as u32, at as u32));
    }
    let read = Cell::new((src.len() + text.len()) as u64);
    let m = check_wgsl_rules(&mut WgslTokenList { text, spans: spans.iter(), read: &read });
    (finish_wgsl_metrics(m, src.len(), lines, depth > 0), read.get())
}

fn find_transfer_wgsl_files() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let src_dir = Path::new(file!()).parent().unwrap_or_else(|| Path::new("."));
    let bin_dirs = [
        PathBuf::from("designs/tools/transfer/src/bin"),
        PathBuf::from("transfer/src/bin"),
        src_dir.join("transfer/src/bin"),
    ];
    for dir in &bin_dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            let mut paths: Vec<PathBuf> = rd
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("wgsl"))
                .collect();
            paths.sort();
            for p in paths {
                if let Ok(content) = fs::read_to_string(&p) {
                    let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("unknown.wgsl");
                    out.push((format!("transfer/{fname}"), content));
                }
            }
            if !out.is_empty() {
                break;
            }
        }
    }
    let extras: &[(&str, &str, &str, &str)] = &[
        (
            "transfer/bloom.wgsl",
            "designs/tools/transfer/src/bloom.wgsl",
            "transfer/src/bloom.wgsl",
            "transfer/src/bloom.wgsl",
        ),
        (
            "transfer/glyphs/filter.wgsl",
            "designs/tools/transfer/src/bin/glyphs/filter.wgsl",
            "transfer/src/bin/glyphs/filter.wgsl",
            "transfer/src/bin/glyphs/filter.wgsl",
        ),
        (
            "graphics/overlay.wgsl",
            "designs/tools/graphics/src/overlay.wgsl",
            "graphics/src/overlay.wgsl",
            "graphics/src/overlay.wgsl",
        ),
    ];
    for &(label, p1, p2, p3) in extras {
        if let Ok(src) = fs::read_to_string(p1)
            .or_else(|_| fs::read_to_string(p2))
            .or_else(|_| fs::read_to_string(src_dir.join(p3)))
        {
            out.push((label.to_string(), src));
        }
    }
    out
}

fn verify_r12_synthetic_traps() {
    // Trap 1: Nested comments must NOT leak banned tokens (PROTO-H09)
    let nested_ok = "/* outer /* inner */ push_constant binding_array override subgroupAdd */ fn f() {}";
    let r_ok = scan_wgsl_fast(nested_ok);
    assert!(r_ok.core_passed && r_ok.banned_hits == 0);

    // Trap 2: Banned token outside comment MUST be caught
    let nested_bad = "/* c1 /* c2 */ still */ var<push_constant> pc: u32;";
    let r_bad = scan_wgsl_fast(nested_bad);
    assert!(!r_bad.core_passed && r_bad.banned_hits >= 1);

    // Each line break of WGSL ends a `//` comment, also those past ASCII.
    for end in ["\n", "\u{b}", "\u{c}", "\r", "\u{85}", "\u{2028}", "\u{2029}"] {
        assert!(!scan_wgsl_fast(&format!("// a{end}override K: u32 = 4u;")).core_passed);
    }

    // Trap 3: Catch PROTO-C01 `-0.0` bitcast on ANY variable name & allow `abs()` or `& 0x7fffffffu`
    let c01_bad = "fn bad_depth(depth_z: f32) -> bool { return bitcast<u32>(depth_z) > bitcast<u32>(496.0); }";
    let r_c01 = scan_wgsl_fast(c01_bad);
    assert!(r_c01.neg_zero_bitcast_hazards >= 1);
    let c01_ok = "fn ok_depth(depth_z: f32) -> bool { let canon = abs(depth_z); return bitcast<u32>(canon) > bitcast<u32>(496.0); }";
    assert_eq!(scan_wgsl_fast(c01_ok).neg_zero_bitcast_hazards, 0);

    // Trap 4: Catch PROTO-C02 NaN-leaky `< 0.0` even when `!` precedes it in `if`!
    let c02 = "fn f(flag: bool, tau: f32) -> f32 { if !flag && tau < 0.0 { return 0.0; } return tau; }";
    let r_c02 = scan_wgsl_fast(c02);
    assert!(r_c02.nan_leaky_lt_zero_hazards >= 1);
    let c02_ok = "fn g(tau: f32) -> f32 { if !(tau >= 0.0) { return 0.0; } return tau; }";
    assert_eq!(scan_wgsl_fast(c02_ok).nan_leaky_lt_zero_hazards, 0);

    // Trap 5: Catch whitespace `var <uniform>` AND vec3h/vec4h/mat2x2h/vec3<f16> non-16B stride!
    let bad_u = "struct BadU { ptes: array<u32, 512>, zb: array<vec3h, 64>, m: array<mat2x2h, 32>, v: array<vec4<f16>, 16>, }\n@group(0) @binding(0) var <uniform> u_bad: BadU;";
    let r_bad_u = scan_wgsl_fast(bad_u);
    assert!(!r_bad_u.core_passed && r_bad_u.uniform_stride_violations >= 1 && r_bad_u.ubos == 1);

    // Trap 6: Catch `const` half-precision `vec2h` / `0.5h` `fma` (PROTO-H10)
    let bad_h = "const c_bad = fma(vec2h(1.0h), vec2h(0.5h), vec2h(0.25h));";
    let r_bad_h = scan_wgsl_fast(bad_h);
    assert!(!r_bad_h.core_passed && r_bad_h.banned_hits >= 1);

    // Trap 7..11: Forward-declared uniform struct, nested struct, enable f16, mat3x2h, whitespace/select < 0.0
    assert!(scan_wgsl_fast("@group(0) @binding(0) var<uniform> u: LateBad;\nstruct LateBad { a: array<u32, 64> }").uniform_stride_violations >= 1);
    assert!(scan_wgsl_fast("struct In { a: array<u32, 64> }\nstruct Out { x: In }\n@group(0) @binding(0) var<uniform> u: Out;").uniform_stride_violations >= 1);
    assert!(scan_wgsl_fast("enable f16;\nfn f() -> f32 { return 1.0; }").banned_hits >= 1);
    assert!(!scan_wgsl_fast("struct M { m: array<mat3x2h, 4> }\n@group(0) @binding(0) var<uniform> u: M;").core_passed);
    assert!(scan_wgsl_fast("fn s(x: f32) -> f32 { return select(0.0, x, x<\t\n0.0); }").nan_leaky_lt_zero_hazards >= 1);

    let uniform = |structs: &str, ty: &str| scan_wgsl_fast(&format!("{structs}\n@group(0) @binding(0) var<uniform> u: {ty};"));
    // Trap 12: strides and offsets follow the WGSL layout, not the sum of the member sizes.
    for (structs, ty) in [
        ("struct P { a: f32, b: vec2<f32>, c: f32 }", "array<P, 4>"),
        ("struct P { a: f32, @size(16) b: f32 }", "array<P, 4>"),
        ("struct P { a: vec2f, b: array<mat2x2f, 2> }", "P"),
        ("struct I { a: vec3f, } struct P { a: f32, b: I }", "array<array<f32, 4>, 2>"),
        ("struct I { a: f32 } struct P { a: I, b: f32 }", "P"),
        ("struct P { a: atomic<u32> }", "P"),
        ("struct P { a: array<vec4f> }", "P"),
        ("struct P { a: P }", "P"),
    ] {
        assert_eq!(uniform(structs, ty).uniform_stride_violations, 1, "{structs} {ty}");
    }
    for (structs, ty) in [
        ("struct P { a: vec3<f32>, b: f32 }", "array<P, 4>"),
        ("struct P { a: f32, @align(16) b: f32, }", "array<P, 4>"),
        ("struct P { @size(16) a: f32 }", "array<P, 4>"),
        ("struct I { a: vec4f, b: vec3f } struct P { a: f32, b: I, c: mat4x4<f32> }", "P"),
        ("struct P { a: vec2f }", "P"),
        ("struct I { a: f32 } struct P { a: I, b: vec4f }", "P"),
        ("const N = 4u; struct P { a: array<mat2x2f, (N + 1u)>, b: vec2f }", "P"),
    ] {
        assert!(uniform(structs, ty).core_passed, "{structs} {ty}");
    }

    // Trap 13: a 17th struct does not fit the table, and an alias is not followed.
    let many: String = (0..16).map(|i| format!("struct S{i} {{ a: vec4f }}\n")).collect();
    assert!(uniform(&many, "S15").core_passed);
    assert!(!uniform(&format!("{many}struct Bad {{ a: array<u32, 4> }}"), "Bad").core_passed);
    assert!(!uniform(&format!("{many}struct Unused {{ a: f32 }}"), "S15").core_passed);
    assert!(!uniform("struct B { a: array<u32, 4> }\nalias U = B;", "U").core_passed);
    assert!(!uniform("alias W = u32;\nstruct B { a: array<W, 4> }", "B").core_passed);

    // Trap 14: comments and line breaks between the words change nothing.
    let hidden = scan_wgsl_fast("@group(0) @binding(0) var/*c*/<uniform> u: array<u32, 64>;");
    assert_eq!((hidden.ubos, hidden.uniform_stride_violations), (1, 1));
    assert_eq!(scan_wgsl_fast("@group(0) @binding(0) var<uniform> u\n : array<u32, 64>;").uniform_stride_violations, 1);
    assert_eq!(scan_wgsl_fast("fn f(x: f32) -> bool { return x < /*c*/ 0.0; }").nan_leaky_lt_zero_hazards, 1);
    assert!(!scan_wgsl_fast("// c\rvar<immediate> x: u32;").core_passed);
    assert!(!scan_wgsl_fast("fn f() {} /* open").core_passed);

    // Trap 15: the whole subgroup and quad families, and both names of the immediate address space.
    for bad in ["var<immediate> pc: u32;", "fn f() { _ = quadSwapX(1.0); }", "@vertex fn quad() {}", "fn f() { let quad_size = 1.0; }", "fn f() { _ = subgroupBroadcastFirst(1u); }", "fn f(@builtin(subgroup_size) s: u32) {}", "fn f(@builtin(num_subgroups) s: u32) {}", "const c = 0.5h;", "var<private>\u{2028}x: u32;"] {
        assert_eq!(scan_wgsl_fast(bad).banned_hits, 1, "{bad}");
    }
    assert_eq!(scan_wgsl_fast("const QUAD = 1u; fn my_quad() {}").banned_hits, 0);

    // 16 textures and a helper with a texture parameter pass, a 17th texture does not, also not behind an alias.
    let textures = |count: u32, ty: &str| (0..count).map(|i| format!("@group(0) @binding({i}) var t{i}: {ty};\n")).collect::<String>();
    let helper = "fn load(t: texture_2d<f32>) -> vec4f { return textureLoad(t, vec2u(0), 0); }";
    let sixteen = scan_wgsl_fast(&(textures(16, "texture_2d<f32>") + helper));
    assert!(sixteen.core_passed && sixteen.textures == 16);
    assert!(!scan_wgsl_fast(&textures(17, "texture_2d<f32>")).core_passed);
    let hidden = scan_wgsl_fast(&format!("alias T = texture_2d<f32>;\n{}", textures(17, "T")));
    assert!(!hidden.core_passed && hidden.banned_hits == 1);

    // Trap 16: every way to write the comparison, and what only looks like it.
    for test in ["x <= 0.0", "0.0 > x", "0.0 >= x", "x < 0.", "x < 0f", "x < .0", "x<-0.0", "x < 0e0", "x < 0.00f", "0.0f>x", "all(v < vec3f(0.0))", "any(vec2<f32>(0.0) > v)", "all(v <= vec4<f32>(0.0, 1.0, 0.0, 0.0))"] {
        assert_eq!(scan_wgsl_fast(&format!("fn f() -> bool {{ return {test}; }}")).nan_leaky_lt_zero_hazards, 1, "{test}");
    }
    for test in ["!(x > 0.0)", "x < 0.05", "0.5 > x", "x >= 0.0", "i < 0", "max(x, 0.0) > y", "a << 0u", "x < 1.0e-5", "0.0 < x"] {
        assert_eq!(scan_wgsl_fast(&format!("fn f() -> bool {{ return {test}; }}")).nan_leaky_lt_zero_hazards, 0, "{test}");
    }

    // Trap 17: what can be -0.0 inside a bitcast. Metal's fast math removes `+ 0.0`.
    let hazards = |body: &str| scan_wgsl_fast(&format!("fn f(x: f32) -> u32 {{ {body} }}")).neg_zero_bitcast_hazards;
    for bad in ["return bitcast<u32>(x + 0.0);", "return bitcast<u32>(max(x, -1.0));", "return bitcast<u32>(max(x, 0.0));", "return bitcast<u32>(clamp(x, 0.0, 1.0));", "return bitcast<u32>(-abs(x));", "let c = x + 0.0; return bitcast<u32>(c);", "let c = abs(x); { let c = x; return bitcast<u32>(c); }", "return bitcast<u32>(0.0);",
        // The innermost declaration decides, up to the end of its block. A variable is never safe.
        "let c = x; { let c = abs(x); } return bitcast<u32>(c);", "let c = abs(x); { var c = x; return bitcast<u32>(c); }", "let c = abs(x); { var<function> c: f32 = x; return bitcast<u32>(c); }",
        "let c = abs(x); for (var c = x; c < 9.0; c += 1.0) { return bitcast<u32>(c); }", "for (let x = abs(x); ;) { break; } return bitcast<u32>(x);", "let c = abs(x); { const c = 0.0; return bitcast<u32>(c); }", "var c = abs(x); c = x; return bitcast<u32>(c);"] {
        assert_eq!(hazards(bad), 1, "{bad}");
    }
    for good in ["return bitcast<u32>(abs(x));", "return bitcast<u32>(max(x, 1.0e-6));", "return bitcast<u32>(clamp(x * (x + 1.0), 0.5, 2.0));", "return bitcast<u32>(x) & 0x7fffffffu;", "return 0x7FFFFFFFu & bitcast<u32>(x);", "let c: f32 = max(0.001, x); return bitcast<u32>(c);", "return bitcast<u32>(i32(x));",
        "let c = abs(x); { let c = x; } return bitcast<u32>(c);", "let c = abs(x); { var c = x; } return bitcast<u32>(c);", "let c = abs(x); for (var c = x; c < 9.0; c += 1.0) { } return bitcast<u32>(c);", "const c = 2.0; if x > 1.0 { return bitcast<u32>(c); }"] {
        assert_eq!(hazards(good), 0, "{good}");
    }
    // A declaration that finds the table of 16 names full still hides the outer one.
    let full: String = (0..15).map(|i| format!("let n{i} = 1.0; ")).collect();
    assert_eq!(hazards(&format!("let c = abs(x); {full} return bitcast<u32>(c);")), 0);
    assert_eq!(hazards(&format!("let c = abs(x); {full} {{ let c = x; return bitcast<u32>(c); }}")), 1);
    assert_eq!(hazards(&format!("{full} let a = 1.0; let c = abs(x); return bitcast<u32>(c);")), 1, "what does not fit is not trusted");
}

fn bench_r12_wgsl_contract_gate() -> (KernelResult, Vec<WgslAuditReport>) {
    verify_r12_synthetic_traps();

    let transfer_files = find_transfer_wgsl_files();
    assert!(
        transfer_files.len() >= 11,
        "expected >= 11 corpus WGSLs (8 transfer/bin + bloom + glyphs/filter + overlay), found {}",
        transfer_files.len()
    );
    let mut reports = Vec::new();
    let mut embedded_all_ok = true;
    for ew in EMBEDDED_WGSL_KERNELS {
        let rep = scan_wgsl_single_pass(ew.filename, ew.source);
        assert!(!ew.stage.is_empty());
        if !rep.m.core_passed || rep.m.neg_zero_bitcast_hazards > 0 || rep.m.nan_leaky_lt_zero_hazards > 0 {
            embedded_all_ok = false;
        }
        reports.push(rep);
    }
    let mut transfer_core_ok = true;
    for (name, src) in &transfer_files {
        let rep = scan_wgsl_single_pass(name, src);
        if !rep.m.core_passed || rep.m.neg_zero_bitcast_hazards > 0 || rep.m.nan_leaky_lt_zero_hazards > 0 {
            transfer_core_ok = false;
        }
        reports.push(rep);
    }
    assert!(embedded_all_ok, "R12 embedded WGSL shader failed contract gate!");
    assert!(transfer_core_ok, "R12 transfer/overlay WGSL shader failed WebGPU-Core contract gate!");

    // Verify struct byte sizes across all 9 EMBEDDED_WGSL_KERNELS
    assert_eq!(EMBEDDED_WGSL_KERNELS[0].expected_struct_bytes, size_of::<MeshletCullDesc32>());
    assert_eq!(EMBEDDED_WGSL_KERNELS[1].expected_struct_bytes, size_of::<HeroLightRig16>());
    assert_eq!(EMBEDDED_WGSL_KERNELS[2].expected_struct_bytes, size_of::<LocalLight64>());
    assert_eq!(EMBEDDED_WGSL_KERNELS[3].expected_struct_bytes, size_of::<VsmPte64>());
    assert_eq!(EMBEDDED_WGSL_KERNELS[4].expected_struct_bytes, size_of::<GiMoment4>());
    assert_eq!(EMBEDDED_WGSL_KERNELS[5].expected_struct_bytes, size_of::<Post17dUniforms16>());
    assert_eq!(EMBEDDED_WGSL_KERNELS[6].expected_struct_bytes, size_of::<QuantVtxTier0_12>());
    assert_eq!(EMBEDDED_WGSL_KERNELS[7].expected_struct_bytes, size_of::<MaterialParamBlock128>());
    assert_eq!(EMBEDDED_WGSL_KERNELS[8].expected_struct_bytes, size_of::<VsmPageTable7680>());

    const ITERS: usize = 80;
    let (mut text, mut spans) = (Vec::with_capacity(4096), Vec::with_capacity(4096));
    // Both scanners must agree on every shader, whatever the checks above made of it.
    let sources = EMBEDDED_WGSL_KERNELS.iter().map(|ew| ew.source).chain(transfer_files.iter().map(|(_, src)| src.as_str()));
    for (src, rep) in sources.zip(&reports) {
        assert_eq!(scan_wgsl_token_list(src, &mut text, &mut spans).0, rep.m, "R12 scanners disagree on {}", rep.name);
    }
    let hits = |m: &WgslMetrics| u64::from(m.textures + m.ssbos + m.ubos + m.banned_hits);
    let mut base_bytes_scanned = 0u64;
    let mut opt_bytes_scanned = 0u64;
    let mut base_peak_scratch = 0u64;
    let mut opt_peak_scratch = 0u64;

    let mut run_base = || -> u64 {
        let mut acc = 0u64;
        let mut scanned = 0u64;
        let mut peak = 0usize;
        for _ in 0..ITERS {
            for ew in EMBEDDED_WGSL_KERNELS {
                let (m, bytes) = scan_wgsl_token_list(ew.source, &mut text, &mut spans);
                acc = acc.wrapping_add(hits(black_box(&m)));
                peak = peak.max(text.len() + spans.len() * 8);
                scanned += bytes;
            }
        }
        base_bytes_scanned = scanned;
        base_peak_scratch = (peak + size_of::<WgslTables<'_, WgslTokenList<'_>>>()) as u64;
        acc
    };

    let mut run_opt = || -> u64 {
        let mut acc = 0u64;
        let mut scanned = 0u64;
        for _ in 0..ITERS {
            for ew in EMBEDDED_WGSL_KERNELS {
                let (m, bytes) = scan_wgsl_counted(ew.source);
                acc = acc.wrapping_add(hits(black_box(&m)));
                scanned += bytes;
            }
        }
        opt_bytes_scanned = scanned;
        opt_peak_scratch = size_of::<WgslTables<'_, WgslLexer<'_>>>() as u64;
        acc
    };

    let (base_us, opt_us) = bench_paired_us(&mut run_base, &mut run_opt);

    let cpu_cut = (1.0 - opt_us / base_us) * 100.0;
    let work_cut = (1.0 - opt_bytes_scanned as f64 / base_bytes_scanned as f64) * 100.0;
    let mem_cut = (1.0 - opt_peak_scratch as f64 / base_peak_scratch as f64) * 100.0;
    let inv_ok = embedded_all_ok && transfer_core_ok && transfer_files.len() >= 11;

    let digest = digest_r12(&reports, EMBEDDED_WGSL_KERNELS.len());

    let kr = KernelResult {
        id: "R12",
        name: "wgsl_contract_gate",
        baseline_us: base_us,
        opt_us,
        baseline_work: base_bytes_scanned as u64,
        v2_work: opt_bytes_scanned as u64,
        baseline_bytes: base_peak_scratch as u64,
        v2_bytes: opt_peak_scratch as u64,
        cpu_reduction_pct: cpu_cut,
        work_reduction_pct: work_cut,
        mem_reduction_pct: mem_cut,
        parity_note: format!(
            "{} embedded + {} corpus WGSLs clean (0 banned, 0 C01/C02, 0 stride violations)",
            EMBEDDED_WGSL_KERNELS.len(),
            transfer_files.len()
        ),
        digest,
        invariant_ok: inv_ok,
    };
    (kr, reports)
}

// ===========================================================================
// Suite Runner, --dump-wgsl Exporter & CLI Entry Point
// ===========================================================================

fn run_kernel_by_id(id: &str) -> Option<(KernelResult, Vec<WgslAuditReport>)> {
    match id {
        "R1" => Some((bench_r1_frame_graph_v2_pso(), Vec::new())),
        "R2" => Some((bench_r2_cluster_cull_v2(), Vec::new())),
        "R3" => Some((bench_r3_draw_sort_v2(), Vec::new())),
        "R4" => Some((bench_r4_bindless_table_v2_hero_rig(), Vec::new())),
        "R5" => Some((bench_r5_light_cluster_v2(), Vec::new())),
        "R6" => Some((bench_r6_vsm_cache_v2(), Vec::new())),
        "R7" => Some((bench_r7_gi1_v3_radiance_chebyshev(), Vec::new())),
        "R8" => Some((bench_r8_atmo_lut_v2_tsr_17d(), Vec::new())),
        "R9" => Some((bench_r9_meshlet_dag_v2(), Vec::new())),
        "R10" => Some((bench_r10_terrain_clipmap_v2_impostor(), Vec::new())),
        "R11" => Some((bench_r11_mat_stream_vfx_ui_safety_v2(), Vec::new())),
        "R12" => {
            let (kr, reps) = bench_r12_wgsl_contract_gate();
            Some((kr, reps))
        }
        _ => None,
    }
}

fn run_all_kernels() -> (Vec<KernelResult>, Vec<WgslAuditReport>, u64) {
    let (r12, wgsl_reports) = bench_r12_wgsl_contract_gate();
    let results = vec![
        bench_r1_frame_graph_v2_pso(),
        bench_r2_cluster_cull_v2(),
        bench_r3_draw_sort_v2(),
        bench_r4_bindless_table_v2_hero_rig(),
        bench_r5_light_cluster_v2(),
        bench_r6_vsm_cache_v2(),
        bench_r7_gi1_v3_radiance_chebyshev(),
        bench_r8_atmo_lut_v2_tsr_17d(),
        bench_r9_meshlet_dag_v2(),
        bench_r10_terrain_clipmap_v2_impostor(),
        bench_r11_mat_stream_vfx_ui_safety_v2(),
        r12,
    ];
    let mut master = Digest::new();
    for r in &results {
        master.push_u64(r.digest);
    }
    (results, wgsl_reports, master.finish())
}

fn dump_embedded_wgsl(dir: &Path) -> Result<usize, String> {
    fs::create_dir_all(dir).map_err(|e| format!("create_dir_all failed: {e}"))?;
    for ew in EMBEDDED_WGSL_KERNELS {
        let p = dir.join(ew.filename);
        fs::write(&p, ew.source).map_err(|e| format!("write {} failed: {e}", p.display()))?;
    }
    Ok(EMBEDDED_WGSL_KERNELS.len())
}

fn check_abi_layouts() -> String {
    let fields: usize = GPU_LAYOUTS.iter().map(|(_, fields)| fields.len()).sum();
    format!("RenderCore v2 ABI: size, alignment and {fields} field offsets of {} GPU structs proven at compile time", GPU_LAYOUTS.len())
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

fn main() {
    exit_1_on_panic();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut as_json, mut check_abi) = (false, false);
    let mut single_id: Option<String> = None;
    let mut dump_dir: Option<String> = None;
    let mut dfg_dir: Option<String> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--json" => as_json = true,
            "--text" => as_json = false,
            "--check-abi" => check_abi = true,
            "--kernel" | "--gate" | "--dump-wgsl" | "--dump-dfg" => {
                let Some(value) = rest.next() else {
                    eprintln!("error: {arg} requires a value");
                    std::process::exit(2);
                };
                if arg == "--dump-dfg" {
                    dfg_dir = Some(value.clone());
                } else if arg == "--dump-wgsl" {
                    dump_dir = Some(value.clone());
                } else {
                    single_id = Some(value.to_ascii_uppercase());
                }
            }
            other => {
                eprintln!("error: unknown argument {other:?}");
                std::process::exit(2);
            }
        }
    }
    if let Some(dir) = dfg_dir {
        match dfg::audit(Some(Path::new(&dir))) {
            Ok([ml, lut]) => println!("Wrote dfg.rg16f and dfg.csv to {dir}. Channel RMSE ML={ml:.8} LUT={lut:.8}"),
            Err(e) => {
                eprintln!("error: DFG output failed: {e}");
                std::process::exit(2);
            }
        }
        return;
    }
    if let Some(dir_arg) = dump_dir {
        match dump_embedded_wgsl(Path::new(&dir_arg)) {
            Ok(n) => {
                println!("Dumped {n} embedded WebGPU-Core WGSL kernels to {dir_arg}");
                return;
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(2);
            }
        }
    }
    if check_abi {
        println!("{}", check_abi_layouts());
        return;
    }

    let (results, wgsl_reports, state_digest) = if let Some(ref kid) = single_id {
        let Some((kr, reps)) = run_kernel_by_id(kid) else {
            eprintln!("error: unknown kernel id {kid:?} (expected R1..R12)");
            std::process::exit(2);
        };
        let mut master = Digest::new();
        master.push_u64(kr.digest);
        (vec![kr], reps, master.finish())
    } else {
        run_all_kernels()
    };

    let all_pass = (single_id.is_some() || results.len() == 12) && results.iter().all(correct_ok);

    if as_json {
        println!("{{");
        println!("  \"suite\": \"render_core_v2\",");
        println!("  \"schema_version\": 1,");
        println!("  \"all_passed\": {all_pass},");
        println!("  \"savings_target_pct\": {SAVINGS_TARGET_PCT:.1},");
        println!("  \"overall_state_digest\": \"0x{state_digest:016x}\",");
        println!("  \"state_digest\": \"0x{state_digest:016x}\",");
        println!("  \"kernels\": [");
        for (i, r) in results.iter().enumerate() {
            let comma = if i + 1 < results.len() { "," } else { "" };
            println!(
                "    {{\"id\": \"{}\", \"name\": \"{}\", \"baseline_us\": {:.3}, \"opt_us\": {:.3}, \"cpu_reduction_pct\": {:.2}, \"baseline_work\": {}, \"v2_work\": {}, \"work_reduction_pct\": {:.2}, \"baseline_bytes\": {}, \"v2_bytes\": {}, \"mem_reduction_pct\": {:.2}, \"baseline\": \"{}\", \"savings\": \"{}\", \"digest\": \"0x{:016x}\", \"invariant_ok\": {}, \"parity\": \"{}\", \"passed\": {}}}{}",
                r.id,
                r.name,
                r.baseline_us,
                r.opt_us,
                r.cpu_reduction_pct,
                r.baseline_work,
                r.v2_work,
                r.work_reduction_pct,
                r.baseline_bytes,
                r.v2_bytes,
                r.mem_reduction_pct,
                json_escape(baseline(r.id)),
                kernel_label(r),
                r.digest,
                r.invariant_ok,
                json_escape(&r.parity_note),
                correct_ok(r),
                comma
            );
        }
        println!("  ],");
        println!("  \"wgsl_contracts\": [");
        for (i, w) in wgsl_reports.iter().enumerate() {
            let comma = if i + 1 < wgsl_reports.len() { "," } else { "" };
            println!(
                "    {{\"name\": \"{}\", \"bytes\": {}, \"lines\": {}, \"textures\": {}, \"ssbos\": {}, \"ubos\": {}, \"banned_hits\": {}, \"uniform_stride_violations\": {}, \"neg_zero_bitcast_hazards\": {}, \"nan_leaky_lt_zero_hazards\": {}, \"passed\": {}}}{}",
                json_escape(&w.name),
                w.m.bytes,
                w.m.lines,
                w.m.textures,
                w.m.ssbos,
                w.m.ubos,
                w.m.banned_hits,
                w.m.uniform_stride_violations,
                w.m.neg_zero_bitcast_hazards,
                w.m.nan_leaky_lt_zero_hazards,
                w.m.core_passed,
                comma
            );
        }
        println!("  ]");
        println!("}}");
    } else {
        println!("Sapphire M7 RenderCore v2 — 12-Kernel SOTA Benchmark, ABI & WGSL Contract Suite");
        println!("overall_state_digest=0x{state_digest:016x}");
        println!("State Digest: 0x{state_digest:016x}");
        println!("{:-<124}", "");
        println!(
            "{:<4} | {:<28} | {:>9} | {:>9} | {:>7} | {:>8} | {:>8} | {}",
            "ID", "Kernel", "Base(us)", "Opt(us)", "CPU%", "Work%", "Mem%", "Parity & Gates"
        );
        println!("{:-<124}", "");
        for r in &results {
            println!(
                "{:<4} | {:<28} | {:>9.2} | {:>9.2} | {:>+6.1}% | {:>+7.1}% | {:>+7.1}% | {} [{}, {} ({})]",
                r.id,
                r.name,
                r.baseline_us,
                r.opt_us,
                -r.cpu_reduction_pct,
                -r.work_reduction_pct,
                -r.mem_reduction_pct,
                r.parity_note,
                if correct_ok(r) { "PASS" } else { "FAIL" },
                kernel_label(r),
                baseline(r.id)
            );
        }
        println!("{:-<124}", "");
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
// Exhaustive Unit & Negative-Control Proofs (`rustc --test --test-threads=1`)
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t76_r2_clipped_tiles_and_pixel_centers_match_scalar_rounding() {
        let check = |lo: f32, hi: f32| {
            for last in [0, 35, 63, i32::MAX as usize] {
                assert_eq!(hiz_tile(lo, last), (det_floor_i32(lo).max(0) as usize).min(last));
            }
            let expected = det_ceil_i32(lo - 0.5) > det_floor_i32(hi - 0.5);
            assert_eq!(misses_pixel_center(lo, hi), expected, "{lo:?}..{hi:?}");
        };
        let special = [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, f32::MIN, f32::MAX, -0.0, 0.0, 0.5,
                       8_388_608.0, 16_777_216.0, i32::MIN as f32, i32::MAX as f32];
        for lo in special {
            for hi in special { check(lo, hi); }
        }
        for i in -64..=1280 {
            let center = i as f32 + 0.5;
            for lo in [center.next_down(), center, center.next_up()] {
                for hi in [center.next_down(), center, center.next_up()] { check(lo, hi); }
            }
        }
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x2076);
        for _ in 0..32_768 {
            check(f32::from_bits(rng.next_u32()), f32::from_bits(rng.next_u32()));
        }
    }

    #[test]
    fn t77_r2_dirty_rows_match_individual_tile_scans() {
        let mut rows = [0u64; 36];
        for y in [0, 18, 35] {
            for x in 0..64 {
                rows[y] = 1 << x;
                for x0 in 0..64 {
                    for x1 in x0..64 {
                        assert_eq!(dirty_rect_64(&rows, x0, 0, x1, 35), (x0..=x1).contains(&x));
                    }
                }
            }
            rows[y] = 0;
        }
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x2077);
        for _ in 0..256 {
            for row in &mut rows { *row = rng.next_u64() & rng.next_u64() & rng.next_u64(); }
            for y0 in 0..36 {
                let y1 = y0 + rng.next_u32() as usize % (36 - y0);
                let x0 = rng.next_u32() as usize % 64;
                let x1 = x0 + rng.next_u32() as usize % (64 - x0);
                let expected = (y0..=y1).any(|y| (x0..=x1).any(|x| (rows[y] >> x) & 1 != 0));
                assert_eq!(dirty_rect_64(&rows, x0, y0, x1, y1), expected);
            }
        }
    }

    #[test]
    fn t78_r2_short_cone_test_matches_full_distance_at_strict_edges() {
        let check = |c: [f32; 3], r: f32, axis: [f32; 3], cutoff: f32| {
            let d2 = v3_dot(c, c);
            let old = cutoff >= 0.0 && cutoff < 1.0 && d2 > r * r
                && v3_dot(c, axis) > cutoff * det_sqrt_f32(d2) + r * (1.0 + cutoff);
            assert_eq!(cone_backface_cull_safe(c, r, axis, cutoff), old);
        };
        for cutoff in [-0.1, 0.0, 0.25, 0.5, 0.75, 1.0f32.next_down(), 1.0, f32::NAN] {
            for r in [0.0, 0.1, 0.5, 1.0, f32::INFINITY, f32::NAN] {
                let guard = r * (1.0 + cutoff);
                for edge in [guard, cutoff + guard] {
                    for dot in [edge.next_down(), edge, edge.next_up()] {
                        check([0.0, 0.0, 1.0], r, [0.0, 0.0, dot], cutoff);
                    }
                }
            }
        }
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x2078);
        for _ in 0..8192 {
            let c = std::array::from_fn(|_| rng.f32_range(-20.0, 20.0));
            let axis = std::array::from_fn(|_| rng.f32_range(-1.0, 1.0));
            check(c, rng.f32_range(0.0, 4.0), axis, rng.f32_range(0.0, 1.0));
        }
    }

    #[test]
    fn t79_r3_cold_buffer_ownership_follows_radix_parity() {
        let mut sc = RadixScratch::new();
        let (mut keys, mut scratch) = (vec![11; 64], vec![22; 64]);
        for (bits, expected_passes) in [(u64::MAX, 7), (0, 0), (1, 1), (1 | (1 << 63), 2)] {
            let mut src = [0; 64];
            src[0] = bits;
            let passes = sort_cold_draws(&src, &mut keys, &mut scratch, &mut sc);
            assert_eq!(passes, expected_passes);
            src.sort();
            assert_eq!(keys, src);
            keys.fill(33);
        }
    }

    #[test]
    fn t80_r3_bundle_repair_matches_radix_and_standard_order() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x3079);
        let mut sc = RadixScratch::new();
        let mut a = [0; 64];
        let mut b = [0; 64];
        for n in 0..=64 {
            for mode in 0..6 {
                let mut keys: Vec<_> = (0..n as u64).map(|i| match mode {
                    0 => i,
                    1 => u64::MAX - i, // exceeds the insertion budget
                    2 => u64::MAX,
                    3 => rng.next_u64() & 7,
                    4 => i ^ 1,
                    _ => rng.next_u64(),
                }).collect();
                let (in_b, _) = radix_sort_draw_keys64(&keys, &mut a, &mut b, &mut sc);
                let mut expected = keys.clone();
                expected.sort();
                repair_draw_bundle(&mut keys);
                assert_eq!(keys, expected);
                assert_eq!(keys, if in_b { &b[..n] } else { &a[..n] });
            }
        }
    }

    #[test]
    fn t81_r3_every_edited_frame_matches_global_sort_including_depth_ties() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x3080);
        let mut keys: Vec<_> = (0..512).rev().map(|ord| {
            pack_draw_key64(0, (ord / 64) as u8, 0, 0, (rng.next_u32() & 0x3fff) as u16, ord)
        }).collect();
        keys.sort();
        let mut expected = keys.clone();
        for frame in 0..64 {
            let dirty = if frame % 4 == 0 { 255 } else { rng.next_u32() & 255 };
            let depths: [u32; 512] = std::array::from_fn(|_| if frame % 3 == 0 { 0 } else { rng.next_u32() & 0x3fff });
            let edit = |key: &mut u64| {
                let depth = u64::from(depths[(*key & 0x3_ffff) as usize]);
                *key = (*key & !(0x3fff << 18)) | (depth << 18);
            };
            for key in &mut expected {
                if (dirty >> ((*key & 0x3_ffff) / 64)) & 1 != 0 { edit(key); }
            }
            expected.sort();
            for (c, bundle) in keys.chunks_exact_mut(64).enumerate() {
                if (dirty >> c) & 1 != 0 {
                    bundle.iter_mut().for_each(edit);
                    repair_draw_bundle(bundle);
                }
            }
            assert_eq!(keys, expected, "frame {frame}");
        }
    }

    #[test]
    fn t73_r4_unorm_and_hdr_codes_match_scalar_rounding() {
        let special = [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, -0.0, f32::from_bits(1), -1.0, 1.0, 65408.0, f32::MAX];
        for top in [127u8, 255] {
            let compare = |x: f32| {
                let old = det_round_f32(x.clamp(0.0, 1.0) * f32::from(top)) as u32;
                assert_eq!(rig_unorm(x, top), old);
            };
            for x in special { compare(x); }
            for i in 0..top {
                let tie = (f32::from(i) + 0.5) / f32::from(top);
                for x in [tie.next_down(), tie, tie.next_up()] { compare(x); }
            }
        }
        // Find the smallest usable shared exponent by direct scaling, without
        // inspecting the input exponent or using the binary32 addition trick.
        let check = |rgb: [f32; 3]| {
            let [r, g, b] = rgb.map(|c| if c.is_finite() { c.clamp(0.0, 65408.0) } else { 0.0 });
            let mut e = 0;
            while e < 31 && r.max(g).max(b) * pow2_f32(24 - e) >= 511.5 { e += 1; }
            let q = |x| det_round_rne_i32(x * pow2_f32(24 - e)) as u32;
            assert_eq!(pack_rgb9e5(rgb), ((e as u32) << 27) | (q(b) << 18) | (q(g) << 9) | q(r));
        };
        for x in special {
            for y in special { check([x, y, 0.0]); }
        }
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x4073);
        for e in 0..=31 {
            let step = pow2_f32(e - 24);
            let carry = 511.5 * step;
            for peak in [carry.next_down(), carry, carry.next_up()] {
                check([peak, 0.5 * step, 31.5 * step]);
            }
        }
        for _ in 0..16_384 {
            check(std::array::from_fn(|_| f32::from_bits(rng.next_u32())));
        }
    }

    #[test]
    fn t74_r4_oct24_matches_ordered_corner_search() {
        // Independent scalar projection, rounding, neighbor enumeration and decoder.
        fn scalar(n: [f32; 3]) -> u32 {
            let p = oct_encode_f32(n).map(|x| x * 2047.0);
            let rounded = p.map(det_round_f32);
            let bits = |x: i32, y: i32| (x as u32 & 4095) | ((y as u32 & 4095) << 12);
            if (p[0] - rounded[0]).abs().max((p[1] - rounded[1]).abs()) <= 0.34 {
                return bits(rounded[0] as i32, rounded[1] as i32);
            }
            let [x, y] = p.map(|a| det_floor_i32(a).clamp(-2047, 2046));
            let unit = v3_norm(n);
            let mut best = (f32::MAX, 0);
            for j in y..=y + 1 {
                for i in x..=x + 1 {
                    let decoded = oct_decode_f32([i as f32 / 2047.0, j as f32 / 2047.0]);
                    let d = v3_sub(unit, decoded);
                    let d2 = v3_dot(d, d);
                    if d2 < best.0 { best = (d2, bits(i, j)); }
                }
            }
            best.1
        }
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x4074);
        for i in 0..32_768 {
            let n = match i % 4 {
                0 => rng.unit_vec3(),
                1 => {
                    let offset = [0.34, 0.5, -0.34, -0.5][(i / 4) & 3];
                    oct_unfold_f32(std::array::from_fn(|_| ((rng.next_u32() % 4093) as f32 - 2046.0 + offset) / 2047.0))
                }
                2 => [rng.f32_range(-1.0, 1.0), -0.0, -1.0],
                _ => rng.unit_vec3().map(|x| x * pow2_f32(((i / 4) % 167) as i32 - 40)),
            };
            assert_eq!(pack_oct24(n), scalar(n), "{n:?}");
        }
    }

    #[test]
    fn t75_r4_dirty_batches_match_every_slot_even_across_invalid_keys() {
        for first in 0..64 {
            for len in 1..=64 - first {
                let mask = (u64::MAX >> (64 - len)) << first;
                assert_eq!(coalesce_two_spans(mask), [(first, len), (0, 0)]);
            }
        }
        let mut rows = [HeroRigUnpacked {
            key_dir: [0.0, 0.0, 1.0], weight: 0.5, key_tint: [1.0; 3], sss: 0.2,
            warm_rim: 0.4, cool_rim: 0.1, rim_tint_lut_id: 4, rim_tint_rgb: rim_tint_lut_entry(4),
            yaw_clamp: PI, angel: 0.1, bangs_shadow: 0.2, catchlight: 0.3, active: true,
        }; 64];
        let mut packed = [HeroLightRig16::default(); 64];
        let mut staged = packed;
        let mut legacy = [[0.0; 16]; 64];
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x4075);
        for frame in 0..1024 {
            let (dirty, full) = match frame % 8 {
                0 => (!0, !0),
                1 => (!0, 0),
                2 => (15 << (frame % 61), 0),
                3 => (15 << (frame % 61), !0),
                4 => (0, !0),
                5 => (0xf000_0000_0000_000f, 0x8000_0000_0000_0001),
                _ => (rng.next_u64(), rng.next_u64()),
            };
            for (i, r) in rows.iter_mut().enumerate() {
                if dirty & (1 << i) == 0 { continue; }
                r.key_dir = match (frame + i) % 43 {
                    0 => [0.0; 3],
                    1 => [f32::INFINITY; 3],
                    2 => [f32::NAN, 0.0, -1.0],
                    3 => [f32::MAX; 3],
                    4 => [0.6e-12, 0.6e-12, 0.0],
                    5 => [-0.0, 0.5, -1.0],
                    _ => rng.unit_vec3(),
                };
                r.weight = match (frame + i) % 43 {
                    9 => f32::from_bits(0x7f80_0001),
                    10 => f32::INFINITY,
                    _ => rng.f32_01(),
                };
                r.active = rng.next_u32() & 1 != 0;
                if full & (1 << i) != 0 {
                    r.sss = rng.f32_01();
                    r.rim_tint_lut_id = rng.next_u32() as u8;
                    r.key_tint = std::array::from_fn(|_| f32::from_bits(rng.next_u32()));
                    r.yaw_clamp = rng.f32_range(-1.0, 4.0);
                    r.catchlight = rng.f32_01();
                }
            }
            update_rig_rows(&mut packed, &rows, dirty, full, update_hero_rig16, update_hero_batch);
            update_rig_rows(&mut legacy, &rows, dirty, full, update_legacy_rig, update_legacy_batch);
            for (start, len) in coalesce_two_spans(dirty) {
                let range = start as usize..(start + len) as usize;
                staged[range.clone()].copy_from_slice(&packed[range]);
            }
            for (i, r) in rows.iter().enumerate() {
                assert_eq!(staged[i], pack_hero_rig16(r), "frame {frame} slot {i}");
                let mut scalar = [0.0; 16];
                update_legacy_rig(&mut scalar, r, true);
                assert_eq!(legacy[i][3].to_bits(), r.weight.to_bits());
                assert_eq!(legacy[i].map(f32::to_bits), scalar.map(f32::to_bits), "frame {frame} slot {i}");
            }
            assert_eq!(packed, staged);
        }
    }

    #[test]
    fn t67_r4_codec_boundaries_and_r9_r10_distance_match_newton() {
        // Multiplying a positive f32 by four shifts the binary64 seed by one exponent
        // and scales each Newton step by two. Cover all significands and both parities.
        for bits in 0.25f32.to_bits()..1.0f32.to_bits() {
            let x = f32::from_bits(bits);
            assert_eq!(x.sqrt().to_bits(), det_sqrt_f32(x).to_bits());
        }
        for x in [0.0, f32::from_bits(1), f32::MIN_POSITIVE, f32::MAX, f32::INFINITY] {
            assert_eq!(x.sqrt().to_bits(), det_sqrt_f32(x).to_bits());
        }
        for i in 0..2047 {
            let tie = i as f32 + 0.5;
            for x in [tie.next_down(), tie, tie.next_up()] {
                assert_eq!(round_oct24(x), det_round_f32(x) as i32);
                assert_eq!(round_oct24(-x), det_round_f32(-x) as i32);
            }
        }
        assert_eq!(round_oct24(f32::NAN), 0);
        for e in 0..=31 {
            let step = pow2_f32(e - 24);
            for i in 0..=511 {
                let tie = i as f32 + 0.5;
                for x in [tie.next_down(), tie, tie.next_up()] {
                    let word = pack_rgb9e5([256.0 * step, x * step, 0.0]);
                    let exponent = e + i32::from(x >= 511.5 && e < 31);
                    let scaled = x * pow2_f32(e - exponent);
                    assert_eq!((word >> 27) as i32, exponent);
                    assert_eq!(((word >> 9) & 511) as i32, det_round_rne_i32(scaled).min(511));
                }
            }
        }
    }

    #[test]
    fn t68_r4_history_is_per_frame_and_key_edits_clear_active() {
        let (mut views, mut arrays) = (DirectMappedEpochCache::new(), DirectMappedEpochCache::new());
        for epoch in 1..=3 {
            for f in 0..64 {
                let a = r4_history_handles::<false>(&mut views, f, epoch);
                let b = r4_history_handles::<true>(&mut arrays, f, epoch);
                for material in 0..2 {
                    let (v, t) = (a[material], b[material]);
                    assert_eq!(views.keys[v] & 7, (2 * (f % HISTORY_LAYERS) + material) as u64);
                    assert_eq!(arrays.keys[t] & 7, material as u64);
                    assert_eq!((views.generations[v], arrays.generations[t]), (epoch, epoch));
                }
            }
            assert_eq!((views.creations, arrays.creations), (8 * epoch, 2 * epoch));
        }
        let mut r = HeroRigUnpacked {
            key_dir: [0.0, 0.0, 1.0], weight: 0.5, key_tint: [1.0; 3], sss: 0.2,
            warm_rim: 0.4, cool_rim: 0.1, rim_tint_lut_id: 4, rim_tint_rgb: rim_tint_lut_entry(4),
            yaw_clamp: PI, angel: 0.1, bangs_shadow: 0.2, catchlight: 0.3, active: true,
        };
        let mut packed = pack_hero_rig16(&r);
        for d in [[0.0; 3], [f32::NAN; 3], [f32::INFINITY; 3], [1e-12, 0.0, 0.0], [-1.0, 0.0, 0.0]] {
            r.key_dir = d;
            update_hero_rig16(&mut packed, &r, false);
            assert_eq!(packed, pack_hero_rig16(&r));
            assert_eq!(unpack_hero_rig16(packed).active, d[0] == -1.0);
        }
        r.sss = 0.9;
        update_hero_rig16(&mut packed, &r, false);
        assert_ne!(packed, pack_hero_rig16(&r), "a scalar edit needs a full refresh");
        update_hero_rig16(&mut packed, &r, true);
        assert_eq!(packed, pack_hero_rig16(&r));
    }

    #[test]
    fn t69_r9_ordered_reuse_rejects_bad_indices_and_rebuilds_on_collision() {
        let input: [u8; 192] = std::array::from_fn(|i| (i & 63) as u8);
        let mut packed = pack_u8_local_ib(&input);
        let mut plain = input.map(u32::from);
        assert_eq!(r9_indices(&packed, true), Some(input));
        assert_eq!(r9_indices(&plain, false), Some(input));
        assert_eq!(r9_indices(&packed[1..], true), None);
        packed[7] |= 64 << 24;
        plain[7] = 256;
        assert_eq!(r9_indices(&packed, true), None);
        assert_eq!(r9_indices(&plain, false), None);
        let mut calls = 0;
        let mut terms = |base| {
            calls += 1;
            let mut values = [0.0; 64];
            values[0] = if base == 0 { 1e8 } else { -1e8 };
            values[1] = 1.0;
            MeshletTerms { values, count: if base == 0 { 1 } else { 2 } }
        };
        assert_eq!(r9_reduce([0, 64, 0, 64], &mut terms), (6, 1.0));
        assert_eq!(r9_reduce([0, 2048, 0, 2048], &mut terms), (6, 1.0));
        assert_eq!(calls, 2 + 4);
        assert_eq!(1e8f32 + (-1e8f32 + 1.0), 0.0, "pre-summing a block loses the final unit");
    }

    #[test]
    fn t70_r10_batched_heights_and_sparse_holes_match_scalar_slots() {
        let mut rng = SplitMix64::new(0x1070);
        for _ in 0..4096 {
            let points = std::array::from_fn(|_| [rng.f32_range(-65536.0, 65536.0), rng.f32_range(-65536.0, 65536.0)]);
            assert_eq!(bi4_heights(points).map(f32::to_bits), points.map(|[x, z]| (bi4_height(x, z) * 1e-3).to_bits()));
        }
        for v in [65537.0, -1e12, f32::MAX, f32::INFINITY, f32::NAN] {
            let y = bi4_heights([[v, 1.0]; 16])[0];
            let scalar = bi4_height(v, 1.0) * 1e-3;
            assert!(y.to_bits() == scalar.to_bits() || (y.is_nan() && scalar.is_nan()));
        }
        for mask in [0, 1, 0x8000, 0x7fff, 0x55aa, 0xffff] {
            let cluster = TreeClusterExact40 {
                anchor_x_q2: u16::MAX, anchor_z_q2: 0, alive_mask: mask,
                slots: std::array::from_fn(|_| rng.next_u32() as u16),
                ..Default::default()
            };
            let (mut got, mut want) = (0.37f32, 0.37f32);
            for i in 0..16 {
                if let Some((x, z, _, _)) = cluster.unpack_slot_q8(i) {
                    want += bi4_height(x as f32 / 256.0 - 640.0, z as f32 / 256.0 - 640.0) * 1e-3;
                }
            }
            assert_eq!(accumulate_cluster(&cluster, &mut got), u64::from(mask.count_ones()));
            assert_eq!(got.to_bits(), want.to_bits());
        }
    }

    #[test]
    fn t71_r10_crowd_tail_and_matched_impostor_control() {
        let mut rng = SplitMix64::new(0x1071);
        let mut crowd = vec![[0.0, 0.0], [0.0, 350.0], [9.0, 10.0], [f32::NAN, 1.0], [0.0, f32::INFINITY]];
        for _ in 0..2048 {
            crowd.push([rng.f32_range(-300.0, 300.0), rng.f32_range(0.1, 350.0)]);
        }
        for _ in 0..16 {
            crowd.push([0.5, 1.0]);
            let mut scalar = 0.3f32;
            let mut n = 0;
            for &[x, z] in &crowd {
                if x.abs() < z * 0.9 && z < 350.0 {
                    scalar += oct_barycentric_lookup([x / z, 0.2, 1.0], 16).1[0];
                    n += 1;
                }
            }
            let mut got = 0.3f32;
            assert_eq!(r10_crowd::<true>(&crowd, &mut got), n);
            assert_eq!(got.to_bits(), scalar.to_bits());
        }
        let matched = bench_r10_fixture::<true>();
        assert!(correct_ok(&matched));
        eprintln!("R10 identical impostor crowd, plants {:.3} us, clusters {:.3} us", matched.baseline_us, matched.opt_us);
    }

    #[test]
    fn t72_r12_fast_tokens_preserve_comments_positions_and_shared_read_budget() {
        let mut text = Vec::new();
        let mut spans = Vec::new();
        for gap in ["", " ", "  ", "\t", "\r\n", "\u{b}", " /* a /* b */ c */ ", " //c\n"] {
            for body in [
                "fn f(){let x=1.0;return bitcast<u32>(x)&0x7fffffffu;}",
                "fn f(){let x=0.;return bitcast<u32>(x);}", "var<push_constant> x:u32;",
                "fn f(){if x<.0{} if 0.0>x{} if x<-1.0e-8{}}", "fn f(){let x=0x1p-9;}",
            ] {
                let src = body.replace('=', &format!("{gap}={gap}")).replace('{', &format!("{{{gap}"));
                assert_eq!(scan_wgsl_fast(&src), scan_wgsl_token_list(&src, &mut text, &mut spans).0, "{src}");
            }
            let src = format!("{gap}abc{gap}/ 1.0e-3\n");
            let count = Cell::new(0);
            let mut t = WgslLexer::new(src.as_bytes(), &count);
            assert_eq!(t.token(), Some(b"abc".as_slice()));
            assert_eq!((t.at(), count.get()), (gap.len() + 3, gap.len() as u64 + 3));
            assert_eq!(t.token(), Some(b"/".as_slice()));
            assert_eq!(t.token(), Some(b"1.0e-3".as_slice()));
            assert_eq!(t.token(), None);
            assert_eq!((count.get(), t.lines), (src.len() as u64, 1 + src.matches('\n').count()));
        }
        let counter = Cell::new(wgsl_rules::MAX_READ_BYTES - 1);
        let mut t = WgslLexer::new(b" x y", &counter);
        assert_eq!(t.clone().token(), Some(b"x".as_slice()));
        assert_eq!(t.token(), None);
        assert_eq!((counter.get(), t.at()), (wgsl_rules::MAX_READ_BYTES + 1, 0));
    }

    #[test]
    fn t01_abi_table_names_every_gpu_struct_and_field() {
        // The table is proven at compile time. Here: no struct with a C layout, and no field of one, is missing from it.
        let source = include_str!("render_core_v2.rs");
        let mut found = 0;
        for block in source.split("\n#[repr(C, align(").skip(1) {
            let (head, body) = block.split_once(" {\n").expect("a struct body");
            let name = head.rsplit(' ').next().expect("a name");
            let body = body.split("\n}").next().expect("the end of the struct");
            let fields: Vec<&str> = body.lines().filter_map(|l| l.trim().strip_prefix("pub ")?.split_once(": ").map(|(f, _)| f)).collect();
            let (_, table) = GPU_LAYOUTS.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("{name} has no layout proof"));
            assert_eq!(fields, *table, "{name}");
            found += 1;
        }
        assert_eq!(found, GPU_LAYOUTS.len());
        assert!(check_abi_layouts().contains(&format!("{found} GPU structs")));
    }

    #[test]
    fn t02_det_floor_round_and_rne_exact() {
        assert_eq!(det_floor_i32(3.9), 3);
        assert_eq!(det_floor_i32(-0.1), -1);
        assert_eq!(det_floor_i32(-3.0), -3);
        assert_eq!(det_ceil_i32(3.1), 4);
        assert_eq!(det_ceil_i32(-0.1), 0);
        assert_eq!(det_ceil_i32(-3.0), -3);
        assert_eq!(det_floor_f32(-2.3), -3.0);
        assert_eq!(det_floor_f64(-2.3), -3.0);
        assert_eq!(det_round_f32(2.5), 3.0);
        assert_eq!(det_round_f32(-2.5), -3.0);
        let below_half = f32::from_bits(0x3EFF_FFFF);
        assert_eq!((det_round_f32(below_half), det_round_f32(-below_half)), (0.0, 0.0));
        for v in [0.5f32, -0.5, 1.5, 4_194_304.5, 8_388_607.5, -8_388_607.5, 8_388_609.0] {
            assert_eq!(det_round_f32(v), v.round(), "{v}");
        }
        assert_eq!(det_round_rne_i32(2.5), 2);
        assert_eq!(det_round_rne_i32(3.5), 4);
        assert_eq!(det_round_rne_i32(-2.5), -2);
        assert_eq!(det_floor_i32(f32::NAN), 0);
        assert_eq!(det_floor_i32(f32::INFINITY), i32::MAX);
        assert_eq!(det_floor_i32(f32::NEG_INFINITY), i32::MIN);
        assert_eq!(det_floor_i32(-1e20), i32::MIN);
        assert_eq!(det_ceil_i32(f32::NAN), 0);
        assert_eq!(det_ceil_i32(f32::INFINITY), i32::MAX);
        assert_eq!(det_ceil_i32(f32::NEG_INFINITY), i32::MIN);
        assert_eq!(det_ceil_i32(1e20), i32::MAX);
        assert_eq!(det_round_rne_i32(f32::NAN), 0);
        assert_eq!(det_round_rne_i32(f32::INFINITY), i32::MAX);
        assert_eq!(det_round_rne_i32(f32::NEG_INFINITY), i32::MIN);
        assert_eq!(det_round_rne_i32(2_147_483_520.0), 2_147_483_520);
        assert_eq!(det_round_rne_i32(2_147_483_648.0), i32::MAX);
        assert_eq!(det_round_rne_i32(-2_147_483_648.0), i32::MIN);
        assert_eq!(det_round_rne_i32(1e20), i32::MAX);
        assert_eq!(det_round_rne_i32(-1e20), i32::MIN);
    }

    #[test]
    fn t03_det_sqrt_trig_and_atan2_accuracy() {
        for &a in &[-3.0f32, -1.7, -0.5, 0.0, 0.4, 1.25, 2.9, 11.7] {
            let (s, c) = det_sin_cos_f32(a);
            assert!((s * s + c * c - 1.0).abs() < 2e-5);
            assert!((s - det_sin_f32(a)).abs() < 1e-7);
            assert!((c - det_cos_f32(a)).abs() < 1e-7);
        }
        // Large-angle Payne-Hanek range reduction (no float % / no libm)
        for &big in &[1.0e10f32, -1.0e10, 1.0e20, -1.0e20, 1.0e35] {
            let (s, c) = det_sin_cos_f32(big);
            assert!(s.is_finite() && c.is_finite(), "non-finite sin_cos at {big}");
            assert!((s * s + c * c - 1.0).abs() < 1e-5, "unit circle failed at {big}: ({s}, {c})");
            // The unit circle holds for a wrong quadrant too, so compare with a reference value.
            let (rs, rc) = f64::from(big).sin_cos();
            assert!((f64::from(s) - rs).abs() < 1e-6 && (f64::from(c) - rc).abs() < 1e-6, "sin_cos at {big}: ({s}, {c}) vs ({rs}, {rc})");
        }
        let (sn, cn) = det_sin_cos_f32(f32::NAN);
        let (si, ci) = det_sin_cos_f32(f32::INFINITY);
        assert!(sn.is_nan() && cn.is_nan() && si.is_nan() && ci.is_nan());
        assert!((det_sqrt_f32(0.0)).abs() == 0.0);
        assert!((det_sqrt_f32(2.0) * det_sqrt_f32(2.0) - 2.0).abs() < 1e-6);
        assert!((det_sqrt_f64(9.0) - 3.0).abs() < 1e-12);
        let mut rng = SplitMix64::new(0x5051);
        for _ in 0..100_000 {
            let x = f64::from_bits((rng.next_u64() >> 2) | 0x3000_0000_0000_0000);
            if x.is_finite() {
                let ulp = det_sqrt_f64(x).to_bits().abs_diff(x.sqrt().to_bits());
                assert!(ulp <= 1, "det_sqrt_f64({x:e}) is {ulp} ULP off");
            }
        }
        assert!((det_to_degrees(det_acos_f32(0.5)) - 60.0).abs() < 0.05);
        assert!(det_acos_f32(f32::NAN).is_nan() && det_acos_f32(f32::INFINITY).is_nan());
        let mid = det_to_degrees(det_atan2_f32(0.0, -1.0)).abs();
        assert!((mid - 180.0).abs() < 0.01);
        assert!(det_atan2_f32(1.0, f32::NAN).is_nan() && det_atan2_f32(f32::NAN, 1.0).is_nan());
        assert!((det_atan2_f32(f32::INFINITY, f32::INFINITY) - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
    }

    #[test]
    fn t04_det_exp_ln_log2_pow_accuracy() {
        assert!((det_exp_f32(0.0) - 1.0).abs() < 1e-6);
        assert_eq!(det_exp_f32(-100.0), 0.0);
        assert_eq!(det_exp_f32(-88.73), 0.0, "flush to zero");
        assert_eq!((det_pow_f32(0.0, -2.0), det_pow_f32(-0.0, -0.5)), (f32::INFINITY, f32::INFINITY));
        assert!(det_exp_f32(f32::INFINITY).is_infinite() && det_exp_f32(f32::NAN).is_nan());
        assert!((det_ln_f32(1.0)).abs() < 1e-6);
        assert_eq!(det_ln_f32(0.0), f32::NEG_INFINITY);
        assert!(det_ln_f32(-1.0).is_nan() && det_ln_f32(f32::NAN).is_nan() && det_ln_f32(f32::INFINITY) == f32::INFINITY);
        assert!((det_log2_f32(8.0) - 3.0).abs() < 2e-4);
        assert_eq!(det_log2_f32(f32::INFINITY), f32::INFINITY);
        assert!((det_pow_f32(0.0, 2.0)).abs() == 0.0);
        assert!((det_pow_f32(3.5, 0.0) - 1.0).abs() == 0.0);
        assert!((det_pow_f32(0.5, 2.0) - 0.25).abs() < 2e-4);
        assert!(det_pow_f32(f32::NAN, 2.0).is_nan() && det_pow_f32(2.0, f32::NAN).is_nan());
    }

    #[test]
    fn t05_ieee754_f16_round_trip_normal_subnormal_inf() {
        assert_eq!(f32_to_f16_bits(0.0), 0x0000);
        assert_eq!(f32_to_f16_bits(-0.0), 0x8000);
        assert_eq!(f32_to_f16_bits(1.0), 0x3C00);
        assert_eq!(f16_bits_to_f32(0x3C00), 1.0);
        assert_eq!(f32_to_f16_bits(65504.0), 0x7BFF);
        assert_eq!(f32_to_f16_bits(70000.0), 0x7C00);
        let sub = f16_bits_to_f32(0x0001);
        assert!(sub > 0.0 && f32_to_f16_bits(sub) == 0x0001);
        assert!(f16_bits_to_f32(0x7E00).is_nan());
        // Two encoders, one rounding rule: every tie between two normal f16 values goes to the even one.
        for b in 0x0400..0x7BFFu16 {
            let tie = f32::from_bits((f16_bits_to_f32(b).to_bits() + f16_bits_to_f32(b + 1).to_bits()) / 2);
            for v in [tie, -tie] {
                assert_eq!(f32_to_f16_ftz(v).to_bits(), f16_bits_to_f32(f32_to_f16_bits(v)).to_bits(), "tie {v:e}");
            }
        }
    }

    #[test]
    fn t06_ieee754_f16_outward_rounding_brackets_exact() {
        let mut rng = SplitMix64::new(0xF16F_16F1);
        for _ in 0..2_000 {
            let v = rng.f32_range(-1000.0, 1000.0);
            let dn = f16_bits_to_f32(next_down_f16_bits(v));
            let up = f16_bits_to_f32(next_up_f16_bits(v));
            assert!(dn <= v && v <= up, "outward bracket failed for {v}: [{dn}, {up}]");
        }
    }

    #[test]
    fn t07_oct_codecs_zero_safe_and_accurate() {
        assert_eq!(oct_encode_f32([0.0, 0.0, 0.0]), [0.0, 0.0]);
        let d0 = unpack_oct24(pack_oct24([0.0, 0.0, 0.0]));
        assert!(d0.iter().all(|v| v.is_finite()));
        let mut rng = SplitMix64::new(0x0C72);
        let mut max_e24 = 0.0f32;
        let mut max_deg20 = 0.0f32;
        for _ in 0..5_000 {
            let n = rng.unit_vec3();
            let d24 = unpack_oct24(pack_oct24(n));
            max_e24 = max_e24.max(v3_len(v3_sub(n, d24)));
            let d20 = unpack_oct20(pack_oct20(n));
            let ca = v3_dot(n, d20).clamp(-1.0, 1.0);
            max_deg20 = max_deg20.max(det_to_degrees(det_acos_f32(ca)));
            let d20f = unpack_oct20_fast(pack_oct20(n));
            let caf = v3_dot(n, d20f).clamp(-1.0, 1.0);
            max_deg20 = max_deg20.max(det_to_degrees(det_acos_f32(caf)));
        }
        assert!(max_e24 <= 0.0007 && max_deg20 <= 0.22);
    }

    #[test]
    fn t08_rgb9e5_ties_to_even_and_nan_inf_safe() {
        assert_eq!(unpack_rgb9e5(pack_rgb9e5([f32::NAN, f32::INFINITY, -1.0])), [0.0, 0.0, 0.0]);
        let p = pack_rgb9e5([1.0, 2.0, 0.5]);
        let u = unpack_rgb9e5(p);
        assert!((u[0] - 1.0).abs() < 0.01 && (u[1] - 2.0).abs() < 0.01 && (u[2] - 0.5).abs() < 0.01);
    }

    #[test]
    fn t09_r1_pso_key_packing_is_injective() {
        let base = WebGpuPsoKey {
            bucket: 1,
            layout_id: 1,
            vertex_buf_count: 0,
            topology: 1,
            strip_index_fmt: 0,
            cull_mode: 1,
            sample_count: 1,
            alpha_to_coverage: false,
            depth_format: 2,
            depth_compare: 3,
            depth_write: true,
            mrt_count: 1,
            target_formats: [1, 0, 0, 0],
            target_blends: [0; 4],
            write_masks: [WRITE_ALL, 0, 0, 0],
            entry_point_id: 7,
        };
        let bf = base.fp_128();
        assert_ne!(bf, 0);
        let mut variants = vec![
            WebGpuPsoKey { layout_id: 9, ..base }, // four bits: 9 must not alias 1
            WebGpuPsoKey { layout_id: 2, ..base },
            WebGpuPsoKey { vertex_buf_count: 1, ..base },
            WebGpuPsoKey { topology: 0, ..base },
            WebGpuPsoKey { strip_index_fmt: 1, ..base },
            WebGpuPsoKey { cull_mode: 2, ..base },
            WebGpuPsoKey { sample_count: 4, ..base },
            WebGpuPsoKey { alpha_to_coverage: true, ..base },
            WebGpuPsoKey { depth_format: 1, ..base },
            WebGpuPsoKey { depth_compare: 2, ..base },
            WebGpuPsoKey { depth_write: false, ..base },
            WebGpuPsoKey { mrt_count: 2, ..base },
            WebGpuPsoKey { entry_point_id: 8, ..base },
            WebGpuPsoKey { entry_point_id: 0x8007, ..base },
        ];
        for i in 0..4 {
            let mut k = [base; 3];
            k[0].target_formats[i] = 13;
            k[1].target_blends[i] = 6;
            k[2].write_masks[i] = WRITE_RGB;
            variants.extend(k);
        }
        for v in &variants {
            assert_ne!(v.descriptor_bits(), base.descriptor_bits(), "collision on {v:?}");
        }
        for (i, a) in variants.iter().enumerate() {
            assert!(variants[i + 1..].iter().all(|b| a.fp_128() != b.fp_128()), "collision on {a:?}");
        }
        let moved = WebGpuPsoKey { bucket: 2, ..base };
        assert_ne!(moved.fp_128(), bf);
        assert_eq!(moved.descriptor_bits(), base.descriptor_bits(), "the bucket is not part of the pipeline");
    }

    #[test]
    fn t10_r1_pso_manifest_counts_and_legality() {
        let sum = |keys: &[WebGpuPsoKey], r11: bool| {
            let s = validate_pso_manifest(keys, r11);
            assert_eq!((s.illegal_merges, s.policy_violations), (0, 0));
            s
        };
        let dh = sum(&build_tier_pso_manifest(0, false, false, true), true);
        let dh_ext = sum(&build_tier_pso_manifest(0, true, false, true), true);
        let dl = sum(&build_tier_pso_manifest(1, false, false, true), true);
        let mh = sum(&build_tier_pso_manifest(2, false, false, true), true);
        let ml4 = build_tier_pso_manifest(3, false, false, false);
        let ml1 = build_tier_pso_manifest(3, false, true, false);
        let ml = sum(&ml4, false);
        assert_eq!(sum(&ml1, false).total, 25);
        assert_eq!((dh.total, dh_ext.total, dl.total, mh.total, ml.total), (45, 51, 41, 35, 30));
        assert_eq!((mh.compute_count, ml.compute_count), (1, 1));
        // 30 + 25 keys with 19 in common.
        assert_eq!(pso_union(&ml4, &ml1).len(), 36);
        // Negative control: capture keys with entry points of their own do not merge with the 1x opaque keys.
        let mut own_capture = ml4.clone();
        for k in own_capture.iter_mut().filter(|k| k.bucket == 1 && (400..=403).contains(&k.entry_point_id)) {
            k.entry_point_id += 1000;
        }
        assert_eq!(pso_union(&own_capture, &ml1).len(), 40);
        // Every tier also builds on an adapter that cannot render to Rg11b10Ufloat.
        for tier in 0..3 {
            sum(&build_tier_pso_manifest(tier, true, false, false), false);
        }
    }

    #[test]
    fn t11_r1_pso_formats_negative_control() {
        let good = build_tier_pso_manifest(0, false, false, true);
        let with = |f: &dyn Fn(&mut WebGpuPsoKey)| {
            let mut m = good.clone();
            f(m.iter_mut().find(|k| k.entry_point_id == 204).expect("missing WL8 splat"));
            let s = validate_pso_manifest(&m, true);
            (s.illegal_merges, s.policy_violations)
        };
        for target in 0..3 {
            for bad in [0u8, 2, 8, 9, 14] {
                assert_eq!(with(&|k| k.target_formats[target] = bad), (1, 0), "format {bad} in target {target}");
            }
            // R8Unorm is WebGPU Core: it breaks the house rule, not the API.
            assert_eq!(with(&|k| k.target_formats[target] = 7), (0, 1));
        }
        assert_eq!(with(&|k| k.target_formats[3] = 1), (1, 0), "a format past mrt_count");
        assert_eq!(with(&|k| (k.mrt_count, k.target_formats) = (3, [6, 6, 3, 0])), (1, 0), "36 B a sample");
        assert_eq!(with(&|k| (k.mrt_count, k.target_formats) = (2, [6, 6, 0, 0])), (0, 0), "32 B a sample");
        assert_eq!(with(&|k| k.alpha_to_coverage = true), (1, 0), "alpha to coverage at one sample");
        // The bloom format needs the adapter feature.
        assert_eq!(validate_pso_manifest(&good, false).illegal_merges, 1);
        assert!(validate_pso_manifest(&[good[0], good[0]], true).illegal_merges > 0, "duplicate key");
    }

    #[test]
    fn t12_r1_edges_and_pool_follow_the_pass_order() {
        let (resources, edges) = build_dh_frame_graph();
        assert_eq!((resources.len(), edges.len()), (45, 45));
        for (r, e) in resources.iter().zip(&edges) {
            assert_eq!(*e, FgEdge { src_pass: r.first_pass, dst_pass: r.last_pass, res_id: r.id });
            assert!(e.src_pass < e.dst_pass && e.dst_pass < 38);
        }
        assert_eq!(edges[8], FgEdge { src_pass: 16, dst_pass: 20, res_id: 8 });
        assert_eq!(edges[44], FgEdge { src_pass: 30, dst_pass: 34, res_id: 44 });

        let pool = |res: &[FgResource]| {
            let order = fg_visit_order(res);
            let (mut a, mut b) = (vec![0u16; res.len()], vec![0u16; res.len()]);
            let v2 = assign_equal_desc_slots(res, &order, &mut Vec::new(), &mut a).0;
            let m6 = m6_assign_slots(res, &order, 38, &mut Vec::new(), &mut b).0;
            assert_eq!((v2, &a), (m6, &b), "both pools follow the same rule");
            (v2, a)
        };
        let (bytes, slots) = pool(&resources[..29]);
        assert_eq!(slot_sharing_violations(&resources[..29], &slots), 0);
        assert!(bytes < resources[..29].iter().map(|r| u64::from(r.bytes)).sum());

        let res = |bytes: u32, first_pass: u16, last_pass: u16| FgResource { id: 0, class_id: 1, bytes, first_pass, last_pass };
        // The same class with another size is another descriptor, so it gets its own slot.
        let (bytes, slots) = pool(&[res(100, 0, 3), res(60, 4, 6)]);
        assert_eq!((bytes, slots[0] == slots[1]), (160, false));
        // A slot is free after its last pass, not in it.
        assert_eq!(pool(&[res(100, 0, 3), res(100, 3, 6)]).0, 200);
        assert_eq!(pool(&[res(100, 0, 3), res(100, 4, 6)]).0, 100);
        // The checker reports both kinds of wrong sharing.
        assert_eq!(slot_sharing_violations(&[res(100, 0, 3), res(100, 3, 6)], &[0, 0]), 1);
        assert_eq!(slot_sharing_violations(&[res(100, 0, 3), res(60, 4, 6)], &[0, 0]), 1);
        assert_eq!(slot_sharing_violations(&[res(100, 0, 3), res(100, 4, 6)], &[0, 0]), 0);
    }

    #[test]
    fn t13_r1_exact_state_of_the_named_keys() {
        let [dh, dl, mh] = [0, 1, 2].map(|tier| build_tier_pso_manifest(tier, tier == 0, false, true));
        let ml4 = build_tier_pso_manifest(3, false, false, false);
        let ml1 = build_tier_pso_manifest(3, false, true, false);
        let all = [&dh, &dl, &mh, &ml4, &ml1];
        let key = |m: &[WebGpuPsoKey], ep: u16| *m.iter().find(|k| k.entry_point_id == ep).unwrap_or_else(|| panic!("missing {ep}"));
        let depth = |k: WebGpuPsoKey| (k.depth_format, k.depth_compare, k.depth_write);

        // Captures: the four scene keys and the sky write 1x Rgba16Float + Depth32Float on every tier.
        for m in [&dh, &dl, &mh] {
            for (ep, layout, cull) in [(203, 1, 1), (209, 2, 1), (210, 1, 0), (211, 2, 0)] {
                let k = key(m, ep);
                assert_eq!((k.layout_id, k.cull_mode, k.sample_count, k.target_formats, depth(k)), (layout, cull, 1, [1, 0, 0, 0], (2, 2, true)));
            }
        }
        for (ep, twin) in [(400, 400), (401, 401), (402, 402), (403, 403), (406, 406)] {
            let capture = ml4.iter().find(|k| k.bucket == 1 && k.entry_point_id == ep).expect("ML capture key");
            assert_eq!(capture.descriptor_bits(), key(&ml1, twin).descriptor_bits(), "ML capture {ep} is the 1x opaque key");
        }
        for m in all {
            let sky = m.iter().find(|k| k.bucket == 3 && k.entry_point_id == 406).expect("17B_SKY");
            assert_eq!((sky.layout_id, sky.cull_mode, depth(*sky)), (8, 0, (2, 3, false)), "GreaterEqual passes at the clear depth 0");
        }

        // Character hair keeps the world share: opaque on ML 4x, PremultOverCharShare elsewhere.
        let hair = |m: &[WebGpuPsoKey]| {
            let k = key(m, 502);
            (k.layout_id, k.sample_count, k.target_blends[0], depth(k))
        };
        assert_eq!(hair(&ml4), (2, 4, 0, (2, 5, false)));
        for m in [&dh, &dl, &mh, &ml1] {
            assert_eq!(hair(m), (2, 1, 6, (2, 1, false)));
            assert_eq!(key(m, 501).target_blends[0], 1, "World transparents stay on PremultOver");
        }
        let fringe = *ml4.iter().find(|k| k.bucket == 3 && k.entry_point_id == 403).expect("B14");
        assert_eq!((fringe.alpha_to_coverage, fringe.write_masks[0], fringe.depth_write), (true, 0, true));

        // Fog keeps scene alpha.
        for m in [&dh, &dl] {
            assert_eq!((key(m, 407).target_blends[0], key(m, 407).write_masks[0]), (1, WRITE_RGB));
        }

        // Targets.
        for m in [&dh, &dl, &mh] {
            assert_eq!(key(m, 204).target_formats, [10, 12, 10, 0]);
            assert_eq!(key(m, 601).target_formats[0], 2);
            assert_eq!(key(m, 604).target_formats, [1, 11, 0, 0]);
            assert_eq!(key(m, 702).target_formats, [1, 0, 0, 0]);
            assert_eq!(depth(key(m, 706)), (1, 1, true));
            assert_eq!(key(m, 707).target_blends[0], 4);
        }
        assert_eq!((key(&dh, 605).target_formats, key(&dl, 605).target_formats, key(&mh, 605).target_formats), ([10, 10, 0, 0], [10, 10, 0, 0], [10, 0, 0, 0]));
        assert_eq!(key(&mh, 607).target_formats, [12, 0, 0, 0]);
        assert_eq!((key(&dh, 302).target_formats, key(&dh, 302).cull_mode, key(&dh, 303).cull_mode), ([13, 0, 0, 0], 1, 0));
        for m in [&ml4, &ml1] {
            assert_eq!(key(m, 204).target_formats, [10, 12, 0, 0]);
            assert_eq!(key(m, 601).target_formats[0], 1);
            assert_eq!(key(m, 702).target_formats, [1, 12, 0, 0]);
            let occluder = key(m, 708);
            assert_eq!((occluder.target_formats, occluder.write_masks, depth(occluder)), ([1, 12, 0, 0], [0; 4], (1, 2, true)));
        }
        for m in all {
            assert_eq!(key(m, 205).target_formats, [10, 10, 0, 0]);
        }
        assert_eq!(ml4.iter().filter(|k| k.bucket == 6 && k.target_blends[0] == 4).count(), 1);
        assert_eq!(dh.iter().filter(|k| k.bucket == 6 && k.target_formats[0] == 4).count(), 1);
    }

    #[test]
    fn t54_r1_world_layout_fits_the_device_limits() {
        for tier in 0..4 {
            let slots = world_layout(tier);
            assert_eq!(layout_violations(&slots), 0, "tier {tier}");
            let (vertex, fragment) = (layout_counts(&slots, false), layout_counts(&slots, true));
            assert_eq!((vertex[0], fragment[0]), (4, 4), "storage buffers");
            assert_eq!(fragment[1], if tier == 3 { 14 } else { 16 }, "fragment views");
            assert!(fragment[3] + WORLD_M6_FRAGMENT_UNIFORMS <= 10);
        }
        // One more fragment view fails on DH and still fits ML.
        let extra = LayoutSlot { group: 3, binding: 10, kind: BindKind::View, vertex: false, fragment: true };
        for (tier, bad) in [(0, 1), (3, 0)] {
            let mut slots = world_layout(tier);
            slots.push(extra);
            assert_eq!(layout_violations(&slots), bad);
        }
        let with = |slot: LayoutSlot| {
            let mut slots = world_layout(0);
            slots.push(slot);
            layout_violations(&slots)
        };
        assert_eq!(with(LayoutSlot { kind: BindKind::Ssbo, ..extra }), 1, "a fifth storage buffer");
        assert_eq!(with(LayoutSlot { kind: BindKind::Uniform(16_400), ..extra }), 1, "a uniform over 16 KiB");
        assert_eq!(with(LayoutSlot { group: 0, binding: 1, kind: BindKind::Sampler, ..extra }), 1, "a slot used twice");
    }

    #[test]
    fn t14_r2_hiz_multi_mip_conservative_no_false_cull() {
        // 23 rows halve to 11. Row 22 folds into the last one, so a rect that reaches it still sees its open depth.
        let mut mip0 = vec![0.99f32; 40 * 23];
        mip0[22 * 40 + 20] = 0.01;
        let (mip1, w1, h1) = hiz_half(&mip0, 40, 23);
        assert_eq!((w1, h1), (20, 11));
        assert_eq!(mip1[10 * 20 + 10], 0.01, "the odd last row folds into the last texel");
        assert_eq!(hiz_conservative_min(&mip0, &mip1, [40, 20, 11], 18, 19, 22, 22), 0.01);
        assert_eq!(hiz_conservative_min(&mip0, &mip1, [40, 20, 11], 18, 17, 22, 19), 0.99);

        // The inner edge of an off-axis sphere is where its far side projects.
        let (x0, y0, x1, y1, z) = proj_rect([10.0, 0.0, 12.0], 2.0, 64, 36).expect("in front of the near plane");
        assert!(x0 <= 52.35, "inner edge at {x0}");
        assert!(x1 >= 70.3 && (y0 - 14.4).abs() < 1e-3 && (y1 - 21.6).abs() < 1e-3, "{x1} {y0} {y1}");
        let mut hiz = vec![0.0f32; 64 * 36];
        for row in hiz.chunks_mut(64) {
            row[57..].fill(0.9);
        }
        let (half, hw, hh) = hiz_half(&hiz, 64, 36);
        let open = hiz_conservative_min(&hiz, &half, [64, hw, hh], x0 as usize, y0 as usize, 63, y1 as usize);
        assert!(z >= open, "an occluder over columns 57..63 must not cull a sphere that starts at column 52");

        // P2 #24: half-pixel center subpixel cull check: ceil(p0 - 0.5) > floor(p1 - 0.5)
        let subpixel_culled = |p0: f32, p1: f32| det_ceil_i32(p0 - 0.5) > det_floor_i32(p1 - 0.5);
        assert!(!subpixel_culled(10.5, 10.6), "covers pixel center 10.5");
        assert!(subpixel_culled(10.6, 10.9), "misses centers 10.5 and 11.5");
        assert!(subpixel_culled(-1.4, -1.1), "negative coords between centers -1.5 and -0.5");
        assert!(!subpixel_culled(-0.6, -0.4), "covers negative center -0.5");
    }

    /// Column-major view matrix of a camera at `eye`, turned by `yaw` and then `pitch`, looking down its -z.
    fn turned_view(eye: [f32; 3], yaw: f32, pitch: f32) -> [[f32; 4]; 4] {
        let ((sy, cy), (sp, cp)) = (det_sin_cos_f32(yaw), det_sin_cos_f32(pitch));
        let rows = [[cy, 0.0, -sy], [sp * sy, cp, sp * cy], [cp * sy, -sp, cp * cy]];
        let mut m = [[0.0; 4]; 4];
        for (r, axis) in rows.iter().enumerate() {
            for c in 0..3 {
                m[c][r] = axis[c];
            }
            m[3][r] = -v3_dot(*axis, eye);
        }
        m[3][3] = 1.0;
        m
    }

    #[test]
    fn t56_r2_shader_keeps_every_visible_sphere_from_any_camera() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x2256);
        let (mut culled, mut checked) = (0u32, 0u32);
        for scene in 0..60 {
            // Odd sizes at several levels; the last scenes stop the chain early, as `cap_mip` does.
            let (w, h) = [(61, 35), (64, 36), (127, 71)][scene % 3];
            let mut hiz = vec![0.9f32; w * h];
            for _ in 0..6 {
                let (x, y) = (rng.next_u32() as usize % w, rng.next_u32() as usize % h);
                hiz[y * w + x] = 0.0;
            }
            let mut mips = vec![(hiz, w, h)];
            while mips.last().is_some_and(|m| m.1 > 1 || m.2 > 1) {
                let (src, sw, sh) = mips.last().expect("not empty");
                mips.push(hiz_half(src, *sw, *sh));
            }
            let eye = [rng.f32_range(-50.0, 50.0), rng.f32_range(-5.0, 20.0), rng.f32_range(-50.0, 50.0)];
            let view = turned_view(eye, rng.f32_range(-3.1, 3.1), rng.f32_range(-1.2, 1.2));
            let u = CullUniforms208 {
                view_from_world: view,
                // Not square, jittered by up to a texel and off centre.
                proj_scale: [0.9, 1.6, rng.f32_range(-0.3, 0.3), rng.f32_range(-0.3, 0.3)],
                cam_pos_znear: [eye[0], eye[1], eye[2], 0.1],
                viewport_hiz: [0.0, 0.0, if scene >= 45 { 2.0 } else { 0.0 }, 540.0],
                ..CullUniforms208::default()
            };
            for _ in 0..400 {
                // A sphere in view space, moved to the world by the transpose of the rotation.
                let z = rng.f32_range(1.0, 60.0);
                let v = [rng.f32_range(-1.2, 1.2) * z, rng.f32_range(-0.8, 0.8) * z, -z];
                let r = rng.f32_range(0.01, 0.4) * z;
                let center: [f32; 3] = std::array::from_fn(|c| eye[c] + v3_dot([view[c][0], view[c][1], view[c][2]], v));
                let kept = r2_shader_keep(center, r, &u, &mips).is_some();
                culled += u32::from(!kept);
                for _ in 0..40 {
                    let d = v3_norm([rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.0)]);
                    let p: [f32; 3] = std::array::from_fn(|a| v[a] + d[a] * r * 0.999);
                    let depth = -p[2];
                    if depth <= 0.1 {
                        continue;
                    }
                    let ndc = [p[0] / depth * u.proj_scale[0] + u.proj_scale[2], p[1] / depth * u.proj_scale[1] + u.proj_scale[3]];
                    let (x, y) = ((ndc[0] * 0.5 + 0.5) * w as f32, (0.5 - 0.5 * ndc[1]) * h as f32);
                    if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 {
                        continue;
                    }
                    if 0.1 / depth >= mips[0].0[y as usize * w + x as usize] {
                        checked += 1;
                        assert!(kept, "scene {scene}: a visible point of sphere {center:?} r={r} was culled");
                    }
                }
            }
        }
        assert!(culled > 5_000 && checked > 1_000, "culled {culled}, visible points {checked}");
    }

    #[test]
    fn t57_r2_mip_feedback_matches_the_cpu_model() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x2257);
        let open = [(vec![0.0f32; 4], 2, 2), (vec![0.0f32], 1, 1)];
        let u = CullUniforms208 {
            view_from_world: turned_view([3.0, 2.0, 1.0], 0.7, -0.2),
            proj_scale: [0.9, 1.6, 0.0, 0.0],
            cam_pos_znear: [3.0, 2.0, 1.0, 0.1],
            viewport_hiz: [0.0, 0.0, 0.0, 864.0],
            ..CullUniforms208::default()
        };
        let mut texels = [0u32; 2_048];
        for t in &mut texels {
            let (density, last) = (rng.f32_range(1.0, 4_000.0), [7.0, 10.0][rng.next_u32() as usize & 1]);
            *t = u32::from(next_down_f16_bits(density)) | (u32::from(next_down_f16_bits(last + 0.001)) << 16);
        }
        assert!(texels.iter().all(|t| [7.0, 10.0].contains(&f16_bits_to_f32((t >> 16) as u16))));
        let mut control = CullControl17936::START;
        let mut model = vec![(u32::MAX, 0u32); 2_048];
        for i in 0..8_192 {
            let slot = (i * 5) % 2_048;
            let center = [rng.f32_range(-300.0, 300.0), rng.f32_range(-40.0, 40.0), rng.f32_range(-300.0, 300.0)];
            let near_z = r2_shader_keep(center, 0.5, &u, &open).expect("nothing hides it");
            r2_request_mip(&mut control, &texels, slot, near_z, u.viewport_hiz[3]);
            // The model counts halvings until a texel is no larger than two pixels.
            let mut ratio = f64::from(f16_bits_to_f32(texels[slot] as u16)) * f64::from(near_z) / 864.0;
            let mut mip = 0;
            while ratio >= 2.0 && mip < f16_bits_to_f32((texels[slot] >> 16) as u16) as u32 {
                ratio *= 0.5;
                mip += 1;
            }
            model[slot] = (model[slot].0.min(mip), model[slot].1 + 1);
        }
        let got: Vec<(u32, u32)> = control.feedback.iter().map(|f| (f.min_mip, f.hits)).collect();
        assert_eq!(got, model);
        assert!(model.iter().all(|m| m.1 == 4), "every material is visible");
        assert!((0..=6).all(|m| model.iter().any(|x| x.0 == m)), "the scene covers the mips");
        assert!(CullControl17936::START.feedback.iter().all(|f| f.hits == 0 && f.min_mip == u32::MAX));

        // A slow reader: three copies are in flight, so frames 3 and 4 skip theirs and never wait.
        let mut ring = ReadbackRing::new();
        for frame in 0..6u64 {
            let _ = ring.newest_finished(frame, (0, 0));
            ring.copy(frame, (0, 0), control.feedback, frame + 5);
        }
        assert_eq!(ring.skipped_copies, 2);
        assert!(ring.newest_finished(9, (0, 0)).is_some_and(|f| f == control.feedback));
        assert!(ring.newest_finished(99, (1, 0)).is_none(), "a new device drops what is pending");
    }

    #[test]
    fn t15_r2_backface_cone_strict_cutoff_guard() {
        assert!(!cone_backface_cull_safe([0.0, 0.0, 10.0], 1.0, [0.0, 0.0, 1.0], 1.0));
        assert!(!cone_backface_cull_safe([0.0, 0.0, 10.0], 1.0, [0.0, 0.0, 0.0], 0.5));
        assert!(cone_backface_cull_safe([0.0, 0.0, 20.0], 0.5, [0.0, 0.0, 1.0], 0.3));
        // Negative cutoff (< 0.0) & camera-enclosing sphere (d <= radius) must NEVER false-cull!
        assert!(!cone_backface_cull_safe([0.0, 0.0, 20.0], 0.5, [0.0, 0.0, 1.0], -0.25));
        assert!(!cone_backface_cull_safe([0.0, 0.0, 20.0], 0.5, [0.0, 0.0, 1.0], -1.0));
        assert!(!cone_backface_cull_safe([0.0, 0.0, 5.0], 10.0, [0.0, 0.0, 1.0], 0.5));
    }

    #[test]
    fn t16_r2_dirty_tile_bitset1024_covers_4k_8160_tiles() {
        let mut bs = DirtyTileBitset1024 { words: [0u64; 128] };
        assert_eq!(120 * 68, 8160);
        assert!(8160 <= bs.words.len() * 64);
        bs.words[0] |= 1u64;
        bs.words[8159 >> 6] |= 1u64 << (8159 & 63);
        let cnt: u32 = bs.words.iter().map(|w| w.count_ones()).sum();
        assert_eq!(cnt, 2);
    }

    #[test]
    fn t17_r2_draw_indirect_args16_capacity_gt_16384() {
        let args = DrawIndirectArgs16 {
            vertex_count: 192,
            instance_count: 49_999,
            first_vertex: 0,
            first_instance: 0,
        };
        assert!(args.instance_count > 16_384);
        assert_eq!(size_of::<DrawIndirectArgs16>(), 16);
    }

    #[test]
    fn t18_r3_draw_key64_bit_layout_exact() {
        let k_low = pack_draw_key64(1, 0, 0, 0, 0, 0);
        let k_high = pack_draw_key64(2, 0, 0, 0, 0, 0);
        assert!(k_low < k_high);
        let k_pso = pack_draw_key64(1, 5, 0, 0, 0, 0);
        assert!(k_pso > k_low && k_pso < k_high);
    }

    #[test]
    fn t19_r3_radix_sort_full_64bit_shuffled_ordinals() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x3F3F);
        let n = 4_096usize;
        let mut ords: Vec<u32> = (0..n as u32).collect();
        for i in (1..n).rev() {
            let j = (rng.next_u32() as usize) % (i + 1);
            ords.swap(i, j);
        }
        let mut src = Vec::with_capacity(n);
        for &ord in &ords {
            src.push(pack_draw_key64(
                (rng.next_u32() % 16) as u8,
                (rng.next_u32() % 256) as u8,
                (rng.next_u32() % 64) as u8,
                (1000 + (rng.next_u32() % 15_000)) as u16,
                (rng.next_u32() & 0x3FFF) as u16,
                ord,
            ));
        }
        let mut expected = src.clone();
        expected.sort();
        let mut opt_a = vec![0u64; n];
        let mut opt_b = vec![0u64; n];
        let mut sc = RadixScratch::new();
        let (in_b, passes) = radix_sort_draw_keys64(&src, &mut opt_a, &mut opt_b, &mut sc);
        assert_eq!(passes, 7);
        let got = if in_b { &opt_b } else { &opt_a };
        assert_eq!(got, &expected);
    }

    #[test]
    fn t20_r3_dirty_chunk_merge_parity() {
        let base_a = [
            pack_draw_key64(1, 2, 0, 10, 5, 0),
            pack_draw_key64(1, 4, 0, 10, 5, 1),
        ];
        let patch = [pack_draw_key64(1, 3, 0, 10, 5, 2)];
        let mut combined = [base_a[0], base_a[1], patch[0]];
        let mut a = [0u64; 3];
        let mut b = [0u64; 3];
        let mut sc = RadixScratch::new();
        let (in_b, _) = radix_sort_draw_keys64(&combined, &mut a, &mut b, &mut sc);
        combined.sort();
        assert_eq!(if in_b { &b[..] } else { &a[..] }, &combined[..]);
    }

    #[test]
    fn t21_r4_hero_light_rig16_50k_and_zero_safe() {
        let (max_dir, max_w, max_tint, max_cl) = verify_hero_rig16_50k();
        assert!(max_dir <= 0.0007 && max_w <= 0.004 && max_tint <= 0.004 && max_cl <= 0.004);
    }

    #[test]
    fn t22_r4_2way_epoch_cache_and_coalesce_two_spans() {
        let mut cache = DirectMappedEpochCache::new();
        let k0 = cache.lookup_or_create(0x100, 1); // way 0 (MRU=0)
        let k1 = cache.lookup_or_create(0x108, 1); // same set, way 1 (MRU=1)
        let k0b = cache.lookup_or_create(0x100, 1); // hit way 0 -> flips MRU=0 (way 1 is now LRU!)
        assert_ne!(k0, k1);
        assert_eq!((k0, k0b, cache.creations), (k0, k0, 2));
        // Inserting third key in same set MUST evict LRU way 1 (0x108), keeping MRU way 0 (0x100) hot!
        let k2 = cache.lookup_or_create(0x110, 1);
        assert_eq!(k2, k1);
        assert_eq!(cache.creations, 3);
        let k0_still_hot = cache.lookup_or_create(0x100, 1);
        assert_eq!((k0_still_hot, cache.creations), (k0, 3));
        let _k1_recreated = cache.lookup_or_create(0x108, 1);
        assert_eq!(cache.creations, 4);

        // Real fence hazard negative control
        let mut slot_fences = [5u64, 4, 3, 2];
        assert!(!acquire_ring_slot_checked(&mut slot_fences, 0, 6, 4));
        assert_eq!(slot_fences[0], 5);
        assert!(acquire_ring_slot_checked(&mut slot_fences, 0, 6, 5));
        assert_eq!(slot_fences[0], 6);

        // Three frames are in flight, so a ring of 2 slots overwrites one the GPU still reads.
        assert_eq!(r4_ring_hazards(HISTORY_LAYERS, 64), 0);
        assert_eq!(r4_ring_hazards(3, 64), 0);
        assert_eq!(r4_ring_hazards(2, 64), 32); // every second use of a slot, since a refused write keeps its fence

        // A material change rewrites exactly one draw record.
        let old: [u32; 64] = std::array::from_fn(|h| r4_draw_record(h as u16 % 8, h as u16));
        let mut new = old;
        new[9] = r4_draw_record(5, 9);
        assert_eq!(r4_changed_records(&old, &new), 1 << 9);
        assert_eq!((new[9] & 0xFFFF, new[9] >> 16), (5, 9));

        let spans = coalesce_two_spans(0b1111_0000_0000_1111u64);
        assert_eq!(spans[0].1 + spans[1].1, 8);
    }

    #[test]
    fn t23_r5_sparse_zbin_and_dense_froxel_state_sizes() {
        assert_eq!(size_of::<LightClusterV2State>(), 5_920);
        assert_eq!(size_of::<DenseFroxelLightGridBase>(), 110_592);
    }

    #[test]
    fn t24_r5_128_light_per_bucket_cap_safe() {
        let mut bucket = [u16::MAX; 128];
        let mut count = 0u32;
        let mut masks = [0u64; 4];
        for id in 0..200u32 {
            let pushed = push_bucket_light_capped(&mut bucket, &mut count, id);
            assert_eq!(pushed, id < 128);
            assert_eq!(set_cluster_light_bit(&mut masks, id as usize), true);
        }
        assert_eq!(count, 128);
        assert_eq!(bucket[0], 0);
        assert_eq!(bucket[127], 127);
        assert!(!set_cluster_light_bit(&mut masks, 256));
        assert_eq!(masks.iter().map(|w| w.count_ones()).sum::<u32>(), 200);
    }

    #[test]
    fn t25_r6_vsm_page_table_covers_1744_dh_pages_as_the_shader_reads_it() {
        let mut ubo = VsmPageTable2LevelUbo {
            l0_packed_12b: [[0; 4]; 164],
            header_and_scales: [[0; 4]; 28],
        };
        assert_eq!(size_of::<VsmPageTable2LevelUbo>(), 3072);
        assert!(size_of::<VsmPageTable2LevelUbo>() <= 16_384);
        for vp in [0usize, 1, 511, 1743] {
            ubo.set_entry(vp, ((vp * 7) & 0xFFF) as u16);
            assert_eq!(ubo.get_entry(vp), ((vp * 7) & 0xFFF) as u16);
        }

        let mut table = VsmPageTable7680::new([1.0 / 32.0; 4]);
        assert_eq!(table.words().len() * 4, size_of::<VsmPageTable7680>());
        assert_eq!(table.words()[164 * 4], (1.0f32 / 32.0).to_bits());
        for slot in 0..VSM_SLOTS {
            let page = (slot * 4) as u8;
            table.ptes[slot] = VsmPte64::pack((page, 1), (page, 2), true, slot % 5 == 0, (slot / 128) as u8, slot as u16, 3);
            table.z_bounds_f16[slot] = [next_down_f16_bits(slot as f32), next_up_f16_bits(slot as f32 + 10.0)];
        }
        // Each page finds the slot that Rust wrote, through the arithmetic of the shader.
        for vp in 0..VSM_DH_PAGES {
            table.level0.set_entry(vp, (vp % VSM_SLOTS) as u16);
        }
        let words = table.words();
        for vp in 0..VSM_DH_PAGES {
            let slot = vp % VSM_SLOTS;
            let got = vsm_shader_lookup(&words, 0, [vp; 4], [slot as f32 + 5.0; 4], false).expect("resident page");
            let row = if slot % 5 == 0 { 2 } else { 1 };
            assert_eq!((got.cascade, got.dynamic, got.atlas_page), (0, slot % 5 == 0, [(slot * 4) as u32 & 0xFF, row]), "page {vp}");
            assert!((got.norm_z - 0.5).abs() < 0.03, "page {vp}: {}", got.norm_z);
        }
        // Entry codes, and a missing page uses the next coarser cascade.
        let pages = [5usize, 1_100, 1_500, 1_700];
        for (vp, code) in pages.into_iter().zip([VSM_NOT_RESIDENT, VSM_NOT_RESIDENT, 9, 7]) {
            table.level0.set_entry(vp, code);
        }
        let cascade = |t: &VsmPageTable7680, finest: usize| vsm_shader_lookup(&t.words(), finest, pages, [12.0; 4], false);
        assert_eq!(cascade(&table, 0).map(|f| f.cascade), Ok(2));
        assert_eq!(cascade(&table, 3).map(|f| f.cascade), Ok(3));
        table.ptes[9].flags_gen &= !1;
        assert_eq!(cascade(&table, 0).map(|f| f.cascade), Ok(3), "an invalid page entry is a miss");
        table.level0.set_entry(5, VSM_EMPTY_LIT);
        assert_eq!(cascade(&table, 0), Err(1.0));
        table.level0.set_entry(5, VSM_EMPTY_SHADOWED);
        assert_eq!(cascade(&table, 0), Err(0.0));
        // A page that is lit in the static map and has a moving caster is sampled; a character reads the static map.
        table.level0.set_entry(5, 11);
        table.ptes[11] = VsmPte64::pack_full((1, 1), (2, 2), true, true, 0, 11, true, false, 0);
        assert_eq!(cascade(&table, 0).map(|f| (f.dynamic, f.atlas_page)), Ok((true, [2, 2])));
        assert_eq!(vsm_shader_lookup(&table.words(), 0, pages, [12.0; 4], true), Err(1.0));
        table.ptes[11].flags_gen &= !2;
        assert_eq!(cascade(&table, 0), Err(1.0));
    }

    #[test]
    fn t55_r6_page_marks_arrive_late_or_never() {
        verify_vsm_page_marks();
        let record = |frame: u64, device_epoch: u32, view_epoch: u32| VsmMarkRecord { frame, device_epoch, view_epoch, origin_page: [[0; 2]; 4] };
        let mut ring = ReadbackRing::new();
        for f in 0..4 {
            ring.copy(f, (0, 0), [f; 28], f + 2);
        }
        assert_eq!(ring.skipped_copies, 1, "the fourth copy finds three buffers in flight");
        assert_eq!(ring.newest_finished(1, (0, 0)), None);
        assert_eq!(ring.newest_finished(3, (0, 0)), Some([1; 28]), "two finished: the newer one counts");
        assert_eq!(ring.slots.iter().flatten().count(), 1);
        assert_eq!(ring.newest_finished(9, (1, 0)), None, "marks of a lost device are dropped");
        assert_eq!(ring.slots.iter().flatten().count(), 0, "and their buffer is free again");
        ring.copy(9, (1, 0), [9; 28], 9);
        assert_eq!(ring.newest_finished(9, (1, 1)), None, "marks of another view are dropped");

        // Marks are absolute: after a scroll by three columns the same world page is still marked.
        let old = [[0; 2]; 4];
        let new = [[3, 0], [1, 0], [0, 0], [0, 0]];
        let full = [!0u64; 28];
        let mut marks = [0u64; 28];
        marks[0] = 1 << 5; // column 5 of cascade 0
        let wanted = vsm_wanted_pages(&new, &full, Some(&(VsmMarkRecord { origin_page: old, ..record(0, 0, 0) }, marks)), &full);
        assert_eq!(wanted[..64].iter().filter(|k| k.0 == 3).count(), 64, "the coarsest cascade comes first");
        assert_eq!(wanted[64], (0, 5, 0));
        // Then the pages that the marked view did not cover, coarse to fine: one new column of cascade 1, three of cascade 0.
        assert_eq!(wanted.len(), 64 + 1 + 20 + 3 * 32);
        // Nothing is known: every bound page is wanted, and the table still holds the whole coarsest cascade.
        let wanted = vsm_wanted_pages(&new, &full, None, &[0; 28]);
        assert_eq!((wanted.len(), wanted.iter().filter(|k| k.0 == 3).count()), (VSM_SLOTS, 64));

        // An unused slot keeps its page; the least recently used one goes first.
        let mut cache = VsmSlotCache::new();
        let key = |i: i32| (0usize, i, 0);
        assert_eq!(cache.place(1, &(0..384).map(key).collect::<Vec<_>>()).len(), 384);
        assert_eq!(cache.place(2, &(10..384).map(key).collect::<Vec<_>>()), Vec::<usize>::new());
        assert_eq!(cache.place(3, &[key(3), key(900)]), vec![0], "page 3 is still there; slot 0 is the oldest unused one");
    }

    #[test]
    fn t26_r6_vsm_toroidal_scroll_invalidation_and_pancake() {
        // Verify VsmPte64 static/dyn split, flying-caster pancake clamp, and 2D bidirectional toroidal invalidation!
        let pte64 = VsmPte64::pack((12, 5), (3, 7), true, false, 2, 17, 9);
        assert_eq!(pte64.static_phys_xy & 0xFF, 12);
        assert_eq!(pte64.dyn_phys_xy & 0xFF, 3);
        assert_eq!(quant_d16(-50.0, 10.0, 200.0), 0); // forward-Z prototype encoding: 0 is nearest, stored as 65,535

        let world_idx = |row: usize, col: usize, sx: i32, sy: i32| -> usize {
            let w_col = (sx + ((col as i32) - sx).rem_euclid(32)).rem_euclid(64) as usize;
            let w_row = (sy + ((row as i32) - sy).rem_euclid(14)).rem_euclid(64) as usize;
            w_row * 64 + w_col
        };
        for &(osx, nsx, osy, nsy) in &[
            (0i32, 3i32, 0i32, 0i32),   // +X right pan
            (3, 1, 0, 0),               // -X left pan
            (1, -2, 0, 0),              // zero-crossing negative -X pan
            (-2, -2, 2, -1),            // negative -Y up pan
            (-2, 0, -1, 3),             // combined diagonal pan
        ] {
            let mut l1 = [0u64; 8];
            vsm_toroidal_scroll_invalidation_2d(nsx, osx, nsy, osy, 32, 14, 436, &mut l1);
            for p in 0..436usize {
                let (row, col) = (p / 32, p & 31);
                let changed = world_idx(row, col, nsx, nsy) != world_idx(row, col, osx, osy);
                let dirty = ((l1[p >> 6] >> (p & 63)) & 1) != 0;
                if changed {
                    assert!(dirty, "missed changed page p={p} ({osx},{osy})->({nsx},{nsy})");
                }
            }
        }
    }

    #[test]
    fn t27_r6_vsm_f16_z_bounds_brackets_outward() {
        for (min_z, max_z) in [(0.123456f32, 0.129876f32), (0.000123, 0.004567), (0.876543, 0.9999)] {
            let d0 = f16_bits_to_f32(next_down_f16_bits(min_z));
            let d1 = f16_bits_to_f32(next_up_f16_bits(max_z));
            assert!(d0 <= min_z && max_z <= d1, "outward bracket fail [{d0}, {d1}] vs [{min_z}, {max_z}]");
        }
    }

    #[test]
    fn t28_r7_cascade_probe_counts_2048_and_morton_bijection() {
        assert_eq!(16 * 8 * 16, 2048);
        assert_eq!(2048 / 64, 32);
        let mut seen = [false; 64];
        for z in 0..4 {
            for y in 0..4 {
                for x in 0..4 {
                    let m = morton3d_4x4x4(x, y, z);
                    assert!(!seen[m]);
                    seen[m] = true;
                }
            }
        }
        assert!(seen.iter().all(|&b| b));
    }

    #[test]
    fn t29_r7_zh2_and_chebyshev3_thin_wall_leak_crushing() {
        let (min_y, avg_err, leak_cut) = verify_zh2_and_chebyshev();
        assert!(min_y >= 0.05 && avg_err <= 1e-3 && leak_cut >= 99.9);
    }

    /// The eight corners of one cell with 2 m spacing for a receiver that faces +Y. `probe` gives light and p³
    /// from the corner position and its distance.
    fn gi1_cell(recv: [f32; 3], probe: impl Fn([f32; 3], f32) -> (f32, f32)) -> Vec<(f32, f32, f32)> {
        (0..8)
            .map(|i| {
                let bit = |axis: usize| ((i >> axis) & 1) as f32;
                let pos = [2.0 * bit(0), 2.0 * bit(1), 2.0 * bit(2)];
                let tw = (0..3).map(|a| if bit(a) == 1.0 { recv[a] / 2.0 } else { 1.0 - recv[a] / 2.0 }).product::<f32>();
                let to_p = v3_sub(pos, recv);
                let dist = v3_len(to_p);
                let (light, p3) = probe(pos, dist);
                (tw * gi1_backface(v3_scale(to_p, 1.0 / dist), [0.0, 1.0, 0.0]), p3, light)
            })
            .collect()
    }

    /// Weighted mean of the corners with `max(p³, floor)`, black below a weight sum of 1e-5.
    fn gi1_gather_without_fill(corners: &[(f32, f32, f32)], floor: f32) -> f32 {
        let sum = |f: &dyn Fn(f32) -> f32| corners.iter().map(|&(o, p3, l)| o * p3.max(floor) * f(l)).sum::<f32>();
        sum(&|l| l) / sum(&|_| 1.0).max(1e-5)
    }

    #[test]
    fn t64_r7_closed_corner_gets_the_light_without_the_visibility_weight() {
        for recv in [[1.0f32, 1.0, 1.0], [0.1, 0.1, 0.1], [1.9, 0.2, 1.0]] {
            // Every probe sees a wall 0.05 m away, so all eight corners are occluded.
            let cell = gi1_cell(recv, |pos, dist| (10.0 + 5.0 * pos[0], chebyshev3_weight(dist, 0.05, 0.0)));
            assert!(cell.iter().all(|c| c.1 < 1e-3 && c.0 > 0.0), "{cell:?}");
            let open: f32 = cell.iter().map(|c| c.0).sum();
            let want = cell.iter().map(|c| c.0 * c.2).sum::<f32>() / open;
            let got = gi1_gather(&cell);
            assert!((10.0..=20.0).contains(&got) && (got / want - 1.0).abs() < 0.02, "{recv:?}: {got} for {want}");
            // Control: without the fill the point is black.
            assert!(gi1_gather_without_fill(&cell, 0.0) < 0.01 * want);
        }
    }

    #[test]
    fn t65_r7_the_fill_leaks_no_light_through_a_wall() {
        // The corners at x = 0 stand behind a wall with 2,000 nits, the receiver sees the four at x = 2 with 2 nits.
        let wall = |pos: [f32; 3], dist: f32| if pos[0] == 0.0 { (2_000.0, chebyshev3_weight(dist, 0.05, 0.04)) } else { (2.0, 1.0) };
        for x in [0.02f32, 0.5, 1.0, 1.9] {
            let cell = gi1_cell([x, 1.0, 1.0], wall);
            let got = gi1_gather(&cell);
            assert_eq!(got, gi1_gather_without_fill(&cell, 0.0), "x {x}: the fill must be 0");
            assert!(got < 5.0, "x {x}: {got} nits");
        }
        // Control: a constant floor of 0.05 brings the light back.
        assert!(gi1_gather_without_fill(&gi1_cell([1.0, 1.0, 1.0], wall), 0.05) > 50.0);
        // The result has no step where the fill starts.
        let at = |share: f32| gi1_gather(&[(0.5, 2.0 * share, 2.0), (0.5, 0.0, 2_000.0)]);
        assert_eq!((at(1.0), at(GI1_MIN_VISIBLE)), (2.0, 2.0));
        let (first, last) = (at(0.999 * GI1_MIN_VISIBLE), at(0.0));
        assert!((first - 3.0).abs() < 0.1 && (last - 1_001.0).abs() < 0.1, "{first} {last}");

        // Recorded limit: a floor point in a room corner, 0.5 m normal bias and 0.3 m view bias straight up. Only the
        // probe in the room (2 nits) sees it, and beside the walls that probe has almost no open weight.
        let room = |pos: [f32; 3], dist: f32| if pos == [2.0; 3] { (2.0, 1.0) } else { (2_000.0, chebyshev3_weight(dist, 0.05, 0.0)) };
        let corner = |from_walls: f32| gi1_cell([from_walls, 0.8, from_walls], room);
        assert!(gi1_gather(&corner(0.005)) > 1_000.0 && gi1_gather_without_fill(&corner(0.005), 0.0) < 2.0);
        for from_walls in [0.01f32, 0.02, 0.1, 1.0] {
            let got = gi1_gather(&corner(from_walls));
            assert!(got < 5.0, "{from_walls} m from both walls: {got} nits");
        }
    }

    /// No GPU runs here, so this compares the text of the shader with the rule of `gi1_gather`.
    #[test]
    fn t66_r7_the_shader_has_the_fill_of_the_kernel() {
        let shader = EMBEDDED_WGSL_KERNELS.iter().find(|k| k.filename == "r7_gi1_v3_zh2_chebyshev.wgsl").unwrap();
        let code: String = shader.source.lines().map(|l| l.split("//").next().unwrap().trim()).collect();
        for want in [
            format!("fn gi1_fill(seen: f32, open: f32) -> f32 {{return max({GI1_MIN_VISIBLE:e} - seen / open, 0.0);}}"),
            format!("const C0_COUNT: u32 = {GI1_C0_COUNT}u;"),
            "@group(0) @binding(12) var gi1_l0_rgb9e5: texture_3d<f32>;".into(),
            "@group(0) @binding(29) var gi1_l1_dir_vis: texture_3d<f32>;".into(),
            "let m = unpack2x16float(gi_words[suffix + idx].mean_std);".into(),
            "let light = eval_zh2_safe(d, n, rgb);".into(),
            "open_light += open * light;seen_light += seen * light;".into(),
            "let fill = gi1_fill(seen_sum, open_sum);".into(),
            "return (seen_light + fill * open_light) / (seen_sum + fill * open_sum);".into(),
        ] {
            assert!(code.contains(&want), "the R7 shader lacks `{want}`");
        }
    }

    #[test]
    fn t66b_r7_c0_packed_suffix_and_independent_dipoles_at_ring_seams() {
        assert_eq!(GiMoment4::pack(1.0, 0.25).mean_std, 0x3400_3c00);
        let base = [31, 11, 31];
        let n = [0.0, 0.0, 1.0];
        let mut words = [GiMoment4::default(); GI1_C0_COUNT + 5];
        let one = pack_rgb9e5([1.0; 3]);
        let fetch = |[x, y, z]: [usize; 3]| {
            assert!([0, 31].contains(&x) && [0, 11].contains(&y) && [0, 31].contains(&z));
            // Opposing +/- Z dipoles. The visibility byte is deliberately
            // different because visibility has already attenuated RGB.
            (one, if x == 31 { 0x407f_0000 } else { 0x7f81_0000 })
        };
        assert!(gi1_gather_c0(&words[..GI1_C0_COUNT - 1], base, [0.5; 3], n, fetch).is_none());
        assert!(gi1_gather_c0(&words, [32, 0, 0], [0.5; 3], n, fetch).is_none());
        for mean in [0.0, 4.0] {
            words[5..].fill(GiMoment4::pack(mean, 0.0));
            let got = gi1_gather_c0(&words, base, [0.5; 3], n, fetch).unwrap();
            let dark_half = gi1_gather_c0(&words, base, [0.5; 3], n, |p| {
                let (rgb, d) = fetch(p);
                (if p[0] == 31 { rgb } else { 0 }, d)
            }).unwrap();
            for c in 0..3 {
                assert!((got[c] - 1.8).abs() < 1e-6);
                assert!((dark_half[c] - 1.7).abs() < 1e-6);
            }
        }
        // Evaluate after direction filtering, as on mobile, and the same
        // two results become 1.0 and 0.5. These are distinct approximations.
        assert_eq!(eval_zh2([0.0; 3], n), 1.0);
        for k in 0..8 {
            let x = if k & 1 == 0 { 31 } else { 0 };
            let y = if k & 2 == 0 { 11 } else { 0 };
            let z = if k & 4 == 0 { 31 } else { 0 };
            words[5..].fill(GiMoment4::default());
            words[5 + x + 32 * y + 384 * z] = GiMoment4::pack(4.0, 0.0);
            let got = gi1_gather_c0(&words, base, [0.5; 3], n, |p| {
                (if p == [x, y, z] { one } else { 0 }, 0)
            }).unwrap();
            assert!((got[0] - 1.0).abs() < 1e-5, "corner {k}: {got:?}");
        }
        let center = gi1_gather_c0(&words, base, [0.0; 3], [0.0; 3], |_| (one, 0)).unwrap();
        assert_eq!(center, [1.0; 3]);
    }

    #[test]
    fn t30_r8_bounded_sqrt_reinhard_16k_zero_f16_inf_vs_unbounded() {
        for code in 0..=1023u32 {
            let dec = sqrt_reinhard_dec((code.min(1019) as f32) / 1023.0);
            let h = f32_to_f16_bits(dec);
            assert_ne!(h & 0x7C00, 0x7C00, "code {code} overflowed f16!");
        }
        let unb = {
            let y = 1022.0f32 / 1023.0;
            let r = y / (1.0 - y);
            r * r
        };
        assert_eq!(f32_to_f16_bits(unb), 0x7C00, "unbounded 1022/1023 should overflow f16 +Inf");
    }

    #[test]
    fn t31_r8_agx_hdr_paper_white_invariant_linear() {
        // Verify transposed AGX_OUTSET_RAW matches inverse of AGX_INSET_RAW (max |M - I| <= 4e-5)
        let inset = normalize_rows_3x3(AGX_INSET_RAW);
        let outset = normalize_rows_3x3(AGX_OUTSET_RAW);
        let mut max_id_err = 0.0f32;
        for r in 0..3 {
            for c in 0..3 {
                let prod = outset[r][0] * inset[0][c] + outset[r][1] * inset[1][c] + outset[r][2] * inset[2][c];
                let expected = if r == c { 1.0 } else { 0.0 };
                max_id_err = max_id_err.max((prod - expected).abs());
            }
        }
        assert!(max_id_err <= 4e-5, "AgX outset*inset != I: {max_id_err}");

        for &rgb in &[
            [0.18f32, 0.18, 0.18],
            [1.0, 1.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ] {
            let m1 = agx_hdr(rgb, 1.0);
            for &p in &[2.0f32, 4.926, 10.0] {
                let mp = agx_hdr(rgb, p);
                for c in 0..3 {
                    assert!((m1[c] - mp[c]).abs() <= 1e-6, "paper-white drift for {rgb:?} at P={p}");
                }
            }
        }
        let sdr_g = agx_hdr([0.18, 0.18, 0.18], 1.0);
        assert!(sdr_g[0] > 0.14 && sdr_g[0] < 0.25);

        // Chromatic HDR hue/ratio preservation & monotonicity above paper-white 1.0
        let hdr_in = [2.0f32, 1.0, 0.5];
        let o1 = agx_hdr(hdr_in, 1.0);
        let o5 = agx_hdr(hdr_in, 4.926);
        let o10 = agx_hdr(hdr_in, 10.0);
        assert!(o10[0] > o5[0] && o5[0] > o1[0]);
        assert!((o5[1] / o5[0] - o1[1] / o1[0]).abs() <= 1e-5);
        assert!((o10[2] / o10[0] - o1[2] / o1[0]).abs() <= 1e-5);

        // PQ-10000 parameterized by paper_white_nits (zero overflow across 0..10,000 nits)
        for &pw in &[80.0f32, DEFAULT_PAPER_WHITE_NITS, 400.0] {
            let mut prev_enc = -1.0f32;
            for &nits in &[0.0f32, 20.0, 203.0, 1_000.0, 8_000.0, 10_000.0] {
                let x = nits / pw;
                let enc = pq10000_tsr_encode(x, pw);
                let dec = pq10000_tsr_decode(enc, pw);
                assert!(enc.is_finite() && (0.0..=1.0).contains(&enc));
                assert!(dec.is_finite() && dec >= 0.0);
                assert!(enc >= prev_enc, "non-monotonic PQ10000 at {nits} nits, pw={pw}");
                prev_enc = enc;
                if nits <= 7_999.0 {
                    assert!((dec - x).abs() <= 0.015, "PQ10000 roundtrip mismatch {dec} vs {x}");
                }
            }
        }
    }

    #[test]
    fn t32_r8_srgb_256_oetf_and_cr5_undershoot() {
        for c in 0..=255u32 {
            let q = det_round_rne_i32(srgb_oetf_scalar(srgb_eotf_scalar(c as f32 / 255.0)) * 255.0);
            assert_eq!(q as u32, c);
        }
        assert!((cr5_raw(0.0, 0.0, 0.0, 1.0, 0.5) - (-0.0625)).abs() < 1e-6);
    }

    #[test]
    fn t33_r8_khronos_pbr_neutral_sdr_and_hdr_monotonic() {
        let mut prev = 0.0f32;
        for i in 0..20 {
            let v = i as f32 * 0.5;
            let o = khronos_pbr_neutral_hdr([v, v * 0.5, v * 0.2], 5.0)[0];
            assert!(o >= prev && o <= 5.0 + 1e-4);
            prev = o;
        }
    }

    #[test]
    fn t34_r9_meshlet_codec_scales_and_arbitrary_n() {
        let (oct_deg, uv_px, crack_mm) = verify_meshlet_dag_codec();
        assert!(oct_deg <= 0.22 && uv_px <= 0.13 && crack_mm == 0.0);
    }

    #[test]
    fn t63_r9_chunk_steps_hold_both_edges() {
        let edge = |half_m: f32, scale: f32, side: f32| {
            let q = pack_tier0_vtx_scaled([side * half_m; 3], [0.0, 1.0, 0.0], [0.5, 0.5], scale);
            unpack_tier0_vtx_scaled(q, scale).0
        };
        for (chunk_m, exp) in [(16.0f32, 11), (32.0, 10), (64.0, 9)] {
            let (half_m, scale) = (chunk_m / 2.0, (1u32 << exp) as f32);
            for side in [-1.0f32, 1.0] {
                assert_eq!(edge(half_m, scale, side), [side * half_m; 3], "{chunk_m} m at 2^-{exp}");
                // Control: at half the step the edge needs code 32,768, which i16 does not have.
                let finer = edge(half_m, 2.0 * scale, side);
                assert_eq!(finer, [side * (half_m - 0.5 / scale); 3], "{chunk_m} m at 2^-{}", exp + 1);
            }
        }
    }

    #[test]
    fn t35_r9_sibling_group_crack_oracle_negative_ctrl() {
        let sib_a = GroupLodDesc48 {
            self_sphere: [3.0, 0.0, 50.0, 2.0],
            parent_sphere: [4.0, 0.0, 50.0, 4.0],
            self_err: 0.032,
            parent_err: 0.18,
            chunk_origin_idx: 0,
            child_range: 0,
        };
        let sib_b = GroupLodDesc48 { self_sphere: [5.0, 0.0, 50.0, 2.0], self_err: 0.048, chunk_origin_idx: 1, ..sib_a };
        // Negative control: ungrouped siblings split asymmetrically at 42 m
        let cut_a_ungrouped = (sib_a.self_err / 42.0) * 1080.0 <= 1.0;
        let cut_b_ungrouped = (sib_b.self_err / 42.0) * 1080.0 <= 1.0;
        assert_ne!(cut_a_ungrouped, cut_b_ungrouped);

        // With shared sibling-group max(self_err), both select identical LOD cut across all distances
        let group_err = sib_a.self_err.max(sib_b.self_err);
        let mut saw_active_cut = false;
        for step in 1..60 {
            let d = step as f32 * 2.5;
            let cut_a = (group_err / d) * 1080.0 <= 1.0 && (sib_a.parent_err / d) * 1080.0 > 1.0;
            let cut_b = (group_err / d) * 1080.0 <= 1.0 && (sib_b.parent_err / d) * 1080.0 > 1.0;
            assert_eq!(cut_a, cut_b, "sibling cut diverged at {d} m");
            if cut_a {
                saw_active_cut = true;
            }
        }
        assert!(saw_active_cut);
    }

    #[test]
    fn t58_r9_every_leaf_is_drawn_exactly_once_at_any_distance() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x5858);
        let leaves: Vec<[f32; 4]> = (0..48)
            .map(|_| [rng.f32_range(-2.0, 2.0), rng.f32_range(0.0, 4.0), rng.f32_range(-2.0, 2.0), rng.f32_range(0.4, 0.8)])
            .collect();
        let errs = [0.032, 0.128, 0.512];
        let nodes = cook_dag(&leaves, &errs).expect("cooks");
        assert_eq!(nodes.len(), 64);
        assert!((DAG_ROOT_ERR * 1080.0 / 0.1).is_finite());
        let mut mixed = 0u32;
        let mut check = |eye: [f32; 3]| {
            let drawn: Vec<bool> = nodes.iter().map(|g| dag_draws(g, eye, 1080.0, 1.2, 0.1)).collect();
            assert!(dag_leaf_cover(&nodes, &drawn).iter().all(|&n| n == 1), "a hole or an overlap from {eye:?}");
            let levels = [0..48, 48..60, 60..63, 63..64].into_iter().filter(|l| drawn[l.clone()].contains(&true)).count();
            mixed += u32::from(levels > 1);
        };
        for step in 0..9_921 {
            check([0.0, 1.6, -(8.0 + 0.1 * step as f32)]);
        }
        for _ in 0..20_000 {
            let (u, a) = (rng.f32_01(), rng.f32_range(0.0, 2.0 * PI));
            let (s, c) = det_sin_cos_f32(a);
            check([200.0 * u * u * c, rng.f32_range(-5.0, 15.0), 200.0 * u * u * s]);
        }
        assert!(mixed > 100, "the views must see several levels in one instance, {mixed} did");

        // Negative control: the old choice of one level from a representative node leaves holes.
        let one_level = |eye: [f32; 3]| {
            let fits = |i: usize| dag_px(&nodes[i].self_sphere, nodes[i].self_err, eye, 1080.0, 0.1) <= 1.2;
            let level = if fits(63) { 63..64 } else if fits(60) { 60..63 } else if fits(48) { 48..60 } else { 0..48 };
            let drawn: Vec<bool> = (0..64).map(|i| level.contains(&i) && dag_draws(&nodes[i], eye, 1080.0, 1.2, 0.1)).collect();
            dag_leaf_cover(&nodes, &drawn).iter().all(|&n| n == 1)
        };
        assert!((0..9_921).any(|s| !one_level([0.0, 1.6, -(8.0 + 0.1 * s as f32)])));

        // The cook refuses a parent sphere that is too small, siblings that differ by one bit, and an error that shrinks.
        let broken = |edit: &dyn Fn(&mut Vec<GroupLodDesc48>)| {
            let mut n = nodes.clone();
            edit(&mut n);
            check_dag(&n).expect_err("must be refused")
        };
        assert!(broken(&|n| {
            let small = n[48].self_sphere[3] * 0.9;
            n[48].self_sphere[3] = small;
            n[..4].iter_mut().for_each(|c| c.parent_sphere[3] = small);
        }).contains("not inside"));
        assert!(broken(&|n| n[1].parent_err = f32::from_bits(n[1].parent_err.to_bits() + 1)).contains("different"));
        assert!(broken(&|n| n[1].parent_sphere[0] = f32::from_bits(n[1].parent_sphere[0].to_bits() ^ 1)).contains("different"));
        assert!(broken(&|n| {
            n[60].self_err = 0.01;
            n[48..52].iter_mut().for_each(|c| c.parent_err = 0.01);
        }).contains("below self_err"));
        assert!(broken(&|n| n[0].self_err = 0.001).contains("leaf 0"));
        assert!(broken(&|n| n[63].parent_err = 1.0).contains("root 63"));
        // Two parents would draw their children twice, and a node that is its own parent would never be drawn.
        assert!(broken(&|n| {
            n[49] = n[48];
            for leaf in &mut n[4..8] {
                (leaf.parent_sphere, leaf.parent_err) = (leaf.self_sphere, DAG_ROOT_ERR);
            }
        }).contains("node 0 has two parents"));
        assert!(broken(&|n| {
            let g = n[48];
            (n[48].parent_sphere, n[48].parent_err) = (g.self_sphere, g.self_err);
            n[48].child_range = 48 | (1 << 20);
        }).contains("node 48: bad child_range"));
        assert!(cook_dag(&leaves, &errs[..2]).is_err());
    }

    #[test]
    fn t62_r9_authored_levels_switch_at_once() {
        let (mesh, clusters) = ([0.5, 1.0, -0.25, 2.0], [40usize, 12, 3]);
        let level = |i: usize| if i < 40 { 0 } else { usize::from(i >= 52) + 1 };
        // The level the whole mesh shows; none or two of them fail.
        let shown = |nodes: &[GroupLodDesc48], eye: [f32; 3]| {
            let drawn: Vec<bool> = nodes.iter().map(|g| dag_draws(g, eye, 1080.0, 1.2, 0.1)).collect();
            let at = level(drawn.iter().position(|&d| d).expect("one level is drawn"));
            assert!(drawn.iter().enumerate().all(|(i, &d)| d == (level(i) == at)), "from {eye:?}");
            at
        };
        let (nodes, moved) = cook_authored_levels(mesh, &clusters, &[0.0, 0.02, 0.1]).expect("cooks");
        assert_eq!((nodes.len(), moved.len()), (55, 0));
        let mut seen = [0u32; 3];
        for step in 0..1_000 {
            seen[shown(&nodes, [0.0, 1.6, -(0.5 + 0.2 * step as f32)])] += 1;
        }
        assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
        // The rule for simplified meshes would refuse levels 1 and 2.
        assert!(check_dag(&nodes).expect_err("no DAG").contains("leaf 40 has an error"));

        // Equal errors in the source: a warning, and still one level.
        let (nodes, moved) = cook_authored_levels(mesh, &clusters, &[0.0, 0.05, 0.05]).expect("cooks");
        assert_eq!(moved, [2]);
        for step in 0..1_000 {
            shown(&nodes, [0.0, 1.6, -(0.5 + 0.2 * step as f32)]);
        }

        let broken = |edit: &dyn Fn(&mut Vec<GroupLodDesc48>)| {
            let mut n = nodes.clone();
            edit(&mut n);
            check_authored_levels(&n).expect_err("must be refused")
        };
        assert!(broken(&|n| n[7].self_sphere[3] = 1.0).contains("sphere of the mesh"));
        assert!(broken(&|n| n[45].child_range = 1 << 20).contains("bad child_range"));
        assert!(broken(&|n| { n.drain(40..52); }).contains("a gap or an overlap"));
        assert!(broken(&|n| n.truncate(52)).contains("root error"));
        assert!(cook_authored_levels(mesh, &clusters, &[0.01, 0.02, 0.1]).is_err());
    }

    /// Applies each edit to each element in turn and requires a new digest.
    fn moves<T: Clone>(out: &[T], digest: impl Fn(&[T]) -> u64, edits: &[fn(&mut T)]) {
        let before = digest(out);
        for i in 0..out.len() {
            for (k, edit) in edits.iter().enumerate() {
                let mut changed = out.to_vec();
                edit(&mut changed[i]);
                assert_ne!(digest(&changed), before, "element {i}, edit {k}");
            }
        }
    }

    #[test]
    fn t61_every_output_element_moves_the_digest_of_its_kernel() {
        let keys = &build_tier_pso_manifest(1, false, false, true)[..4];
        let r1 = |b: &[u64], rt: &[u16], buf: &[u32], keys: &[WebGpuPsoKey]| digest_r1([b[0], b[1], b[2]], rt, buf, &[keys, keys], 36);
        moves(&[7, 8, 9], |b| r1(b, &[3, 4], &[256, 512], keys), &[|v| *v += 1, |v| *v += 1 << 40]);
        moves(&[3, 4], |s| r1(&[7, 8, 9], s, &[256, 512], keys), &[|v| *v += 1]);
        moves(&[256, 512], |s| r1(&[7, 8, 9], &[3, 4], s, keys), &[|v| *v += 256]);
        moves(keys, |k| r1(&[7, 8, 9], &[3, 4], &[256, 512], k), &[|k| k.entry_point_id ^= 1, |k| k.bucket ^= 1, |k| k.depth_write = !k.depth_write]);

        moves(&[3, 5, 9], digest_r2, &[|v| *v += 1]);
        assert_ne!(digest_r2(&[3, 5]), digest_r2(&[3, 5, 0]));

        // Two chunks of three words, the second with one unused word.
        let (keys, cmds) = ([11u64, 12, 13], [1u64, 2, 3, 4, 5]);
        let with_spare = |c: &[u64], spare| [c, &[spare]].concat();
        moves(&keys, |k| digest_r3(k, &with_spare(&cmds, 0), &[3, 2], 5), &[|v| *v ^= 1, |v| *v ^= 1 << 63]);
        moves(&cmds, |c| digest_r3(&keys, &with_spare(c, 0), &[3, 2], 5), &[|v| *v ^= 1, |v| *v ^= 1 << 63]);
        assert_eq!(digest_r3(&keys, &with_spare(&cmds, 0), &[3, 2], 5), digest_r3(&keys, &with_spare(&cmds, 9), &[3, 2], 5));

        let rigs = [HeroLightRig16::default(); 3];
        moves(&rigs, |r| digest_r4(r, 64), &[|r| r.w0_oct24_weight ^= 1, |r| r.w1_tint_rgb9e5 ^= 1, |r| r.w2_sss_rim ^= 1, |r| r.w3_face_ctrl ^= 1]);

        let lights = LightClusterV2State { zbin_masks: [[0; 4]; 32], tile_masks: [[0; 4]; 144], tile_z_range: [[0; 2]; 144] };
        moves(&[[1.0f32, 2.0, 3.0]; 5], |r| digest_r5(r, &lights), &[|c| c[0] += 0.5, |c| c[1] += 0.5, |c| c[2] += 0.5]);
        moves(&[lights], |s| digest_r5(&[], &s[0]), &[|s| s.zbin_masks[31][3] ^= 1 << 63, |s| s.tile_masks[143][3] ^= 1 << 63, |s| s.tile_z_range[143][1] ^= 1, |s| s.tile_masks[0][0] ^= 1]);

        let pages = [VsmPte64::default(); 3];
        moves(&[5, 6, 7], |s| digest_r6(s, &[1; 3], &[[0; 2]; 3], &pages), &[|v| *v += 1]);
        moves(&[5, 6, 7], |s| digest_r6(&[1; 3], s, &[[0; 2]; 3], &pages), &[|v| *v += 1]);
        moves(&[[5, 6]; 3], |s| digest_r6(&[1; 3], &[1; 3], s, &pages), &[|v| v[0] += 1, |v| v[1] += 1]);
        moves(&pages, |s| digest_r6(&[1; 3], &[1; 3], &[[0; 2]; 3], s), &[|p| p.static_phys_xy ^= 1, |p| p.dyn_phys_xy ^= 1, |p| p.flags_gen ^= 1 << 31]);

        moves(&[0.5f32, 0.25, 1.0], |s| digest_r7(s, &[1, 2]), &[|v| *v += 0.125]);
        moves(&[1, 2], |s| digest_r7(&[0.5], s), &[|v| *v += 1]);
        moves(&[[1.0f32, 2.0, 3.0]; 3], |s| digest_r8(&s[1..], s[0]), &[|c| c[0] += 0.5, |c| c[1] += 0.5, |c| c[2] += 0.5]);
        moves(&[4, 9], |s| digest_r9(s, 128, [0.1, 0.2]), &[|v| *v += 1]);
        moves(&[0.1, 0.2], |s| digest_r9(&[4, 9], 128, [s[0], s[1]]), &[|v| *v += 0.5]);

        let trees = [(3u32, TreeClusterExact40::default()), (4, TreeClusterExact40::default())];
        moves(&[TerrainNodeDesc16::default(); 2], |n| digest_r10(n, &trees, 1), &[
            |n| n.origin_patch_xz[0] = -1,
            |n| n.origin_patch_xz[1] = -1,
            |n| n.min_y_q4 = -1,
            |n| n.max_y_q4 = 1,
            |n| n.lod_lock_morph ^= 1 << 4,
            |n| n.cutout_page_idx ^= 1,
        ]);
        moves(&trees, |t| digest_r10(&[], t, 1), &[
            |t| t.0 += 1,
            |t| t.1.anchor_x_q2 += 1,
            |t| t.1.anchor_z_q2 += 1,
            |t| t.1.alive_mask += 1,
            |t| t.1.species_id += 1,
            |t| t.1.tint_seed += 1,
            |t| t.1.slots[0] += 1,
            |t| t.1.slots[15] += 1,
        ]);

        let slot = MatStreamSlot { resident_mip: 4, requested_mip: 0, last_used_frame: 0, benefit_q: 0 };
        moves(&[slot; 3], |s| digest_r11(1, 2, 3, s, &[4], &[5]), &[|s| s.resident_mip -= 1]);
        moves(&[4, 5], |s| digest_r11(1, 2, 3, &[slot], s, &[5]), &[|m| *m ^= 1 << 63]);
        moves(&[4, 5], |s| digest_r11(1, 2, 3, &[slot], &[4], s), &[|w| *w ^= 1]);

        let reports = [scan_wgsl_single_pass("a", "fn f() {}"), scan_wgsl_single_pass("b", "fn g() {}")];
        moves(&reports, |r| digest_r12(r, 1), &[
            |r| r.m.textures += 1,
            |r| r.m.ssbos += 1,
            |r| r.m.ubos += 1,
            |r| r.m.banned_hits += 1,
            |r| r.m.uniform_stride_violations += 1,
            |r| r.m.nested_comment_unclosed = true,
            |r| r.m.neg_zero_bitcast_hazards += 1,
            |r| r.m.nan_leaky_lt_zero_hazards += 1,
            |r| r.m.core_passed = false,
        ]);
        moves(&reports[..1], |r| digest_r12(r, 1), &[|r| r.m.bytes += 1, |r| r.m.lines += 1]);
    }

    #[test]
    fn t36_r10_borders_are_whole_and_locks_follow_the_cutouts() {
        let bounds = TerrainBounds::new();
        let mut out = [TerrainNodeDesc16::default(); TERRAIN_NODES];
        let (mut flush, mut needed) = (0, 0);
        for eye in [[5.0f32, 3.0], [-200.5, 130.25], [470.0, -500.0], [0.0, 0.0]] {
            let cutouts: Vec<[i32; 4]> = (0..400)
                .map(|i| [eye[0] as i32 - 190 + i % 20 * 19, eye[1] as i32 - 190 + i / 20 * 19])
                .filter(|c| c.iter().all(|v| (-512..=503).contains(v)))
                .map(|[x, z]| [x, z, x + 6, z + 9])
                .collect();
            let (n, coarse, dropped) = select_terrain(TERRAIN_NEAR, eye, &cutouts, &bounds, &mut out);
            assert_eq!((coarse, dropped), (0, 0), "{n} nodes");
            let nodes = &out[..n];
            let (gap, collars) = terrain_gaps_mm(TERRAIN_NEAR, nodes, eye, &cutouts);
            assert!(gap <= 0.001, "{eye:?}: {gap} mm between nodes");
            assert!(nodes.iter().all(|d| (d.lod_lock_morph >> 4) & 0xFF == 0 || d.cutout_page_idx & 0xFFFF != 0));

            // Negative control: without locks a morphing edge leaves the collar.
            let mut changed = out;
            changed[..n].iter_mut().for_each(|d| d.lod_lock_morph &= !0xFF0);
            let unlocked = terrain_gaps_mm(TERRAIN_NEAR, &changed[..n], eye, &cutouts).1;

            // A collar may stand apart only beside a change of level.
            let rect = |d: &TerrainNodeDesc16| {
                let (x, z, side) = (i32::from(d.origin_patch_xz[0]) * 16, i32::from(d.origin_patch_xz[1]) * 16, 16 << (d.lod_lock_morph & 15));
                [x, z, x + side, z + side]
            };
            let touch = |a: [i32; 4], b: [i32; 4]| a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3];
            for ((c, mm), without) in cutouts.iter().zip(&collars).zip(&unlocked) {
                let uneven = nodes.iter().filter(|d| touch(rect(d), *c)).any(|d| nodes.iter().any(|o| touch(rect(d), rect(o)) && (o.lod_lock_morph ^ d.lod_lock_morph) & 15 != 0));
                assert!(*mm <= 0.001 || uneven, "{eye:?}: {mm} mm at cutout {c:?}");
                flush += u32::from(!uneven);
                needed += u32::from(!uneven && *without > 1.0);
            }

            // Negative control: the old rule locked every edge between 30 and 300 m, also beside a coarser node.
            changed = out;
            for d in &mut changed[..n] {
                let r = rect(d).map(|v| v as f32);
                let (dx, dz) = ((r[0] + r[2]) * 0.5 - eye[0], (r[1] + r[3]) * 0.5 - eye[1]);
                if (30.0..300.0).contains(&det_sqrt_f32(dx * dx + dz * dz)) {
                    d.lod_lock_morph |= 0xFF0;
                }
            }
            assert!(terrain_gaps_mm(TERRAIN_NEAR, &changed[..n], eye, &cutouts).0 > 1.0, "{eye:?}");
        }
        assert!(flush > 100 && needed > 10, "{flush} cutouts away from a change of level, {needed} of them need the lock");
    }

    #[test]
    fn t59_r10_a_full_node_list_draws_the_parent_and_leaves_no_hole() {
        let bounds = TerrainBounds::new();
        let mut out = [TerrainNodeDesc16::default(); TERRAIN_NODES];
        // This range asks for 4,096 nodes of level 0.
        let (n, coarse, dropped) = select_terrain(100.0, [0.0, 0.0], &[], &bounds, &mut out);
        assert!(n > 500 && n <= 512, "{n} nodes");
        assert!(coarse > 0);
        assert_eq!(dropped, 0);
        let mut covered = [[0u8; TERRAIN_PATCHES]; TERRAIN_PATCHES];
        for d in &out[..n] {
            let size = 1usize << (d.lod_lock_morph & 15);
            let (x, z) = ((d.origin_patch_xz[0] + 32) as usize, (d.origin_patch_xz[1] + 32) as usize);
            covered[z..z + size].iter_mut().for_each(|row| row[x..x + size].iter_mut().for_each(|c| *c += 1));
        }
        assert!(covered.iter().flatten().all(|&c| c == 1), "every patch is drawn once");
        // The height bounds hold every vertex, morphed or not.
        for d in &out[..n] {
            for g in 0..17 * 17 {
                let h = terrain_vertex_height(100.0, d, g % 17, g / 17, [0.0, 0.0]) * 16.0;
                assert!(f32::from(d.min_y_q4) <= h && h <= f32::from(d.max_y_q4));
            }
        }
    }

    #[test]
    fn t37_r10_terrain_impostors_u16_w13_snap_and_tree40() {
        let (stretch, dominant, float_mm, bary, mv, bytes) = verify_terrain_and_impostor_invariants();
        assert!(stretch <= 1.82 && dominant <= 1.74 && float_mm <= 20.0 && bary <= 1e-6 && mv <= 0.05 && bytes == 125_000);
        assert!(stretch > 1.7 && dominant > 1.7, "the sweep reaches the diagonal normals");
        // Negative control: with the two side projections alone, the strongest one stretches too far at 45 deg.
        let (s, _) = det_sin_cos_f32(det_to_radians(32.0));
        let side = s * det_sqrt_f32(0.5);
        assert!(1.0 / side > 1.82);
        assert_eq!(cliff_weights([side, 0.848, side]), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn t60_r10_tree_clusters_have_the_p9_bytes_and_fit_the_ml_zone() {
        // Bytes worked out by hand from the P9 encoder: anchors 1000 >> 6 and 2000 >> 6, offsets in quarter metres.
        let c = pack_tree_cluster(&[(1_000, 2_000, 1, 2), (1_100, 5_900, 3, 0), (4_991, 2_015, 0, 3)], 2, 0xAB).expect("fits");
        assert_eq!((c.anchor_x_q2, c.anchor_z_q2, c.alive_mask, c.species_id, c.tint_seed), (15, 31, 0b111, 2, 0xAB));
        assert_eq!(c.slots[..3], [1 | (0 << 6) | (1 << 12) | (2 << 14), 2 | (61 << 6) | (3 << 12), 63 | (0 << 6) | (3 << 14)]);
        assert_eq!(c.unpack_slot_q8(1), Some((1_088, 5_888, 3, 0)));
        assert_eq!(c.unpack_slot_q8(3), None);
        assert!(pack_tree_cluster(&[(0, 0, 0, 0), (4_065, 0, 0, 0)], 0, 0).is_none(), "wider than 63 steps");
        assert!(pack_tree_cluster(&[], 0, 0).is_none());

        // 50,000 trees at full fill fit. At 10 a cluster 1,621 of 5,000 clusters turn into cards, the farthest ones.
        assert_eq!(fit_ml_tree_zone("full", &[(16, 0.0); 3_125], 1_271).map(|k| k.len()), Ok(3_125));
        let sparse: Vec<(u32, f32)> = (0..5_000).map(|i| (10, 80.0 + i as f32)).collect();
        assert_eq!(fit_ml_tree_zone("sparse", &sparse, 0), Ok((0..3_379).collect()));
        let err = fit_ml_tree_zone("Greenhollow", &[(16, 0.0); 3_400], 0).expect_err("nothing sparse to merge");
        assert!(err.contains("Greenhollow") && err.contains("136000"));
    }

    #[test]
    fn t38_r10_terrain_node_desc16_morph_q7_encoding() {
        let morph_q7 = 99u32;
        let node = TerrainNodeDesc16 {
            origin_patch_xz: [-12, 34],
            min_y_q4: -64,
            max_y_q4: 128,
            lod_lock_morph: 2u32 | (0xFFu32 << 4) | (1u32 << 12) | (morph_q7 << 13),
            cutout_page_idx: 7,
        };
        assert_eq!((node.lod_lock_morph >> 4) & 0xFF, 0xFF);
        assert_eq!((node.lod_lock_morph >> 13) & 0x7F, morph_q7);
    }

    #[test]
    fn t39_r11_fp16_ftz_aniso_ggx_safe_and_tokuyoshi_aa() {
        assert!(d_ggx_aniso_safe_f32(0.0, 0.0, 0.0, 0.0, 0.0).is_finite());
        let (naive_bad, safe_bad, _, _, _) = verify_r11_safety_and_pbr_oracle();
        assert!(naive_bad > 10_000 && safe_bad == 0);
    }

    #[test]
    fn t39b_r11_material_anisotropy_is_axial_and_feature_gated() {
        let mut mat = MaterialParamBlock128::default();
        let evaluate = |m: &MaterialParamBlock128| d_ggx_material(m, 0.8, 0.6, 0.0);
        mat.pbr_core[1] = 0.5;
        mat.aniso_sss_and_cel[0] = 1.0;
        let iso = d_ggx_aniso_safe_f32(0.8, 0.6, 0.0, 0.25, 0.25);
        assert_eq!(evaluate(&mat), iso); // Default rotation has unit cosine even with zero strength.
        mat.specular_and_coat[3] = 0.8;
        mat.control_words[0] = 1 << (16 + 5); // clearcoat only
        assert_eq!(evaluate(&mat), iso);
        mat.control_words[0] = 1 << (16 + 6);
        let tangent = evaluate(&mat);
        mat.aniso_sss_and_cel[0] = -1.0;
        assert_eq!(evaluate(&mat), tangent);
        mat.aniso_sss_and_cel = [0.0, 1.0, 0.0, 0.0];
        let bitangent = evaluate(&mat);
        assert!(tangent > iso && iso > bitangent);
        assert_eq!(d_ggx_material(&mat, 0.8, 0.0, 0.6), tangent);
        mat.aniso_sss_and_cel = [0.6, 0.8, 0.0, 0.0];
        assert!((d_ggx_material(&mat, 0.8, 0.36, 0.48) / tangent - 1.0).abs() < 1e-6);
        mat.specular_and_coat[3] = 0.0;
        assert_eq!(evaluate(&mat), iso);
        mat.specular_and_coat[3] = 1.0;
        mat.pbr_core[1] = 0.045;
        let peak = d_ggx_material(&mat, 1.0, 0.0, 0.0);
        assert!((peak - 1.0 / (PI * 0.00405 * 0.002)).abs() < 0.02);
    }

    #[test]
    fn t40_r11_lagarde_burley_and_dfg_analytic_ml_v2() {
        let dfg = dfg::dfg_analytic_ml_v2(0.5, 0.3);
        assert!((0.0..=1.0).contains(&dfg[0]) && (0.0..=1.0).contains(&dfg[1]));
    }

    #[test]
    fn t40b_r11_correlated_smith_reference_and_domain_edges() {
        // Analytic at alpha=1: E = 1 - v*log(1+1/v), with E(0)=1.
        for (v, expected) in [(0.0, 1.0), (0.0625, 0.8229241659964865), (0.5, 0.4506938556659451),
                              (1.0, 0.3068528194400547)] {
            let [e, _] = dfg::reference(v, 1.0);
            assert!((e - expected).abs() < 1e-7);
            let [a, b] = dfg::dfg_analytic_ml_v2(v as f32, 1.0);
            assert!((e / f64::from(a + b) - 1.0).abs() < 0.009);
        }
        assert!((dfg::reference(0.0, 1.0)[1] - 1.0 / 21.0).abs() < 1e-8);
        for (v, r) in [(-1.0f32, 0.0f32), (0.0, 0.045), (0.05, 0.045), (1.1, 2.0)] {
            assert_eq!(dfg::dfg_analytic_ml_v2(v, r),
                       dfg::dfg_analytic_ml_v2(v.clamp(0.0, 1.0), r.clamp(0.045, 1.0)));
        }
    }

    #[test]
    fn t41_r11_r16float_13421km_and_outward_floor_zero_leaks() {
        // Exact outward-floor R16Float formula: next_down_f16_bits(sqrt(0.05/z) * (1 - 2^-10))
        let z_safe = 13_390_000.0f32;
        let margin = 1.0f32 - 1.0 / 1024.0;
        let h_ceil = next_down_f16_bits(det_sqrt_f32(0.05 / z_safe) * margin);
        let h_inner = next_down_f16_bits(det_sqrt_f32(0.05 / 13_350_000.0) * margin);
        let h_ftz = next_down_f16_bits(det_sqrt_f32(0.05 / 13_421_000.0) * margin);
        assert!(h_ceil >= 0x0400, "13,390 km floor dipped into subnormal FTZ: 0x{h_ceil:04x}");
        assert!(h_inner > 0x0400, "13,350 km should strictly exceed 0x0400, got 0x{h_inner:04x}");
        assert_eq!(h_ftz, 0x03FF, "13,421 km outward floor hits FTZ subnormal boundary 0x03FF");
        assert!(f16_bits_to_f32(h_ceil) <= det_sqrt_f32(0.05 / z_safe));
    }

    #[test]
    fn t42_r11_hud_atlas_262144_exhaustive_bijective() {
        let mut seen = vec![0u64; (1024 * 512) / 64];
        for i in 0..262_144u32 {
            let (x, y) = hud_zone_coord_v2_rs(i);
            assert!(x < 1024 && y < 512);
            let idx = (y as usize) * 1024 + (x as usize);
            let m = 1u64 << (idx & 63);
            assert_eq!(seen[idx >> 6] & m, 0);
            seen[idx >> 6] |= m;
        }
        // Out-of-bounds indices must clamp cleanly to y == 499 (< 500 atlas bounds!)
        assert_eq!(hud_zone_coord_v2_rs(262_144).1, 499);
        assert_eq!(hud_zone_coord_v2_rs(268_288).1, 499);
    }

    #[test]
    fn t43_r11_material_streaming_v2_60frame_lru() {
        // The last id is the only one in use this frame, and the pool has room for one more texture.
        let slot = |last_used_frame, benefit_q| MatStreamSlot { resident_mip: 4, requested_mip: 0, last_used_frame, benefit_q };
        let mut slots = vec![slot(59, 2_000), slot(59, 3_000), slot(60, 10)];
        let room = |n: u64| 3 * stream_mip_bytes(4) + n * (stream_mip_bytes(0) - stream_mip_bytes(4));
        assert_eq!(stream_fill(&mut slots, 60, room(1)), (room(1), 2, 0));
        assert_eq!(slots.iter().map(|s| s.resident_mip).collect::<Vec<_>>(), [4, 4, 0]);
        assert_eq!(stream_fill(&mut slots, 60, room(2)), (room(2), 1, 0));
        assert_eq!(slots.iter().map(|s| s.resident_mip).collect::<Vec<_>>(), [4, 0, 0]);
        assert_eq!(stream_fill(&mut slots, 60, room(0)).2, 1, "a texture in use that finds no room is reported");

        let (bytes, hot_ev, stale_dem) = verify_r11_material_streaming_lru();
        assert!(bytes <= 12 * 1024 * 1024 && hot_ev == 0 && stale_dem > 0);
        // Non-tautological negative control: under 2 MiB budget (< 5.18 MiB hero demand), hot_ev > 0!
        let (tight_bytes, tight_hot_ev, _) = verify_r11_material_streaming_lru_with_cap(2 * 1024 * 1024);
        assert!(tight_bytes <= 2 * 1024 * 1024 && tight_hot_ev > 0);
    }

    #[test]
    fn t44_r11_decal_and_count_sat_an5_checkerboard() {
        let r = bench_r11_mat_stream_vfx_ui_safety_v2();
        assert!(r.invariant_ok);
    }

    #[test]
    fn t45_r12_wgsl_nested_comment_isolation_and_leak() {
        assert!(scan_wgsl_fast("/* a /* b */ push_constant */ fn f(){}").core_passed);
        assert!(!scan_wgsl_fast("/* a /* b */ c */ push_constant").core_passed);
    }

    #[test]
    fn t46_r12_wgsl_whitespace_var_uniform_half_stride() {
        let bad = "struct S { a: array<vec3h, 4>, b: array<vec4<f16>, 4>, c: array<mat2x2h, 4> }\n@group(0) @binding(0) var <uniform> u: S;";
        let r = scan_wgsl_fast(bad);
        assert!(!r.core_passed && r.uniform_stride_violations >= 1 && r.ubos == 1);
        let good = "struct G { a: array<vec4<f32>, 4> }\n@group(0) @binding(0) var <uniform> u: G;";
        assert!(scan_wgsl_fast(good).core_passed);
    }

    #[test]
    fn t47_r12_wgsl_bitcast_any_var_and_no_bang_bypass() {
        let bad_b = "fn h(my_val: f32) -> u32 { return bitcast<u32>(my_val); }";
        assert!(scan_wgsl_fast(bad_b).neg_zero_bitcast_hazards >= 1);
        let good_b = "fn h(my_val: f32) -> u32 { let c = abs(my_val); return bitcast<u32>(c); }";
        assert_eq!(scan_wgsl_fast(good_b).neg_zero_bitcast_hazards, 0);
        let bad_lt = "fn c(ok: bool, v: f32) -> f32 { if !ok && v < 0.0 { return 0.0; } return v; }";
        assert!(scan_wgsl_fast(bad_lt).nan_leaky_lt_zero_hazards >= 1);
    }

    #[test]
    fn t48_r12_wgsl_const_f16_fma_and_banned_keywords() {
        assert!(!scan_wgsl_fast("const c = fma(vec2h(1.0h), vec2h(0.5h), vec2h(0.25h));").core_passed);
        assert!(!scan_wgsl_fast("var<push_constant> x: u32;").core_passed);
        assert!(!scan_wgsl_fast("override k: u32 = 1u;").core_passed);
        assert!(!scan_wgsl_fast("fn s() { _ = subgroupAdd(1u); }").core_passed);
    }

    #[test]
    fn t49_r12_all_9_embedded_wgsls_have_entry_points_and_pass() {
        assert_eq!(EMBEDDED_WGSL_KERNELS.len(), 9);
        for ew in EMBEDDED_WGSL_KERNELS {
            let has_ep = ew.source.contains("@compute") || ew.source.contains("@fragment") || ew.source.contains("@vertex");
            assert!(has_ep, "embedded {} lacks entry point!", ew.filename);
            let rep = scan_wgsl_fast(ew.source);
            assert!(rep.core_passed, "embedded {} failed", ew.filename);
            assert_eq!(rep.neg_zero_bitcast_hazards, 0);
            assert_eq!(rep.nan_leaky_lt_zero_hazards, 0);
        }
        // The encode of R8 has other values than the `TonemapMode` of D12, so it must not use that name.
        let post = EMBEDDED_WGSL_KERNELS[5].source;
        assert!(post.contains("encode_mode: u32") && !post.contains("tonemap_mode"));
    }

    #[test]
    fn t50_r12_all_11_corpus_wgsls_clean() {
        let files = find_transfer_wgsl_files();
        assert!(files.len() >= 11, "expected >= 11 WGSL files, found {}", files.len());
        for (name, src) in &files {
            let rep = scan_wgsl_fast(src);
            assert!(rep.core_passed, "{name} failed WebGPU-Core");
            assert_eq!(rep.neg_zero_bitcast_hazards, 0, "{name} bitcast hazard");
            assert_eq!(rep.nan_leaky_lt_zero_hazards, 0, "{name} <0.0 hazard");
        }
    }

    #[test]
    fn t51_cli_single_kernel_lookup_valid() {
        for kid in ["R1", "R2", "R4", "R5", "R6", "R12"] {
            let res = run_kernel_by_id(kid);
            assert!(res.is_some(), "missing kernel {kid}");
            assert!(res.unwrap().0.invariant_ok);
        }
        assert!(run_kernel_by_id("R99").is_none());
    }

    #[test]
    fn t52_all_12_render_core_v2_kernels_correct_and_bit_deterministic() {
        let (r1, _, dig1) = run_all_kernels();
        let (r2, _, dig2) = run_all_kernels();
        assert_eq!(r1.len(), 12);
        assert_eq!(dig1, dig2, "master state_digest mismatch across runs");
        for (a, b) in r1.iter().zip(r2.iter()) {
            assert!(correct_ok(a), "Kernel {} ({}) is not correct ({})", a.id, a.name, a.parity_note);
            assert_eq!(
                [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
                [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes],
                "{} counts changed between two runs",
                a.id
            );
            assert_eq!(a.digest, b.digest, "Kernel {} digest non-deterministic!", a.id);
        }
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
            id: "R1",
            name: "x",
            baseline_us: 2.0,
            opt_us: 1.9,
            baseline_work: 10,
            v2_work: 9,
            baseline_bytes: 8,
            v2_bytes: 7,
            cpu_reduction_pct: 5.0,
            work_reduction_pct: 10.0,
            mem_reduction_pct: 12.5,
            parity_note: String::new(),
            digest: 0xD1,
            invariant_ok: true,
        };
        let (digests, counts) = ([("R1", 0xD1)], [("R1", [10, 9, 8, 7])]);
        assert!(correct_against(&r, &[], &[]) && correct_against(&r, &digests, &counts));
        (r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct) = (99.0, 99.0, 99.0);
        assert!(correct_against(&r, &digests, &counts));
        assert!(!correct_against(&r, &[("R1", 0xD2)], &counts), "wrong digest");
        for i in 0..4 {
            let mut wrong = counts;
            wrong[0].1[i] += 1;
            assert!(!correct_against(&r, &digests, &wrong), "wrong count {i}");
        }
        assert!(!correct_against(&r, &[("R2", 0xD1)], &counts), "kernel without a pin");
        r.invariant_ok = false;
        assert!(!correct_against(&r, &digests, &counts));
    }

    #[test]
    fn scorecard_every_kernel_names_its_baseline() {
        for (i, (id, name)) in BASELINES.iter().enumerate() {
            assert_eq!(*id, format!("R{}", i + 1));
            let what = name.strip_prefix("m6: ").or_else(|| name.strip_prefix("standard: "));
            assert!(what.is_some_and(|w| !w.is_empty()) || matches!(*name, "uncached" | "synthetic"), "{id} {name}");
        }
    }

    #[test]
    #[should_panic(expected = "a timing round returned digest")]
    fn scorecard_a_round_with_another_digest_fails() {
        let mut calls = 0u64;
        bench_paired_us(|| 1, || {
            calls += 1;
            calls
        });
    }

    /// (name, module, answer) of each case of `wgsl_gate_cases.txt`; `column` 1 holds the answer of R12, 2 that of P6.
    fn wgsl_gate_cases(column: usize) -> Vec<(&'static str, &'static str, bool)> {
        let parts = include_str!("wgsl_gate_cases.txt").split("\n== ").skip(1);
        parts
            .map(|part| {
                let (head, text) = part.split_once('\n').unwrap();
                let fields: Vec<&str> = head.split('|').map(str::trim).collect();
                assert!(fields[1] == fields[2] || !fields[4].is_empty(), "{head}: the gates differ without a reason");
                assert!(matches!(fields[column], "accept" | "refuse"), "{head}");
                (fields[0], text, fields[column] == "accept")
            })
            .collect()
    }

    #[test]
    fn t54_r12_judges_the_shared_cases_as_listed() {
        let cases = wgsl_gate_cases(1);
        assert!(cases.len() >= 102, "{}", cases.len());
        let (mut words, mut spans) = (Vec::new(), Vec::new());
        for (name, text, accepted) in cases {
            let m = scan_wgsl_fast(text);
            assert_eq!(m.core_passed && m.neg_zero_bitcast_hazards + m.nan_leaky_lt_zero_hazards == 0, accepted, "{name}: {m:?}");
            assert_eq!(scan_wgsl_token_list(text, &mut words, &mut spans).0, m, "the scanners disagree on {name}");
        }
    }

    #[test]
    fn t55_r12_bounds_the_bytes_that_the_memory_rule_reads() {
        let limit = wgsl_rules::MAX_READ_BYTES;
        let variables: String = (0..200).map(|i| format!("var a{i}: S; ")).collect();
        let module = format!("struct S {{ a: f32 }}\n@compute @workgroup_size(1) fn main() {{ {variables}}}");
        assert!(scan_wgsl_fast(&module).core_passed);
        for filler in [" ".repeat(1 << 20), format!("/*{}*/", "x".repeat(1 << 20))] {
            let source = filler + &module;
            let (m, read) = scan_wgsl_counted(&source);
            assert!(m.memory_refused && !m.core_passed);
            // The lexer ends the token that passes the limit.
            assert!(read > limit && read <= limit + source.len() as u64, "{read}");
        }
    }

    #[test]
    fn t56_r12_bounds_every_look_ahead() {
        let n = 100_000;
        let (mut words, mut spans) = (Vec::new(), Vec::new());
        let main = |body: String| format!("@compute @workgroup_size(1) fn main() {{ {body} }}\n");
        let limit = wgsl_rules::MAX_READ_BYTES;
        let nested = |n: usize, open: &str, close: &str| open.repeat(n) + "1.0" + &close.repeat(n);
        let bodies = |n: usize| [
            format!("let a = {};", nested(n, "vec2(0.0, ", ")")),
            format!("let a = {};", nested(n, "bitcast<u32>(", ")")),
            format!("let a = {};", nested(n, "vec2(0.0 < ", ")")),
            format!("let a = {};", nested(n, "a[", "]")),
            format!("let a = {};", nested(n, "max(a, ", ")")),
            format!("let a = {};", nested(n, "(", ")")),
            nested(n, "{", "}"),
            "vec2(0.0, ".repeat(n),
            "bitcast<u32>(1.0 } ".repeat(n),
        ];
        for body in bodies(1_000) {
            let source = main(body);
            let (m, read) = scan_wgsl_counted(&source);
            assert!(m.nesting_refused && !m.core_passed && read < 256 * source.len() as u64, "{read} {}", &source[..60]);
            assert_eq!(scan_wgsl_token_list(&source, &mut words, &mut spans).0, m);
        }
        for body in bodies(n) {
            let source = main(body);
            let (m, read) = scan_wgsl_counted(&source);
            assert!((m.nesting_refused || m.memory_refused) && !m.core_passed && read <= limit + source.len() as u64, "{read} {}", &source[..60]);
        }
        // Looks ahead that no bracket ends stop at the limit of reads.
        let main = main(String::new());
        let tree: String = (0..15).map(|i| format!("struct S{i} {{ {} }}\n", format!("a: S{}, ", i + 1).repeat(12))).collect();
        for source in [
            format!("fn f() {{ {} }}", "let a ".repeat(n)),
            format!("fn f() {{ {} }}", "let a = abs ".repeat(n)),
            "var<uniform> ".repeat(n) + &main,
            format!("{tree}struct S15 {{ a: vec4f }}\n@group(0) @binding(0) var<uniform> u: S2;\n{main}"),
        ] {
            let (m, read) = scan_wgsl_counted(&source);
            assert!(m.memory_refused && !m.core_passed && read <= limit + source.len() as u64, "{read} {}", &source[..60]);
        }
        // A type of too many levels ends the check of its layout before the stack does.
        let uniform = |ty: &str| format!("@group(0) @binding(0) var<uniform> u: {ty};\n{main}");
        let arrays = |n: usize, leaf: &str| uniform(&("array<".repeat(n) + leaf + &", 1>".repeat(n)));
        let structs = |n: usize, leaf: &str| {
            let outer: String = (1..n).map(|i| format!("struct S{i} {{ a: S{} }}\n", i + 1)).collect();
            format!("{outer}struct S{n} {{ a: {leaf} }}\n{}", uniform("S1"))
        };
        // A vector is one of the 15 levels, a matrix two, a scalar none.
        for (leaf, most) in [("vec4f", 14), ("vec4<f32>", 14), ("mat4x4f", 13), ("mat4x4<f32>", 13)] {
            assert!(scan_wgsl_fast(&arrays(most, leaf)).core_passed && scan_wgsl_fast(&structs(most, leaf)).core_passed, "{leaf}");
            for source in [arrays(most + 1, leaf), arrays(n, leaf), structs(most + 1, leaf)] {
                assert_eq!(scan_wgsl_fast(&source).uniform_stride_violations, 1, "{leaf}");
            }
        }
        assert!(scan_wgsl_fast(&structs(15, "f32")).core_passed);
        assert_eq!(scan_wgsl_fast(&structs(16, "f32")).uniform_stride_violations, 1);
    }

    #[test]
    fn t57_r12_counts_braces_and_brackets_apart() {
        let source = |braces: usize, brackets: usize| {
            let value = "(".repeat(brackets) + "1.0" + &")".repeat(brackets);
            // The body of the function is the first of the braces. Those of a comment do not count.
            format!("fn f() {{ /* {{{{(( */ {}let a = {value};{} }}\n{}", "{ ".repeat(braces - 1), " }".repeat(braces - 1), "fn g() { { } }\n".repeat(200))
        };
        assert!(scan_wgsl_fast(&source(127, 127)).core_passed);
        for (braces, brackets) in [(128, 1), (1, 128)] {
            let m = scan_wgsl_fast(&source(braces, brackets));
            assert!(m.nesting_refused && !m.core_passed);
        }
    }

    #[test]
    fn t53_r12_scanner_forward_nested_f16_and_whitespace_lt_zero() {
        verify_r12_synthetic_traps();
        assert!(!scan_wgsl_fast("struct T { m: array<mat4x2h, 2> }\n@group(0) @binding(0) var<uniform> u: T;").core_passed);
        assert!(scan_wgsl_fast("fn k(a: f32) -> bool { return a\n  < 0.0; }").nan_leaky_lt_zero_hazards >= 1);
    }
}
