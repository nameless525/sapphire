//! WorldRenderCore v2 — Submodule 2: G6–G9 (City Crowds, Masked SOC, Ocean Newton & Froxel/Wind/Shelter).
//!
//! Strict Safe-Rust rules:
//! - Pure Safe-Rust only (zero FFI/safety bypasses, zero fused multiply-add calls, zero external `libm` calls, zero FMA instructions, zero banned H08 tokens).
//! - Pure-Rust deterministic `crate::det_*` + local pure-Rust helpers, `#[repr(C)]` ABI proofs,
//!   and honest paired AB/BA benchmarking.

use crate::{
    canon_zero_f32, det_atan_f32, det_exp_f32, det_floor_f32, det_floor_i32, det_round_rne_i32,
    det_sin_cos_f32, f16_bits_to_f32, f32_to_f16_bits, fnv_mix_f32, fnv_mix_u32,
    fnv_mix_u64, paired_bench_hashed, pct_reduction, pct_reduction_u64, Bs3PortalLink24, KernelResult,
    PairedRun, PortalAcousticCacheV2, PortalGraph16, PortalPath32, SimWindProfile32, SplitMix64, FNV_OFFSET, MASTER_SEED,
};
use core::mem::{align_of, offset_of, size_of, size_of_val};
use std::hint::black_box;

const DET_PI_F32: f32 = 3.141_592_65;
const DET_TAU_F32: f32 = 6.283_185_3;
const DET_TAU_F64: f64 = 6.283_185_307_179_586_5;

// ===========================================================================
// Pure-Rust Zero-Libm Local Math Helpers
// ===========================================================================

#[inline]
fn det_tan_f32(x: f32) -> f32 {
    let (s, c) = det_sin_cos_f32(x);
    s / c
}

#[inline]
fn det_floor_i64(x: f64) -> i64 {
    let t = x as i64;
    if (t as f64) > x {
        t - 1
    } else {
        t
    }
}

#[inline]
fn det_floor_f64(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    if x >= 4_503_599_627_370_496.0 || x <= -4_503_599_627_370_496.0 {
        return x;
    }
    det_floor_i64(x) as f64
}

#[inline]
fn det_sin_cos_f64(x: f64) -> (f64, f64) {
    const INV_FRAC_PI_2: f64 = 0.636_619_772_367_581_4;
    const PI_2_A: f64 = 1.570_796_326_794_896_6;
    const PI_2_B: f64 = 6.123_233_995_736_766e-17;
    const PI_2_C: f64 = -1.497_384_904_859_169_7e-33;
    let q_f = x * INV_FRAC_PI_2;
    let q = if q_f >= 0.0 {
        (q_f + 0.5) as i64
    } else {
        (q_f - 0.5) as i64
    };
    let qf = q as f64;
    let r = ((x - qf * PI_2_A) - qf * PI_2_B) - qf * PI_2_C;
    let r2 = r * r;
    let s = r
        * (1.0
            + r2 * (-0.166_666_666_666_666_66
                + r2 * (0.008_333_333_333_333_333
                    + r2 * (-0.000_198_412_698_412_698_4
                        + r2 * (2.755_731_922_398_589e-6
                            + r2 * (-2.505_210_838_544_172e-8
                                + r2 * 1.605_904_383_682_161_3e-10))))));
    let c = 1.0
        + r2 * (-0.5
            + r2 * (0.041_666_666_666_666_664
                + r2 * (-0.001_388_888_888_888_889
                    + r2 * (2.480_158_730_158_73e-5
                        + r2 * (-2.755_731_922_398_589e-7
                            + r2 * (2.087_675_698_786_81e-9
                                - r2 * 1.147_074_559_772_972_5e-11))))));
    match q & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

#[cfg(test)]
/// Legacy upload-side control. 8 f32 lanes without FMA: Cody-Waite reduction in f64, then Taylor sine and cosine. Absolute error at most 1.2e-7
/// for |x| <= 1e5; near a zero of the function that can be many ULP.
#[inline]
fn det_sin_cos_soa8(xs: [f32; 8]) -> ([f32; 8], [f32; 8]) {
    const INV_FRAC_PI_2: f64 = 0.636_619_772_367_581_4;
    const PI_2_HI: f64 = 1.570_796_326_794_896_6;
    const PI_2_LO: f64 = 6.123_233_995_736_766e-17;
    let mut s_out = [0.0f32; 8];
    let mut c_out = [0.0f32; 8];
    let mut i = 0usize;
    while i < 8 {
        let x = xs[i];
        if !x.is_finite() || x > 1.0e7 || x < -1.0e7 {
            let (sv, cv) = det_sin_cos_f32(x);
            s_out[i] = sv;
            c_out[i] = cv;
            i += 1;
            continue;
        }
        let xd = x as f64;
        let qf = xd * INV_FRAC_PI_2;
        let q = if qf >= 0.0 {
            (qf + 0.5) as i64
        } else {
            (qf - 0.5) as i64
        };
        let qi = q as f64;
        let r = ((xd - qi * PI_2_HI) - qi * PI_2_LO) as f32;
        let r2 = r * r;
        let s = r
            * (1.0
                + r2 * (-0.166_666_67
                    + r2 * (0.008_333_334
                        + r2 * (-0.000_198_412_7 + r2 * 2.755_732e-6))));
        let c = 1.0
            + r2 * (-0.5
                + r2 * (0.041_666_668
                    + r2 * (-0.001_388_888_9 + r2 * 2.480_158_7e-5)));
        let (sv, cv) = match q & 3 {
            0 => (s, c),
            1 => (c, -s),
            2 => (-s, -c),
            _ => (-c, s),
        };
        s_out[i] = canon_zero_f32(sv);
        c_out[i] = canon_zero_f32(cv);
        i += 1;
    }
    (s_out, c_out)
}

/// Pure-Rust zero-libm positive IEEE-754 f64 sqrt (safe for all x > 0 including x < 1.0).
#[inline]
fn det_sqrt_f64(x: f64) -> f64 {
    if !(x > 0.0) {
        return if x == 0.0 { 0.0 } else { f64::NAN };
    }
    if !x.is_finite() {
        return x;
    }
    let mut xs = x;
    let mut scale = 1.0f64;
    if xs < 1e-200 {
        xs *= 1.801_439_850_948_198_4e16;
        scale = 7.450_580_596_923_828e-9;
    }
    let bits = xs.to_bits();
    let guess_bits = (bits >> 1).wrapping_add(0x1FF8_0000_0000_0000);
    let mut g = f64::from_bits(guess_bits);
    g = 0.5 * (g + xs / g);
    g = 0.5 * (g + xs / g);
    g = 0.5 * (g + xs / g);
    g = 0.5 * (g + xs / g);
    g = 0.5 * (g + xs / g);
    g = 0.5 * (g + xs / g);
    g * scale
}

/// Pure-Rust zero-libm positive IEEE-754 f32 sqrt (safe for all x > 0 including x < 1.0).
#[inline]
fn det_sqrt_f32(x: f32) -> f32 {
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
    g = 0.5 * (g + xd / g);
    g as f32
}

/// Pure-Rust zero-libm atan2(y, x).
#[inline]
fn det_atan2_f32(y: f32, x: f32) -> f32 {
    const PI: f32 = core::f32::consts::PI;
    const FRAC_PI_2: f32 = core::f32::consts::FRAC_PI_2;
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

/// Pure-Rust zero-libm positive-sqrt acos(x) safe for x near +-1.0.
#[inline]
fn det_acos_f32(x: f32) -> f32 {
    let xc = (x as f64).clamp(-1.0, 1.0);
    let s = det_sqrt_f64(((1.0 - xc) * (1.0 + xc)).max(0.0)) as f32;
    det_atan2_f32(s, xc as f32)
}

/// Branchless non-FMA Pade-(2,2) rational exp(-u) via 4 squarings (rel err < 3.5e-4 on u in [0, 8]).
#[inline]
fn exp_neg_pade22(u: f32) -> f32 {
    if u <= 0.0 {
        return 1.0;
    }
    if u >= 10.0 {
        return 0.0;
    }
    let v = u * 0.0625; // v in (0, 0.625)
    let v2 = v * v;
    let six_v = 6.0 * v;
    let num = (12.0 - six_v) + v2;
    let den = (12.0 + six_v) + v2;
    let r1 = num / den;
    let r2 = r1 * r1;
    let r4 = r2 * r2;
    let r8 = r4 * r4;
    r8 * r8
}

/// Pure-Rust non-FMA bit-seeded 2-step Newton-Raphson rsqrt(x) for x > 0.
#[inline]
fn det_rsqrt_f32(x: f32) -> f32 {
    if !(x > 0.0) {
        return 0.0;
    }
    let bits = x.to_bits();
    let guess_bits = 0x5F37_5A86u32.wrapping_sub(bits >> 1);
    let mut y = f32::from_bits(guess_bits);
    let half_x = 0.5 * x;
    y = y * (1.5 - half_x * y * y);
    y = y * (1.5 - half_x * y * y);
    y
}

#[inline]
fn fnv_mix_u16(h: u64, v: u16) -> u64 {
    fnv_mix_u32(h, v as u32)
}

// ===========================================================================
// ABI Struct Definitions & Compile-Time Proofs (>= 16 proofs)
// ===========================================================================

/// G6: Hasselgren 8x4 tile Hi-Z state (12 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SocTile8x4 {
    pub z0: f32,
    pub z1: f32,
    pub mask: u32,
}

/// G6: Quantized i16 edge deltas for an occluder hull triangle (12 B exact).
#[repr(C, align(2))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HullTriEdges12 {
    pub a: [i16; 3],
    pub b: [i16; 3],
}

/// G6: Q22 Coupled Off-Center Guard-Band & 4-Corner Clamp config (24 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Q22GuardConfig24 {
    pub vfov_deg: f32,
    pub aspect: f32,
    pub guard_trail_deg: f32,
    pub guard_lead_deg: f32,
    pub clamped_yaw_deg: f32,
    pub clamped_pitch_deg: f32,
}

/// G7 (WL2): Coincident actor run-length span descriptor (8 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoincidentSpan8 {
    pub start_rank: u16,
    pub len: u16,
    pub epoch_and_flags: u32,
}

/// G7 (WL2): L5 PresScratch AoSoA-8 lane block (128 B exact: 8 agents x (x, z, vx, vz)).
#[repr(C, align(32))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PresCrowdLane128 {
    pub x: [f32; 8],
    pub z: [f32; 8],
    pub vx: [f32; 8],
    pub vz: [f32; 8],
}

/// G7 (WL3): Per-page metadata in SpatialAtlasSlice21 (16 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpatialPageMeta16 {
    pub cell_xz: [i16; 2],
    pub realm_floor: u16,
    pub smart_obj_epoch: u16,
    pub dirty_mask: u16,
    pub actor_count: u16,
    pub flags: u32,
}

/// G7 (WL2/G8 control): Desktop Pool 5 Slice 21 (32,768 B exact; L5 writes 0 B here!).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct SpatialAtlasSlice21Da {
    pub actor_subcell_masks: [[[u64; 4]; 16]; 48],
    pub channel_l0_4m: [[u64; 12]; 8],
    pub channel_l1_16m: [u64; 8],
    pub page_meta: [SpatialPageMeta16; 48],
    pub slot_remap: [u8; 256],
    pub dense_2m_overlay_and_hdr: [u8; 6336],
}

/// G7 (WL3): Transactional S3 SmartObjectSlot (16 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SmartObjectSlot16 {
    pub owner_actor64: u64,
    pub entity_id: u32,
    pub slot_idx: u8,
    pub flags: u8,
    pub page_epoch: u16,
}

/// G7 (WL3): Contested SmartObject arbitration claim (16 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArbClaim16 {
    pub actor_id: u64,
    pub target_entity: u32,
    pub slot_idx: u8,
    pub priority: u8,
    pub fifo_seq: u16,
}

/// G7 (WL2): Baseline uncompacted AoS crowd agent record (64 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BaselineCrowdAgent64 {
    pub x: f32,
    pub z: f32,
    pub vx: f32,
    pub vz: f32,
    pub fx: f32,
    pub fz: f32,
    pub heading_and_pad: [f32; 10],
}

/// G7 (WL3): Baseline uncompacted ECS SmartObject slot with inline bounds & pad (64 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BaselineSmartSlot64 {
    pub owner_actor64: u64,
    pub entity_id: u32,
    pub slot_idx: u8,
    pub flags: u8,
    pub page_epoch: u16,
    pub world_bounds_and_pose: [f32; 8],
    pub meta_pad: [u32; 4],
}

/// G7 (WL8): Bit-exact 624 B (39 x vec4<u32>) G0 UBO with 320-bit flag tail at bytes 580..620.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct Wl8PageTableUbo624 {
    /// 289 cells x (slot0: u8, slot1: u8) = 578 B.
    pub slots: [[u8; 2]; 289],
    /// 2 B alignment pad to offset 580 (word 145).
    pub _pad: u16,
    /// 10 x u32 = 320 bits covering all 289 cells at bytes 580..620.
    pub flags: [u32; 10],
    /// 4 B header: device_epoch: u16 | rev_lo: u16 at bytes 620..624.
    pub epoch_rev: u32,
}

/// G8 (BI1a): Double-float k + Gerstner wave band descriptor (32 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GerstnerBand32 {
    pub k_hi: [f32; 2],
    pub k_lo: [f32; 2],
    pub amp: f32,
    pub chop: f32,
    pub omega: f32,
    pub phase0: f32,
}

/// G8 (BI1a): Rebase-invariant local chop offset state (8 B exact, 0..30 m/s & +-50 km safe).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PontoonState8 {
    pub d_prev_xz: [f32; 2],
}

/// G8 (BI1a): Symmetric part of the last sampled Jacobian and horizontal rate, for prediction only
/// (20 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PontoonPredict20 {
    pub jacobian: [f32; 3],
    pub d_dt: [f32; 2],
}

/// G8 (BI1a): Historical scalar-row ABI control (64 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BaselinePontoon64 {
    pub world_xz: [f64; 2],
    pub hull_step: [f32; 2],
    pub d_prev: [f32; 2],
    pub predict: PontoonPredict20,
    pub coast_damp: f32,
    pub height: f32,
    pub _pad: u32,
}

/// G8 (BI1a): 8-wave Gerstner SoA-8 upload block (256 B exact).
#[repr(C, align(32))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GerstnerWaveSoa8 {
    pub kx_hi: [f32; 8],
    pub kx_lo: [f32; 8],
    pub kz_hi: [f32; 8],
    pub kz_lo: [f32; 8],
    pub amp: [f32; 8],
    pub chop: [f32; 8],
    pub omega: [f32; 8],
    pub phase0: [f32; 8],
}

/// G9 (BI5): 144-bit macro-tile active-column mask over 64x36 grid (24 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FroxelActiveMask24 {
    pub words: [u64; 3],
}

/// G9 (BI6): 128 B 2-bit super-tile summary over 16 KiB ShelterBitplane (128 B exact).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShelterSuperMask128 {
    pub words: [u64; 16],
}

/// G9 (BI6): Compact WL12 indoor OBB descriptor (32 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wl12Obb32 {
    pub min_xyz: [f32; 3],
    pub is_void: u32,
    pub max_xyz: [f32; 3],
    pub room_id: u32,
}

/// G9 (BI6): 8-volume wind group AABB bound in f64 source frame (64 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindVolGroup8 {
    pub min_xyz: [f64; 3],
    pub max_xyz: [f64; 3],
    pub max_radius: f32,
    pub max_reach: f32,
    pub _pad: [u32; 2],
}

/// G9 (BI6): W6 3x3 ring per-slot slab origin Y header (48 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct W6RingHeader48 {
    pub slab_origin_y: [f32; 9],
    pub origin_cell_xz: [i32; 2],
    pub rev: u32,
}

// Compile-time ABI size_of proofs (the count is abi_proof_count()) + alignment & field offset proofs
const _: () = assert!(size_of::<SocTile8x4>() == 12);
const _: () = assert!(size_of::<HullTriEdges12>() == 12);
const _: () = assert!(size_of::<TriSetupI16>() == 112);
const _: () = assert!(size_of::<Q22GuardConfig24>() == 24);
const _: () = assert!(size_of::<CoincidentSpan8>() == 8);
const _: () = assert!(size_of::<PresCrowdLane128>() == 128);
const _: () = assert!(size_of::<SpatialPageMeta16>() == 16);
const _: () = assert!(size_of::<SpatialAtlasSlice21Da>() == 32768);
const _: () = assert!(size_of::<SmartObjectSlot16>() == 16);
const _: () = assert!(size_of::<ArbClaim16>() == 16);
const _: () = assert!(size_of::<Wl8PageTableUbo624>() == 624);
const _: () = assert!(size_of::<PortalPath32>() == 4);
const _: () = assert!(size_of::<Bs3PortalLink24>() == 24);
const _: () = assert!(size_of::<PortalAcousticCacheV2>() == 2256);
const _: () = assert!(size_of::<GerstnerBand32>() == 32);
const _: () = assert!(size_of::<PontoonState8>() == 8);
const _: () = assert!(size_of::<PontoonPredict20>() == 20);
const _: () = assert!(size_of::<BaselinePontoon64>() == 64);
const _: () = assert!(size_of::<GerstnerWaveSoa8>() == 256);
const _: () = assert!(size_of::<FroxelActiveMask24>() == 24);
const _: () = assert!(size_of::<ShelterSuperMask128>() == 128);
const _: () = assert!(size_of::<Wl12Obb32>() == 32);
const _: () = assert!(size_of::<SimWindProfile32>() == 32);
const _: () = assert!(size_of::<WindVolGroup8>() == 64);
const _: () = assert!(size_of::<W6RingHeader48>() == 48);
const _: () = assert!(size_of::<BaselineCrowdAgent64>() == 64);
const _: () = assert!(size_of::<BaselineSmartSlot64>() == 64);

const _: () = assert!(offset_of!(Wl8PageTableUbo624, flags) == 580);
const _: () = assert!(offset_of!(Wl8PageTableUbo624, epoch_rev) == 620);
const _: () = assert!(offset_of!(SimWindProfile32, ekman_veer_q8) == 30);
const _: () = assert!(align_of::<PortalAcousticCacheV2>() == 16);
const _: () = assert!(align_of::<SimWindProfile32>() == 16);
const _: () = assert!(align_of::<Wl8PageTableUbo624>() == 16);

pub fn abi_proof_count() -> usize {
    27
}

// ===========================================================================
// G6: wl5_masked_soc_i16_v2 (D14/WL5)
// ===========================================================================

/// Desktop buffer: 32 x 36 tiles, 13,824 B.
const SOC_DESKTOP: (usize, usize) = (256, 144);
/// Mobile-High buffer: 20 x 19 tiles, 4,560 B.
const SOC_MOBILE_HIGH: (usize, usize) = (160, 76);
/// Occluders are clipped to this many pixels on both sides of the origin, so that 1/16 px fits in i16.
const SOC_GUARD_PX: f32 = 512.0;

const ROW_COV_LUT: [u8; 256] = {
    let mut lut = [0u8; 256];
    let mut s = 0usize;
    while s < 16 {
        let mut e = 0usize;
        while e < 16 {
            if s < 8 && e <= 8 && e > s {
                lut[(s << 4) | e] = (((1u16 << e) - (1u16 << s)) & 0xFF) as u8;
            }
            e += 1;
        }
        s += 1;
    }
    lut
};

#[derive(Clone, Copy)]
struct OccTriF32 {
    x: [f32; 3],
    y: [f32; 3],
    z: [f32; 3],
}

#[derive(Clone, Copy)]
struct QueryAabbF32 {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z_max: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TriSetupI16 {
    edges: HullTriEdges12,
    vx16: [i32; 3],
    vy16: [i32; 3],
    thresh: [i32; 3],
    inv_step: [u32; 3],
    z_min: f32,
    z_max: f32,
    z_base: f32,
    dz_dx: f32,
    dz_dy: f32,
    px0: usize,
    py0: usize,
    px1: usize,
    py1: usize,
}

/// Q22 Analytic 4-Corner Runtime Late-Latch Clamp: guarantees 0.00 px black borders at ALL FOVs/aspects!
fn q22_clamp_late_latch_4corner(
    vfov_deg: f32,
    aspect: f32,
    guard_neg_deg: f32,
    guard_pos_deg: f32,
    req_yaw_deg: f32,
    req_pitch_deg: f32,
) -> (f32, f32, f32, f32) {
    let deg2rad = DET_PI_F32 / 180.0;
    let hy = 0.5 * vfov_deg * deg2rad;
    let ty = det_tan_f32(hy);
    let tx = ty * aspect;
    let hx = det_atan_f32(tx);
    let tx_max = det_tan_f32(hx + guard_pos_deg * deg2rad);
    let tx_min = -det_tan_f32(hx + guard_neg_deg * deg2rad);
    let ty_max = det_tan_f32(hy + guard_pos_deg * deg2rad);
    let ty_min = -det_tan_f32(hy + guard_neg_deg * deg2rad);

    // Shaded area inflation ratio relative to nominal viewport
    let area_ratio = ((tx_max - tx_min) * (ty_max - ty_min)) / (4.0 * tx * ty);

    let corner_fits = |yaw_d: f32, pitch_d: f32| -> bool {
        let (sy, cy) = det_sin_cos_f32(yaw_d * deg2rad);
        let (sp, cp) = det_sin_cos_f32(pitch_d * deg2rad);
        for &sx in &[-1.0f32, 1.0] {
            for &sy_c in &[-1.0f32, 1.0] {
                let vx = sx * tx;
                let vy = sy_c * ty;
                let vz = 1.0f32;
                // Positive pitch looks up, towards the leading margin `guard_pos_deg`.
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

    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    if !corner_fits(req_yaw_deg, req_pitch_deg) {
        for _ in 0..16 {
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
    let (_, cy2) = det_sin_cos_f32(0.5 * y_out.abs() * deg2rad);
    let (_, cp2) = det_sin_cos_f32(0.5 * p_out.abs() * deg2rad);
    let delta_diag_deg = (2.0 * det_acos_f32((cy2 * cp2).clamp(-1.0, 1.0))) / deg2rad;
    (y_out, p_out, delta_diag_deg, area_ratio)
}

/// Mobile aspect-adaptive guard-band tightening keeping pixel overhead <= +12.0%.
fn q22_mobile_adaptive_guards(vfov_deg: f32, aspect: f32) -> (f32, f32) {
    let base_lead = 2.0f32;
    let base_trail = if vfov_deg >= 85.0 { 0.8f32 } else { 1.0f32 };
    let deg2rad = DET_PI_F32 / 180.0;
    let hy = 0.5 * vfov_deg * deg2rad;
    let ty = det_tan_f32(hy);
    let tx = ty * aspect;
    let hx = det_atan_f32(tx);
    let check_scale = |s: f32| -> f32 {
        let lp = base_lead * s * deg2rad;
        let ln = base_trail * s * deg2rad;
        let tx_span = det_tan_f32(hx + lp) + det_tan_f32(hx + ln);
        let ty_span = det_tan_f32(hy + lp) + det_tan_f32(hy + ln);
        (tx_span * ty_span) / (4.0 * tx * ty)
    };
    if check_scale(1.0) <= 1.12 {
        return (base_trail, base_lead);
    }
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..16 {
        let mid = 0.5 * (lo + hi);
        if check_scale(mid) <= 1.119_5 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (base_trail * lo, base_lead * lo)
}

/// Clip a projected occluder to the guard band and hand each triangle of the resulting fan to `emit`: at most 7
/// vertices, so at most 5 triangles. Reverse-Z depth is linear in screen space. The new vertices are solved in f64 and
/// rounded to f32 once, which the error bound of `setup_tri_i16` covers. A nonfinite vertex drops the occluder.
#[inline]
fn clip_to_guard_band(t: &OccTriF32, mut emit: impl FnMut(&OccTriF32)) {
    let outside = |v: &f32| !(v.abs() <= SOC_GUARD_PX);
    if !t.x.iter().chain(&t.y).any(outside) {
        emit(t);
        return;
    }
    if !t.x.iter().chain(&t.y).chain(&t.z).all(|v| v.is_finite()) {
        return;
    }
    let mut poly = [[0.0f64; 3]; 8];
    let mut n = 3usize;
    for k in 0..3 {
        poly[k] = [t.x[k] as f64, t.y[k] as f64, t.z[k] as f64];
    }
    for (axis, sign) in [(0usize, 1.0f64), (0, -1.0), (1, 1.0), (1, -1.0)] {
        let input = poly;
        let count = n;
        n = 0;
        let room = |p: &[f64; 3]| SOC_GUARD_PX as f64 - sign * p[axis];
        for k in 0..count {
            let (a, b) = (input[k], input[(k + 1) % count]);
            let (ra, rb) = (room(&a), room(&b));
            if ra >= 0.0 {
                poly[n] = a;
                n += 1;
            }
            if (ra >= 0.0) != (rb >= 0.0) {
                let s = ra / (ra - rb);
                poly[n] = core::array::from_fn(|c| a[c] + (b[c] - a[c]) * s);
                poly[n][axis] = sign * SOC_GUARD_PX as f64;
                n += 1;
            }
        }
    }
    for k in 2..n {
        let v = [poly[0], poly[k - 1], poly[k]];
        emit(&OccTriF32 {
            x: v.map(|p| p[0] as f32),
            y: v.map(|p| p[1] as f32),
            z: v.map(|p| p[2] as f32),
        });
    }
}

/// Clip and set up every occluder. Returns 16 units for each triangle set up, as the reference raster is billed.
fn setup_occluders(tris: &[OccTriF32], (w, h): (usize, usize), setups: &mut Vec<TriSetupI16>) -> u64 {
    setups.clear();
    let mut work = 0u64;
    for t in tris {
        clip_to_guard_band(t, |piece| {
            work += 16;
            setups.extend(setup_tri_i16(piece, w, h));
        });
    }
    work
}

#[inline]
fn setup_tri_i16(t: &OccTriF32, w_px: usize, h_px: usize) -> Option<TriSetupI16> {
    let dx1 = t.x[1] - t.x[0];
    let dy1 = t.y[1] - t.y[0];
    let dx2 = t.x[2] - t.x[0];
    let dy2 = t.y[2] - t.y[0];
    let area2 = dx1 * dy2 - dy1 * dx2;
    // Drop (never clamp) triangles outside the i16 1/16-px range; `!(..)` also rejects NaN. `clip_to_guard_band`
    // runs first, so a large wall arrives here in pieces.
    let in_range =
        (0..3).all(|k| t.x[k].abs() <= SOC_GUARD_PX && t.y[k].abs() <= SOC_GUARD_PX && t.z[k].is_finite());
    if !in_range || !(area2 > 1e-3) {
        return None;
    }
    let min_x = t.x[0].min(t.x[1]).min(t.x[2]);
    let max_x = t.x[0].max(t.x[1]).max(t.x[2]);
    let min_y = t.y[0].min(t.y[1]).min(t.y[2]);
    let max_y = t.y[0].max(t.y[1]).max(t.y[2]);
    if max_x <= 0.0 || min_x >= (w_px as f32) || max_y <= 0.0 || min_y >= (h_px as f32) {
        return None;
    }
    let px0 = det_floor_i32(min_x).max(0) as usize;
    let py0 = det_floor_i32(min_y).max(0) as usize;
    let px1 = det_floor_i32(max_x).min((w_px - 1) as i32) as usize;
    let py1 = det_floor_i32(max_y).min((h_px - 1) as i32) as usize;
    if px0 > px1 || py0 > py1 {
        return None;
    }

    let vx16 = [
        det_round_rne_i32(t.x[0] * 16.0).clamp(-8192, 8192),
        det_round_rne_i32(t.x[1] * 16.0).clamp(-8192, 8192),
        det_round_rne_i32(t.x[2] * 16.0).clamp(-8192, 8192),
    ];
    let vy16 = [
        det_round_rne_i32(t.y[0] * 16.0).clamp(-8192, 8192),
        det_round_rne_i32(t.y[1] * 16.0).clamp(-8192, 8192),
        det_round_rne_i32(t.y[2] * 16.0).clamp(-8192, 8192),
    ];

    let mut a = [0i16; 3];
    let mut b = [0i16; 3];
    let mut thresh = [0i32; 3];
    let mut inv_step = [0u32; 3];
    for k in 0..3 {
        // Farthest pixel of the clipped box from vertex k (the vertex may lie off screen).
        let span_x = (t.x[k] - px0 as f32).abs().max((t.x[k] - (px1 + 1) as f32).abs()) + 1.0;
        let span_y = (t.y[k] - py0 as f32).abs().max((t.y[k] - (py1 + 1) as f32).abs()) + 1.0;
        let j = (k + 1) % 3;
        let ai = (vy16[k] - vy16[j]).clamp(-16384, 16384);
        let bi = (vx16[j] - vx16[k]).clamp(-16384, 16384);
        a[k] = ai as i16;
        b[k] = bi as i16;
        let step_abs = (ai.abs() as u64) * 16;
        if ai > 0 {
            inv_step[k] = (((1u64 << 32) + step_abs - 1) / step_abs) as u32;
        } else if ai < 0 {
            inv_step[k] = ((1u64 << 32) / step_abs) as u32;
        }

        let af = t.y[k] - t.y[j];
        let bf = t.x[j] - t.x[k];
        let da = (af - (ai as f32) * (1.0 / 16.0)).abs();
        let db = (bf - (bi as f32) * (1.0 / 16.0)).abs();
        let dx_err = (t.x[k] - (vx16[k] as f32) * (1.0 / 16.0)).abs();
        let dy_err = (t.y[k] - (vy16[k] as f32) * (1.0 / 16.0)).abs();
        if da == 0.0 && db == 0.0 && dx_err == 0.0 && dy_err == 0.0 {
            thresh[k] = 0;
        } else {
            // Rigorous conservative bound in 1/256 px^2 units ensuring 0.000% false coverage
            let err_f = (da * span_x
                + db * span_y
                + af.abs() * dx_err
                + bf.abs() * dy_err
                + 2e-5 * (af.abs() * span_x + bf.abs() * span_y))
                * 256.0;
            thresh[k] = det_round_rne_i32(err_f).max(0) + 16;
        }
    }

    let inv_area = 1.0 / area2;
    let dz1 = t.z[1] - t.z[0];
    let dz2 = t.z[2] - t.z[0];
    let dz_dx = (dz1 * dy2 - dz2 * dy1) * inv_area;
    let dz_dy = (dx1 * dz2 - dx2 * dz1) * inv_area;
    let z_base = t.z[0] - dz_dx * t.x[0] - dz_dy * t.y[0];
    let z_min = t.z[0].min(t.z[1]).min(t.z[2]);
    let z_max = t.z[0].max(t.z[1]).max(t.z[2]);

    Some(TriSetupI16 {
        edges: HullTriEdges12 { a, b },
        vx16,
        vy16,
        thresh,
        inv_step,
        z_min,
        z_max,
        z_base,
        dz_dx,
        dz_dy,
        px0,
        py0,
        px1,
        py1,
    })
}

fn rasterize_ref_depth_f32(tris: &[OccTriF32], depth: &mut [f32], w: usize, h: usize) -> u64 {
    depth.fill(0.0);
    let mut ops = 0u64;
    for t in tris {
        ops += 16; // triangle setup
        let dx1 = t.x[1] - t.x[0];
        let dy1 = t.y[1] - t.y[0];
        let dx2 = t.x[2] - t.x[0];
        let dy2 = t.y[2] - t.y[0];
        let area2 = dx1 * dy2 - dy1 * dx2;
        if area2 <= 1e-3 {
            continue;
        }
        let px0 = det_floor_i32(t.x[0].min(t.x[1]).min(t.x[2])).max(0) as usize;
        let py0 = det_floor_i32(t.y[0].min(t.y[1]).min(t.y[2])).max(0) as usize;
        let px1 = det_floor_i32(t.x[0].max(t.x[1]).max(t.x[2])).min((w - 1) as i32) as usize;
        let py1 = det_floor_i32(t.y[0].max(t.y[1]).max(t.y[2])).min((h - 1) as i32) as usize;
        let inv_area = 1.0 / area2;
        let dz1 = t.z[1] - t.z[0];
        let dz2 = t.z[2] - t.z[0];
        let dz_dx = (dz1 * dy2 - dz2 * dy1) * inv_area;
        let dz_dy = (dx1 * dz2 - dx2 * dz1) * inv_area;
        let z_base = t.z[0] - dz_dx * t.x[0] - dz_dy * t.y[0];

        let a0 = t.y[0] - t.y[1];
        let b0 = t.x[1] - t.x[0];
        let a1 = t.y[1] - t.y[2];
        let b1 = t.x[2] - t.x[1];
        let a2 = t.y[2] - t.y[0];
        let b2 = t.x[0] - t.x[2];

        for py in py0..=py1 {
            let cy = (py as f32) + 0.5;
            let row = py * w;
            for px in px0..=px1 {
                ops += 1;
                let cx = (px as f32) + 0.5;
                let e0 = a0 * (cx - t.x[0]) + b0 * (cy - t.y[0]);
                let e1 = a1 * (cx - t.x[1]) + b1 * (cy - t.y[1]);
                let e2 = a2 * (cx - t.x[2]) + b2 * (cy - t.y[2]);
                if e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 {
                    let z = z_base + dz_dx * cx + dz_dy * cy;
                    if z > depth[row + px] {
                        depth[row + px] = z;
                    }
                }
            }
        }
    }
    ops
}

fn query_ref_depth_f32(
    queries: &[QueryAabbF32],
    depth: &[f32],
    w: usize,
    h: usize,
    out_vis: &mut [bool],
) -> u64 {
    if w == 0 || h == 0 {
        out_vis.fill(true);
        return 0;
    }
    let mut ops = 0u64;
    let w_i = w as i32;
    let h_i = h as i32;
    for (qi, q) in queries.iter().enumerate() {
        let ix0 = det_floor_i32(q.x0);
        let iy0 = det_floor_i32(q.y0);
        let ix1 = det_floor_i32(q.x1);
        let iy1 = det_floor_i32(q.y1);
        if ix1 < 0 || iy1 < 0 || ix0 >= w_i || iy0 >= h_i || ix0 > ix1 || iy0 > iy1 {
            out_vis[qi] = true;
            continue;
        }
        let px0 = ix0.max(0) as usize;
        let py0 = iy0.max(0) as usize;
        let px1 = ix1.min(w_i - 1) as usize;
        let py1 = iy1.min(h_i - 1) as usize;
        let mut vis = false;
        'outer: for py in py0..=py1 {
            let row = py * w;
            for px in px0..=px1 {
                ops += 1;
                if depth[row + px] <= q.z_max {
                    vis = true;
                    break 'outer;
                }
            }
        }
        out_vis[qi] = vis;
    }
    ops
}

/// Branchless O(1) reciprocal column-interval resolver in [0..8] for e0 + c * step_x >= thresh.
#[inline]
fn row_edge_interval(
    a: i16,
    e0: i32,
    step_x: i32,
    inv_step: u32,
    thresh: i32,
    col_start: &mut usize,
    col_end: &mut usize,
) {
    if a > 0 {
        if e0 >= thresh {
            return;
        }
        if e0 + 7 * step_x < thresh {
            *col_start = 8;
            return;
        }
        let need_m1 = (thresh - e0 - 1) as u64;
        let c = (((need_m1 * (inv_step as u64)) >> 32) as usize) + 1;
        *col_start = (*col_start).max(c.min(8));
    } else if a < 0 {
        if e0 < thresh {
            *col_end = 0;
            return;
        }
        if e0 + 7 * step_x >= thresh {
            return;
        }
        let avail = (e0 - thresh) as u64;
        let c_max = ((avail * (inv_step as u64)) >> 32) as usize;
        *col_end = (*col_end).min((c_max + 1).min(8));
    } else if e0 < thresh {
        *col_start = 8;
    }
}

fn rasterize_masked_soc_i16(
    setups: &[TriSetupI16],
    tiles: &mut [SocTile8x4],
    super_z0: &mut [f32],
    tx_count: usize,
    ty_count: usize,
) -> u64 {
    tiles.fill(SocTile8x4 {
        z0: 0.0,
        z1: 0.0,
        mask: 0,
    });
    super_z0.fill(0.0);
    let st_x_count = (tx_count + 3) >> 2;
    let st_y_count = (ty_count + 3) >> 2;
    let mut ops = 0u64;

    for ts in setups {
        let tx0 = ts.px0 >> 3;
        let ty0 = ts.py0 >> 2;
        let tx1 = ts.px1 >> 3;
        let ty1 = ts.py1 >> 2;
        let sx0 = tx0 >> 2;
        let sy0 = ty0 >> 2;
        let sx1 = (tx1 >> 2).min(st_x_count - 1);
        let sy1 = (ty1 >> 2).min(st_y_count - 1);

        let a = ts.edges.a;
        let b = ts.edges.b;
        let step_x = [
            (a[0] as i32) * 16,
            (a[1] as i32) * 16,
            (a[2] as i32) * 16,
        ];
        let step_y = [
            (b[0] as i32) * 16,
            (b[1] as i32) * 16,
            (b[2] as i32) * 16,
        ];
        let mut cmin = [0i32; 3];
        let mut cmax = [0i32; 3];
        for k in 0..3 {
            let sx = 7 * step_x[k];
            let sy = 3 * step_y[k];
            cmin[k] = sx.min(0) + sy.min(0);
            cmax[k] = sx.max(0) + sy.max(0);
        }

        for sy in sy0..=sy1 {
            let st_row = sy * st_x_count;
            let base_ty = sy << 2;
            let end_ty = (base_ty + 4).min(ty_count);
            let r_ty0 = ty0.max(base_ty);
            let r_ty1 = ty1.min(end_ty - 1);
            for sx in sx0..=sx1 {
                ops += 1;
                if ts.z_max <= super_z0[st_row + sx] {
                    continue;
                }
                let base_tx = sx << 2;
                let end_tx = (base_tx + 4).min(tx_count);
                let r_tx0 = tx0.max(base_tx);
                let r_tx1 = tx1.min(end_tx - 1);
                let mut super_dirty = false;

                for ty in r_ty0..=r_ty1 {
                    let y0_px = ((ty << 2) as f32) + 0.5;
                    let y1_px = y0_px + 3.0;
                    let py_tl = (ty as i32) * 64 + 8;
                    let tile_row = ty * tx_count;

                    for tx in r_tx0..=r_tx1 {
                        ops += 1;
                        let tidx = tile_row + tx;
                        let tile = &mut tiles[tidx];
                        if ts.z_max <= tile.z0 {
                            continue;
                        }
                        let px_tl = (tx as i32) * 128 + 8;
                        let mut e_tl = [0i32; 3];
                        let mut reject = false;
                        let mut accept_all = true;
                        for k in 0..3 {
                            let val = (a[k] as i32) * (px_tl - ts.vx16[k])
                                + (b[k] as i32) * (py_tl - ts.vy16[k]);
                            e_tl[k] = val;
                            if val + cmax[k] < ts.thresh[k] {
                                reject = true;
                                break;
                            }
                            if val + cmin[k] < ts.thresh[k] {
                                accept_all = false;
                            }
                        }
                        if reject {
                            continue;
                        }

                        let x0_px = ((tx << 3) as f32) + 0.5;
                        let x1_px = x0_px + 7.0;
                        let z_c0 = ts.z_base + ts.dz_dx * x0_px + ts.dz_dy * y0_px;
                        let z_c1 = ts.z_base + ts.dz_dx * x1_px + ts.dz_dy * y0_px;
                        let z_c2 = ts.z_base + ts.dz_dx * x0_px + ts.dz_dy * y1_px;
                        let z_c3 = ts.z_base + ts.dz_dx * x1_px + ts.dz_dy * y1_px;
                        let z_tile_min =
                            (z_c0.min(z_c1).min(z_c2).min(z_c3).max(ts.z_min) - 1e-5).max(0.0);
                        let z_eff = z_tile_min.max(tile.z0);

                        let tri_mask = if accept_all {
                            0xFFFF_FFFFu32
                        } else {
                            let mut m = 0u32;
                            let mut r = 0usize;
                            while r < 4 {
                                let off = (r as i32) * step_y[0];
                                let off1 = (r as i32) * step_y[1];
                                let off2 = (r as i32) * step_y[2];
                                let mut cs = 0usize;
                                let mut ce = 8usize;
                                row_edge_interval(a[0], e_tl[0] + off, step_x[0], ts.inv_step[0], ts.thresh[0], &mut cs, &mut ce);
                                if cs < ce {
                                    row_edge_interval(a[1], e_tl[1] + off1, step_x[1], ts.inv_step[1], ts.thresh[1], &mut cs, &mut ce);
                                }
                                if cs < ce {
                                    row_edge_interval(a[2], e_tl[2] + off2, step_x[2], ts.inv_step[2], ts.thresh[2], &mut cs, &mut ce);
                                }
                                if cs < ce {
                                    let rm = ROW_COV_LUT[(cs << 4) | ce];
                                    m |= (rm as u32) << (r * 8);
                                }
                                r += 1;
                            }
                            m
                        };

                        if tri_mask == 0 {
                            continue;
                        }
                        if tile.mask == 0 {
                            tile.z1 = z_eff;
                        } else {
                            tile.z1 = tile.z1.min(z_eff);
                        }
                        tile.mask |= tri_mask;
                        if tile.mask == 0xFFFF_FFFF {
                            tile.z0 = tile.z1;
                            tile.mask = 0;
                            super_dirty = true;
                        }
                    }
                }

                if super_dirty {
                    // Fix B-D14-24: partial super-tiles initialize out-of-bounds lanes to 1.0 (not 0.0!)
                    let mut zmin = 1.0f32;
                    for ty in base_ty..(base_ty + 4) {
                        if ty >= ty_count {
                            // Explicit 1.0 padding lane: min(zmin, 1.0) leaves valid tiles intact
                            continue;
                        }
                        let row = ty * tx_count;
                        for tx in base_tx..(base_tx + 4) {
                            if tx >= tx_count {
                                continue;
                            }
                            zmin = zmin.min(tiles[row + tx].z0);
                        }
                    }
                    super_z0[st_row + sx] = zmin;
                }
            }
        }
    }
    ops
}

fn query_masked_soc_i16(
    queries: &[QueryAabbF32],
    tiles: &[SocTile8x4],
    super_z0: &[f32],
    tx_count: usize,
    ty_count: usize,
    out_vis: &mut [bool],
) -> u64 {
    let st_x_count = (tx_count + 3) >> 2;
    let w_px = (tx_count * 8) as i32;
    let h_px = (ty_count * 4) as i32;
    let mut ops = 0u64;

    for (qi, q) in queries.iter().enumerate() {
        let ix0 = det_floor_i32(q.x0);
        let iy0 = det_floor_i32(q.y0);
        let ix1 = det_floor_i32(q.x1);
        let iy1 = det_floor_i32(q.y1);
        if ix1 < 0 || iy1 < 0 || ix0 >= w_px || iy0 >= h_px || ix0 > ix1 || iy0 > iy1 {
            out_vis[qi] = true;
            continue;
        }
        let px0 = ix0.max(0);
        let py0 = iy0.max(0);
        let px1 = ix1.min(w_px - 1);
        let py1 = iy1.min(h_px - 1);
        let tx0 = (px0 as usize) >> 3;
        let ty0 = (py0 as usize) >> 2;
        let tx1 = (px1 as usize) >> 3;
        let ty1 = (py1 as usize) >> 2;
        let sx0 = tx0 >> 2;
        let sy0 = ty0 >> 2;
        let sx1 = tx1 >> 2;
        let sy1 = ty1 >> 2;
        if sx0 == sx1 && sy0 == sy1 && super_z0[sy0 * st_x_count + sx0] > q.z_max {
            ops += 1;
            out_vis[qi] = false;
            continue;
        }

        let mut vis = false;
        'q_outer: for sy in sy0..=sy1 {
            let st_row = sy * st_x_count;
            let base_ty = sy << 2;
            let r_ty0 = ty0.max(base_ty);
            let r_ty1 = ty1.min(base_ty + 3);
            for sx in sx0..=sx1 {
                ops += 1;
                if super_z0[st_row + sx] > q.z_max {
                    continue;
                }
                let base_tx = sx << 2;
                let r_tx0 = tx0.max(base_tx);
                let r_tx1 = tx1.min(base_tx + 3);
                for ty in r_ty0..=r_ty1 {
                    let row = ty * tx_count;
                    for tx in r_tx0..=r_tx1 {
                        ops += 1;
                        if tiles[row + tx].z0 <= q.z_max {
                            vis = true;
                            break 'q_outer;
                        }
                    }
                }
            }
        }
        out_vis[qi] = vis;
    }
    ops
}

fn build_g6_scene(seed: u64, (w_px, h_px): (usize, usize)) -> (Vec<OccTriF32>, Vec<QueryAabbF32>) {
    // Authored on a 384 x 224 canvas and scaled to the buffer.
    let (kx, ky) = (w_px as f32 / 384.0, h_px as f32 / 224.0);
    let mut rng = SplitMix64::new(seed ^ 0x6006);
    let mut tris = Vec::with_capacity(256);
    // 128 city wall/tower occluder quads (256 triangles)
    for i in 0..128usize {
        let bx = ((i % 16) as f32) * 22.5 + 3.0 + rng.f32_range(-3.0, 3.0);
        let by = ((i / 16) as f32) * 25.0 + 3.0 + rng.f32_range(-3.0, 3.0);
        let w = rng.f32_range(42.0, 102.0);
        let h = rng.f32_range(36.0, 84.0);
        let z = rng.f32_range(0.45, 0.90);
        tris.push(OccTriF32 {
            x: [bx, bx + w, bx + w],
            y: [by, by, by + h],
            z: [z, z, z],
        });
        tris.push(OccTriF32 {
            x: [bx, bx + w, bx],
            y: [by, by + h, by + h],
            z: [z, z, z],
        });
    }
    for t in &mut tris {
        t.x = t.x.map(|v| v * kx);
        t.y = t.y.map(|v| v * ky);
    }
    // 1,024 query AABBs (mix of occluded behind buildings, foreground, and thin gaps)
    let mut queries = Vec::with_capacity(1024);
    for i in 0..1024usize {
        let qx = rng.f32_range(6.0, 348.0);
        let qy = rng.f32_range(6.0, 198.0);
        let qw = rng.f32_range(9.0, 27.0);
        let qh = rng.f32_range(9.0, 24.0);
        let qz = if (i & 3) == 0 {
            rng.f32_range(0.80, 0.98)
        } else {
            rng.f32_range(0.05, 0.42)
        };
        queries.push(QueryAabbF32 {
            x0: qx * kx,
            y0: qy * ky,
            x1: (qx + qw) * kx,
            y1: (qy + qh) * ky,
            z_max: qz,
        });
    }
    (tris, queries)
}

fn verify_g6_mh_row4_and_q22() -> bool {
    // 1. B-D14-24: MH 160x76 -> 20x19 tiles -> 5x5 super-tiles (sy=4 uses 16,17,18; row 19 is pad)
    let mh_tx = 20usize;
    let mh_ty = 19usize;
    let mut mh_tiles = vec![
        SocTile8x4 {
            z0: 0.0,
            z1: 0.0,
            mask: 0
        };
        mh_tx * mh_ty
    ];
    let mut mh_super = vec![0.0f32; 25];
    // Occluder covering bottom band y in [64, 76) (tile rows 16, 17, 18) at z = 0.8
    let tris = [
        OccTriF32 {
            x: [0.0, 160.0, 160.0],
            y: [64.0, 64.0, 76.0],
            z: [0.8, 0.8, 0.8],
        },
        OccTriF32 {
            x: [0.0, 160.0, 0.0],
            y: [64.0, 76.0, 76.0],
            z: [0.8, 0.8, 0.8],
        },
    ];
    let setups: Vec<TriSetupI16> = tris
        .iter()
        .filter_map(|t| setup_tri_i16(t, 160, 76))
        .collect();
    rasterize_masked_soc_i16(&setups, &mut mh_tiles, &mut mh_super, mh_tx, mh_ty);
    // Super-tile row sy=4 must have z0_min >= 0.79 (not poisoned to 0.0 by missing row 19!)
    let mh_ok = mh_super[20..25].iter().all(|&z| z >= 0.79);

    // 2. B-D14-10: Q22 4-corner Late-Latch clamp at 90 deg vFOV 16:9 (+3 deg yaw + +3 deg pitch)
    let (cy, cp, diag, area_dh) = q22_clamp_late_latch_4corner(90.0, 16.0 / 9.0, 1.5, 3.0, 3.0, 3.0);
    // Verify 0.00 px overshoot across all 4 corners at clamped (cy, cp)
    let deg2rad = DET_PI_F32 / 180.0;
    let ty = det_tan_f32(45.0 * deg2rad);
    let tx = ty * (16.0 / 9.0);
    let hx = det_atan_f32(tx);
    let tx_max = det_tan_f32(hx + 3.0 * deg2rad);
    let tx_min = -det_tan_f32(hx + 1.5 * deg2rad);
    let ty_max = det_tan_f32(48.0 * deg2rad);
    let ty_min = -det_tan_f32(46.5 * deg2rad);
    let (sy_r, cy_r) = det_sin_cos_f32(cy * deg2rad);
    let (sp_r, cp_r) = det_sin_cos_f32(cp * deg2rad);
    let mut max_corner_err = 0.0f32;
    for &sx in &[-1.0f32, 1.0] {
        for &sy_c in &[-1.0f32, 1.0] {
            let vx = sx * tx;
            let vy = sy_c * ty;
            let y1 = cp_r * vy + sp_r;
            let z1 = cp_r - sp_r * vy;
            let x2 = cy_r * vx + sy_r * z1;
            let z2 = -sy_r * vx + cy_r * z1;
            let px = x2 / z2;
            let py = y1 / z2;
            if px > tx_max {
                max_corner_err = max_corner_err.max(px - tx_max);
            }
            if px < tx_min {
                max_corner_err = max_corner_err.max(tx_min - px);
            }
            if py > ty_max {
                max_corner_err = max_corner_err.max(py - ty_max);
            }
            if py < ty_min {
                max_corner_err = max_corner_err.max(ty_min - py);
            }
        }
    }
    let (mob_trail, mob_lead) = q22_mobile_adaptive_guards(90.0, 20.0 / 9.0);
    let (_, _, _, area_mob) =
        q22_clamp_late_latch_4corner(90.0, 20.0 / 9.0, mob_trail, mob_lead, mob_lead, mob_lead);

    mh_ok
        && cy < 2.95
        && cp < 2.95
        && diag > 0.0
        && max_corner_err <= 1e-5
        && area_dh <= 1.20
        && area_mob <= 1.1205
}

fn hash_g6(vis: &[bool], tiles: &[SocTile8x4], super_z0: &[f32]) -> u64 {
    let mut h = vis.iter().fold(FNV_OFFSET, |h, &v| fnv_mix_u32(h, v as u32));
    for t in tiles {
        h = fnv_mix_u32(fnv_mix_f32(fnv_mix_f32(h, t.z0), t.z1), t.mask);
    }
    super_z0.iter().fold(h, |h, &z| fnv_mix_f32(h, z))
}

/// Figures of one buffer size.
struct SocRow {
    run: PairedRun,
    base_work: u64,
    v2_work: u64,
    baseline_bytes: u64,
    v2_bytes: u64,
    false_culls: usize,
    v2_culled: usize,
    ref_culled: usize,
    tile_bytes: usize,
    tile_inv_ok: bool,
}

/// Reference depth raster and masked raster over one city scene at one buffer size. One unit in both arms: a depth
/// record visited, which is a pixel or a tile, and 16 units for each triangle set up.
fn measure_soc((w, h): (usize, usize)) -> SocRow {
    let (tris, queries) = build_g6_scene(MASTER_SEED, (w, h));
    let (tx, ty) = (w / 8, h / 4);
    let mut setups: Vec<TriSetupI16> = Vec::with_capacity(tris.len());
    let mut depth_buf = vec![0.0f32; w * h];
    let mut ref_vis = vec![false; queries.len()];
    let mut tiles = vec![SocTile8x4::default(); tx * ty];
    let mut super_z0 = vec![0.0f32; tx.div_ceil(4) * ty.div_ceil(4)];
    let mut v2_vis = vec![false; queries.len()];
    let (mut base_work, mut v2_work) = (0u64, 0u64);

    let run = paired_bench_hashed(
        9,
        4,
        |hash| {
            if hash {
                return depth_buf.iter().fold(hash_g6(&ref_vis, &[], &[]), |h, &z| fnv_mix_f32(h, z));
            }
            base_work = rasterize_ref_depth_f32(black_box(&tris), black_box(&mut depth_buf), w, h)
                + query_ref_depth_f32(black_box(&queries), black_box(&depth_buf), w, h, black_box(&mut ref_vis));
            base_work ^ (ref_vis[0] as u64)
        },
        |hash| {
            if hash {
                return hash_g6(&v2_vis, &tiles, &super_z0);
            }
            v2_work = setup_occluders(black_box(&tris), (w, h), &mut setups)
                + rasterize_masked_soc_i16(black_box(&setups), black_box(&mut tiles), black_box(&mut super_z0), tx, ty)
                + query_masked_soc_i16(
                    black_box(&queries),
                    black_box(&tiles),
                    black_box(&super_z0),
                    tx,
                    ty,
                    black_box(&mut v2_vis),
                );
            v2_work ^ (v2_vis[0] as u64)
        },
    );

    let culled = |vis: &[bool]| vis.iter().filter(|&&v| !v).count();
    let inputs = tris.len() * size_of::<OccTriF32>() + queries.len() * size_of::<QueryAabbF32>();
    let tile_bytes = tiles.len() * size_of::<SocTile8x4>();
    SocRow {
        run,
        base_work,
        v2_work,
        baseline_bytes: (depth_buf.len() * size_of::<f32>() + inputs + ref_vis.len()) as u64,
        v2_bytes: (tile_bytes
            + super_z0.len() * size_of::<f32>()
            + ROW_COV_LUT.len()
            + setups.capacity() * size_of::<TriSetupI16>()
            + inputs
            + v2_vis.len()) as u64,
        false_culls: ref_vis.iter().zip(&v2_vis).filter(|(&r, &v)| r && !v).count(),
        v2_culled: culled(&v2_vis),
        ref_culled: culled(&ref_vis),
        tile_bytes,
        tile_inv_ok: tiles.iter().all(|t| t.mask == 0 || t.z1 >= t.z0),
    }
}

fn run_g6_kernel() -> KernelResult {
    let dh = measure_soc(SOC_DESKTOP);
    let mh = measure_soc(SOC_MOBILE_HIGH);
    let q22_mh_ok = verify_g6_mh_row4_and_q22();
    // At least a third of the boxes the reference culls are culled, and none that it shows.
    let row_ok = |r: &SocRow| r.false_culls == 0 && r.tile_inv_ok && 3 * r.v2_culled >= r.ref_culled;
    let invariant_ok = row_ok(&dh) && row_ok(&mh) && dh.v2_culled >= 350 && q22_mh_ok;

    KernelResult {
        id: "G6",
        name: "wl5_masked_soc_i16_v2",
        subsystem: "D14/WL5",
        baseline_us: dh.run.base_us,
        v2_us: dh.run.v2_us,
        cpu_reduction_pct: pct_reduction(dh.run.base_us, dh.run.v2_us),
        baseline_work: dh.base_work,
        v2_work: dh.v2_work,
        work_reduction_pct: pct_reduction_u64(dh.base_work, dh.v2_work),
        baseline_bytes: dh.baseline_bytes,
        v2_bytes: dh.v2_bytes,
        mem_reduction_pct: pct_reduction_u64(dh.baseline_bytes, dh.v2_bytes),
        digest: fnv_mix_u64(dh.run.v2_digest, mh.run.v2_digest),
        invariant_ok,
        notes: format!(
            "{}x{}: false_culls={} culled={}/{} tiles_B={} | {}x{} Mobile-High: false_culls={} culled={}/{} tiles_B={} work {} -> {}, bytes {} -> {}, us {:.1} -> {:.1} | q22_mh={}",
            SOC_DESKTOP.0,
            SOC_DESKTOP.1,
            dh.false_culls,
            dh.v2_culled,
            dh.ref_culled,
            dh.tile_bytes,
            SOC_MOBILE_HIGH.0,
            SOC_MOBILE_HIGH.1,
            mh.false_culls,
            mh.v2_culled,
            mh.ref_culled,
            mh.tile_bytes,
            mh.base_work,
            mh.v2_work,
            mh.baseline_bytes,
            mh.v2_bytes,
            mh.run.base_us,
            mh.run.v2_us,
            q22_mh_ok
        ),
    }
}

// ===========================================================================
// G7: wl2_wl3_wl8_wl13_city_crowd_v2 (D14/WL2-3-8-13)
// ===========================================================================

#[derive(Clone, Copy)]
struct LeanActor {
    id: u32,
    x: f32,
    y: f32,
    z: f32,
    apart: f32,
    foe: Option<u32>,
}

/// Exact f32 transcription of crowd.rs::lean_on (0-ULP reference).
fn scalar_lean_actor(actor: &LeanActor, want: [f32; 2], actors: &[LeanActor]) -> ([f32; 2], u64) {
    if actor.apart <= 0.0 {
        return ([0.0, 0.0], 0);
    }
    let wx = want[0];
    let wz = want[1];
    let wanted = det_sqrt_f32(wx * wx + wz * wz);
    let (hx, hz) = if wanted != 0.0 {
        (wx / wanted, wz / wanted)
    } else {
        (0.0, 0.0)
    };
    let rx = -hz;
    let rz = hx;
    let mut lx = 0.0f32;
    let mut lz = 0.0f32;
    let mut held = 0.0f32;
    let mut adds = 0u64;
    let mut visits = 0u64;

    for other in actors {
        visits += 1;
        let dx = actor.x - other.x;
        if dx >= actor.apart || dx <= -actor.apart || other.id == actor.id || Some(other.id) == actor.foe {
            continue;
        }
        let dz = actor.z - other.z;
        let dy = actor.y - other.y;
        let sq = dx * dx + dz * dz;
        if sq >= actor.apart * actor.apart || dy.abs() > 1.5 {
            continue;
        }
        let dist = det_sqrt_f32(sq);
        let (ax, az) = if dist < 0.001 {
            (if actor.id < other.id { 1.0f32 } else { -1.0f32 }, 0.0f32)
        } else {
            (dx / dist, dz / dist)
        };
        let closeness = 1.0 - dist / actor.apart;
        lx += (ax * closeness) * 3.0;
        lz += (az * closeness) * 3.0;
        adds += 2;
        let ahead = -(ax * hx + az * hz);
        if ahead > 0.0 {
            let beside = ax * rx + az * rz;
            let side = if beside > 0.0 || (beside == 0.0 && actor.id < other.id) {
                1.0f32
            } else {
                -1.0f32
            };
            let step = ((side * (1.0 - beside.abs()) * ahead) * closeness) * 3.0;
            lx += rx * step;
            lz += rz * step;
            held += ahead * closeness;
            adds += 3;
        }
    }
    let h = (4.0 * held).min(1.0);
    let _ = adds;
    ([lx - wx * h, lz - wz * h], visits)
}

/// Split L4 0-ULP 4-quadrant lean_on preserving exact f32 associativity across +X/-X/+Z/-Z.
fn stacked_lean_4quad_0ulp(
    actors: &[LeanActor],
    wants: &[[f32; 2]],
    out: &mut [[f32; 2]],
    scratch_lz: &mut [f32],
    scratch_held: &mut [f32],
) -> (bool, u64) {
    let n = actors.len();
    if n == 0 || n > 256 || wants.len() != n {
        return (false, 0);
    }
    let x0 = actors[0].x;
    let z0 = actors[0].z;
    let mut lo_y = actors[0].y;
    let mut hi_y = actors[0].y;
    let mut prev_id = 0u32;
    for (i, (a, w)) in actors.iter().zip(wants.iter()).enumerate() {
        if i > 0 && a.id <= prev_id {
            return (false, (i + 1) as u64);
        }
        if a.x != x0
            || a.z != z0
            || !a.x.is_finite()
            || !a.y.is_finite()
            || !a.z.is_finite()
            || !a.apart.is_finite()
            || !w[0].is_finite()
            || !w[1].is_finite()
            || a.x.abs() > 1.073_741_8e9
            || a.y.abs() > 1.073_741_8e9
            || a.z.abs() > 1.073_741_8e9
            || w[0].abs() > 1.0
            || w[1].abs() > 1.0
            || a.apart > 2.0
            || (a.apart > 0.0 && a.apart < 8.673_617e-19)
            || (w[0] != 0.0 && w[0].abs() < 8.673_617e-19)
            || (w[1] != 0.0 && w[1].abs() < 8.673_617e-19)
        {
            return (false, (i + 1) as u64);
        }
        prev_id = a.id;
        lo_y = lo_y.min(a.y);
        hi_y = hi_y.max(a.y);
        if (hi_y - lo_y) > 1.5 {
            return (false, (i + 1) as u64);
        }
    }

    let mut ops = n as u64;
    // Detect uniform want across actors with no foes for fast prefix reuse
    let uniform_want = wants.iter().all(|&w| w == wants[0]);
    let no_foes = actors.iter().all(|a| a.foe.is_none() && a.apart > 0.0);

    if uniform_want && no_foes && n >= 16 && wants[0][0] != 0.0 && wants[0][1] != 0.0 {
        let wx = wants[0][0];
        let wz = wants[0][1];
        let wanted = det_sqrt_f32(wx * wx + wz * wz);
        let hx = wx / wanted;
        let hz = wz / wanted;
        let rx = -hz;
        let rz = hx;

        if hx > 0.0 {
            // Below actors (other < me, ax=-1.0) trigger sidestep; prefix carries O(1) per rank!
            let ahead = -( -1.0f32 * hx + 0.0f32 * hz);
            let beside = -1.0f32 * rx + 0.0f32 * rz;
            let side = if beside > 0.0 { 1.0f32 } else { -1.0f32 };
            let step = ((side * (1.0 - beside.abs()) * ahead) * 1.0) * 3.0;
            let sx = rx * step;
            let sz = rz * step;

            let mut pref_lx = 0.0f32;
            let mut pref_lz = 0.0f32;
            let mut pref_held = 0.0f32;
            for rank in 0..n {
                ops += 1;
                let mut lx = pref_lx;
                let mut lz = pref_lz;
                let held = pref_held;
                let above = n - 1 - rank;
                let az_term = 0.0f32 * 3.0;
                for _ in 0..above {
                    ops += 1;
                    lx += 3.0;
                    lz += az_term;
                }
                let h = (4.0 * held).min(1.0);
                out[rank] = [lx - wx * h, lz - wz * h];
                // Advance below prefix by 1 actor for rank+1
                pref_lx += -3.0;
                pref_lz += 0.0f32 * 3.0;
                pref_lx += sx;
                pref_lz += sz;
                pref_held += ahead;
            }
            return (true, ops);
        } else if hx < 0.0 {
            // Below actors (ax=-1.0) add exact -3*below with 0 sidesteps!
            // Above actors (ax=+1.0) sidestep starting from lz=0.0, held=0.0 (reusable reverse prefix!)
            let ahead = -(1.0f32 * hx + 0.0f32 * hz);
            let beside = 1.0f32 * rx + 0.0f32 * rz;
            let side = if beside >= 0.0 { 1.0f32 } else { -1.0f32 };
            let step = ((side * (1.0 - beside.abs()) * ahead) * 1.0) * 3.0;
            let sx = rx * step;
            let sz = rz * step;

            let mut acc_lz = 0.0f32;
            let mut acc_held = 0.0f32;
            for rank in (0..n).rev() {
                ops += 1;
                scratch_lz[rank] = acc_lz;
                scratch_held[rank] = acc_held;
                acc_lz += 0.0f32 * 3.0;
                acc_lz += sz;
                acc_held += ahead;
            }
            for rank in 0..n {
                ops += 1;
                let mut lx = (-3.0f32) * (rank as f32);
                let above = n - 1 - rank;
                for _ in 0..above {
                    ops += 1;
                    lx += 3.0;
                    lx += sx;
                }
                let h = (4.0 * scratch_held[rank]).min(1.0);
                out[rank] = [lx - wx * h, scratch_lz[rank] - wz * h];
            }
            return (true, ops);
        }
    }

    // General closed-form / binary-search-foe coincident path for all 4 quadrants & foes
    for (rank, a) in actors.iter().enumerate() {
        ops += 1;
        if a.apart <= 0.0 {
            out[rank] = [0.0, 0.0];
            continue;
        }
        let mut foe_rank: Option<usize> = None;
        if let Some(fid) = a.foe {
            if fid != a.id {
                let mut lo = 0usize;
                let mut hi = n;
                while lo < hi {
                    let mid = (lo + hi) >> 1;
                    ops += 1;
                    let mid_id = actors[mid].id;
                    if mid_id == fid {
                        foe_rank = Some(mid);
                        break;
                    } else if mid_id < fid {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
            }
        }
        let mut below = rank;
        let mut above = n - 1 - rank;
        if let Some(fr) = foe_rank {
            if fr < rank {
                below -= 1;
            } else if fr > rank {
                above -= 1;
            }
        }
        let wx = wants[rank][0];
        let wz = wants[rank][1];
        if wx == 0.0 {
            out[rank] = [(3 * (above as i32 - below as i32)) as f32, 0.0];
            continue;
        }
        let wanted = det_sqrt_f32(wx * wx + wz * wz);
        let hx = wx / wanted;
        let hz = wz / wanted;
        if hz == 0.0 && hx.abs() == 1.0 {
            let cnt = if hx > 0.0 { below } else { above };
            let hold_w = if cnt > 0 { wx } else { 0.0 };
            out[rank] = [
                (3 * (above as i32 - below as i32)) as f32 - hold_w,
                (-3 * (cnt as i32)) as f32,
            ];
            continue;
        }
        let rx = -hz;
        let rz = hx;
        let mut lx = 0.0f32;
        let mut lz = 0.0f32;
        let mut held = 0.0f32;
        // Below (ax=-1.0)
        {
            let ahead = -(-1.0f32 * hx + 0.0f32 * hz);
            if ahead > 0.0 {
                let beside = -1.0f32 * rx + 0.0f32 * rz;
                let side = if beside > 0.0 { 1.0f32 } else { -1.0f32 };
                let step = ((side * (1.0 - beside.abs()) * ahead) * 1.0) * 3.0;
                let sx = rx * step;
                let sz = rz * step;
                for _ in 0..below {
                    ops += 1;
                    lx += -3.0;
                    lz += 0.0f32 * 3.0;
                    lx += sx;
                    lz += sz;
                    held += ahead;
                }
            } else {
                lx = (-3 * (below as i32)) as f32;
            }
        }
        // Above (ax=+1.0)
        {
            let ahead = -(1.0f32 * hx + 0.0f32 * hz);
            if ahead > 0.0 {
                let beside = 1.0f32 * rx + 0.0f32 * rz;
                let side = if beside >= 0.0 { 1.0f32 } else { -1.0f32 };
                let step = ((side * (1.0 - beside.abs()) * ahead) * 1.0) * 3.0;
                let sx = rx * step;
                let sz = rz * step;
                for _ in 0..above {
                    ops += 1;
                    lx += 3.0;
                    lz += 0.0f32 * 3.0;
                    lx += sx;
                    lz += sz;
                    held += ahead;
                }
            } else {
                for _ in 0..above {
                    ops += 1;
                    lx += 3.0;
                    lz += 0.0f32 * 3.0;
                }
            }
        }
        let h = (4.0 * held).min(1.0);
        out[rank] = [lx - wx * h, lz - wz * h];
    }
    (true, ops)
}

const MORTON_16X16_LUT: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut z = 0usize;
    while z < 16 {
        let mut x = 0usize;
        while x < 16 {
            let mut sx = x;
            let mut sz = z;
            sx = (sx | (sx << 2)) & 0x33;
            sx = (sx | (sx << 1)) & 0x55;
            sz = (sz | (sz << 2)) & 0x33;
            sz = (sz | (sz << 1)) & 0x55;
            t[(z << 4) | x] = (sx | (sz << 1)) as u8;
            x += 1;
        }
        z += 1;
    }
    t
};

/// Time-to-contact push of one neighbour at offset `(dx, dz)` and closing velocity `(dvx, dvz)`. `exact` takes the
/// 1e-7 exponential and square root of the root file, otherwise the approximations that the 8-wide path uses.
#[inline]
fn ttc_push(dx: f32, dz: f32, dvx: f32, dvz: f32, exact: bool) -> Option<[f32; 2]> {
    const R_SQ: f32 = 0.9 * 0.9;
    const INV_TAU0: f32 = 1.0 / 2.5;
    let c = (dx * dx + dz * dz) - R_SQ;
    if c <= 0.0 || c > 25.0 {
        return None;
    }
    let a = dvx * dvx + dvz * dvz;
    let b = dx * dvx + dz * dvz;
    let discr = b * b - a * c;
    if a <= 1e-4 || b <= 0.0 || discr <= 0.0 {
        return None;
    }
    let len2 = dx * dx + dz * dz + 1e-4;
    let (root, inv_len) = if exact {
        (det_sqrt_f32(discr), 1.0 / det_sqrt_f32(len2))
    } else {
        (discr * det_rsqrt_f32(discr), det_rsqrt_f32(len2))
    };
    let ttc = (b - root) / a;
    if !(ttc > 0.0 && ttc < 5.0) {
        return None;
    }
    let decay = if exact { det_exp_f32(-ttc * INV_TAU0) } else { exp_neg_pade22(ttc * INV_TAU0) };
    let mag = decay / (ttc * ttc + 0.02);
    Some([dx * inv_len * mag, dz * inv_len * mag])
}

/// Untimed reference: every pair, exact functions.
fn wl2_l5_ttc_reference(agents: &[BaselineCrowdAgent64]) -> Vec<[f32; 2]> {
    agents
        .iter()
        .enumerate()
        .map(|(i, me)| {
            let mut push = [0.0f32; 2];
            for (_, o) in agents.iter().enumerate().filter(|(j, _)| *j != i) {
                if let Some(p) = ttc_push(o.x - me.x, o.z - me.z, me.vx - o.vx, me.vz - o.vz, true) {
                    push = [push[0] - p[0], push[1] - p[1]];
                }
            }
            push
        })
        .collect()
}

/// Uniform 6 m counting-sort grid of the scalar baseline.
struct CrowdGrid {
    cell_end: Vec<u32>,
    order: Vec<u16>,
}

/// Scalar baseline: 6 m cells, 3 x 3 cells for each pedestrian, one pair at a time. Work is agent records read.
fn wl2_l5_ttc_baseline(agents: &mut [BaselineCrowdAgent64], grid: &mut CrowdGrid) -> u64 {
    const INV_CELL: f32 = 1.0 / 6.0; // over the 5.08 m reach, so 3 x 3 cells miss no neighbour
    let n = agents.len();
    let cell_of = |a: &BaselineCrowdAgent64| (det_floor_i32(a.x * INV_CELL), det_floor_i32(a.z * INV_CELL));
    let (mut lo, mut hi) = ((i32::MAX, i32::MAX), (i32::MIN, i32::MIN));
    for a in agents.iter() {
        let c = cell_of(a);
        lo = (lo.0.min(c.0), lo.1.min(c.1));
        hi = (hi.0.max(c.0), hi.1.max(c.1));
    }
    if n == 0 {
        return 0;
    }
    let (w, h) = ((hi.0 - lo.0 + 1) as usize, (hi.1 - lo.1 + 1) as usize);
    let index = |c: (i32, i32)| (c.1 - lo.1) as usize * w + (c.0 - lo.0) as usize;
    grid.cell_end.clear();
    grid.cell_end.resize(w * h + 1, 0);
    grid.order.resize(n, 0);
    for a in agents.iter() {
        grid.cell_end[index(cell_of(a)) + 1] += 1;
    }
    for c in 1..=w * h {
        grid.cell_end[c] += grid.cell_end[c - 1];
    }
    // Filling moves each start to its cell's end; the start of cell `c` is then the end of cell `c - 1`.
    for (i, a) in agents.iter().enumerate() {
        let c = index(cell_of(a));
        grid.order[grid.cell_end[c] as usize] = i as u16;
        grid.cell_end[c] += 1;
    }
    let mut ops = 3 * n as u64;
    for i in 0..n {
        let me = agents[i];
        let (cx, cz) = cell_of(&me);
        let mut push = [0.0f32; 2];
        for z in (cz - 1).max(lo.1)..=(cz + 1).min(hi.1) {
            let row = index((lo.0, z));
            let (x0, x1) = ((cx - 1).max(lo.0) - lo.0, (cx + 1).min(hi.0) - lo.0);
            let first = row + x0 as usize;
            let start = if first == 0 { 0 } else { grid.cell_end[first - 1] as usize };
            for &j in &grid.order[start..grid.cell_end[row + x1 as usize] as usize] {
                ops += 1;
                let o = &agents[j as usize];
                if j as usize == i {
                    continue;
                }
                if let Some(p) = ttc_push(o.x - me.x, o.z - me.z, me.vx - o.vx, me.vz - o.vz, false) {
                    push = [push[0] - p[0], push[1] - p[1]];
                }
            }
        }
        (agents[i].fx, agents[i].fz) = (push[0], push[1]);
    }
    ops
}

/// Work is agent records read, the seven passes that bin and pack them included.
fn wl2_l5_ttc_pres_scratch_v2(
    pos_x: &[f32],
    pos_z: &[f32],
    vel_x: &[f32],
    vel_z: &[f32],
    lanes: &mut [PresCrowdLane128],
    morton_keys: &mut [u16],
    order: &mut [u16],
    tmp_order: &mut [u16],
    cell_start: &mut [u16],
    out_fx: &mut [f32],
    out_fz: &mut [f32],
) -> u64 {
    const CELL_W: f32 = 5.25;
    const INV_CELL: f32 = 1.0 / CELL_W; // >= sqrt(25.81) = 5.0804 m so 3x3 guarantees 0 dropped neighbors
    const MAX_R: f32 = 5.085;
    let n = pos_x.len();
    if n == 0 {
        return 0;
    }
    let mut ops = 7 * n as u64;
    let mut min_cx = i32::MAX;
    let mut min_cz = i32::MAX;
    for i in 0..n {
        let cx = det_floor_i32(pos_x[i] * INV_CELL);
        let cz = det_floor_i32(pos_z[i] * INV_CELL);
        if cx < min_cx {
            min_cx = cx;
        }
        if cz < min_cz {
            min_cz = cz;
        }
    }
    for i in 0..n {
        let cx = (det_floor_i32(pos_x[i] * INV_CELL) - min_cx).clamp(0, 15) as usize;
        let cz = (det_floor_i32(pos_z[i] * INV_CELL) - min_cz).clamp(0, 15) as usize;
        morton_keys[i] = MORTON_16X16_LUT[(cz << 4) | cx] as u16;
        order[i] = i as u16;
    }
    // 256-bucket radix sort on 8-bit 16x16 Morton code in L1D scratch (0 B Pool 5!)
    let mut counts = [0u16; 256];
    for &idx in &order[..n] {
        counts[(morton_keys[idx as usize] & 0xFF) as usize] += 1;
    }
    let mut acc = 0u16;
    for c in &mut counts {
        let v = *c;
        *c = acc;
        acc += v;
    }
    for &idx in &order[..n] {
        let b = (morton_keys[idx as usize] & 0xFF) as usize;
        let dst = counts[b] as usize;
        counts[b] += 1;
        tmp_order[dst] = idx;
    }
    order[..n].copy_from_slice(&tmp_order[..n]);

    // Pack AoSoA-8 lanes in Morton order + build exact [start, end) ranges in cell_start[0..512]
    for (s_idx, &orig) in order[..n].iter().enumerate() {
        let blk = s_idx >> 3;
        let ln = s_idx & 7;
        let oi = orig as usize;
        lanes[blk].x[ln] = pos_x[oi];
        lanes[blk].z[ln] = pos_z[oi];
        lanes[blk].vx[ln] = vel_x[oi];
        lanes[blk].vz[ln] = vel_z[oi];
    }
    let n_blks = (n + 7) >> 3;
    if (n & 7) != 0 {
        let last_blk = n_blks - 1;
        for ln in (n & 7)..8 {
            lanes[last_blk].x[ln] = 1.0e9;
            lanes[last_blk].z[ln] = 1.0e9;
            lanes[last_blk].vx[ln] = 0.0;
            lanes[last_blk].vz[ln] = 0.0;
        }
    }
    cell_start[..512].fill(0);
    let mut scan = 0usize;
    while scan < n {
        let mk = (morton_keys[order[scan] as usize] & 0xFF) as usize;
        let start = scan;
        scan += 1;
        while scan < n && ((morton_keys[order[scan] as usize] & 0xFF) as usize) == mk {
            scan += 1;
        }
        cell_start[mk] = start as u16;
        cell_start[256 + mk] = scan as u16;
    }

    let r_sum = 0.9f32;
    let r_sq = r_sum * r_sum;
    let inv_tau0 = 1.0 / 2.5f32;
    let lanes_s = &lanes[..n_blks];
    let cs_s = &cell_start[..512];

    // Query full 3x3 2D cell neighborhood via cell_start[n_mk]..cell_start[256+n_mk]
    // Branchless 8-wide AoSoA-8 evaluation eliminates branch mispredictions.
    for s_idx in 0..n {
        let blk_i = s_idx >> 3;
        let ln_i = s_idx & 7;
        let xi = lanes_s[blk_i].x[ln_i];
        let zi = lanes_s[blk_i].z[ln_i];
        let vxi = lanes_s[blk_i].vx[ln_i];
        let vzi = lanes_s[blk_i].vz[ln_i];
        let ux = (det_floor_i32(xi * INV_CELL) - min_cx).clamp(0, 15);
        let uz = (det_floor_i32(zi * INV_CELL) - min_cz).clamp(0, 15);
        let cell_x0 = ((min_cx + ux) as f32) * CELL_W;
        let cell_z0 = ((min_cz + uz) as f32) * CELL_W;
        let dx_lo = if ux == 0 || (ux < 15 && (xi - cell_x0) > MAX_R) { 0 } else { -1 };
        let dx_hi = if ux == 15 || (ux > 0 && ((cell_x0 + CELL_W) - xi) > MAX_R) { 0 } else { 1 };
        let dz_lo = if uz == 0 || (uz < 15 && (zi - cell_z0) > MAX_R) { 0 } else { -1 };
        let dz_hi = if uz == 15 || (uz > 0 && ((cell_z0 + CELL_W) - zi) > MAX_R) { 0 } else { 1 };
        let mut fx = 0.0f32;
        let mut fz = 0.0f32;

        let mut dz = dz_lo;
        while dz <= dz_hi {
            let nz = (uz + dz) as usize;
            let row_base = nz << 4;
            let mut dx_c = dx_lo;
            while dx_c <= dx_hi {
                let nx = (ux + dx_c) as usize;
                let n_mk = MORTON_16X16_LUT[row_base | nx] as usize;
                let c_start = (cs_s[n_mk] as usize).min(n);
                let c_end = (cs_s[256 + n_mk] as usize).min(n);
                if c_start < c_end {
                    let b_start = c_start >> 3;
                    let b_end = (c_end - 1) >> 3;
                    ops += (c_end - c_start) as u64;
                    for jb in b_start..=b_end {
                        let lane = &lanes_s[jb];
                        let l_lo = if jb == b_start { c_start & 7 } else { 0 };
                        let l_hi = if jb == b_end { (c_end - 1) & 7 } else { 7 };
                        let mut valid_mask = ((0xFFu32 >> (7 - l_hi)) & (0xFFu32 << l_lo)) as u8;
                        if jb == blk_i {
                            valid_mask &= !(1u8 << ln_i);
                        }
                        let mut hit_mask = 0u8;
                        let mut dx_a = [0.0f32; 8];
                        let mut dz_a = [0.0f32; 8];
                        let mut a_a = [0.0f32; 8];
                        let mut b_a = [0.0f32; 8];
                        let mut discr_a = [0.0f32; 8];
                        for jl in 0..8usize {
                            let dx = lane.x[jl] - xi;
                            let dz = lane.z[jl] - zi;
                            let c = (dx * dx + dz * dz) - r_sq;
                            let dvx = vxi - lane.vx[jl];
                            let dvz = vzi - lane.vz[jl];
                            let a = dvx * dvx + dvz * dvz;
                            let b = dx * dvx + dz * dvz;
                            let discr = b * b - a * c;
                            dx_a[jl] = dx;
                            dz_a[jl] = dz;
                            a_a[jl] = a;
                            b_a[jl] = b;
                            discr_a[jl] = discr;
                            let ok = (c > 0.0) & (c <= 25.0) & (a > 1e-4) & (b > 0.0) & (discr > 0.0);
                            hit_mask |= (ok as u8) << jl;
                        }
                        let mut m = hit_mask & valid_mask;
                        while m != 0 {
                            let jl = m.trailing_zeros() as usize;
                            m &= m - 1;
                            let discr = discr_a[jl];
                            let sqrt_d = discr * det_rsqrt_f32(discr);
                            let ttc = (b_a[jl] - sqrt_d) / a_a[jl];
                            if ttc > 0.0 && ttc < 5.0 {
                                let mag = exp_neg_pade22(ttc * inv_tau0) / (ttc * ttc + 0.02);
                                let dx = dx_a[jl];
                                let dz = dz_a[jl];
                                let inv_len = det_rsqrt_f32(dx * dx + dz * dz + 1e-4);
                                fx -= dx * inv_len * mag;
                                fz -= dz * inv_len * mag;
                            }
                        }
                    }
                }
                dx_c += 1;
            }
            dz += 1;
        }
        let orig = order[s_idx] as usize;
        out_fx[orig] = fx;
        out_fz[orig] = fz;
    }
    ops
}

// --- WL3: Transactional S3 SmartObjectSlot arbitration + O(1) epoch eviction ---

#[inline]
fn claim_beats(a: &ArbClaim16, b: &ArbClaim16) -> bool {
    if a.priority != b.priority {
        a.priority > b.priority
    } else if a.fifo_seq != b.fifo_seq {
        a.fifo_seq < b.fifo_seq
    } else {
        a.actor_id < b.actor_id
    }
}

#[inline]
fn effective_smart_slot_owner(slot: &SmartObjectSlot16, pages: &[SpatialPageMeta16]) -> u64 {
    let page = (slot.entity_id as usize) >> 4;
    if slot.page_epoch == pages[page].smart_obj_epoch {
        slot.owner_actor64
    } else {
        0
    }
}

/// Index of a claimed seat, or `None` when the object has no such seat.
#[inline]
fn smart_slot_index(c: &ArbClaim16, slots: usize) -> Option<usize> {
    let flat = c.target_entity as usize * 4 + c.slot_idx as usize;
    (c.slot_idx < 4 && flat < slots).then_some(flat)
}

/// Baseline: a scan of every slot evicts the destroyed page; then one direct lookup for each claim. `winner` holds the
/// best claim of this batch for each slot. An occupant from an earlier batch keeps its seat, also when it claims it again.
fn wl3_arbitrate_baseline(
    claims: &[ArbClaim16],
    slots: &mut [BaselineSmartSlot64],
    page_epochs: &[u16],
    destroyed_page: usize,
    winner: &mut [u16],
) -> u64 {
    let mut ops = 0u64;
    for s in slots.iter_mut() {
        ops += 1;
        if ((s.entity_id as usize) >> 4) == destroyed_page {
            s.owner_actor64 = 0;
            s.page_epoch = page_epochs[destroyed_page];
        }
    }
    winner.fill(u16::MAX);
    for (ci, c) in claims.iter().enumerate() {
        ops += 1;
        let Some(flat) = smart_slot_index(c, slots.len()) else {
            continue;
        };
        let s = &mut slots[flat];
        let best = winner[flat];
        if best == u16::MAX && s.owner_actor64 != 0 {
            continue;
        }
        if best == u16::MAX || claim_beats(c, &claims[best as usize]) {
            winner[flat] = ci as u16;
            s.owner_actor64 = c.actor_id;
            s.flags = c.priority;
        }
    }
    ops
}

fn wl3_arbitrate_v2(
    claims: &[ArbClaim16],
    slots: &mut [SmartObjectSlot16],
    pages: &mut [SpatialPageMeta16],
    destroyed_page: usize,
    best_idx: &mut [u16],
) -> u64 {
    let mut ops = 1u64;
    // O(1) epoch invalidation on SpatialPageMeta16!
    pages[destroyed_page].smart_obj_epoch = pages[destroyed_page].smart_obj_epoch.wrapping_add(1);

    best_idx.fill(u16::MAX);
    for (ci, c) in claims.iter().enumerate() {
        ops += 1;
        let Some(flat) = smart_slot_index(c, slots.len()) else {
            continue; // no such seat: refuse, never wrap onto another object
        };
        let page = (c.target_entity as usize) >> 4;
        // Lazy O(1) epoch eviction check on access
        if slots[flat].page_epoch != pages[page].smart_obj_epoch {
            slots[flat].owner_actor64 = 0;
            slots[flat].page_epoch = pages[page].smart_obj_epoch;
        }
        let cur = best_idx[flat];
        if cur == u16::MAX && slots[flat].owner_actor64 != 0 {
            // Prior-tick valid non-evicted occupant keeps its seat (no double-occupancy / preemption)
            continue;
        }
        if cur == u16::MAX || claim_beats(c, &claims[cur as usize]) {
            best_idx[flat] = ci as u16;
            slots[flat].owner_actor64 = c.actor_id;
            slots[flat].flags = c.priority;
        }
    }
    ops
}

// --- WL8: 128-tile sparse clipmap, least recently used out first (0.1875 MiB) + 624 B G0 UBO ---

impl Wl8PageTableUbo624 {
    pub fn new(epoch: u16, rev: u16) -> Self {
        Self {
            slots: [[0xFF, 0xFF]; 289],
            _pad: 0,
            flags: [0u32; 10],
            epoch_rev: ((epoch as u32) << 16) | (rev as u32),
        }
    }

    #[inline]
    pub fn set_cell_flag(&mut self, cell_idx: usize, val: bool) {
        if cell_idx >= 289 {
            return;
        }
        let w = cell_idx >> 5;
        let b = cell_idx & 31;
        if val {
            self.flags[w] |= 1u32 << b;
        } else {
            self.flags[w] &= !(1u32 << b);
        }
    }

    #[inline]
    pub fn get_cell_flag(&self, cell_idx: usize) -> bool {
        if cell_idx >= 289 {
            return false;
        }
        ((self.flags[cell_idx >> 5] >> (cell_idx & 31)) & 1) != 0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Wl8SplatCmd {
    x0: i32,
    z0: i32,
    x1: i32,
    z1: i32,
    floor: u8,
    bend_u8: u8,
    ripple_u8: u8,
    surf_y: u16,
}

#[inline]
fn decode_wl8_bend(byte: u8) -> f32 {
    (((byte as f32) - 128.0) / 127.0).clamp(-1.0, 1.0)
}

fn wl8_dense_baseline(
    splats: &[Wl8SplatCmd],
    dense_rgba: &mut [u32],
    dense_h: &mut [u16],
) -> u64 {
    let mut ops = 0u64;
    // Clear both dense 256x256 layers neutrally (128 in RG, 0 in BA)
    dense_rgba.fill(WL8_NEUTRAL);
    dense_h.fill(0);
    ops += dense_rgba.len() as u64;

    for s in splats {
        let floor_off = (s.floor as usize & 1) * 65_536;
        let px0 = s.x0.clamp(0, 255) as usize;
        let pz0 = s.z0.clamp(0, 255) as usize;
        let px1 = s.x1.clamp(0, 255) as usize;
        let pz1 = s.z1.clamp(0, 255) as usize;
        let word = s.word();
        for z in pz0..=pz1 {
            let row = floor_off + z * 256;
            for x in px0..=px1 {
                ops += 1;
                dense_rgba[row + x] = word;
                dense_h[row + x] = s.surf_y;
            }
        }
    }
    ops
}

const WL8_NEUTRAL: u32 = 0x0000_8080;
const WL8_TILES: usize = 128;
const WL8_FALLBACK: usize = 16;

impl Wl8SplatCmd {
    fn word(&self) -> u32 {
        self.bend_u8 as u32 | (self.bend_u8 as u32) << 8 | (self.ripple_u8 as u32) << 16
    }
}

/// Sparse trample pool. A mapped tile always equals the dense layer. A tile used in this frame is never evicted: when
/// all 128 are in use, the splat goes to the fallback list, which a sampler reads only where no tile is mapped.
struct Wl8Pool {
    ubo: Wl8PageTableUbo624,
    rgba: Vec<u32>,
    height: Vec<u16>,
    /// Logical `(cell, floor)` of each tile, `u16::MAX` = free.
    owner: [(u16, u8); WL8_TILES],
    /// Frame of the last splat of each tile, 0 = free.
    last_use: [u32; WL8_TILES],
    frame: u32,
    dirty: [u64; 2],
    fallback: [Wl8SplatCmd; WL8_FALLBACK],
    fallback_len: usize,
    /// Splats of this frame that neither a tile nor the fallback list could take.
    overflow: u32,
}

impl Wl8Pool {
    fn new(epoch: u16, rev: u16) -> Self {
        Self {
            ubo: Wl8PageTableUbo624::new(epoch, rev),
            rgba: vec![WL8_NEUTRAL; WL8_TILES * 256],
            height: vec![0; WL8_TILES * 256],
            owner: [(u16::MAX, 0); WL8_TILES],
            last_use: [0; WL8_TILES],
            frame: 0,
            dirty: [0; 2],
            fallback: [Wl8SplatCmd::default(); WL8_FALLBACK],
            fallback_len: 0,
            overflow: 0,
        }
    }

    /// Back to the empty pool of `new`. The texels stay: a tile is cleared when it is mapped, and before that
    /// nothing reads it.
    fn reset(&mut self) {
        let (epoch, rev) = ((self.ubo.epoch_rev >> 16) as u16, self.ubo.epoch_rev as u16);
        self.ubo = Wl8PageTableUbo624::new(epoch, rev);
        self.owner = [(u16::MAX, 0); WL8_TILES];
        self.last_use = [0; WL8_TILES];
        self.frame = 0;
        self.dirty = [0; 2];
        (self.fallback_len, self.overflow) = (0, 0);
    }

    fn clear_tile(&mut self, phys: usize, ops: &mut u64) {
        self.rgba[phys * 256..][..256].fill(WL8_NEUTRAL);
        self.height[phys * 256..][..256].fill(0);
        self.dirty[phys >> 6] |= 1u64 << (phys & 63);
        *ops += 256;
    }

    /// The tile of `(cell, fl)` for this frame. `None` when every tile is already used in this frame.
    fn tile(&mut self, cell: usize, fl: usize, ops: &mut u64) -> Option<usize> {
        let mapped = self.ubo.slots[cell][fl] as usize;
        let phys = if mapped != 0xFF {
            if self.last_use[mapped] == self.frame {
                return Some(mapped);
            }
            mapped
        } else {
            *ops += WL8_TILES as u64;
            let phys = (0..WL8_TILES).min_by_key(|&p| self.last_use[p]).unwrap_or(0);
            if self.last_use[phys] == self.frame {
                return None;
            }
            let (old_cell, old_fl) = self.owner[phys];
            if old_cell != u16::MAX {
                let oc = old_cell as usize;
                self.ubo.slots[oc][old_fl as usize] = 0xFF;
                self.ubo.set_cell_flag(oc, self.ubo.slots[oc] != [0xFF; 2]);
            }
            self.owner[phys] = (cell as u16, fl as u8);
            self.ubo.slots[cell][fl] = phys as u8;
            self.ubo.set_cell_flag(cell, true);
            phys
        };
        self.last_use[phys] = self.frame;
        self.clear_tile(phys, ops);
        Some(phys)
    }

    /// Rebuild the layer from this frame's splats. Work is texels written or cleared and tiles searched.
    fn draw_frame(&mut self, splats: &[Wl8SplatCmd]) -> u64 {
        let mut ops = 0u64;
        self.frame += 1;
        self.dirty = [0; 2];
        (self.fallback_len, self.overflow) = (0, 0);
        for s in splats {
            let (px0, pz0) = (s.x0.clamp(0, 255) as usize, s.z0.clamp(0, 255) as usize);
            let (px1, pz1) = (s.x1.clamp(0, 255) as usize, s.z1.clamp(0, 255) as usize);
            let (fl, word) = (s.floor as usize & 1, s.word());
            ops += 1;
            let mut all_drawn = true;
            // One tile for most splats, at most a few.
            for tz in pz0 >> 4..=pz1 >> 4 {
                for tx in px0 >> 4..=px1 >> 4 {
                    let Some(phys) = self.tile(tz * 17 + tx, fl, &mut ops) else {
                        all_drawn = false;
                        continue;
                    };
                    let (gx, gz) = (tx * 16, tz * 16);
                    for z in pz0.max(gz)..=pz1.min(gz + 15) {
                        let row = phys * 256 + (z - gz) * 16;
                        let span = row + px0.max(gx) - gx..=row + px1.min(gx + 15) - gx;
                        ops += (span.end() - span.start() + 1) as u64;
                        self.rgba[span.clone()].fill(word);
                        self.height[span].fill(s.surf_y);
                    }
                }
            }
            if !all_drawn {
                if self.fallback_len < WL8_FALLBACK {
                    self.fallback[self.fallback_len] = *s;
                    self.fallback_len += 1;
                } else {
                    self.overflow += 1;
                }
            }
        }
        // A mapped tile that got no splat this time goes back to neutral, once.
        ops += WL8_TILES as u64;
        for phys in 0..WL8_TILES {
            if self.last_use[phys] != 0 && self.last_use[phys] + 1 == self.frame {
                self.clear_tile(phys, &mut ops);
            }
        }
        ops
    }

    /// What the shader reads at one texel.
    fn sample(&self, fl: usize, x: usize, z: usize) -> (u32, u16) {
        let phys = self.ubo.slots[(z >> 4) * 17 + (x >> 4)][fl] as usize;
        if phys != 0xFF {
            let i = phys * 256 + (z & 15) * 16 + (x & 15);
            return (self.rgba[i], self.height[i]);
        }
        let covers = |s: &&Wl8SplatCmd| {
            s.floor as usize & 1 == fl
                && (s.x0.clamp(0, 255)..=s.x1.clamp(0, 255)).contains(&(x as i32))
                && (s.z0.clamp(0, 255)..=s.z1.clamp(0, 255)).contains(&(z as i32))
        };
        let last = self.fallback[..self.fallback_len].iter().rev().find(covers);
        last.map_or((WL8_NEUTRAL, 0), |s| (s.word(), s.surf_y))
    }

    /// No tile has two owners, and the page table, its flags and the owners agree.
    fn tables_agree(&self) -> bool {
        let mapped = self.owner.iter().enumerate().filter(|(_, o)| o.0 != u16::MAX);
        let owners_ok = mapped.clone().all(|(p, o)| self.ubo.slots[o.0 as usize][o.1 as usize] as usize == p);
        let slots = self.ubo.slots.iter().flatten().filter(|&&p| p != 0xFF).count();
        owners_ok
            && slots == mapped.count()
            && (0..289).all(|c| self.ubo.get_cell_flag(c) == (self.ubo.slots[c] != [0xFF; 2]))
    }

    /// Texels of both floors that differ from the dense layers.
    fn texels_wrong(&self, dense_rgba: &[u32], dense_h: &[u16]) -> usize {
        (0..2 * 65_536usize)
            .filter(|&i| self.sample(i >> 16, i & 255, (i >> 8) & 255) != (dense_rgba[i], dense_h[i]))
            .count()
    }

    fn bytes(&self) -> usize {
        self.rgba.len() * size_of::<u32>()
            + self.height.len() * size_of::<u16>()
            + size_of::<Wl8PageTableUbo624>()
            + size_of_val(&self.owner)
            + size_of_val(&self.last_use)
            + size_of_val(&self.dirty)
            + size_of_val(&self.fallback)
    }
}

// --- WL13: Incremental Single-Edge PortalAcousticCacheV2 (O(R^2) vs O(R^3)) ---

const ACOUSTIC_INF: u32 = 0x7FFF_FFFF;
const ACOUSTIC_UNREACHABLE_U16: u16 = 0xFFFF;
const ROOM_COUNT_DA: usize = 32;

/// Piecewise-log u8 distance encoding: 0..127 -> 0..12.7 m (0.1 m), 128..254 -> 13..265 m (2.0 m), 255 -> UNREACHABLE.
#[inline]
fn encode_dist_pwlog(dist_dm: u32) -> u8 {
    if dist_dm <= 127 {
        dist_dm as u8
    } else if dist_dm >= 2650 {
        254
    } else {
        (128 + (dist_dm.saturating_sub(130) + 10) / 20).min(254) as u8
    }
}

#[inline]
fn decode_dist_pwlog_dm(code: u8) -> Option<u32> {
    if code == 255 {
        None
    } else if code <= 127 {
        Some(code as u32)
    } else {
        Some(130 + ((code as u32) - 128) * 20)
    }
}

#[inline]
fn pack_acoustic_entry(cost: u32, open_direct: bool) -> u16 {
    if cost >= ACOUSTIC_INF {
        return ACOUSTIC_UNREACHABLE_U16;
    }
    let loss_q1 = ((cost >> 16) & 0x7F).min(126) as u16;
    let dist_dm = cost & 0xFFFF;
    let d_code = encode_dist_pwlog(dist_dm) as u16;
    let dir_bit = if open_direct { 1u16 } else { 0u16 };
    (d_code << 8) | ((loss_q1 & 0x7F) << 1) | dir_bit
}

#[derive(Clone)]
struct AcousticGraph32 {
    adj: [[u32; ROOM_COUNT_DA]; ROOM_COUNT_DA],
    deg: [u8; ROOM_COUNT_DA],
    nbr: [[u8; 4]; ROOM_COUNT_DA],
}

impl AcousticGraph32 {
    /// Rooms 0 to 15 with the open doors between them, in door order, for the portal cache.
    fn first_16_rooms(&self) -> PortalGraph16 {
        let mut g = PortalGraph16::new();
        for u in 0..16usize {
            for &v in self.nbr[u][..self.deg[u] as usize].iter().filter(|&&v| (v as usize) < 16) {
                let w = self.adj[u][v as usize];
                if w < ACOUSTIC_INF {
                    let e = g.deg[u] as usize;
                    g.to[u][e] = v;
                    g.dist_dm[u][e] = (w & 0xFFFF) as u16;
                    g.loss_db_q1[u][e] = (w >> 16).min(255) as u8;
                    g.deg[u] += 1;
                }
            }
        }
        g
    }

    fn build_skyscraper() -> Self {
        let mut adj = [[ACOUSTIC_INF; ROOM_COUNT_DA]; ROOM_COUNT_DA];
        let mut deg = [0u8; ROOM_COUNT_DA];
        let mut nbr = [[0u8; 4]; ROOM_COUNT_DA];
        for i in 0..ROOM_COUNT_DA {
            adj[i][i] = 0;
        }
        let mut add_edge = |u: usize, v: usize, loss_q1: u32, dist_dm: u32| {
            let w = (loss_q1 << 16) | dist_dm;
            adj[u][v] = w;
            adj[v][u] = w;
            let du = deg[u] as usize;
            let dv = deg[v] as usize;
            if du < 4 {
                nbr[u][du] = v as u8;
                deg[u] += 1;
            }
            if dv < 4 {
                nbr[v][dv] = u as u8;
                deg[v] += 1;
            }
        };
        // 4 floors x 8 rooms + elevator/stairwells + skybridge links (up to 180 m paths!)
        for f in 0..4usize {
            let base = f * 8;
            for r in 0..7usize {
                add_edge(base + r, base + r + 1, 4 + ((r as u32) & 3), 120 + (r as u32) * 30);
            }
            add_edge(base, base + 7, 8, 220);
            if f < 3 {
                add_edge(base + 2, base + 10, 10, 180);
                add_edge(base + 6, base + 14, 14, 240);
            }
        }
        Self { adj, deg, nbr }
    }

    fn full_floyd_warshall(&self, dist: &mut [[u32; ROOM_COUNT_DA]; ROOM_COUNT_DA]) -> u64 {
        *dist = self.adj;
        let mut ops = 0u64;
        for k in 0..ROOM_COUNT_DA {
            for i in 0..ROOM_COUNT_DA {
                let dik = dist[i][k];
                if dik >= ACOUSTIC_INF {
                    continue;
                }
                for j in 0..ROOM_COUNT_DA {
                    ops += 1;
                    let dkj = dist[k][j];
                    if dkj >= ACOUSTIC_INF {
                        continue;
                    }
                    let cand = dik + dkj;
                    if cand < dist[i][j] {
                        dist[i][j] = cand;
                    }
                }
            }
        }
        ops
    }

    fn incremental_single_edge(
        &self,
        u: usize,
        v: usize,
        w_old: u32,
        w_new: u32,
        dist: &mut [[u32; ROOM_COUNT_DA]; ROOM_COUNT_DA],
    ) -> u64 {
        let mut ops = 0u64;
        if w_new == w_old {
            return 0;
        }
        if w_new < w_old {
            // Edge opened / weight decreased: exact candidate pruning in O(R^2) worst, O(|S|*|T|) typical
            let mut s_u = [0usize; ROOM_COUNT_DA];
            let mut s_v = [0usize; ROOM_COUNT_DA];
            let mut nu = 0usize;
            let mut nv = 0usize;
            for i in 0..ROOM_COUNT_DA {
                ops += 1;
                if dist[i][u] < ACOUSTIC_INF && dist[i][u] + w_new < dist[i][v] {
                    s_u[nu] = i;
                    nu += 1;
                }
                if dist[i][v] < ACOUSTIC_INF && dist[i][v] + w_new < dist[i][u] {
                    s_v[nv] = i;
                    nv += 1;
                }
            }
            for &i in &s_u[..nu] {
                for &j in &s_v[..nv] {
                    ops += 1;
                    let cand = dist[i][u] + w_new + dist[v][j];
                    if cand < dist[i][j] {
                        dist[i][j] = cand;
                        dist[j][i] = cand;
                    }
                }
            }
            return ops;
        }

        // Edge closed / weight increased: identify affected sources where shortest path passed (u,v)
        let mut aff = 0u32;
        for i in 0..ROOM_COUNT_DA {
            ops += 1;
            let via_uv = dist[i][u] < ACOUSTIC_INF && dist[i][u] + w_old == dist[i][v];
            let via_vu = dist[i][v] < ACOUSTIC_INF && dist[i][v] + w_old == dist[i][u];
            if via_uv || via_vu {
                aff |= 1u32 << i;
            }
        }
        // Recompute ONLY affected sources via 32-bit bitmask Dijkstra (matches Floyd-Warshall bit-for-bit!)
        let mut m = aff;
        while m != 0 {
            let src = m.trailing_zeros() as usize;
            m &= m - 1;
            let mut d = [ACOUSTIC_INF; ROOM_COUNT_DA];
            d[src] = 0;
            let mut unvis = u32::MAX;
            while unvis != 0 {
                let mut best_u = usize::MAX;
                let mut best_d = ACOUSTIC_INF;
                let mut um = unvis;
                while um != 0 {
                    let k = um.trailing_zeros() as usize;
                    um &= um - 1;
                    ops += 1;
                    if d[k] < best_d {
                        best_d = d[k];
                        best_u = k;
                    }
                }
                if best_u == usize::MAX {
                    break;
                }
                unvis &= !(1u32 << best_u);
                let du = self.deg[best_u] as usize;
                for ei in 0..du {
                    let nbr_u = self.nbr[best_u][ei] as usize;
                    let w = self.adj[best_u][nbr_u];
                    if w < ACOUSTIC_INF {
                        ops += 1;
                        let nd = best_d + w;
                        if nd < d[nbr_u] {
                            d[nbr_u] = nd;
                        }
                    }
                }
            }
            for j in 0..ROOM_COUNT_DA {
                dist[src][j] = d[j];
                dist[j][src] = d[j];
            }
        }
        ops
    }
}

struct G7Output<'a> {
    lean: &'a [[f32; 2]],
    push: [&'a [f32]; 2],
    slots: &'a [SmartObjectSlot16],
    pages: &'a [SpatialPageMeta16],
    pool: &'a Wl8Pool,
    rooms: &'a [[u32; ROOM_COUNT_DA]; ROOM_COUNT_DA],
}

/// Every output of a tick. For each slot this is the owner that a reader gets and the epoch that decides it.
fn hash_g7(o: &G7Output) -> u64 {
    let mut h = o.lean.iter().flatten().chain(o.push.into_iter().flatten()).fold(FNV_OFFSET, |h, &v| fnv_mix_f32(h, v));
    for s in o.slots {
        h = fnv_mix_u64(h, effective_smart_slot_owner(s, o.pages));
        let word = s.slot_idx as u32 | (s.flags as u32) << 8 | (s.page_epoch as u32) << 16;
        h = fnv_mix_u32(fnv_mix_u32(h, s.entity_id), word);
    }
    h = o.pages.iter().fold(h, |h, p| fnv_mix_u32(h, p.smart_obj_epoch as u32));
    let p = o.pool;
    h = p.ubo.slots.iter().fold(h, |h, s| fnv_mix_u32(h, s[0] as u32 | (s[1] as u32) << 8));
    h = p.ubo.flags.iter().chain(&p.rgba).fold(fnv_mix_u32(h, p.ubo.epoch_rev), |h, &w| fnv_mix_u32(h, w));
    h = p.height.iter().fold(h, |h, &y| fnv_mix_u32(h, y as u32));
    h = p.dirty.iter().fold(h, |h, &w| fnv_mix_u64(h, w));
    for s in &p.fallback[..p.fallback_len] {
        h = [s.x0, s.z0, s.x1, s.z1].iter().fold(h, |h, &v| fnv_mix_u32(h, v as u32));
        h = fnv_mix_u64(h, (s.word() as u64) << 32 | (s.floor as u64) << 16 | s.surf_y as u64);
    }
    h = fnv_mix_u32(h, p.overflow);
    o.rooms.iter().flatten().fold(h, |h, &d| fnv_mix_u32(h, d))
}

fn run_g7_kernel() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x7007);

    // 7A setup: 64 coincident L4 actors, M6's pool size, + 1,536 L5 pedestrians
    const N_LEAN: usize = 64;
    let mut actors = Vec::with_capacity(N_LEAN);
    for i in 0..N_LEAN as u32 {
        actors.push(LeanActor {
            id: i * 3 + 1,
            x: 12.5,
            y: 0.0,
            z: -4.25,
            apart: 1.2,
            foe: None,
        });
    }
    let wants_neg = vec![[-0.7f32, 0.13f32]; N_LEAN];
    let mut lean_ref = vec![[0.0f32; 2]; N_LEAN];
    let mut lean_v2 = vec![[0.0f32; 2]; N_LEAN];
    let mut scratch_lz = vec![0.0f32; N_LEAN];
    let mut scratch_held = vec![0.0f32; N_LEAN];

    const N_PED: usize = 1536;
    let mut ped_x = vec![0.0f32; N_PED];
    let mut ped_z = vec![0.0f32; N_PED];
    let mut ped_vx = vec![0.0f32; N_PED];
    let mut ped_vz = vec![0.0f32; N_PED];
    let mut base_agents = vec![BaselineCrowdAgent64::default(); N_PED];
    for i in 0..N_PED {
        ped_x[i] = rng.f32_range(-32.0, 32.0);
        ped_z[i] = rng.f32_range(-32.0, 32.0);
        ped_vx[i] = rng.f32_range(-1.8, 1.8);
        ped_vz[i] = rng.f32_range(-1.8, 1.8);
        base_agents[i].x = ped_x[i];
        base_agents[i].z = ped_z[i];
        base_agents[i].vx = ped_vx[i];
        base_agents[i].vz = ped_vz[i];
    }
    let mut base_grid = CrowdGrid { cell_end: Vec::new(), order: Vec::new() };
    let mut v2_fx = vec![0.0f32; N_PED];
    let mut v2_fz = vec![0.0f32; N_PED];
    let mut pres_lanes = vec![PresCrowdLane128::default(); N_PED / 8];
    let mut morton_keys = vec![0u16; N_PED];
    let mut order = vec![0u16; N_PED];
    let mut tmp_order = vec![0u16; N_PED];
    let mut cell_start = vec![0u16; 512];

    // 7B setup: 512 smart objects x 4 slots = 2,048 slots, 256 contested claims
    let mut slots_base = vec![BaselineSmartSlot64::default(); 2048];
    let mut slots_v2 = vec![SmartObjectSlot16::default(); 2048];
    for s in 0..2048usize {
        let ent = (s / 4) as u32;
        let sl = (s % 4) as u8;
        let init_owner = if (s & 7) == 0 { (s as u64) + 1 } else { 0 };
        slots_base[s] = BaselineSmartSlot64 {
            owner_actor64: init_owner,
            entity_id: ent,
            slot_idx: sl,
            flags: 1,
            page_epoch: 1,
            world_bounds_and_pose: [0.0; 8],
            meta_pad: [0; 4],
        };
        slots_v2[s] = SmartObjectSlot16 {
            owner_actor64: init_owner,
            entity_id: ent,
            slot_idx: sl,
            flags: 1,
            page_epoch: 1,
        };
    }
    let mut pages_meta = vec![
        SpatialPageMeta16 {
            smart_obj_epoch: 1,
            ..Default::default()
        };
        32
    ];
    let mut page_epochs = vec![1u16; 32];
    let mut claims = Vec::with_capacity(256);
    for c in 0..256usize {
        claims.push(ArbClaim16 {
            actor_id: 1000 + (c as u64) * 17,
            target_entity: (c % 128) as u32,
            slot_idx: (c % 4) as u8,
            priority: ((c * 3) % 5) as u8,
            fifo_seq: (c & 63) as u16,
        });
    }
    // Each call starts from these, so it is the first tick after a load: 100 claims get a seat and every trample tile
    // is mapped anew. A later tick with the same input seats 16 claims and saves 128 tile searches of 128 units.
    let (start_base, start_v2, start_pages) = (slots_base.clone(), slots_v2.clone(), pages_meta.clone());
    let mut best_idx_scratch = vec![u16::MAX; 2048];
    let mut base_winner = vec![u16::MAX; 2048];
    page_epochs[3] = page_epochs[3].wrapping_add(1);

    // 7C setup: WL8 512 splats over 2 floors + 128-tile LRU + 624 B UBO
    // The splats need 135 tiles, 7 more than the pool has, so the fallback list is in use.
    let mut splats = Vec::with_capacity(512);
    for i in 0..512usize {
        let corner = (i & 3) == 0;
        let sz = if corner { 1 } else { 4 };
        let (cx, cz) = if i < 470 {
            (((i * 19) % 104) as i32, ((i * 37) % 104) as i32)
        } else {
            let k = i - 470;
            (
                (128 + (k % 7) * 16 + 2) as i32,
                (128 + ((k / 7) % 6) * 16 + 2) as i32,
            )
        };
        splats.push(Wl8SplatCmd {
            x0: cx,
            z0: cz,
            x1: cx + sz,
            z1: cz + sz,
            floor: (i & 1) as u8,
            bend_u8: (140 + (i % 90)) as u8,
            ripple_u8: (i & 255) as u8,
            surf_y: ((i & 1) as u16) * 400 + 100,
        });
    }
    let mut dense_rgba = vec![0u32; 2 * 256 * 256]; // 524,288 B
    let mut dense_h = vec![0u16; 2 * 256 * 256]; // 262,144 B -> 786,432 B = 0.750 MiB
    let mut pool = Wl8Pool::new(1, 1); // 131,072 + 65,536 B of texels = 0.1875 MiB

    // 7D setup: 32-room acoustic skyscraper + 16 alternating door open/close toggles
    let base_graph = AcousticGraph32::build_skyscraper();
    let mut base_dist = [[ACOUSTIC_INF; ROOM_COUNT_DA]; ROOM_COUNT_DA];
    base_graph.full_floyd_warshall(&mut base_dist);
    let toggles: [(usize, usize, u32); 16] = [
        (0, 1, ACOUSTIC_INF),
        (0, 1, (4 << 16) | 120),
        (10, 11, ACOUSTIC_INF),
        (10, 11, (6 << 16) | 180),
        (18, 19, ACOUSTIC_INF),
        (18, 19, (5 << 16) | 150),
        (2, 10, ACOUSTIC_INF),
        (2, 10, (10 << 16) | 180),
        (24, 25, ACOUSTIC_INF),
        (24, 25, (4 << 16) | 120),
        (6, 14, ACOUSTIC_INF),
        (6, 14, (14 << 16) | 240),
        (14, 15, ACOUSTIC_INF),
        (14, 15, (7 << 16) | 210),
        (28, 29, ACOUSTIC_INF),
        (28, 29, (6 << 16) | 200),
    ];

    let (mut base_work, mut v2_work) = (0u64, 0u64);
    let (mut lean_ok, mut d_fw, mut d_inc) = (false, base_dist, base_dist);
    // One unit in both arms: a record read or written, which is an actor, a slot or claim, a texel, a room distance.
    let run = paired_bench_hashed(
        9,
        3,
        |hash| {
            if hash {
                let mut h = lean_ref.iter().flatten().fold(FNV_OFFSET, |h, &v| fnv_mix_f32(h, v));
                h = base_agents.iter().fold(h, |h, a| fnv_mix_f32(fnv_mix_f32(h, a.fx), a.fz));
                h = slots_base.iter().fold(h, |h, s| fnv_mix_u32(fnv_mix_u64(h, s.owner_actor64), s.flags as u32));
                h = dense_rgba.iter().zip(&dense_h).fold(h, |h, (&c, &y)| fnv_mix_u32(fnv_mix_u32(h, c), y as u32));
                return d_fw.iter().flatten().fold(h, |h, &d| fnv_mix_u32(h, d));
            }
            slots_base.copy_from_slice(&start_base);
            let mut w = 0u64;
            for (i, a) in actors.iter().enumerate() {
                let (r, lw) = scalar_lean_actor(a, wants_neg[i], &actors);
                lean_ref[i] = r;
                w += lw;
            }
            w += wl2_l5_ttc_baseline(&mut base_agents, &mut base_grid);
            w += wl3_arbitrate_baseline(&claims, &mut slots_base, &page_epochs, 3, &mut base_winner);
            w += wl8_dense_baseline(&splats, &mut dense_rgba, &mut dense_h);
            let mut gb = base_graph.clone();
            for &(u, v, wn) in &toggles {
                gb.adj[u][v] = wn;
                gb.adj[v][u] = wn;
                w += gb.full_floyd_warshall(&mut d_fw);
            }
            base_work = w;
            w ^ dense_rgba[0] as u64 ^ (d_fw[0][31] as u64) ^ (base_agents[0].fx.to_bits() as u64)
        },
        |hash| {
            if hash {
                return hash_g7(&G7Output {
                    lean: &lean_v2,
                    push: [&v2_fx, &v2_fz],
                    slots: &slots_v2,
                    pages: &pages_meta,
                    pool: &pool,
                    rooms: &d_inc,
                });
            }
            slots_v2.copy_from_slice(&start_v2);
            pages_meta.copy_from_slice(&start_pages);
            pool.reset();
            let mut w = 0u64;
            let lw;
            (lean_ok, lw) = stacked_lean_4quad_0ulp(
                &actors,
                &wants_neg,
                &mut lean_v2,
                &mut scratch_lz,
                &mut scratch_held,
            );
            w += lw;
            w += wl2_l5_ttc_pres_scratch_v2(
                &ped_x,
                &ped_z,
                &ped_vx,
                &ped_vz,
                &mut pres_lanes,
                &mut morton_keys,
                &mut order,
                &mut tmp_order,
                &mut cell_start,
                &mut v2_fx,
                &mut v2_fz,
            );
            w += wl3_arbitrate_v2(&claims, &mut slots_v2, &mut pages_meta, 3, &mut best_idx_scratch);
            w += pool.draw_frame(&splats);
            let mut gv = base_graph.clone();
            d_inc = base_dist;
            for &(u, v, wn) in &toggles {
                let wo = gv.adj[u][v];
                gv.adj[u][v] = wn;
                gv.adj[v][u] = wn;
                w += gv.incremental_single_edge(u, v, wo, wn, &mut d_inc);
            }
            v2_work = w;
            w ^ pool.rgba[0] as u64 ^ (d_inc[0][31] as u64)
        },
    );

    // 1) WL2: the lean is equal bit for bit, the push within 0.02 of the exact all-pairs reference in both arms
    let lean_0ulp = lean_ok
        && lean_ref
            .iter()
            .zip(lean_v2.iter())
            .all(|(a, b)| a[0].to_bits() == b[0].to_bits() && a[1].to_bits() == b[1].to_bits());
    let mut max_ttc_err = 0.0f32;
    for (i, r) in wl2_l5_ttc_reference(&base_agents).iter().enumerate() {
        for got in [[v2_fx[i], v2_fz[i]], [base_agents[i].fx, base_agents[i].fz]] {
            max_ttc_err = max_ttc_err.max((got[0] - r[0]).abs()).max((got[1] - r[1]).abs());
        }
    }
    let wl2_ttc_ok = max_ttc_err < 0.02;

    // 2) WL3: lazy O(1) epoch eviction leaves the owners that the full scan leaves
    let wl3_ok = slots_base
        .iter()
        .zip(&slots_v2)
        .all(|(a, b)| a.owner_actor64 == effective_smart_slot_owner(b, &pages_meta));

    // 3) WL8: every texel of both floors reads as in the dense layers, and the 289 flags round-trip
    let texels_wrong = pool.texels_wrong(&dense_rgba, &dense_h);
    let mut ubo_test = Wl8PageTableUbo624::new(2, 9);
    for idx in 0..289usize {
        ubo_test.set_cell_flag(idx, (idx % 3) == 0);
    }
    let ubo_289_ok = (0..289usize).all(|i| ubo_test.get_cell_flag(i) == ((i % 3) == 0))
        && decode_wl8_bend(0) == -1.0
        && decode_wl8_bend(128) == 0.0
        && pool.tables_agree();
    let wl8_ok = texels_wrong == 0 && pool.overflow == 0 && pool.fallback_len > 0;

    // 4) WL13: the incremental distances equal Floyd-Warshall after every toggle. The portal cache comes from the
    // two-label row build over its own graph, never from these one-label distances.
    let mut acoustic_ok = d_fw == d_inc;
    let (mut g, mut full, mut inc) = (base_graph.clone(), base_dist, base_dist);
    for &(u, v, w_new) in &toggles {
        let w_old = g.adj[u][v];
        g.adj[u][v] = w_new;
        g.adj[v][u] = w_new;
        g.full_floyd_warshall(&mut full);
        g.incremental_single_edge(u, v, w_old, w_new, &mut inc);
        acoustic_ok &= full == inc;
    }
    let mut cache_v2 = Box::new(PortalAcousticCacheV2::zeroed());
    cache_v2.icell_id = 77;
    cache_v2.sound_portal_rev = 1;
    let rooms_16 = g.first_16_rooms();
    let mut portal_work = 0u64;
    for s in 0..16usize {
        let (row, visited) = rooms_16.pareto_row(s);
        cache_v2.pairs[s] = row;
        portal_work += visited;
    }
    let two_labels = cache_v2.pairs.iter().flatten().filter(|p| p[1].is_valid()).count();
    let reachable = cache_v2.pairs.iter().flatten().filter(|p| p[0].is_valid()).count();
    // Floyd-Warshall has the least loss over any number of hops, so 3 hops can only match it or lose more.
    let pareto_ok = (0..256).all(|i| {
        let (s, d) = (i / 16, i % 16);
        let [quiet, near] = cache_v2.pairs[s][d];
        let floor_loss = d_inc[s][d] >> 16;
        (!quiet.is_valid() || quiet.loss_db_q1 as u32 >= floor_loss)
            && (!near.is_valid() || near.dist_q2 < quiet.dist_q2 && near.loss_db_q1 > quiet.loss_db_q1)
    });
    let unreach_ok = pack_acoustic_entry(ACOUSTIC_INF, false) == ACOUSTIC_UNREACHABLE_U16;
    let pwlog_ok = decode_dist_pwlog_dm(encode_dist_pwlog(1800)) == Some(1810);

    let invariant_ok = lean_0ulp
        && wl2_ttc_ok
        && wl3_ok
        && ubo_289_ok
        && wl8_ok
        && acoustic_ok
        && pareto_ok
        && unreach_ok
        && pwlog_ok;

    let dig = cache_v2
        .pairs
        .iter()
        .flatten()
        .flatten()
        .fold(run.v2_digest, |h, p| fnv_mix_u32(h, p.to_u32()));

    let baseline_bytes = (base_agents.len() * size_of::<BaselineCrowdAgent64>()
        + lean_ref.len() * size_of::<[f32; 2]>()
        + base_grid.cell_end.len() * size_of::<u32>()
        + base_grid.order.len() * size_of::<u16>()
        + slots_base.len() * size_of::<BaselineSmartSlot64>()
        + base_winner.len() * size_of::<u16>()
        + page_epochs.len() * size_of::<u16>()
        + dense_rgba.len() * size_of::<u32>()
        + dense_h.len() * size_of::<u16>()
        + size_of_val(&base_graph.adj)
        + size_of_val(&d_fw)) as u64;
    // The search of `incremental_single_edge`: two source lists and one distance row.
    const ROUTING_SCRATCH: usize = ROOM_COUNT_DA * (2 * size_of::<usize>() + size_of::<u32>());
    let v2_bytes = ((ped_x.len() + ped_z.len() + ped_vx.len() + ped_vz.len()) * size_of::<f32>()
        + pres_lanes.len() * size_of::<PresCrowdLane128>()
        + morton_keys.len() * size_of::<u16>()
        + order.len() * size_of::<u16>()
        + tmp_order.len() * size_of::<u16>()
        + cell_start.len() * size_of::<u16>()
        + v2_fx.len() * size_of::<f32>()
        + v2_fz.len() * size_of::<f32>()
        + lean_v2.len() * size_of::<[f32; 2]>()
        + scratch_lz.len() * size_of::<f32>()
        + scratch_held.len() * size_of::<f32>()
        + slots_v2.len() * size_of::<SmartObjectSlot16>()
        + pages_meta.len() * size_of::<SpatialPageMeta16>()
        + best_idx_scratch.len() * size_of::<u16>()
        + pool.bytes()
        + size_of::<PortalAcousticCacheV2>()
        + size_of::<AcousticGraph32>()
        + size_of_val(&d_inc)
        + ROUTING_SCRATCH) as u64;

    KernelResult {
        id: "G7",
        name: "wl2_wl3_wl8_wl13_city_crowd_v2",
        subsystem: "D14/WL2-3-8-13",
        baseline_us: run.base_us,
        v2_us: run.v2_us,
        cpu_reduction_pct: pct_reduction(run.base_us, run.v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: dig,
        invariant_ok,
        notes: format!(
            "lean_0ulp={lean_0ulp}, wl2_ttc={wl2_ttc_ok}({max_ttc_err:.4}), wl3={wl3_ok}, ubo289={ubo_289_ok}, wl8_texels_wrong={texels_wrong} fallback={}/{WL8_FALLBACK}, acoustic={acoustic_ok}, portal_cache={pareto_ok} pairs={reachable} two_labels={two_labels} edges_visited={portal_work} (untimed)",
            pool.fallback_len
        ),
    }
}

// ===========================================================================
// G8: bi1_ocean_gerstner_newton_v2 (D15/BI1a)
// ===========================================================================

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterSurfaceState {
    Dry = 0,
    Liquid = 1,
    Frozen = 2,
    Unready = 3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterSampleOutcome {
    pub state: WaterSurfaceState,
    pub surface_y: f32,
    pub normal_y: f32,
}

fn classify_water_surface_sample(
    has_water_body: bool,
    cell_ready: bool,
    is_frozen: bool,
    wave_y: f32,
    normal_y: f32,
) -> WaterSampleOutcome {
    if !cell_ready {
        return WaterSampleOutcome {
            state: WaterSurfaceState::Unready,
            surface_y: 0.0,
            normal_y: 1.0,
        };
    }
    if !has_water_body {
        return WaterSampleOutcome {
            state: WaterSurfaceState::Dry,
            surface_y: 0.0,
            normal_y: 1.0,
        };
    }
    if is_frozen {
        return WaterSampleOutcome {
            state: WaterSurfaceState::Frozen,
            surface_y: 0.0,
            normal_y: 1.0,
        };
    }
    WaterSampleOutcome {
        state: WaterSurfaceState::Liquid,
        surface_y: wave_y,
        normal_y,
    }
}

/// `(kx, kz, amplitude, chop, angular speed, phase)`.
type GerstnerWaveF64 = (f64, f64, f64, f64, f64, f64);

/// M6 control only. IS7 damping radius that keeps the effective steepness at or below max(0.90, (1 + l_max) / 2). `None` is a cook
/// error: a sea of steepness 0.95 or more, or an input that is not a finite length.
fn is7_damp_radius(max_d_amp: f32, l_max: f32) -> Option<f32> {
    if !(0.0..0.95).contains(&l_max) || !(0.0..f32::INFINITY).contains(&max_d_amp) {
        return None;
    }
    let radius = (1.5 * max_d_amp / (0.90 - l_max).max(0.5 * (1.0 - l_max))).max(12.0);
    radius.is_finite().then_some(radius)
}

/// IS7 smoothstep wave damping at `dist_m` from the ice: the weight, its slope, and the effective steepness.
#[inline]
fn is7_smoothstep_damping(dist_m: f32, r_damp: f32, max_d_amp: f32, l_max: f32) -> (f32, f32, f32) {
    if dist_m <= 0.0 {
        return (0.0, 0.0, l_max);
    }
    if dist_m >= r_damp {
        return (1.0, 0.0, l_max);
    }
    let u = dist_m / r_damp;
    let w = u * u * (3.0 - 2.0 * u);
    let dw_dd = (6.0 * u * (1.0 - u)) / r_damp;
    let l_eff = l_max + max_d_amp * dw_dd;
    (w, dw_dd, l_eff)
}

/// Independent oracle for fixtures up to 10 h. Reduce the world phase
/// directly and use a different Taylor recurrence on [-pi, pi]. The 40-year
/// controls instead use independently computed high-precision goldens.
fn oracle_sc(a: f64) -> (f64, f64) {
    let x = a - DET_TAU_F64 * det_floor_f64(a / DET_TAU_F64 + 0.5);
    let mut s = x;
    let mut c = 1.;
    let (mut ds, mut dc) = (s, c);
    for i in 1..=15 {
        let j = 2. * i as f64;
        ds *= -x * x / (j * (j + 1.));
        dc *= -x * x / (j * (j - 1.));
        s += ds;
        c += dc;
    }
    (s, c)
}

/// No Jacobian, extrapolation or supplied predictor. Iterate the
/// contraction on offsets, then check its residual at the returned point.
fn solve_gerstner_f64_oracle(
    x: [f64; 2],
    t: f64,
    waves: &[GerstnerWaveF64; 8],
    weight: impl Fn([f64; 2]) -> f64,
) -> (f64, [f64; 2]) {
    let mut u = [0.; 2];
    for _ in 0..2048 {
        let q = [x[0] + u[0], x[1] + u[1]];
        let w = weight(q);
        let (mut next, mut h) = ([0., 0.], 0.);
        for &(kx, kz, a, chop, omega, phi) in waves {
            if a == 0. {
                continue;
            }
            let (sn, cs) = oracle_sc(kx * q[0] + kz * q[1] - omega * t + phi);
            let b = w * chop * a * cs / det_sqrt_f64(kx * kx + kz * kz);
            next[0] -= kx * b;
            next[1] -= kz * b;
            h += w * a * sn;
        }
        if (next[0] - u[0]).abs() + (next[1] - u[1]).abs() <= 3e-10 {
            return (h, q);
        }
        u = next;
    }
    panic!("reference contraction did not converge at {x:?}");
}

// D15 §2.1 budgets for f64 host evaluation and a linearized step.
// G8_HEIGHT applies before the final f32 store. The upload record is separate.
const G8_EVAL: f64 = 2e-8;
const G8_STEP: f64 = 6e-8;
const G8_HEIGHT: f64 = 2e-5;
const G8_REST: f64 = 1.25e-4;
const G8_FALLBACK: usize = 640;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BandPolicy {
    Cook,
    // Original benchmark. All eight bands sampled even beyond the visual cap.
    FullBandStress,
}

#[derive(Clone, Copy, Debug)]
struct SeaBounds {
    radius: f64,
    l: f64,  // Lipschitz constant of w d, strictly below one
    h: f64,  // Lipschitz constant of w h
    md: f64, // derivative Lipschitz constants on a planar collar
    mh: f64,
    direct_sq: f64,
}

fn largest_eigenvalue([a, b, d]: [f64; 3]) -> f64 {
    0.5 * (a + d + det_sqrt_f64((a - d) * (a - d) + 4.0 * b * b))
}

impl SeaBounds {
    fn check(waves: &[GerstnerWaveF64; 8], mode: BandPolicy) -> Option<Self> {
        let (mut d, mut a, mut l, mut h, mut md, mut mh, mut tail) = (0., 0., 0., 0., 0., 0., 0.);
        for (i, &(x, z, amp, chop, omega, phi)) in waves.iter().enumerate() {
            if ![x, z, amp, chop, omega, phi].iter().all(|x| x.is_finite()) || omega.abs() > 32.0 || phi.abs() > 8.0 {
                return None;
            }
            let k = det_sqrt_f64(x * x + z * z);
            if k > 8.0 || (amp != 0.0 && k < 1e-6) {
                return None;
            }
            let (ai, bi) = (amp.abs(), (amp * chop).abs());
            if i >= 4 {
                tail += ai;
            }
            d += bi;
            a += ai;
            l += bi * k;
            h += ai * k;
            md += bi * k * k;
            mh += ai * k * k;
        }
        if (mode == BandPolicy::Cook && tail > 0.04) || d > 4.0 || a > 2.0 || h > 4.0 || l + 1e-10 >= 0.95 {
            return None;
        }
        let radius = (1.5 * d / (0.90 - l).max(0.5 * (1.0 - l))).max(12.0);
        let (g, curv) = (1.5 / radius, 6.0 / (radius * radius));

        // D15 §2.1. Cauchy over the phases, then the bands. The tangential
        // and normal responses need not attain their maxima together.
        let (mut m, mut n, mut c) = ([0.; 3], [0.; 3], 0.);
        for &(x, z, amp, chop, _, _) in waves {
            if amp == 0.0 {
                continue;
            }
            let k2 = x * x + z * z;
            let scale = det_sqrt_f64(k2.max(curv));
            let b = (amp * chop).abs();
            for (j, p) in [x * x, x * z, z * z].into_iter().enumerate() {
                m[j] += b * scale * (p / k2);
                n[j] += b * p / scale;
            }
            c += b * curv / scale;
        }
        let dir = det_sqrt_f64(largest_eigenvalue(m) * largest_eigenvalue(n).max(c));
        let lw = dir.min(l + d * g) + 1e-10;
        if lw > 0.975 {
            return None;
        }
        let hw = h + a * g + 1e-10;
        let tol = (1.0 - lw) * G8_REST.min((G8_HEIGHT - G8_EVAL) / hw) - G8_EVAL;
        Some(Self {
            radius,
            l: lw,
            h: hw,
            md: md + 2.0 * l * g + d * curv + 1e-10,
            mh: mh + 2.0 * h * g + a * curv + 1e-10,
            direct_sq: tol * tol,
        })
    }
}

/// Static straight IS7 shore. Signed distance at the patch origin and
/// gradient in rest coordinates. No texture interpolation in this host test.
#[derive(Clone, Copy, Debug)]
struct Shore {
    distance: f64,
    normal: [f64; 2],
}

impl Shore {
    const OPEN: Self = Self { distance: 1024., normal: [0., 0.] };

    fn sample(self, q: [f64; 2], radius: f64) -> (f64, [f64; 2]) {
        let t = ((self.distance + dot(self.normal, q)) / radius).clamp(0., 1.);
        let dw = 6. * t * (1. - t) / radius;
        (t * t * (3. - 2. * t), self.normal.map(|v| v * dw))
    }
}

#[inline]
fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

#[path = "../water/phase.rs"]
mod phase;
use phase::tick_phase;

/// The bias has unit ULP and a low bit of zero. Its low two bits
/// after addition hold the nearest quadrant modulo four, even for
/// negative phases. Here |phase| < 2^18. No out-of-range integer cast.
#[inline]
fn g8_sin_cos(a: f64) -> (f64, f64) {
    const BIAS: f64 = 6_755_399_441_055_744.;
    let n = BIAS + a * std::f64::consts::FRAC_2_PI;
    let r = a - (n - BIAS) * std::f64::consts::FRAC_PI_2;
    let t = r * r;
    let s = r * (1. + t * (-1. / 6. + t * (1. / 120. + t * (-1. / 5040. + t * (1. / 362880. - t * (1. / 39916800.))))));
    let c = 1.
        + t * (-0.5
            + t * (1. / 24. + t * (-1. / 720. + t * (1. / 40320. + t * (-1. / 3628800. + t * (1. / 479001600.))))));
    // Quadrant bit 0 swaps the functions. Bit 1 negates the sine.
    // Their exclusive OR negates the cosine.
    let q = n.to_bits();
    let (s, c) = if q & 1 == 0 { (s, c) } else { (c, s) };
    (f64::from_bits(s.to_bits() ^ ((q & 2) << 62)), f64::from_bits(c.to_bits() ^ (((q ^ (q << 1)) & 2) << 62)))
}

/// Per-patch host coefficients. Precompute b e once, including the direction
/// normalization. Preserve both local coordinates and phase in f64.
struct G8Patch {
    sea: SeaBounds,
    kx: [f64; 8],
    kz: [f64; 8],
    // Two four-wide dot products and the material velocity per band.
    cosine: [[f64; 4]; 8],
    sine: [[f64; 4]; 8],
    velocity: [[f64; 2]; 8],
    vertical: [f64; 8],
    phase: [f64; 8],
}

#[derive(Default, Clone, Copy, Debug)]
struct G8Eval {
    d: [f64; 2],
    h: f64,
    j: [f64; 4],
    dh: [f64; 2],
    rate: [f64; 2],
    vertical: f64,
}

impl G8Patch {
    fn new(origin: [f64; 2], tick: u64, waves: &[GerstnerWaveF64; 8], mode: BandPolicy) -> Option<Self> {
        if tick > (1 << 37) || !origin.iter().all(|v| v.abs() <= 65536.) {
            return None;
        }
        let mut p = Self {
            sea: SeaBounds::check(waves, mode)?,
            kx: [0.; 8],
            kz: [0.; 8],
            cosine: [[0.; 4]; 8],
            sine: [[0.; 4]; 8],
            velocity: [[0.; 2]; 8],
            vertical: [0.; 8],
            phase: [0.; 8],
        };
        for (i, &(kx, kz, a, chop, omega, phi)) in waves.iter().enumerate() {
            if a == 0.0 {
                continue;
            }
            let b = a * chop / det_sqrt_f64(kx * kx + kz * kz);
            let phase = kx * origin[0] + kz * origin[1] + phi - tick_phase(omega, tick);
            p.phase[i] = phase - DET_TAU_F64 * det_floor_f64(phase / DET_TAU_F64 + 0.5);
            p.kx[i] = kx;
            p.kz[i] = kz;
            let (bx, bz) = (b * kx, b * kz);
            p.cosine[i] = [bx, bz, a * kx, a * kz];
            p.sine[i] = [-bx * kx, -bx * kz, -bz * kz, a];
            p.velocity[i] = [bx * omega, bz * omega];
            p.vertical[i] = -a * omega;
        }
        Some(p)
    }

    #[inline]
    fn eval(&self, q: [f64; 2], shore: Shore) -> G8Eval {
        let mut e = G8Eval::default();
        let mut sin = [0.; 8];
        let mut cos = [0.; 8];
        for i in 0..8 {
            let a = self.kx[i] * q[0] + self.kz[i] * q[1] + self.phase[i];
            (sin[i], cos[i]) = g8_sin_cos(a);
        }
        let (mut a, mut b) = ([0.; 4], [0.; 4]);
        for i in 0..8 {
            for j in 0..4 {
                a[j] += self.cosine[i][j] * cos[i];
                b[j] += self.sine[i][j] * sin[i];
            }
            for j in 0..2 {
                e.rate[j] += self.velocity[i][j] * sin[i];
            }
            e.vertical += self.vertical[i] * cos[i];
        }
        e.d = [a[0], a[1]];
        e.dh = [a[2], a[3]];
        e.j = [b[0], b[1], b[1], b[2]];
        e.h = b[3];
        let (w, g) = shore.sample(q, self.sea.radius);
        for i in 0..2 {
            for j in 0..2 {
                e.j[2 * i + j] = w * e.j[2 * i + j] + e.d[i] * g[j];
            }
            e.j[2 * i + i] += 1.;
            e.dh[i] = w * e.dh[i] + e.h * g[i];
            e.d[i] *= w;
            e.rate[i] *= w;
        }
        e.h *= w;
        e.vertical *= w;
        e
    }
}

impl G8Eval {
    /// Gradient in displaced x,z. The unit normal is proportional to
    /// (-grad.x, 1, -grad.z). Material velocity holds q fixed.
    fn slope_velocity(self) -> ([f64; 2], [f64; 3]) {
        let [a, b, c, d] = self.j;
        let det = a * d - b * c;
        let [x, z] = self.dh;
        ([(d * x - c * z) / det, (a * z - b * x) / det], [self.rate[0], self.vertical, self.rate[1]])
    }

    fn predictor(self) -> PontoonPredict20 {
        let [a, b, c, d] = self.j;
        PontoonPredict20 { jacobian: [a, (b + c) * 0.5, d].map(|x| x as f32), d_dt: self.rate.map(|x| x as f32) }
    }
}

/// Symmetrization is a preconditioner for the start only. The Newton
/// update, its certificate and the surface normal keep both off-diagonals.
#[inline]
fn predict_offset(dx: [f32; 2], state: PontoonState8, p: PontoonPredict20) -> [f64; 2] {
    let [a, b, d] = p.jacobian.map(f64::from);
    let [x, z] = [0, 1].map(|i| dx[i] as f64 - p.d_dt[i] as f64 * G8_DT);
    let det = a * d - b * b;
    let mut u = state.d_prev_xz.map(f64::from);
    if det > 0.05 {
        u[0] += (d * x - b * z) / det - dx[0] as f64;
        u[1] += (a * z - b * x) / det - dx[1] as f64;
    }
    if dot(u, u) <= 36. {
        u
    } else {
        [0.; 2]
    }
}

#[derive(Default, Debug, Clone, Copy)]
struct G8Work {
    waves: u64,
    fallback: u64,
    picard: u64,
}

#[inline]
fn step_bound(r: [f64; 2], j: [f64; 4], step: [f64; 2], sea: SeaBounds) -> (f64, f64) {
    let [a, b, c, d] = j;
    let [x, z] = step;
    let linear = (r[0] + a * x + b * z).abs() + (r[1] + c * x + d * z).abs();
    let half_sq = 0.5 * dot(step, step);
    let q_err = (linear + sea.md * half_sq + G8_STEP) / (1.0 - sea.l);
    (q_err, sea.h * q_err + sea.mh * half_sq + G8_STEP)
}

/// Solve for u = q - x. An initial guess never qualifies a height by
/// itself. Both arms share the same three fast trials and bounded recovery.
/// DIRECT samples the proposed position before returning any result.
#[inline]
fn solve_pontoon_newton_v2<const DIRECT: bool>(
    x: [f64; 2],
    dx: [f32; 2],
    state: &mut PontoonState8,
    predict: &mut PontoonPredict20,
    patch: &G8Patch,
    shore: Shore,
    work: &mut G8Work,
) -> Option<(f32, [f64; 2])> {
    if !(x[0].abs() <= 21000.
        && x[1].abs() <= 21000.
        && shore.distance.abs() <= 65536.
        && dot(shore.normal, shore.normal) <= 1.)
    {
        return None;
    }
    let sea = patch.sea;
    let mut u = predict_offset(dx, *state, *predict);
    let mut bound = 10.; // ||u|| <= 6, true offset <= 4
    for iter in 0..=3 + G8_FALLBACK {
        let q = [x[0] + u[0], x[1] + u[1]];
        let e = patch.eval(q, shore);
        work.waves += 8;
        let r = [u[0] + e.d[0], u[1] + e.d[1]];
        if dot(r, r) <= sea.direct_sq || (bound <= G8_REST && sea.h * bound + G8_EVAL <= G8_HEIGHT) {
            state.d_prev_xz = u.map(|v| canon_zero_f32(v as f32));
            *predict = e.predictor();
            return Some((e.h as f32, q));
        }
        if iter == 3 {
            work.fallback += 1;
        }
        // ||D(wd)|| < 1 guarantees a positive determinant. Do not assume symmetry.
        let [a, b, c, d] = e.j;
        let det = a * d - b * c;
        let s = [(b * r[1] - d * r[0]) / det, (c * r[0] - a * r[1]) / det];
        let next = [u[0] + s[0], u[1] + s[1]];
        let picard_bound = sea.l * bound + G8_EVAL;
        if dot(s, s) <= 0.25 * 0.25 {
            let (q_err, h_err) = step_bound(r, e.j, s, sea);
            if !DIRECT && q_err <= G8_REST && h_err <= G8_HEIGHT {
                state.d_prev_xz = next.map(|v| canon_zero_f32(v as f32));
                *predict = e.predictor();
                return Some(((e.h + dot(e.dh, s)) as f32, [x[0] + next[0], x[1] + next[1]]));
            }
            if iter >= 3 && q_err <= picard_bound {
                bound = q_err;
                u = next;
                continue;
            }
        }
        if iter < 3 && dot(next, next) <= 36. {
            u = next;
        } else {
            // Contract even on a poor proposal. After the three fast trials
            // each accepted bound is at most L * last_bound + evaluation error.
            work.picard += 1;
            u = e.d.map(|v| -v);
            if iter >= 3 {
                bound = picard_bound;
            }
        }
    }
    None // No state publication on invalid input or a failed certificate.
}

/// Stateless liquid sample on the pinned profile. Query velocity and the
/// displaced normal at the solved rest point. The station height benchmark
/// does not include this extra sample.
fn g8_surface(patch: &G8Patch, x: [f64; 2], shore: Shore) -> Option<(f64, [f64; 3], [f64; 3])> {
    let (_, q) = solve_pontoon_newton_v2::<true>(
        x,
        [0.; 2],
        &mut PontoonState8::default(),
        &mut PontoonPredict20::default(),
        patch,
        shore,
        &mut G8Work::default(),
    )?;
    let e = patch.eval(q, shore);
    let (slope, velocity) = e.slope_velocity();
    let length = det_sqrt_f64(1. + dot(slope, slope));
    Some((e.h, [-slope[0] / length, 1. / length, -slope[1] / length], velocity))
}

fn g8_surface_control() -> bool {
    // At rest (0,0) w=1/2, d=(0,.3), grad w=(.125,0). A symmetric
    // Jacobian would lose the x component of the physical slope.
    let mut waves = [(0., 0., 0., 0., 0., 0.); 8];
    waves[0] = (0., 1., 0.3, 1., 2., 0.);
    let patch = G8Patch::new([0.; 2], 0, &waves, BandPolicy::Cook).unwrap();
    let (h, n, v) = g8_surface(&patch, [0., 0.15], Shore { distance: 6., normal: [1., 0.] }).unwrap();
    h.abs() < 2e-5
        && (n[0] / n[1] - 0.005625).abs() < 2e-5
        && (n[2] / n[1] + 0.15).abs() < 2e-5
        && v[0].abs() < 2e-5
        && (v[1] + 0.30).abs() < 2e-5
        && v[2].abs() < 2e-5
}

/// Resolved waves in the layout of M6's `ResolvedWaves` (sapphire_look `water.rs`), here for 8 waves and with the
/// phase of the tick already relative to the patch origin, which spares M6 its f32 loss at 50 km.
#[derive(Clone, Copy, Default)]
struct M6Waves {
    /// Heading x and z, wave number in cycles for each metre, phase in cycles.
    travel: [[f32; 4]; 8],
    /// Amplitude, reach across, share of a fold, peak slope.
    shape: [[f32; 4]; 8],
}

impl M6Waves {
    fn new(ox: f64, oz: f64, t: f64, waves: &[GerstnerWaveF64; 8]) -> Self {
        let mut out = Self::default();
        for (i, &(kx, kz, amp, chop, omega, phi)) in waves.iter().enumerate() {
            let k = det_sqrt_f64(kx * kx + kz * kz);
            let cycles = (kx * ox + kz * oz - omega * t + phi) / DET_TAU_F64;
            let phase = cycles - det_floor_f64(cycles);
            out.travel[i] = [kx / k, kz / k, k / DET_TAU_F64, phase].map(|v| v as f32);
            out.shape[i] = [amp, chop * amp, chop * amp * k, amp * k].map(|v| v as f32);
        }
        out
    }

    fn sin_cos(&self, i: usize, rest: [f32; 2]) -> (f32, f32) {
        let t = &self.travel[i];
        let cycles = (t[0] * rest[0] + t[1] * rest[1]) * t[2] + t[3];
        det_sin_cos_f32(DET_TAU_F32 * (cycles - det_floor_f32(cycles)))
    }

    /// M6's `displacement`: x, height, z.
    fn displacement(&self, rest: [f32; 2], damp: f32, wave_evals: &mut u64) -> [f32; 3] {
        let mut moved = [0.0f32; 3];
        for i in 0..8 {
            *wave_evals += 1;
            let (sin, cos) = self.sin_cos(i, rest);
            moved[0] += self.travel[i][0] * self.shape[i][1] * damp * cos;
            moved[2] += self.travel[i][1] * self.shape[i][1] * damp * cos;
            moved[1] += self.shape[i][0] * damp * sin;
        }
        moved
    }

    /// M6's `gradient`, of which the solve uses the Jacobian (xx, xz, zz).
    fn jacobian(&self, rest: [f32; 2], damp: f32, wave_evals: &mut u64) -> [f32; 3] {
        let mut j = [1.0f32, 0.0, 1.0];
        for i in 0..8 {
            *wave_evals += 1;
            let [hx, hz, _, _] = self.travel[i];
            let fold = self.shape[i][2] * damp * self.sin_cos(i, rest).0;
            j = [j[0] - fold * hx * hx, j[1] - fold * hx * hz, j[2] - fold * hz * hz];
        }
        j
    }

    /// M6's `height`: 4 Newton steps from the ground point, each halved up to 4 times while it would miss by more.
    fn height(&self, ground: [f32; 2], damp: f32, wave_evals: &mut u64) -> f32 {
        const HEIGHT_STEPS: usize = 4;
        const HEIGHT_HALVINGS: usize = 4;
        const FOLD_FLOOR: f32 = 0.02;
        let miss_from = |rest: [f32; 2], evals: &mut u64| {
            let moved = self.displacement(rest, damp, evals);
            [rest[0] + moved[0] - ground[0], rest[1] + moved[2] - ground[1]]
        };
        let len2 = |v: [f32; 2]| v[0] * v[0] + v[1] * v[1];
        let mut rest = ground;
        let mut miss = miss_from(rest, wave_evals);
        for _ in 0..HEIGHT_STEPS {
            let [xx, xz, zz] = self.jacobian(rest, damp, wave_evals);
            let det = (xx * zz - xz * xz).max(FOLD_FLOOR);
            let mut step = [(zz * miss[0] - xz * miss[1]) / det, (xx * miss[1] - xz * miss[0]) / det];
            let mut next = [rest[0] - step[0], rest[1] - step[1]];
            let mut next_miss = miss_from(next, wave_evals);
            for _ in 0..HEIGHT_HALVINGS {
                if len2(next_miss) < len2(miss) {
                    break;
                }
                step = [step[0] * 0.5, step[1] * 0.5];
                next = [rest[0] - step[0], rest[1] - step[1]];
                next_miss = miss_from(next, wave_evals);
            }
            (rest, miss) = (next, next_miss);
        }
        self.displacement(rest, damp, wave_evals)[1]
    }
}

const GL8_NODES: [f32; 8] = [
    -0.960_289_86,
    -0.796_666_5,
    -0.525_532_4,
    -0.183_434_64,
    0.183_434_64,
    0.525_532_4,
    0.796_666_5,
    0.960_289_86,
];
const GL8_WEIGHTS: [f32; 8] = [
    0.101_228_54,
    0.222_381_03,
    0.313_706_64,
    0.362_683_78,
    0.362_683_78,
    0.313_706_64,
    0.222_381_03,
    0.101_228_54,
];

/// Eight waves whose steepness `sum(chop * amp * k)` is `l_target`, with their bounds and their largest displacement.
fn make_g8_waves(l_target: f64) -> ([GerstnerWaveF64; 8], SeaBounds, f32) {
    let mut waves: [GerstnerWaveF64; 8] = Default::default();
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x8008);
    let mut steepness = 0.0f64;
    for (i, w) in waves.iter_mut().enumerate() {
        let ang = rng.f32_range(0.0, DET_TAU_F32) as f64;
        let (sa, ca) = det_sin_cos_f64(ang);
        let k = 0.14 + (i as f64) * 0.18;
        let amp = 0.34 / (1.0 + (i as f64) * 0.65);
        *w = (k * ca, k * sa, amp, 1.0, det_sqrt_f64(9.81 * k), (i as f64) * 0.73);
        steepness += amp * k;
    }
    let mut max_d = 0.0f64;
    for w in &mut waves {
        w.3 = l_target / steepness;
        max_d += w.3 * w.2;
    }
    (waves, SeaBounds::check(&waves, BandPolicy::FullBandStress).unwrap(), max_d as f32)
}

const G8_CRAFT: usize = 64;
const G8_NODES: usize = G8_CRAFT * 8;
const G8_DT: f64 = 1.0 / 60.0;
const G8_HALF_HULL: f32 = 2.5;

/// 64 craft about 50 km from the world origin. `x`, `z` are positions at tick 0.
struct G8Scene {
    waves: [GerstnerWaveF64; 8],
    sea: SeaBounds,
    shore: Shore,
    mode: BandPolicy,
    origin: [f64; 2],
    now: u64,
    x: [f64; G8_CRAFT],
    z: [f64; G8_CRAFT],
    velocity: [[f64; 2]; G8_CRAFT],
    /// Heading of the keel.
    ahead: [[f64; 2]; G8_CRAFT],
}

impl G8Scene {
    fn new() -> (Self, [f32; G8_CRAFT]) {
        // A moderate swell: at 0.252 the longest wave has a chop of 0.42.
        let (waves, sea, max_d) = make_g8_waves(0.252);
        let r_damp = is7_damp_radius(max_d, 0.252).expect("the cook refuses a steeper sea");
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x8108);
        let mut s = Self {
            waves,
            sea,
            shore: Shore { distance: -17., normal: [0.6, 0.8] },
            mode: BandPolicy::FullBandStress,
            origin: [det_floor_f64(50_000.0 / 128.0) * 128.0, det_floor_f64(-49_920.0 / 128.0) * 128.0],
            now: 601,
            x: [0.0; G8_CRAFT],
            z: [0.0; G8_CRAFT],
            velocity: [[0.0; 2]; G8_CRAFT],
            ahead: [[0.0; 2]; G8_CRAFT],
        };
        let mut damp = [1.; G8_CRAFT];
        for c in 0..G8_CRAFT {
            let speed = [0.0f64, 5.0, 15.0, 30.0][c & 3];
            let (sd, cd) = det_sin_cos_f64((c as f64) * 0.37);
            s.x[c] = s.origin[0] + rng.f32_range(8.0, 96.0) as f64;
            s.z[c] = s.origin[1] + rng.f32_range(8.0, 96.0) as f64;
            s.velocity[c] = [speed * cd, speed * sd];
            s.ahead[c] = [cd, sd];
            let ice_dist = if (c % 8) == 0 { rng.f32_range(2.0, 14.0) } else { 40.0 };
            damp[c] = is7_smoothstep_damping(ice_dist, r_damp, max_d, 0.252).0;
        }
        (s, damp)
    }

    /// Centre of craft `c` at `tick`, 0 being now.
    fn centre(&self, c: usize, tick: i32) -> [f64; 2] {
        let t = tick as f64 * G8_DT;
        [self.x[c] + self.velocity[c][0] * t, self.z[c] + self.velocity[c][1] * t]
    }

    fn hull_step(&self, c: usize) -> [f32; 2] {
        self.velocity[c].map(|v| (v * G8_DT) as f32)
    }

    /// World position on the keel, `along` metres ahead of the centre, now.
    fn keel_point(&self, c: usize, along: f64) -> [f64; 2] {
        [self.x[c] + along * self.ahead[c][0], self.z[c] + along * self.ahead[c][1]]
    }

    fn oracle_height(&self, at: [f64; 2]) -> f64 {
        solve_gerstner_f64_oracle(at, self.now as f64 / 60.0, &self.waves, |q| {
            let d = self.shore.distance
                + self.shore.normal[0] * (q[0] - self.origin[0])
                + self.shore.normal[1] * (q[1] - self.origin[1]);
            let u = (d / self.sea.radius).clamp(0., 1.);
            3. * u * u - 2. * u * u * u
        })
        .0
    }
}

/// What a v2 tick keeps and gives.
#[derive(Clone)]
struct G8Nodes {
    states: Vec<PontoonState8>,
    predict: Vec<PontoonPredict20>,
    heights: Vec<f32>,
    heave: [f32; G8_CRAFT],
    pitch: [f32; G8_CRAFT],
}

impl G8Nodes {
    fn new() -> Self {
        Self {
            states: vec![PontoonState8::default(); G8_NODES],
            predict: vec![PontoonPredict20::default(); G8_NODES],
            heights: vec![0.0; G8_NODES],
            heave: [0.0; G8_CRAFT],
            pitch: [0.0; G8_CRAFT],
        }
    }

    fn bytes(&self) -> usize {
        size_of_val(&self.states[..])
            + size_of_val(&self.predict[..])
            + size_of_val(&self.heights[..])
            + size_of::<Self>()
    }
}

/// Both arms start with the same eight nodes per keel and calculate
/// the same quantities, including the first moment in square metres.
fn g8_tick<const DIRECT: bool>(s: &G8Scene, tick: i32, n: &mut G8Nodes) -> G8Work {
    let patch = G8Patch::new(s.origin, s.now.checked_add_signed(tick as i64).unwrap(), &s.waves, s.mode).unwrap();
    let mut work = G8Work::default();
    for c in 0..G8_CRAFT {
        let centre = s.centre(c, tick);
        let mut heave = 0.;
        let mut pitch = 0.;
        for k in 0..8 {
            let i = c * 8 + k;
            let along = GL8_NODES[k] * G8_HALF_HULL;
            let x = [0, 1].map(|a| centre[a] + along as f64 * s.ahead[c][a] - s.origin[a]);
            let (h, _) = solve_pontoon_newton_v2::<DIRECT>(
                x,
                s.hull_step(c),
                &mut n.states[i],
                &mut n.predict[i],
                &patch,
                s.shore,
                &mut work,
            )
            .expect("admitted G8 profile");
            n.heights[i] = h;
            let w = GL8_WEIGHTS[k] * 0.5;
            heave += w * h;
            pitch += w * h * along;
        }
        (n.heave[c], n.pitch[c]) = (heave, pitch);
    }
    work
}

/// Where M6 samples a hull: its middle, bow, stern, port and starboard, as (ahead, abeam).
const M6_HULL_POINTS: [[f64; 2]; 5] = [[0.0, 0.0], [2.5, 0.0], [-2.5, 0.0], [0.0, 2.5], [0.0, -2.5]];

fn m6_hull_point(s: &G8Scene, c: usize, p: [f64; 2]) -> [f64; 2] {
    let [ax, az] = s.ahead[c];
    [s.x[c] + ax * p[0] - az * p[1], s.z[c] + az * p[0] + ax * p[1]]
}

/// M6's floaters for this tick: the mean of the five heights and the slope along the keel. Returns wave evaluations.
fn g8_tick_m6(
    s: &G8Scene,
    damp: &[f32; G8_CRAFT],
    heights: &mut [[f32; 5]],
    heave: &mut [f32],
    pitch: &mut [f32],
) -> u64 {
    let waves = M6Waves::new(s.origin[0], s.origin[1], s.now as f64 / 60.0, &s.waves);
    let mut evals = 0u64;
    for c in 0..G8_CRAFT {
        for (h, &p) in heights[c].iter_mut().zip(&M6_HULL_POINTS) {
            let at = m6_hull_point(s, c, p);
            *h = waves.height([0, 1].map(|a| (at[a] - s.origin[a]) as f32), damp[c], &mut evals);
        }
        let [middle, bow, stern, port, starboard] = heights[c];
        heave[c] = (middle + bow + stern + port + starboard) / 5.0;
        pitch[c] = (bow - stern) / (2.0 * G8_HALF_HULL);
    }
    evals
}

/// Every output of a v2 tick, the state for the next one included.
fn hash_g8(n: &G8Nodes) -> u64 {
    let states = n.states.iter().flat_map(|s| s.d_prev_xz);
    let predict = n.predict.iter().flat_map(|p| p.jacobian.into_iter().chain(p.d_dt));
    let outputs = n.heights.iter().chain(&n.heave).chain(&n.pitch).copied();
    states.chain(predict).chain(outputs).fold(FNV_OFFSET, fnv_mix_f32)
}

/// A legal near-folding wave. Every keel runs along z, near the same
/// phase of the x wave. All 512 cold points need recovery.
fn g8_recovery_scene() -> G8Scene {
    let mut waves = [(0., 0., 0., 0., 0., 0.); 8];
    waves[0] = (3., 0., 0.3, 1., 0., 2.);
    G8Scene {
        waves,
        sea: SeaBounds::check(&waves, BandPolicy::Cook).unwrap(),
        origin: [0.; 2],
        shore: Shore::OPEN,
        mode: BandPolicy::Cook,
        now: 601,
        x: std::array::from_fn(|i| (i as f64 - 32.) / 12500.),
        z: std::array::from_fn(|i| i as f64 * 8.),
        velocity: [[0.; 2]; G8_CRAFT],
        ahead: [[0., 1.]; G8_CRAFT],
    }
}

/// Bench copies reset the previous tick on both sides, including cold onsets.
fn g8_arm<const DIRECT: bool>(hash: bool, s: &G8Scene, seed: &G8Nodes, n: &mut G8Nodes, w: &mut G8Work) -> u64 {
    if hash {
        return hash_g8(n);
    }
    n.states.copy_from_slice(&seed.states);
    n.predict.copy_from_slice(&seed.predict);
    *w = g8_tick::<DIRECT>(black_box(s), 0, n);
    w.waves ^ n.heave[0].to_bits() as u64
}

fn run_g8_kernel() -> KernelResult {
    const REFERENCE_POINTS: usize = 64;
    let (scene, damp) = G8Scene::new();
    let mut seed = G8Nodes::new();
    let (mut direct, mut fast) = (seed.clone(), seed.clone());
    let (mut wd, mut wf) = (G8Work::default(), G8Work::default());
    let cold = paired_bench_hashed(
        9,
        3,
        |hash| g8_arm::<true>(hash, &scene, &seed, &mut direct, &mut wd),
        |hash| g8_arm::<false>(hash, &scene, &seed, &mut fast, &mut wf),
    );
    let cold_work = (wd.waves, wf.waves);
    let cold_heights = (direct.heights.clone(), fast.heights.clone());

    let adverse = g8_recovery_scene();
    let recovery = paired_bench_hashed(
        9,
        3,
        |hash| g8_arm::<true>(hash, &adverse, &seed, &mut direct, &mut wd),
        |hash| g8_arm::<false>(hash, &adverse, &seed, &mut fast, &mut wf),
    );
    let recovery_work = (wd.waves, wf.waves);
    let all_recovered = wd.fallback == G8_NODES as u64 && wf.fallback == G8_NODES as u64;
    let mut recovery_mm = 0.0f64;
    for i in 0..G8_NODES {
        let want = adverse.oracle_height(adverse.keel_point(i / 8, (GL8_NODES[i % 8] * G8_HALF_HULL) as f64));
        for v in [direct.heights[i], fast.heights[i]] {
            recovery_mm = recovery_mm.max((v as f64 - want).abs() * 1e3);
        }
    }

    for tick in -60..0 {
        g8_tick::<false>(&scene, tick, &mut seed);
    }
    let warm = paired_bench_hashed(
        9,
        3,
        |hash| g8_arm::<true>(hash, &scene, &seed, &mut direct, &mut wd),
        |hash| g8_arm::<false>(hash, &scene, &seed, &mut fast, &mut wf),
    );

    // Historical M6 comparison, five different points per hull and a constant
    // damping weight per craft. Never count it as the matched 512-node arm.
    let mut m6_heights = vec![[0.0f32; 5]; G8_CRAFT];
    let (mut m6_heave, mut m6_pitch) = ([0.0f32; G8_CRAFT], [0.0f32; G8_CRAFT]);
    let m6_work = g8_tick_m6(&scene, &damp, &mut m6_heights, &mut m6_heave, &mut m6_pitch);
    let (mut err_mm, mut cold_mm, mut m6_mm) = (0.0f64, 0.0f64, 0.0f64);
    let (mut heave_err, mut moment) = (0.0f64, 0.0f64);
    for c in 0..G8_CRAFT {
        for k in 0..8 {
            let i = c * 8 + k;
            let want = scene.oracle_height(scene.keel_point(c, (GL8_NODES[k] * G8_HALF_HULL) as f64));
            for v in [direct.heights[i], fast.heights[i]] {
                err_mm = err_mm.max((v as f64 - want).abs() * 1e3);
            }
            for v in [cold_heights.0[i], cold_heights.1[i]] {
                cold_mm = cold_mm.max((v as f64 - want).abs() * 1e3);
            }
        }
        for (h, &p) in m6_heights[c].iter().zip(&M6_HULL_POINTS) {
            let at = m6_hull_point(&scene, c, p);
            let want = solve_gerstner_f64_oracle(at, scene.now as f64 / 60.0, &scene.waves, |_| damp[c] as f64).0;
            m6_mm = m6_mm.max((*h as f64 - want).abs() * 1e3);
        }
        let (mut heave, mut pitch) = (0., 0.);
        for k in 0..REFERENCE_POINTS {
            let along = G8_HALF_HULL as f64 * (2. * (k as f64 + 0.5) / REFERENCE_POINTS as f64 - 1.);
            let h = scene.oracle_height(scene.keel_point(c, along));
            heave += h / REFERENCE_POINTS as f64;
            pitch += h * along / REFERENCE_POINTS as f64;
        }
        for n in [&fast, &direct] {
            heave_err = heave_err.max((n.heave[c] as f64 - heave).abs());
            moment = moment.max((n.pitch[c] as f64 - pitch).abs());
        }
    }
    let states = [(false, true, false), (true, true, false), (true, true, true), (true, false, false)]
        .map(|(water, ready, frozen)| classify_water_surface_sample(water, ready, frozen, 0.0, 1.0).state);
    let state4_ok = states
        == [WaterSurfaceState::Dry, WaterSurfaceState::Liquid, WaterSurfaceState::Frozen, WaterSurfaceState::Unready];
    let invariant_ok = g8_surface_control()
        && all_recovered
        && recovery_mm <= 0.10
        && err_mm <= 0.10
        && cold_mm <= 0.10
        && m6_mm <= 0.10
        && m6_work == 42624
        && heave_err < 0.01
        && moment < 0.01
        && state4_ok
        && scene.sea.l <= 0.975;

    let dig = [warm.v2_digest, cold.base_digest, cold.v2_digest, recovery.base_digest, recovery.v2_digest]
        .into_iter()
        .fold(warm.base_digest, fnv_mix_u64);
    let dig = states.iter().fold(dig, |h, &s| fnv_mix_u32(h, s as u32));
    // Named data and one evaluation's scratch arrays. Reserve the same
    // payload on each side. This is not compiler stack or allocator telemetry.
    let scratch = size_of::<G8Eval>() + size_of::<[[f64; 8]; 2]>() + size_of::<[[f64; 4]; 2]>();
    let bytes = (size_of::<G8Scene>() + size_of::<G8Patch>() + size_of::<G8Work>() + fast.bytes() + scratch) as u64;

    KernelResult {
        id: "G8",
        name: "bi1_ocean_gerstner_newton_v2",
        subsystem: "D15/BI1a",
        baseline_us: warm.base_us,
        v2_us: warm.v2_us,
        cpu_reduction_pct: pct_reduction(warm.base_us, warm.v2_us),
        baseline_work: wd.waves,
        v2_work: wf.waves,
        work_reduction_pct: pct_reduction_u64(wd.waves, wf.waves),
        baseline_bytes: bytes,
        v2_bytes: bytes,
        mem_reduction_pct: 0.0,
        digest: dig,
        invariant_ok,
        notes: format!(
            "512 nodes, same seed, 8-band stress + straight IS7, L={:.5}, states4={state4_ok}; \
             warm max_err_mm={err_mm:.5}, cold {cold_mm:.5}, cold waves {}->{}, cold us {:.2}->{:.2}; \
             512 forced recoveries {recovery_mm:.5} mm, waves {}->{}, us {:.2}->{:.2}; \
             warm recovery {}->{}, Picard steps {}->{}; 8 vs 64 points: heave {heave_err:.6} m, \
             moment {moment:.6} m²; separate 320-point constant-damping M6 {m6_work} waves, {m6_mm:.5} mm",
            scene.sea.l, cold_work.0, cold_work.1, cold.base_us, cold.v2_us,
            recovery_work.0, recovery_work.1, recovery.base_us, recovery.v2_us,
            wd.fallback, wf.fallback, wd.picard, wf.picard
        ),
    }
}

// ===========================================================================
// G9: bi5_bi6_froxel_wind_shelter_v2 (D15/BI5-6)
// ===========================================================================

const FOG_W: usize = 64;
const FOG_H: usize = 36;
const FOG_SLICES: usize = 32;
const FOG_EDGES: usize = 33; // 64*36*33*8 = 608,256 B = 594.0 KiB
// M6's own grid (`sapphire_render::froxels::GRID`): two RGBA16F textures, 4,718,592 B each. The f32 volume of the
// baseline has the same bytes in all.
const DENSE_FOG_W: usize = 128;
const DENSE_FOG_H: usize = 72;
const DENSE_FOG_SLICES: usize = 64; // 128*72*64*16 = 9,437,184 B = 9.00 MiB

#[inline]
fn froxel_partial_ratio_tau(tau: f32, u: f32) -> f32 {
    if u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    if tau <= 1e-4 {
        // Stable Taylor limit of (1 - exp(-u*tau)) / (1 - exp(-tau)) -> u
        return u * (1.0 + 0.5 * tau * (1.0 - u));
    }
    let num = 1.0 - det_exp_f32(-u * tau);
    let den = 1.0 - det_exp_f32(-tau);
    if den <= 1e-12 {
        u
    } else {
        num / den
    }
}

/// Exact 2-edge integration with -0.0 canonicalization & -1.0 sentinel rejection.
#[inline]
fn froxel_eval_2edge_tap(lo: [u16; 4], hi: [u16; 4], u: f32) -> Option<[f32; 3]> {
    let tau_raw = f16_bits_to_f32(hi[3]);
    let tau = tau_raw + 0.0; // Canonicalize -0.0 -> +0.0!
    if !tau.is_finite() || tau < 0.0 || tau > 496.0 {
        // Rejects -1.0 invalid sentinel & NaN/Inf/OOB!
        return None;
    }
    let r = froxel_partial_ratio_tau(tau, u);
    let one_m_r = 1.0 - r;
    let c0 = [
        f16_bits_to_f32(lo[0]),
        f16_bits_to_f32(lo[1]),
        f16_bits_to_f32(lo[2]),
    ];
    let c1 = [
        f16_bits_to_f32(hi[0]),
        f16_bits_to_f32(hi[1]),
        f16_bits_to_f32(hi[2]),
    ];
    Some([
        one_m_r * c0[0] + r * c1[0],
        one_m_r * c0[1] + r * c1[1],
        one_m_r * c0[2] + r * c1[2],
    ])
}

/// BUG-M6-02 Fix: Compare sea_plane depth against character depth before choosing share.
#[inline]
fn resolve_fog_receiver_share_v2(
    d_bed: f32,
    d_inland_rest: Option<f32>,
    d_sea: Option<f32>,
    d_char: Option<f32>,
    char_share: f32,
) -> (f32, f32) {
    let mut d_front = d_bed;
    if let Some(dr) = d_inland_rest {
        if dr < d_front {
            d_front = dr;
        }
    }
    if let Some(ds) = d_sea {
        if ds < d_front {
            d_front = ds;
        }
    }
    let share = if let Some(dc) = d_char {
        if dc <= d_front {
            d_front = dc;
            char_share
        } else {
            1.0
        }
    } else {
        1.0
    };
    (d_front, share)
}

/// Work is froxels written.
fn froxel_dense_baseline(vol: &mut [[f32; 4]], lamp_mask: &[u8]) -> u64 {
    let mut ops = 0u64;
    let stride_col = DENSE_FOG_SLICES;
    for y in 0..DENSE_FOG_H {
        for x in 0..DENSE_FOG_W {
            let mt_idx = ((y >> 3) * 16 + (x >> 3)).min(lamp_mask.len() - 1);
            let lit = (lamp_mask[mt_idx] as f32) * 0.25;
            let tau = if lamp_mask[mt_idx] != 0 { 0.015f32 } else { 0.0f32 };
            let base = (y * DENSE_FOG_W + x) * stride_col;
            let mut dc0 = 0.0f32;
            let mut dc1 = 0.0f32;
            let mut dc2 = 0.0f32;
            let mut trans = 1.0f32;
            for z in 0..DENSE_FOG_SLICES {
                ops += 1;
                let op = 1.0 - det_exp_f32(-tau);
                let src = lit * (1.0 / ((z as f32) * 0.1 + 1.0));
                dc0 += trans * op * src;
                dc1 += trans * op * (src * 0.8);
                dc2 += trans * op * (src * 0.6);
                trans *= 1.0 - op;
                vol[base + z] = [dc0, dc1, dc2, tau];
            }
        }
    }
    ops
}

/// Work is froxel edges written, the cleared columns and the copied tail of a short column included.
fn froxel_sparse_active_v2(
    active_mask: &FroxelActiveMask24,
    prev_active_mask: &mut FroxelActiveMask24,
    lamp_mask: &[u8],
    vol_f16: &mut [[u16; 4]],
    prev_z_max: &[u8],
) -> u64 {
    let mut ops = 0u64;
    // Clear deactivated macro-tiles cleanly to [0, 0, 0, 0] (transmittance = 1.0)
    for w_idx in 0..3usize {
        let mut deact = prev_active_mask.words[w_idx] & !active_mask.words[w_idx];
        while deact != 0 {
            let b = deact.trailing_zeros() as usize;
            deact &= deact - 1;
            let mt = (w_idx << 6) + b;
            if mt >= 144 {
                break;
            }
            let mx = mt & 15;
            let my = mt >> 4;
            let x0 = mx << 2;
            let y0 = my << 2;
            for dy in 0..4usize {
                let y = y0 + dy;
                if y >= FOG_H {
                    continue;
                }
                for dx in 0..4usize {
                    let x = x0 + dx;
                    let col_idx = y * FOG_W + x;
                    let base = col_idx * FOG_EDGES;
                    vol_f16[base..base + FOG_EDGES].fill([0, 0, 0, 0]);
                    ops += FOG_EDGES as u64;
                }
            }
        }
    }

    let mut src_decay = [0.0f32; FOG_SLICES];
    for z in 0..FOG_SLICES {
        src_decay[z] = 1.0 / ((z as f32) * 0.2 + 1.05);
    }
    let tau = 0.03f32; // matched 2 x 0.015 dense subslice optical depth
    let tau_f16 = f32_to_f16_bits(tau);
    let op = 1.0 - det_exp_f32(-tau);

    // 144 macro-tiles (16 x 9), each covering 4 x 4 columns in 64x36 grid
    for w_idx in 0..3usize {
        let mut word = active_mask.words[w_idx];
        while word != 0 {
            let b = word.trailing_zeros() as usize;
            word &= word - 1;
            let mt = (w_idx << 6) + b;
            if mt >= 144 {
                break;
            }
            let lit = (lamp_mask[mt] as f32) * 0.25;
            let mx = mt & 15;
            let my = mt >> 4;
            let x0 = mx << 2;
            let y0 = my << 2;
            for dy in 0..4usize {
                let y = y0 + dy;
                if y >= FOG_H {
                    continue;
                }
                for dx in 0..4usize {
                    let x = x0 + dx;
                    let col_idx = y * FOG_W + x;
                    let z_lim = (prev_z_max[col_idx] as usize).min(FOG_SLICES);
                    let base = col_idx * FOG_EDGES;
                    vol_f16[base] = [0, 0, 0, 0]; // edge 0
                    ops += FOG_EDGES as u64;
                    let mut dc0 = 0.0f32;
                    let mut dc1 = 0.0f32;
                    let mut dc2 = 0.0f32;
                    let mut trans = 1.0f32;
                    let mut last_z = 0usize;
                    for z in 0..z_lim {
                        let src = lit * src_decay[z];
                        dc0 += trans * op * src;
                        dc1 += trans * op * (src * 0.8);
                        dc2 += trans * op * (src * 0.6);
                        trans *= 1.0 - op;
                        vol_f16[base + z + 1] = [
                            f32_to_f16_bits(dc0),
                            f32_to_f16_bits(dc1),
                            f32_to_f16_bits(dc2),
                            tau_f16,
                        ];
                        last_z = z + 1;
                    }
                    // Tail replication for short columns
                    let term = vol_f16[base + last_z];
                    for z in (last_z + 1)..FOG_EDGES {
                        vol_f16[base + z] = [term[0], term[1], term[2], 0];
                    }
                }
            }
        }
    }
    *prev_active_mask = *active_mask;
    ops
}

// --- BI6: 128 B Super-Tile Shelter + SimWindProfile32 + W6 3x3 Signed i16 Ring ---

#[inline]
fn shelter_super_idx(cx: usize, cy: usize, cz: usize) -> usize {
    // 64x16x64 -> 8x8x8 = 512 super-tiles (8x2x8 cells per super-tile)
    ((cy >> 1) << 6) | ((cz >> 3) << 3) | (cx >> 3)
}

#[inline]
fn shelter_cell_idx(cx: usize, cy: usize, cz: usize) -> usize {
    (cy << 12) | (cz << 6) | cx
}

#[inline]
fn shelter_super_get(mask: &ShelterSuperMask128, st_idx: usize) -> u8 {
    let b = st_idx << 1;
    ((mask.words[b >> 6] >> (b & 63)) & 3) as u8
}

#[inline]
fn shelter_super_set(mask: &mut ShelterSuperMask128, st_idx: usize, val: u8) {
    let b = st_idx << 1;
    let w = b >> 6;
    let s = b & 63;
    mask.words[w] = (mask.words[w] & !(3u64 << s)) | (((val as u64) & 3) << s);
}

#[inline]
fn shelter_plane_get(plane: &[u64], cell_idx: usize) -> u8 {
    let b = cell_idx << 1;
    ((plane[b >> 6] >> (b & 63)) & 3) as u8
}

#[inline]
fn shelter_plane_set(plane: &mut [u64], cell_idx: usize, val: u8) {
    let b = cell_idx << 1;
    let w = b >> 6;
    let s = b & 63;
    plane[w] = (plane[w] & !(3u64 << s)) | (((val as u64) & 3) << s);
}

#[inline]
fn obb_contains(obb: &Wl12Obb32, p: [f32; 3]) -> bool {
    p[0] >= obb.min_xyz[0]
        && p[0] <= obb.max_xyz[0]
        && p[1] >= obb.min_xyz[1]
        && p[1] <= obb.max_xyz[1]
        && p[2] >= obb.min_xyz[2]
        && p[2] <= obb.max_xyz[2]
}

/// The exact answer: in a room and in no void. A position that is not finite is in no box, so it is unsheltered.
fn sheltered_by_boxes(p: [f32; 3], obbs: &[Wl12Obb32], ops: &mut u64) -> bool {
    let mut inside = false;
    let mut voided = false;
    for obb in obbs {
        *ops += 1;
        if obb_contains(obb, p) {
            if obb.is_void != 0 {
                voided = true;
            } else {
                inside = true;
            }
        }
    }
    inside && !voided
}

/// Work is boxes tested.
fn query_shelter_dense_obbs(probes: &[[f32; 3]], obbs: &[Wl12Obb32], out: &mut [bool]) -> u64 {
    let mut ops = 0u64;
    for (o, &p) in out.iter_mut().zip(probes) {
        *o = sheltered_by_boxes(p, obbs, &mut ops);
    }
    ops
}

/// The block covers [0, 64) x [0, 16) x [0, 64) m. Work is summary and cell lookups, and boxes tested.
fn query_shelter_super_v2(
    probes: &[[f32; 3]],
    super_mask: &ShelterSuperMask128,
    plane: &[u64],
    obbs: &[Wl12Obb32],
    out: &mut [bool],
) -> u64 {
    let mut ops = 0u64;
    for (pi, &p) in probes.iter().enumerate() {
        ops += 1;
        // Another block owns a position outside this one, and its cells say nothing about it. NaN fails the test too.
        if !((0.0..64.0).contains(&p[0]) && (0.0..16.0).contains(&p[1]) && (0.0..64.0).contains(&p[2])) {
            out[pi] = sheltered_by_boxes(p, obbs, &mut ops);
            continue;
        }
        let (cx, cy, cz) = (p[0] as usize, p[1] as usize, p[2] as usize);
        let st = shelter_super_idx(cx, cy, cz);
        let st_cat = shelter_super_get(super_mask, st);
        if st_cat == 0 {
            out[pi] = false;
            continue;
        }
        if st_cat == 1 {
            out[pi] = true;
            continue;
        }
        ops += 1;
        let cell_cat = shelter_plane_get(plane, shelter_cell_idx(cx, cy, cz));
        if cell_cat <= 1 {
            out[pi] = cell_cat == 1;
            continue;
        }
        // Only MixedDoorway cells invoke OBB fallback
        out[pi] = sheltered_by_boxes(p, obbs, &mut ops);
    }
    ops
}

#[derive(Clone, Copy)]
struct WindVol64 {
    center: [f64; 3],
    radius: f32,
    reach: f32,
    zone_id: u32,
}

#[inline]
fn wind_vol_score_f64_probe(probe: [f64; 3], vol: &WindVol64) -> f32 {
    // Subtract probe in f64 BEFORE narrowing to f32 (exact D15 L170 contract)
    let dx = (vol.center[0] - probe[0]) as f32;
    let dy = (vol.center[1] - probe[1]) as f32;
    let dz = (vol.center[2] - probe[2]) as f32;
    let dist = det_sqrt_f32(dx * dx + dy * dy + dz * dz);
    let r = vol.radius.max(1e-4);
    vol.reach / (1.0 + dist / r)
}

fn select_top4_wind_volumes(probe: [f64; 3], vols: &[WindVol64]) -> [(u32, f32); 4] {
    let mut best = [(u32::MAX, -1.0f32); 4];
    for v in vols {
        let sc = wind_vol_score_f64_probe(probe, v);
        if !sc.is_finite() || sc <= 0.0 {
            continue;
        }
        // Strict insertion: higher score wins; ties preserve ascending zone_id
        for slot in 0..4 {
            let cur = best[slot];
            let wins = sc > cur.1 || (sc == cur.1 && v.zone_id < cur.0);
            if wins {
                let mut k = 3;
                while k > slot {
                    best[k] = best[k - 1];
                    k -= 1;
                }
                best[slot] = (v.zone_id, sc);
                break;
            }
        }
    }
    best
}

const W6_OPEN_SKY_U16: u16 = 0x8000;

#[inline]
fn w6_slot_index(cx: i32, cz: i32) -> usize {
    let rx = cx.rem_euclid(3) as usize;
    let rz = cz.rem_euclid(3) as usize;
    rz * 3 + rx
}

/// How far above a point a roof still shelters it, so that a sky island does not keep the ground dry.
const W6_REACH_M: f32 = 128.0;

#[inline]
fn w6_decode_ceiling_m(raw_u16: u16, slab_origin_y: f32, query_y: f32) -> Option<f32> {
    if raw_u16 == W6_OPEN_SKY_U16 {
        return None;
    }
    let ceil_y = slab_origin_y + ((raw_u16 as i16) as f32) * (1.0 / 16.0);
    // Written so that a NaN query finds no roof
    (ceil_y >= query_y && ceil_y - query_y <= W6_REACH_M).then_some(ceil_y)
}

/// `(x0, z0, x1, z1, roof_y)`.
type W6Roof = (f32, f32, f32, f32, f32);

fn w6_roofs_over(roofs: &[W6Roof], x: f32, z: f32) -> impl Iterator<Item = f32> + '_ {
    roofs.iter().filter(move |r| x >= r.0 && x <= r.2 && z >= r.1 && z <= r.3).map(|r| r.4)
}

/// Cooks one 32 m cell at 1 m a texel. `floor_y` is the lowest walkable surface of this slab in each column, or
/// `slab_y` where there is none. A texel keeps the highest roof within 128 m above its floor, rounded up as M6 does. A
/// column with a roof above that also sets its bit in `tall`, which only the CPU reads.
fn w6_fill_tile_from_roofs(
    cell_x: i32,
    cell_z: i32,
    slab_y: f32,
    floor_y: &[f32],
    roofs: &[W6Roof],
    tile_buf: &mut [u16],
    tall: &mut [u64; 16],
) {
    let base_x = (cell_x * 32) as f32;
    let base_z = (cell_z * 32) as f32;
    tall.fill(0);
    for j in 0..32usize {
        for i in 0..32usize {
            // 128 x (32^2/128) = 128x8 tile mapping k = j*32 + i
            let k = j * 32 + i;
            let floor = floor_y[k];
            let mut ceiling = f32::NEG_INFINITY;
            for ry in w6_roofs_over(roofs, base_x + i as f32 + 0.5, base_z + j as f32 + 0.5) {
                if ry > floor + W6_REACH_M {
                    tall[k >> 6] |= 1u64 << (k & 63);
                } else if ry > floor {
                    ceiling = ceiling.max(ry);
                }
            }
            tile_buf[k] = if ceiling.is_finite() {
                (-det_floor_i32(-((ceiling - slab_y) * 16.0))).clamp(-32767, 32767) as i16 as u16
            } else {
                W6_OPEN_SKY_U16
            };
        }
    }
}

/// The live exposure query: the lowest roof within reach over the point, from the roofs themselves.
fn w6_live_ceiling_m(roofs: &[W6Roof], at: [f32; 3]) -> Option<f32> {
    w6_roofs_over(roofs, at[0], at[2]).filter(|&ry| ry >= at[1] && ry - at[1] <= W6_REACH_M).reduce(f32::min)
}

/// The 3 x 3 ring of cells round the camera, addressed modulo 3.
#[derive(Clone, PartialEq, Debug)]
struct W6Ring {
    header: W6RingHeader48,
    /// Cell that each slot holds, `None` before the first move.
    held: [Option<[i32; 2]>; 9],
    tiles: [[u16; 1024]; 9],
    tall: [[u64; 16]; 9],
}

impl W6Ring {
    fn new() -> Self {
        Self {
            header: W6RingHeader48::default(),
            held: [None; 9],
            tiles: [[W6_OPEN_SKY_U16; 1024]; 9],
            tall: [[0; 16]; 9],
        }
    }

    /// Centres the ring on `cell` and cooks only the slots that hold another cell. `floor_at` gives the floor of a
    /// column, `slab_of` the slab origin of a cell. Returns the number of tiles cooked.
    fn move_to(
        &mut self,
        cell: [i32; 2],
        roofs: &[W6Roof],
        floor_at: impl Fn(f32, f32) -> f32,
        slab_of: impl Fn([i32; 2]) -> f32,
    ) -> usize {
        let mut cooked = 0;
        for cz in cell[1] - 1..=cell[1] + 1 {
            for cx in cell[0] - 1..=cell[0] + 1 {
                let s = w6_slot_index(cx, cz);
                if self.held[s] == Some([cx, cz]) {
                    continue;
                }
                let floor: [f32; 1024] = std::array::from_fn(|k| {
                    floor_at((cx * 32) as f32 + (k & 31) as f32 + 0.5, (cz * 32) as f32 + (k >> 5) as f32 + 0.5)
                });
                let slab = slab_of([cx, cz]);
                w6_fill_tile_from_roofs(cx, cz, slab, &floor, roofs, &mut self.tiles[s], &mut self.tall[s]);
                (self.held[s], self.header.slab_origin_y[s]) = (Some([cx, cz]), slab);
                cooked += 1;
            }
        }
        self.header.origin_cell_xz = cell;
        self.header.rev = self.header.rev.wrapping_add(u32::from(cooked > 0));
        cooked
    }

    /// What the CPU answers at a point: the stored ceiling where it is over the point, else the live query in a tall
    /// column or outside the ring, else open sky. The GPU has no tall bit: above the stored ceiling it sees open sky.
    fn ceiling_m(&self, at: [f32; 3], roofs: &[W6Roof]) -> Option<f32> {
        if !at.iter().all(|v| v.is_finite()) {
            return None;
        }
        let (x, z) = (det_floor_i32(at[0]), det_floor_i32(at[2]));
        let cell = [x.div_euclid(32), z.div_euclid(32)];
        let s = w6_slot_index(cell[0], cell[1]);
        if self.held[s] != Some(cell) {
            return w6_live_ceiling_m(roofs, at);
        }
        let k = (z.rem_euclid(32) * 32 + x.rem_euclid(32)) as usize;
        w6_decode_ceiling_m(self.tiles[s][k], self.header.slab_origin_y[s], at[1]).or_else(|| {
            let tall = (self.tall[s][k >> 6] >> (k & 63)) & 1 == 1;
            tall.then(|| w6_live_ceiling_m(roofs, at)).flatten()
        })
    }
}

/// M6's tile (sapphire_zone `shelter.rs`): the highest roof over the texel, `ceil(height * 32) + 32,768`, 0 for open sky.
fn w6_fill_tile_m6(cell: [i32; 2], roofs: &[W6Roof], tile: &mut [u16]) {
    for (k, texel) in tile.iter_mut().enumerate() {
        let at = [0, 1].map(|a| (cell[a] * 32) as f32 + [k & 31, k >> 5][a] as f32 + 0.5);
        let top = w6_roofs_over(roofs, at[0], at[1]).reduce(f32::max);
        *texel = top.map_or(0, |y| (32_768 - det_floor_i32(-(y * 32.0))).clamp(1, 65_535) as u16);
    }
}

struct G9Output<'a> {
    fog: &'a [[u16; 4]],
    active: &'a FroxelActiveMask24,
    sheltered: &'a [bool],
}

/// Every output of the timed arm.
fn hash_g9(o: &G9Output) -> u64 {
    let h = o.fog.iter().flatten().fold(FNV_OFFSET, |h, &v| fnv_mix_u16(h, v));
    let h = o.active.words.iter().fold(h, |h, &w| fnv_mix_u64(h, w));
    o.sheltered.iter().fold(h, |h, &s| fnv_mix_u32(h, s as u32))
}

/// The 16 KiB ShelterBitplane and its 128 B super-tile summary, from the boxes.
fn build_shelter_block(obbs: &[Wl12Obb32]) -> (Vec<u64>, ShelterSuperMask128) {
    let mut shelter_plane = vec![0u64; (64 * 16 * 64 * 2) / 64]; // 16,384 B
    let mut super_mask = ShelterSuperMask128::default();
    for sy in 0..8usize {
        let y0 = (sy * 2) as f32;
        let y1 = y0 + 2.0;
        for sz in 0..8usize {
            let z0 = (sz * 8) as f32;
            let z1 = z0 + 8.0;
            for sx in 0..8usize {
                let x0 = (sx * 8) as f32;
                let x1 = x0 + 8.0;
                let st_idx = (sy << 6) | (sz << 3) | sx;
                let mut any_solid = false;
                let mut full_solid = false;
                let mut any_void = false;
                for obb in obbs {
                    let overlaps = obb.max_xyz[0] >= x0
                        && obb.min_xyz[0] <= x1
                        && obb.max_xyz[1] >= y0
                        && obb.min_xyz[1] <= y1
                        && obb.max_xyz[2] >= z0
                        && obb.min_xyz[2] <= z1;
                    if !overlaps {
                        continue;
                    }
                    if obb.is_void != 0 {
                        any_void = true;
                    } else {
                        any_solid = true;
                        if obb.min_xyz[0] <= x0
                            && obb.max_xyz[0] >= x1
                            && obb.min_xyz[1] <= y0
                            && obb.max_xyz[1] >= y1
                            && obb.min_xyz[2] <= z0
                            && obb.max_xyz[2] >= z1
                        {
                            full_solid = true;
                        }
                    }
                }
                let st_cat = if !any_solid {
                    0u8
                } else if full_solid && !any_void {
                    1u8
                } else {
                    2u8
                };
                shelter_super_set(&mut super_mask, st_idx, st_cat);
                if st_cat == 2 {
                    for dy in 0..2usize {
                        let cy = sy * 2 + dy;
                        let cy0 = cy as f32;
                        let cy1 = cy0 + 1.0;
                        for dz in 0..8usize {
                            let cz = sz * 8 + dz;
                            let cz0 = cz as f32;
                            let cz1 = cz0 + 1.0;
                            for dx in 0..8usize {
                                let cx = sx * 8 + dx;
                                let cx0 = cx as f32;
                                let cx1 = cx0 + 1.0;
                                let mut c_in = false;
                                let mut c_full = false;
                                let mut c_void = false;
                                for obb in obbs {
                                    let ov = obb.max_xyz[0] >= cx0
                                        && obb.min_xyz[0] <= cx1
                                        && obb.max_xyz[1] >= cy0
                                        && obb.min_xyz[1] <= cy1
                                        && obb.max_xyz[2] >= cz0
                                        && obb.min_xyz[2] <= cz1;
                                    if !ov {
                                        continue;
                                    }
                                    if obb.is_void != 0 {
                                        c_void = true;
                                    } else {
                                        c_in = true;
                                        if obb.min_xyz[0] <= cx0
                                            && obb.max_xyz[0] >= cx1
                                            && obb.min_xyz[1] <= cy0
                                            && obb.max_xyz[1] >= cy1
                                            && obb.min_xyz[2] <= cz0
                                            && obb.max_xyz[2] >= cz1
                                        {
                                            c_full = true;
                                        }
                                    }
                                }
                                let cell_cat = if !c_in {
                                    0u8
                                } else if c_full && !c_void {
                                    1u8
                                } else {
                                    2u8
                                };
                                shelter_plane_set(&mut shelter_plane, shelter_cell_idx(cx, cy, cz), cell_cat);
                            }
                        }
                    }
                }
            }
        }
    }
    (shelter_plane, super_mask)
}

fn run_g9_kernel() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x9009);

    // 9A setup: 144 macro-tiles (16x9), 28 (19.4%) of them with active lamps or shafts, so 80.6% are skipped
    let mut active_mask = FroxelActiveMask24::default();
    let mut lamp_mask = [0u8; 144];
    for mt in 0..144usize {
        if (mt % 9) == 1 || (mt % 11) == 3 {
            active_mask.words[mt >> 6] |= 1u64 << (mt & 63);
            lamp_mask[mt] = 1;
        }
    }
    let prev_z_max = vec![24u8; FOG_W * FOG_H]; // 24/32 slices before solid geometry!
    let mut dense_vol = vec![[0.0f32; 4]; DENSE_FOG_W * DENSE_FOG_H * DENSE_FOG_SLICES]; // 9.00 MiB
    let mut sparse_vol = vec![[0u16; 4]; FOG_W * FOG_H * FOG_EDGES]; // 594.0 KiB

    // 9B setup: ShelterBitplane + 128 B super-tile summary from 64 WL12 boxes, all in the block, + 8,192 probes
    let mut obbs = Vec::with_capacity(64);
    for b in 0..12usize {
        let sx = (b % 4) * 2;
        let sz = (b / 4) * 2;
        let min_x = (sx * 8) as f32;
        let max_x = ((sx + 1) * 8) as f32;
        let min_z = (sz * 8) as f32;
        let max_z = ((sz + 1) * 8) as f32;
        obbs.push(Wl12Obb32 {
            min_xyz: [min_x, 0.0, min_z],
            is_void: 0,
            max_xyz: [max_x, 8.0, max_z],
            room_id: b as u32,
        });
    }
    obbs[0].max_xyz[0] = 7.5; // doorway cut inside super-tile 0..3
    // A hut in each 8 m column that has no room
    for column in 0..64usize {
        let (sx, sz) = (column % 8, column / 8);
        if sx % 2 == 0 && sz % 2 == 0 && sz < 6 {
            continue;
        }
        let min = [(sx * 8) as f32 + 3.0, 0.0, (sz * 8) as f32 + 3.0];
        obbs.push(Wl12Obb32 {
            min_xyz: min,
            is_void: 0,
            max_xyz: [min[0] + 2.0, 4.0, min[2] + 2.0],
            room_id: obbs.len() as u32,
        });
    }
    let (shelter_plane, super_mask) = build_shelter_block(&obbs);

    let mut probes = Vec::with_capacity(8192);
    for _ in 0..8192usize {
        probes.push([
            rng.f32_range(0.1, 63.9),
            rng.f32_range(0.1, 15.9),
            rng.f32_range(0.1, 63.9),
        ]);
    }
    let mut shelter_ref = vec![false; 8192];
    let mut shelter_v2 = vec![false; 8192];

    let (mut base_work, mut v2_work) = (0u64, 0u64);
    let mut prev_active_mask = FroxelActiveMask24::default();
    let run = paired_bench_hashed(
        9,
        3,
        |hash| {
            if hash {
                let h = dense_vol.iter().flatten().fold(FNV_OFFSET, |h, &v| fnv_mix_f32(h, v));
                return shelter_ref.iter().fold(h, |h, &s| fnv_mix_u32(h, s as u32));
            }
            base_work = froxel_dense_baseline(black_box(&mut dense_vol), black_box(&lamp_mask))
                + query_shelter_dense_obbs(black_box(&probes), black_box(&obbs), black_box(&mut shelter_ref));
            base_work ^ dense_vol[0][0].to_bits() as u64 ^ (shelter_ref[0] as u64)
        },
        |hash| {
            if hash {
                return hash_g9(&G9Output { fog: &sparse_vol, active: &prev_active_mask, sheltered: &shelter_v2 });
            }
            v2_work = froxel_sparse_active_v2(
                black_box(&active_mask),
                black_box(&mut prev_active_mask),
                black_box(&lamp_mask),
                black_box(&mut sparse_vol),
                black_box(&prev_z_max),
            ) + query_shelter_super_v2(
                black_box(&probes),
                black_box(&super_mask),
                black_box(&shelter_plane),
                black_box(&obbs),
                black_box(&mut shelter_v2),
            );
            v2_work ^ sparse_vol[FOG_EDGES + 1][0] as u64 ^ (shelter_v2[0] as u64)
        },
    );

    // Active-tile transmittance & inscatter parity between dense baseline and sparse v2
    let mut froxel_parity_ok = true;
    for mt in 0..144usize {
        if lamp_mask[mt] == 0 {
            continue;
        }
        let mx = mt & 15;
        let my = mt >> 4;
        for dy in 0..4usize {
            let y = my * 4 + dy;
            if y >= FOG_H {
                continue;
            }
            for dx in 0..4usize {
                let x = mx * 4 + dx;
                let col_idx = y * FOG_W + x;
                let z_lim = prev_z_max[col_idx] as usize;
                let s_base = col_idx * FOG_EDGES;
                let mut tau_v2 = 0.0f32;
                for z in 1..=z_lim {
                    tau_v2 += f16_bits_to_f32(sparse_vol[s_base + z][3]);
                }
                let trans_v2 = det_exp_f32(-tau_v2);
                let d_base = ((y * 2) * DENSE_FOG_W + (x * 2)) * DENSE_FOG_SLICES;
                let mut tau_base = 0.0f32;
                for z in 0..(2 * z_lim) {
                    tau_base += dense_vol[d_base + z][3];
                }
                let trans_base = det_exp_f32(-tau_base);
                let dc0_v2 = f16_bits_to_f32(sparse_vol[s_base + z_lim][0]);
                let dc0_base = dense_vol[d_base + 2 * z_lim - 1][0];
                if (trans_v2 - trans_base).abs() > 1e-3 || (dc0_v2 - dc0_base).abs() > 3e-3 {
                    froxel_parity_ok = false;
                }
            }
        }
    }

    // 1) Partial-slice ratio r(tau=4, u=0.5) == 0.864665 (within f16 error ~1e-3)
    let lo_t4 = [0, 0, 0, 0];
    let hi_t4 = [
        f32_to_f16_bits(1.0 - det_exp_f32(-4.0)),
        0,
        0,
        f32_to_f16_bits(4.0),
    ];
    let mid_t4 = froxel_eval_2edge_tap(lo_t4, hi_t4, 0.5).unwrap_or([0.0; 3]);
    let ratio_ok = (mid_t4[0] - 0.864_665).abs() < 2e-3;

    // 2) -0.0 accepted vs -1.0 rejected
    let hi_neg_zero = [0, 0, 0, 0x8000u16]; // f16 -0.0
    let hi_neg_one = [0, 0, 0, f32_to_f16_bits(-1.0)];
    let sentinel_ok = froxel_eval_2edge_tap(lo_t4, hi_neg_zero, 0.5).is_some()
        && froxel_eval_2edge_tap(lo_t4, hi_neg_one, 0.5).is_none();

    // 3) BUG-M6-02 sea-plane character depth fix
    let (_, share_behind_sea) = resolve_fog_receiver_share_v2(16.0, None, Some(4.0), Some(8.0), 0.25);
    let (_, share_front_sea) = resolve_fog_receiver_share_v2(16.0, None, Some(4.0), Some(2.0), 0.25);
    let bug_m6_02_fixed = (share_behind_sea - 1.0).abs() < 1e-6 && (share_front_sea - 0.25).abs() < 1e-6;

    // 4) Shelter parity across all 8,192 probes
    let shelter_ok = shelter_ref == shelter_v2;

    // 5) Canonical SimWindProfile32 POD + +-50 km tie-breaks & 0..4.5 km shear
    let wind_prof = SimWindProfile32 {
        base_wind_q8: [2560, 0, 0], // 10 m/s
        gust_amp_q8: 512,
        alt_shear_lut_q8: [256, 300, 350, 400, 450, 500, 550, 600],
        realm_surface_mode: 0,
        weather_rev_lo: 1,
        gust_phase_q16: 0,
        thermal_updraft_q8: 128,
        ekman_veer_q8: 0,
    };
    let wind_bytes = wind_prof.to_pod_bytes();
    let wind_pod_ok = SimWindProfile32::from_pod_bytes(&wind_bytes) == Some(wind_prof);
    let w_low = wind_prof.sample_wind_q8(0, false, [0, 0, 0]);
    let w_hi = wind_prof.sample_wind_q8(4500, false, [0, 0, 0]);
    let vols_50km = [
        WindVol64 {
            center: [50_000.0 - 1.0, 0.0, 0.0],
            radius: 4.0,
            reach: 1.0,
            zone_id: 1,
        },
        WindVol64 {
            center: [50_000.0 + 1.0, 0.0, 0.0],
            radius: 4.0,
            reach: 1.0,
            zone_id: 2,
        },
    ];
    let pick_1mm = select_top4_wind_volumes([50_000.0 + 0.001, 0.0, 0.0], &vols_50km);
    let pick_2m25 = select_top4_wind_volumes([50_000.0 + (1.0 / 33_554_432.0), 0.0, 0.0], &vols_50km);
    let wind_ok = wind_pod_ok && w_low[0] == 2560 && w_hi[0] == 6000 && pick_1mm[0].0 == 2 && pick_2m25[0].0 == 1;

    // 6) W6 ring: a 3 m hut over a 2 m terrace, alone, under a 150 m roof and under a 2,500 m island. Walking height
    // is dry wherever M6's own tile says so; the point between the two roofs is dry only with the hut's.
    let mut m6_tiles = vec![[0u16; 1024]; 9];
    let mut w6_ok = w6_decode_ceiling_m(W6_OPEN_SKY_U16, 0.0, 0.0).is_none();
    let mut w6_dig = FNV_OFFSET;
    let (terrace, hut) = ((2.0f32, 2.0, 12.0, 12.0, 2.0), (2.0f32, 2.0, 12.0, 12.0, 3.0));
    for above in [None, Some(150.0f32), Some(2_500.0)] {
        let mut roofs = vec![terrace, hut];
        roofs.extend(above.map(|y| (0.0, 0.0, 20.0, 20.0, y)));
        let mut ring = W6Ring::new();
        ring.move_to([0, 0], &roofs, |_, _| 0.0, |_| 0.0);
        for cz in -1..=1 {
            for cx in -1..=1 {
                w6_fill_tile_m6([cx, cz], &roofs, &mut m6_tiles[w6_slot_index(cx, cz)]);
            }
        }
        let m6_dry = m6_tiles[w6_slot_index(0, 0)][5 * 32 + 5] >= 32_768 + 32;
        w6_ok &= m6_dry && ring.ceiling_m([5.5, 1.0, 5.5], &roofs) == Some(3.0);
        w6_ok &= ring.ceiling_m([5.5, 2.5, 5.5], &roofs) == Some(3.0);
        w6_ok &= ring.ceiling_m([5.5, 100.0, 5.5], &roofs) == above.filter(|&y| y < 200.0);
        roofs.remove(1);
        let mut open = W6Ring::new();
        open.move_to([0, 0], &roofs, |_, _| 0.0, |_| 0.0);
        w6_ok &= open.ceiling_m([5.5, 1.0, 5.5], &roofs) == Some(2.0);
        w6_ok &= open.ceiling_m([5.5, 2.5, 5.5], &roofs).is_none();
        w6_dig = ring.tiles.iter().flatten().fold(w6_dig, |h, &t| fnv_mix_u16(h, t));
        w6_dig = ring.tall.iter().flatten().fold(w6_dig, |h, &w| fnv_mix_u64(h, w));
    }

    let invariant_ok =
        froxel_parity_ok && ratio_ok && sentinel_ok && bug_m6_02_fixed && shelter_ok && wind_ok && w6_ok;

    let dig = w_low.iter().chain(&w_hi).fold(fnv_mix_u64(run.v2_digest, w6_dig), |h, &v| fnv_mix_u32(h, v as u32));

    let baseline_bytes = (size_of_val(&dense_vol[..]) // 9,437,184 B
        + size_of_val(&lamp_mask)
        + size_of_val(&obbs[..])
        + size_of_val(&probes[..])
        + size_of_val(&shelter_ref[..])
        + size_of_val(&m6_tiles[..])) as u64;
    let v2_bytes = (size_of_val(&sparse_vol[..]) // 608,256 B (594.0 KiB)
        + 2 * size_of::<FroxelActiveMask24>()
        + size_of_val(&lamp_mask)
        + size_of_val(&prev_z_max[..])
        + size_of_val(&shelter_plane[..]) // 16,384 B
        + size_of::<ShelterSuperMask128>() // 128 B
        + size_of_val(&obbs[..])
        + size_of_val(&probes[..])
        + size_of_val(&shelter_v2[..])
        + size_of::<W6Ring>()) as u64;

    KernelResult {
        id: "G9",
        name: "bi5_bi6_froxel_wind_shelter_v2",
        subsystem: "D15/BI5-6",
        baseline_us: run.base_us,
        v2_us: run.v2_us,
        cpu_reduction_pct: pct_reduction(run.base_us, run.v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: dig,
        invariant_ok,
        notes: format!(
            "froxel_par={froxel_parity_ok}, tau4={ratio_ok}, sent={sentinel_ok}, bug_m6_02={bug_m6_02_fixed}, shelter={shelter_ok}, wind={wind_ok}, w6={w6_ok}; fog grid {DENSE_FOG_W}x{DENSE_FOG_H}x{DENSE_FOG_SLICES} vs {FOG_W}x{FOG_H}x{FOG_SLICES}"
        ),
    }
}

// ===========================================================================
// Public Registry Entry Points (Called by world_render_core_v2.rs)
// ===========================================================================

pub fn run_all() -> Vec<KernelResult> {
    vec![
        run_g6_kernel(),
        run_g7_kernel(),
        run_g8_kernel(),
        run_g9_kernel(),
    ]
}

pub fn run_by_id(id: &str) -> Option<KernelResult> {
    match id {
        "G6" => Some(run_g6_kernel()),
        "G7" => Some(run_g7_kernel()),
        "G8" => Some(run_g8_kernel()),
        "G9" => Some(run_g9_kernel()),
        _ => None,
    }
}

// ===========================================================================
// Comprehensive Unit & Negative-Control Tests (>= 20 tests)
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    const SOC_W: usize = SOC_DESKTOP.0;
    const SOC_H: usize = SOC_DESKTOP.1;
    const SOC_TX: usize = SOC_W / 8;
    const SOC_TY: usize = SOC_H / 4;
    const SOC_TILES: usize = SOC_TX * SOC_TY;
    const SOC_SUPER_TILES: usize = SOC_TX.div_ceil(4) * SOC_TY.div_ceil(4);

    #[test]
    fn t25_g6_guard_band_fuzz_has_no_false_coverage() {
        let (w, h) = SOC_DESKTOP;
        let (tx, ty) = (w / 8, h / 4);
        let mut tiles = vec![SocTile8x4::default(); tx * ty];
        let mut super_z0 = vec![0.0f32; tx.div_ceil(4) * ty.div_ceil(4)];
        let mut setups = Vec::new();
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x50C);
        for (lo, hi) in [(-100.0f32, 480.0f32), (-900.0, 1_200.0), (-3_000.0, 3_000.0), (-15_000.0, 15_000.0)] {
            let (mut covered, mut exact) = (0u64, 0u64);
            for case in 0..1_500 {
                let mut t = OccTriF32 {
                    x: core::array::from_fn(|_| rng.f32_range(lo, hi)),
                    y: core::array::from_fn(|_| rng.f32_range(lo, hi)),
                    z: core::array::from_fn(|_| rng.f32_range(0.1, 0.9)),
                };
                let e = |i: usize, j: usize, px: f64, py: f64| {
                    let (xi, yi) = (t.x[i] as f64, t.y[i] as f64);
                    (yi - t.y[j] as f64) * (px - xi) + (t.x[j] as f64 - xi) * (py - yi)
                };
                if e(0, 1, t.x[2] as f64, t.y[2] as f64) < 0.0 {
                    (t.x.swap(1, 2), t.y.swap(1, 2), t.z.swap(1, 2));
                }
                let e = |i: usize, j: usize, px: f64, py: f64| {
                    let (xi, yi) = (t.x[i] as f64, t.y[i] as f64);
                    (yi - t.y[j] as f64) * (px - xi) + (t.x[j] as f64 - xi) * (py - yi)
                };
                setup_occluders(&[t], (w, h), &mut setups);
                rasterize_masked_soc_i16(&setups, &mut tiles, &mut super_z0, tx, ty);
                for py in 0..h {
                    for px in 0..w {
                        let tile = &tiles[(py / 4) * tx + px / 8];
                        let bit = tile.mask >> ((py % 4) * 8 + px % 8) & 1 != 0;
                        let (cx, cy) = (px as f64 + 0.5, py as f64 + 0.5);
                        let inside = e(0, 1, cx, cy) >= 0.0 && e(1, 2, cx, cy) >= 0.0 && e(2, 0, cx, cy) >= 0.0;
                        exact += u64::from(inside);
                        if bit || tile.z0 > 0.0 {
                            covered += 1;
                            assert!(inside, "case {case} in {lo}..{hi}: ({px},{py}) is outside {:?} {:?}", t.x, t.y);
                        }
                    }
                }
            }
            // Conservative, not empty: what crosses the guard band still occludes.
            assert!(covered * 10 >= exact * 9, "{lo}..{hi}: {covered} of {exact} pixels kept");
        }
    }

    #[test]
    fn t26_g6_a_wide_wall_occludes_and_a_nan_vertex_does_not() {
        let (w, h) = SOC_DESKTOP;
        let (tx, ty) = (w / 8, h / 4);
        let wall = |x0: f32, x1: f32| {
            let z = [0.8f32; 3];
            [
                OccTriF32 { x: [x0, x1, x1], y: [-200.0, -200.0, 900.0], z },
                OccTriF32 { x: [x0, x1, x0], y: [-200.0, 900.0, 900.0], z },
            ]
        };
        let behind = [QueryAabbF32 { x0: 40.0, y0: 30.0, x1: 90.0, y1: 80.0, z_max: 0.3 }];
        let sees = |tris: &[OccTriF32]| {
            let mut setups = Vec::new();
            let mut tiles = vec![SocTile8x4::default(); tx * ty];
            let mut super_z0 = vec![0.0f32; tx.div_ceil(4) * ty.div_ceil(4)];
            let mut vis = [false];
            setup_occluders(tris, (w, h), &mut setups);
            rasterize_masked_soc_i16(&setups, &mut tiles, &mut super_z0, tx, ty);
            query_masked_soc_i16(&behind, &tiles, &super_z0, tx, ty, &mut vis);
            (setups.len(), vis[0])
        };
        let (pieces, visible) = sees(&wall(-1_500.0, 1_500.0));
        assert!(!visible, "a wall 3,000 px wide must occlude");
        assert!((2..=10).contains(&pieces));
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for (axis, corner) in (0..9).map(|i| (i / 3, i % 3)) {
                let mut tris = wall(0.0, 256.0);
                for t in &mut tris {
                    [&mut t.x, &mut t.y, &mut t.z][axis][corner] = bad;
                }
                assert_eq!(sees(&tris), (0, true), "{bad} on axis {axis}");
            }
        }
        // The worst fan: a triangle that crosses all four sides has 7 corners.
        let mut n = 0;
        let big = OccTriF32 { x: [-900.0, 1_000.0, -100.0], y: [-600.0, -100.0, 1_100.0], z: [0.5; 3] };
        clip_to_guard_band(&big, |p| {
            n += 1;
            assert!(p.x.iter().chain(&p.y).all(|v| v.abs() <= SOC_GUARD_PX));
        });
        assert!((3..=5).contains(&n), "{n} pieces");
    }

    #[test]
    fn t27_g6_digest_covers_every_output() {
        let tiles = [SocTile8x4 { z0: 0.1, z1: 0.2, mask: 3 }; 2];
        let h = hash_g6(&[true, false], &tiles, &[0.5, 0.5]);
        let edits: [fn(&mut SocTile8x4); 3] = [|t| t.z0 = 0.3, |t| t.z1 = 0.3, |t| t.mask = 1];
        for edit in edits {
            let mut t = tiles;
            edit(&mut t[1]);
            assert_ne!(hash_g6(&[true, false], &t, &[0.5, 0.5]), h);
        }
        assert_ne!(hash_g6(&[true, true], &tiles, &[0.5, 0.5]), h);
        assert_ne!(hash_g6(&[true, false], &tiles, &[0.5, 0.6]), h);
    }

    #[test]
    fn t01_abi_layout_proofs_and_zero_implicit_padding() {
        assert_eq!(abi_proof_count(), 27);
        assert_eq!(size_of::<SocTile8x4>(), 12);
        assert_eq!(size_of::<HullTriEdges12>(), 12);
        assert_eq!(size_of::<TriSetupI16>(), 112);
        assert_eq!(size_of::<BaselineCrowdAgent64>(), 64);
        assert_eq!(size_of::<BaselineSmartSlot64>(), 64);
        assert_eq!(size_of::<Wl8PageTableUbo624>(), 624);
        assert_eq!(offset_of!(Wl8PageTableUbo624, flags), 580);
        assert_eq!(offset_of!(Wl8PageTableUbo624, epoch_rev), 620);
        assert_eq!(size_of::<PortalPath32>(), 4);
        assert_eq!(size_of::<Bs3PortalLink24>(), 24);
        assert_eq!(size_of::<PortalAcousticCacheV2>(), 2256);
        assert_eq!(size_of::<SimWindProfile32>(), 32);
        assert_eq!(offset_of!(SimWindProfile32, ekman_veer_q8), 30);
        assert_eq!(size_of::<PontoonState8>(), 8);
        assert_eq!(size_of::<ShelterSuperMask128>(), 128);
    }

    #[test]
    fn t02_g6_masked_soc_zero_false_culls_across_1024_queries() {
        let (tris, queries) = build_g6_scene(MASTER_SEED ^ 0xA11, SOC_DESKTOP);
        let setups: Vec<TriSetupI16> = tris
            .iter()
            .filter_map(|t| setup_tri_i16(t, SOC_W, SOC_H))
            .collect();
        let mut depth_buf = vec![0.0f32; SOC_W * SOC_H];
        let mut ref_vis = vec![false; queries.len()];
        let mut tiles = vec![SocTile8x4::default(); SOC_TILES];
        let mut super_z0 = vec![0.0f32; SOC_SUPER_TILES];
        let mut v2_vis = vec![false; queries.len()];
        rasterize_ref_depth_f32(&tris, &mut depth_buf, SOC_W, SOC_H);
        query_ref_depth_f32(&queries, &depth_buf, SOC_W, SOC_H, &mut ref_vis);
        rasterize_masked_soc_i16(&setups, &mut tiles, &mut super_z0, SOC_TX, SOC_TY);
        query_masked_soc_i16(&queries, &tiles, &super_z0, SOC_TX, SOC_TY, &mut v2_vis);
        let false_culls = (0..queries.len()).filter(|&i| ref_vis[i] && !v2_vis[i]).count();
        assert_eq!(false_culls, 0);
        assert!(tiles.iter().all(|t| t.mask == 0 || t.z1 >= t.z0));
        let culled = v2_vis.iter().filter(|&&v| !v).count();
        assert!(culled > 300, "expected real occlusion culling, got {culled}");
    }

    #[test]
    fn t03_g6_mh_row4_super_tile_padding_negative_control() {
        let mh_tx = 20usize;
        let mh_ty = 19usize;
        let mut mh_tiles = vec![SocTile8x4::default(); mh_tx * mh_ty];
        let mut mh_super = vec![0.0f32; 25];
        let tris = [
            OccTriF32 {
                x: [0.0, 160.0, 160.0],
                y: [64.0, 64.0, 76.0],
                z: [0.75, 0.75, 0.75],
            },
            OccTriF32 {
                x: [0.0, 160.0, 0.0],
                y: [64.0, 76.0, 76.0],
                z: [0.75, 0.75, 0.75],
            },
        ];
        let setups: Vec<TriSetupI16> = tris.iter().filter_map(|t| setup_tri_i16(t, 160, 76)).collect();
        rasterize_masked_soc_i16(&setups, &mut mh_tiles, &mut mh_super, mh_tx, mh_ty);
        for st_idx in 20..25 {
            assert!(
                mh_super[st_idx] >= 0.74,
                "MH super-tile {st_idx} poisoned by missing row 19: {}",
                mh_super[st_idx]
            );
        }
    }

    #[test]
    fn t04_g6_thin_1px_slit_not_falsely_culled() {
        // Two walls leaving an exact 1-pixel vertical slit at x in [32, 33)
        let tris = [
            OccTriF32 {
                x: [0.0, 32.0, 32.0],
                y: [0.0, 0.0, 64.0],
                z: [0.8, 0.8, 0.8],
            },
            OccTriF32 {
                x: [0.0, 32.0, 0.0],
                y: [0.0, 64.0, 64.0],
                z: [0.8, 0.8, 0.8],
            },
            OccTriF32 {
                x: [33.0, 64.0, 64.0],
                y: [0.0, 0.0, 64.0],
                z: [0.8, 0.8, 0.8],
            },
            OccTriF32 {
                x: [33.0, 64.0, 33.0],
                y: [0.0, 64.0, 64.0],
                z: [0.8, 0.8, 0.8],
            },
        ];
        let setups: Vec<TriSetupI16> = tris.iter().filter_map(|t| setup_tri_i16(t, SOC_W, SOC_H)).collect();
        let mut tiles = vec![SocTile8x4::default(); SOC_TILES];
        let mut super_z0 = vec![0.0f32; SOC_SUPER_TILES];
        rasterize_masked_soc_i16(&setups, &mut tiles, &mut super_z0, SOC_TX, SOC_TY);
        let q = [QueryAabbF32 {
            x0: 32.1,
            y0: 16.0,
            x1: 32.9,
            y1: 24.0,
            z_max: 0.2,
        }];
        let mut vis = [false; 1];
        query_masked_soc_i16(&q, &tiles, &super_z0, SOC_TX, SOC_TY, &mut vis);
        assert!(vis[0], "1-px slit between occluders must stay visible!");
    }

    #[test]
    fn t04b_g6_negative_and_oob_query_coords_safe() {
        let depth = vec![1.0f32; 64 * 64];
        let tiles = vec![
            SocTile8x4 {
                z0: 1.0,
                z1: 1.0,
                mask: 0,
            };
            8 * 16
        ];
        let super_z0 = vec![1.0f32; 2 * 4];
        let queries = [
            QueryAabbF32 { x0: -2.0, y0: -1.0, x1: -1.0, y1: -0.5, z_max: 0.2 },
            QueryAabbF32 { x0: -5.0, y0: 4.0, x1: -0.1, y1: 10.0, z_max: 0.2 },
            QueryAabbF32 { x0: 64.0, y0: 4.0, x1: 70.0, y1: 10.0, z_max: 0.2 },
            QueryAabbF32 { x0: 4.0, y0: 64.0, x1: 10.0, y1: 70.0, z_max: 0.2 },
        ];
        let mut vis_ref = [false; 4];
        let mut vis_v2 = [false; 4];
        let ops_ref = query_ref_depth_f32(&queries, &depth, 64, 64, &mut vis_ref);
        let ops_v2 = query_masked_soc_i16(&queries, &tiles, &super_z0, 8, 16, &mut vis_v2);
        assert_eq!(ops_ref, 0);
        assert_eq!(ops_v2, 0);
        assert_eq!(vis_ref, [true; 4]);
        assert_eq!(vis_v2, [true; 4]);
    }

    #[test]
    fn t05_g6_q22_4corner_late_latch_clamp_and_mobile_aspect() {
        // Unclamped +3.0 yaw & +3.0 pitch at 90 deg vFOV 16:9 leaks trailing corners -> 4-corner clamp scales down smoothly!
        let (cy, cp, diag, area_dh) = q22_clamp_late_latch_4corner(90.0, 16.0 / 9.0, 1.5, 3.0, 3.0, 3.0);
        assert!(cy > 0.7 && cy < 2.95, "unexpected clamped yaw {cy}");
        assert!(cp > 0.7 && cp < 2.95, "unexpected clamped pitch {cp}");
        assert!(diag > 1.0, "diagonal clamp angle must remain positive: {diag}");
        assert!(area_dh <= 1.20);
        // At 16:9 pitch runs into the margin on its own side: up into the leading 3 degrees, down into the trailing 1.5.
        for (vfov, pitch, want) in [(60.0, 3.0, 2.011), (90.0, 3.0, 1.546), (60.0, -3.0, 1.022), (90.0, -3.0, 0.783)] {
            let (yaw, got, _, _) = q22_clamp_late_latch_4corner(vfov, 16.0 / 9.0, 1.5, 3.0, 3.0, pitch);
            assert!((yaw - want).abs() < 0.002 && (got.abs() - want).abs() < 0.002, "{vfov} deg, (3,{pitch}): {yaw} {got}");
        }
        // Verify all 4 viewport corners lie strictly inside [tx_min, tx_max] x [ty_min, ty_max] (0.00 px black borders)
        let deg2rad = DET_PI_F32 / 180.0;
        let ty = det_tan_f32(45.0 * deg2rad);
        let tx = ty * (16.0 / 9.0);
        let hx = det_atan_f32(tx);
        let tx_max = det_tan_f32(hx + 3.0 * deg2rad);
        let tx_min = -det_tan_f32(hx + 1.5 * deg2rad);
        let ty_max = det_tan_f32(48.0 * deg2rad);
        let ty_min = -det_tan_f32(46.5 * deg2rad);
        let (sy, cy_r) = det_sin_cos_f32(cy * deg2rad);
        let (sp, cp_r) = det_sin_cos_f32(cp * deg2rad);
        for &sx in &[-1.0f32, 1.0] {
            for &sy_c in &[-1.0f32, 1.0] {
                let vx = sx * tx;
                let vy = sy_c * ty;
                let y1 = cp_r * vy + sp;
                let z1 = cp_r - sp * vy;
                let x2 = cy_r * vx + sy * z1;
                let z2 = -sy * vx + cy_r * z1;
                let px = x2 / z2;
                let py = y1 / z2;
                assert!(px >= tx_min - 1e-5 && px <= tx_max + 1e-5, "X corner leak: {px}");
                assert!(py >= ty_min - 1e-5 && py <= ty_max + 1e-5, "Y corner leak: {py}");
            }
        }
        // Negative control: even symmetric +-3.0 deg guard leaks corners under combined +3/+3 rotation
        let (cy_sym, cp_sym, _, _) = q22_clamp_late_latch_4corner(90.0, 16.0 / 9.0, 3.0, 3.0, 3.0, 3.0);
        assert!(cy_sym < 2.95 && cp_sym < 2.95);
        // Pure yaw +3.0 deg fits cleanly along trailing edge until horizontal projection hits tx_max
        let (cy_pure, cp_pure, _, _) = q22_clamp_late_latch_4corner(90.0, 16.0 / 9.0, 1.5, 3.0, 3.0, 0.0);
        assert!(cy_pure < 2.95 && cp_pure == 0.0);
        // Ultra-wide 20:9 mobile aspect adaptive clamp stays strictly <= +12.0% shaded pixels
        let (tr, ld) = q22_mobile_adaptive_guards(90.0, 20.0 / 9.0);
        let (_, _, _, area_mob) = q22_clamp_late_latch_4corner(90.0, 20.0 / 9.0, tr, ld, ld, ld);
        assert!(area_mob <= 1.1205, "20:9 mobile overscan exceeded +12%: {area_mob}");
    }

    #[test]
    fn t06b_g7_lean_on_negative_x_addition_count() {
        for (n, additions) in [(16u64, 285u64), (64, 4_221), (256, 66_045)] {
            let actors: Vec<LeanActor> =
                (0..n as u32).map(|i| LeanActor { id: i + 1, x: -2.0, y: 0.0, z: 7.0, apart: 1.5, foe: None }).collect();
            let wants = vec![[-0.7f32, 0.13f32]; n as usize];
            let (mut out, mut sz, mut sh) = (vec![[0.0f32; 2]; n as usize], vec![0.0f32; n as usize], vec![0.0f32; n as usize]);
            let (ok, ops) = stacked_lean_4quad_0ulp(&actors, &wants, &mut out, &mut sz, &mut sh);
            // n checks, n steps of the reverse prefix (3 additions), n ranks, n(n-1)/2 inner steps (2 additions).
            assert!(ok && ops == 3 * n + n * (n - 1) / 2);
            let inner = ops - 3 * n;
            assert_eq!(2 * inner + 3 * (n - 1), additions); // the last reverse step is not used
            for (i, a) in actors.iter().enumerate() {
                let (exp, _) = scalar_lean_actor(a, wants[i], &actors);
                assert_eq!(out[i].map(f32::to_bits), exp.map(f32::to_bits));
            }
        }
    }

    #[test]
    fn t06_g7_wl2_4quadrant_lean_on_0ulp_parity() {
        let mut actors = Vec::with_capacity(64);
        for i in 0..64u32 {
            actors.push(LeanActor {
                id: i * 5 + 3,
                x: -2.0,
                y: if (i & 3) == 0 { 1.25 } else { 0.0 },
                z: 7.0,
                apart: 1.5,
                foe: None,
            });
        }
        let headings = [
            [0.7f32, 0.13f32],
            [0.7f32, -0.13f32],
            [-0.7f32, 0.13f32],
            [-0.7f32, -0.13f32],
            [0.0f32, 1.0f32],
            [1.0f32, 0.0f32],
            [-1.0f32, -0.0f32],
        ];
        let mut v2_out = vec![[0.0f32; 2]; 64];
        let mut sz = vec![0.0f32; 64];
        let mut sh = vec![0.0f32; 64];
        for h in headings {
            let wants = vec![h; 64];
            let (ok, _) = stacked_lean_4quad_0ulp(&actors, &wants, &mut v2_out, &mut sz, &mut sh);
            assert!(ok);
            for (i, a) in actors.iter().enumerate() {
                let (exp, _) = scalar_lean_actor(a, h, &actors);
                assert_eq!(
                    v2_out[i][0].to_bits(),
                    exp[0].to_bits(),
                    "0-ULP mismatch X on heading {h:?} rank {i}"
                );
                assert_eq!(
                    v2_out[i][1].to_bits(),
                    exp[1].to_bits(),
                    "0-ULP mismatch Z on heading {h:?} rank {i}"
                );
            }
        }
        // Also test excluded foes in coincident batch
        let mut actors_foe = actors.clone();
        actors_foe[5].foe = Some(actors_foe[0].id);
        actors_foe[17].foe = Some(actors_foe[33].id);
        let wants = vec![[-0.7f32, 0.13f32]; 64];
        let (ok, _) = stacked_lean_4quad_0ulp(&actors_foe, &wants, &mut v2_out, &mut sz, &mut sh);
        assert!(ok);
        for (i, a) in actors_foe.iter().enumerate() {
            let (exp, _) = scalar_lean_actor(a, wants[i], &actors_foe);
            assert_eq!(v2_out[i][0].to_bits(), exp[0].to_bits());
            assert_eq!(v2_out[i][1].to_bits(), exp[1].to_bits());
        }
    }

    #[test]
    fn t07_g7_wl2_lean_on_rejects_invalid_or_noncoincident() {
        let base = LeanActor {
            id: 1,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            apart: 1.0,
            foe: None,
        };
        let mut out = vec![[0.0f32; 2]; 2];
        let mut sz = vec![0.0f32; 2];
        let mut sh = vec![0.0f32; 2];
        let wants = [[0.7f32, 0.13]; 2];
        // Unsorted IDs
        let bad_id = [base, LeanActor { id: 1, ..base }];
        assert!(!stacked_lean_4quad_0ulp(&bad_id, &wants, &mut out, &mut sz, &mut sh).0);
        // Non-coincident XZ
        let bad_xz = [base, LeanActor { id: 2, x: 0.01, ..base }];
        assert!(!stacked_lean_4quad_0ulp(&bad_xz, &wants, &mut out, &mut sz, &mut sh).0);
        // Height spread > 1.5 m
        let bad_y = [base, LeanActor { id: 2, y: 1.51, ..base }];
        assert!(!stacked_lean_4quad_0ulp(&bad_y, &wants, &mut out, &mut sz, &mut sh).0);
        // NaN axis
        let bad_w = [[f32::NAN, 0.0], [0.7, 0.13]];
        assert!(!stacked_lean_4quad_0ulp(&[base, LeanActor { id: 2, ..base }], &bad_w, &mut out, &mut sz, &mut sh).0);
    }

    #[test]
    fn t08_g7_wl2_pade22_and_rsqrt_accuracy() {
        let mut max_rel = 0.0f32;
        for i in 0..=80 {
            let u = (i as f32) * 0.1;
            let got = exp_neg_pade22(u);
            let exact = det_exp_f32(-u);
            if exact > 1e-3 {
                let rel = (got - exact).abs() / exact;
                if rel > max_rel {
                    max_rel = rel;
                }
            }
        }
        assert!(max_rel < 5e-4, "Pade(2,2) rel error too high: {max_rel}");
        for &v in &[0.01f32, 0.5, 1.0, 4.0, 25.0] {
            let r = det_rsqrt_f32(v);
            let exact = 1.0 / det_sqrt_f32(v);
            assert!((r - exact).abs() / exact < 2e-4);
        }
    }

    #[test]
    fn t09_g7_wl3_smart_slot_arbitration_and_epoch_eviction() {
        let mut slots_b = Vec::with_capacity(64);
        let mut slots_v = Vec::with_capacity(64);
        for s in 0..64usize {
            let ent = (s / 4) as u32;
            let sl = (s % 4) as u8;
            // Entity 0..3 on page 0; entity 15.. on page 1 if ent>=16 — use 32 entities x 4 slots
            let owner = if ent == 4 || ent == 0 { 99 } else { 0 };
            slots_b.push(BaselineSmartSlot64 {
                owner_actor64: owner,
                entity_id: ent,
                slot_idx: sl,
                flags: 1,
                page_epoch: 1,
                world_bounds_and_pose: [0.0; 8],
                meta_pad: [0; 4],
            });
            slots_v.push(SmartObjectSlot16 {
                owner_actor64: owner,
                entity_id: ent,
                slot_idx: sl,
                flags: 1,
                page_epoch: 1,
            });
        }
        // Resize to 128 slots covering entity 0..31 (page 0 = ent 0..15, page 1 = ent 16..31)
        slots_b.resize_with(128, BaselineSmartSlot64::default);
        slots_v.resize(128, SmartObjectSlot16::default());
        for s in 64..128usize {
            let ent = (s / 4) as u32;
            let sl = (s % 4) as u8;
            slots_b[s] = BaselineSmartSlot64 {
                owner_actor64: 99,
                entity_id: ent,
                slot_idx: sl,
                flags: 1,
                page_epoch: 1,
                world_bounds_and_pose: [0.0; 8],
                meta_pad: [0; 4],
            };
            slots_v[s] = SmartObjectSlot16 {
                owner_actor64: 99,
                entity_id: ent,
                slot_idx: sl,
                flags: 1,
                page_epoch: 1,
            };
        }
        let mut pages = vec![SpatialPageMeta16 { smart_obj_epoch: 1, ..Default::default() }; 4];
        let page_epochs = [1, 2, 1, 1];
        let claims = [
            // Page 1 (entity 16) gets evicted -> priority/fifo/ActorId picks 10!
            ArbClaim16 { actor_id: 20, target_entity: 16, slot_idx: 0, priority: 2, fifo_seq: 5 },
            ArbClaim16 { actor_id: 10, target_entity: 16, slot_idx: 0, priority: 2, fifo_seq: 5 },
            ArbClaim16 { actor_id: 30, target_entity: 16, slot_idx: 0, priority: 1, fifo_seq: 0 },
            // Negative control: page 0 (entity 0) was NOT evicted -> live owner 99 must not be preempted!
            ArbClaim16 { actor_id: 50, target_entity: 0, slot_idx: 0, priority: 5, fifo_seq: 0 },
        ];
        let mut best_idx = vec![u16::MAX; 128];
        wl3_arbitrate_baseline(&claims, &mut slots_b, &page_epochs, 1, &mut vec![0; 128]);
        wl3_arbitrate_v2(&claims, &mut slots_v, &mut pages, 1, &mut best_idx);
        let idx = 16 * 4;
        assert_eq!(slots_b[idx].owner_actor64, 10); // priority 2, fifo 5, smaller ActorId 10 wins!
        assert_eq!(effective_smart_slot_owner(&slots_v[idx], &pages), 10);
        // Live non-evicted occupant on page 0 stays intact
        assert_eq!(slots_b[0].owner_actor64, 99);
        assert_eq!(effective_smart_slot_owner(&slots_v[0], &pages), 99);
        // Unclaimed slot on evicted page 1 must report effective owner 0 via O(1) epoch check
        assert_eq!(slots_b[65].owner_actor64, 0);
        assert_eq!(effective_smart_slot_owner(&slots_v[65], &pages), 0);
        assert_eq!(pages[1].smart_obj_epoch, 2);
    }

    #[test]
    fn t10_g7_wl8_624b_ubo_all_289_flags_roundtrip() {
        let mut ubo = Wl8PageTableUbo624::new(3, 42);
        // Set cells specifically in 256..289 (truncated in old 32 B layout!) plus 0..256
        for i in 0..289usize {
            ubo.set_cell_flag(i, (i & 1) == 1 || i >= 256);
        }
        for i in 0..289usize {
            let expected = (i & 1) == 1 || i >= 256;
            assert_eq!(ubo.get_cell_flag(i), expected, "flag bit {i} lost/corrupted");
        }
    }

    #[test]
    fn t11_g7_wl8_2floor_isolation_neutral_clear_and_single_tile_fastpath() {
        assert!((decode_wl8_bend(0) - (-1.0)).abs() < 1e-6); // Fixes -1.007874 underflow!
        assert_eq!(decode_wl8_bend(128), 0.0);
        assert!((decode_wl8_bend(255) - 1.0).abs() < 1e-6);

        let splats = [
            Wl8SplatCmd { x0: 2, z0: 2, x1: 5, z1: 5, floor: 0, bend_u8: 200, ripple_u8: 10, surf_y: 100 },
            Wl8SplatCmd { x0: 2, z0: 2, x1: 5, z1: 5, floor: 1, bend_u8: 50, ripple_u8: 90, surf_y: 500 },
        ];
        let mut pool = Wl8Pool::new(1, 1);
        pool.draw_frame(&splats);
        let (ubo, lru_rgba) = (&pool.ubo, &pool.rgba);
        let p0 = ubo.slots[0][0] as usize;
        let p1 = ubo.slots[0][1] as usize;
        assert_ne!(p0, p1);
        assert_eq!(lru_rgba[p0 * 256 + 2 * 16 + 2] & 0xFF, 200);
        assert_eq!(lru_rgba[p1 * 256 + 2 * 16 + 2] & 0xFF, 50);
        // Untouched pixel inside allocated tile must remain neutral 128 (0x8080)
        assert_eq!(lru_rgba[p0 * 256] & 0xFFFF, 0x8080);
    }

    #[test]
    fn t11b_g7_wl8_eviction_zero_aliasing_and_resident_parity() {
        // Stress > 128 unique logical tiles (258 tiles) to verify eviction clears old owners & prevents aliasing
        let mut splats = Vec::with_capacity(512);
        for i in 0..512usize {
            let corner = (i & 3) == 0;
            let cx = ((i * 19) % 240) as i32;
            let cz = ((i * 37) % 240) as i32;
            let sz = if corner { 1 } else { 4 };
            splats.push(Wl8SplatCmd {
                x0: cx,
                z0: cz,
                x1: cx + sz,
                z1: cz + sz,
                floor: (i & 1) as u8,
                bend_u8: (140 + (i % 90)) as u8,
                ripple_u8: (i & 255) as u8,
                surf_y: ((i & 1) as u16) * 400 + 100,
            });
        }
        let mut pool = Wl8Pool::new(1, 1);
        pool.draw_frame(&splats);
        let ubo = &pool.ubo;

        let mut phys_seen = [0u16; 128];
        let mut mapped = 0usize;
        for cell in 0..289usize {
            let expected_flag = ubo.slots[cell][0] != 0xFF || ubo.slots[cell][1] != 0xFF;
            assert_eq!(ubo.get_cell_flag(cell), expected_flag);
            for fl in 0..2usize {
                let p = ubo.slots[cell][fl];
                if p != 0xFF {
                    assert!(p < 128);
                    assert_eq!(phys_seen[p as usize], 0, "physical slot {p} aliased!");
                    phys_seen[p as usize] = 1;
                    mapped += 1;
                }
            }
        }
        assert_eq!(mapped, 128);

        // Also test <= 128 active tiles: 100% texel parity vs dense baseline, also in the tiles the last frame left
        let small_splats = &splats[..64];
        let mut dense_rgba = vec![0u32; 2 * 256 * 256];
        let mut dense_h = vec![0u16; 2 * 256 * 256];
        wl8_dense_baseline(small_splats, &mut dense_rgba, &mut dense_h);
        pool.draw_frame(small_splats);
        assert_eq!((pool.fallback_len, pool.overflow), (0, 0));
        assert!(pool.tables_agree());
        assert_eq!(pool.texels_wrong(&dense_rgba, &dense_h), 0);
    }

    /// One 1-texel splat at the corner of tile `t` of 512 (floor, row, column).
    fn wl8_tile_splat(t: usize, tag: usize) -> Wl8SplatCmd {
        let (x, z) = ((t % 16) as i32 * 16, (t / 16 % 16) as i32 * 16);
        Wl8SplatCmd { x0: x, z0: z, x1: x, z1: z, floor: (t / 256) as u8, bend_u8: 200, ripple_u8: tag as u8, surf_y: tag as u16 }
    }

    #[test]
    fn t28_g7_wl8_keeps_this_frames_tiles_and_evicts_the_oldest_use() {
        let mut pool = Wl8Pool::new(1, 1);
        let frame = |tiles: std::ops::Range<usize>| -> Vec<_> { tiles.map(|t| wl8_tile_splat(t, t)).collect() };
        let mapped = |p: &Wl8Pool, t: usize| p.ubo.slots[t / 16 % 16 * 17 + t % 16][t / 256] != 0xFF;
        // 128 + 16 tiles in one frame: the first 128 keep their tiles, 16 splats wait in the list, one more overflows.
        for (tiles, overflow) in [(144usize, 0u32), (145, 1)] {
            pool.draw_frame(&frame(0..tiles));
            assert_eq!((pool.fallback_len, pool.overflow), (16, overflow));
            assert!((0..128).all(|t| mapped(&pool, t)) && pool.tables_agree());
            let missing = (0..tiles).filter(|&t| {
                let want = (wl8_tile_splat(t, t).word(), t as u16);
                pool.sample(t / 256, t % 16 * 16, t / 16 % 16 * 16) != want
            });
            assert_eq!(missing.count(), overflow as usize);
        }
        // Tiles 0..64 are used again, tiles 64..128 are not: the next 64 new tiles take exactly those.
        pool.draw_frame(&frame(0..64));
        pool.draw_frame(&frame(300..364));
        assert!((0..64).all(|t| mapped(&pool, t)) && (300..364).all(|t| mapped(&pool, t)));
        assert!((64..128).all(|t| !mapped(&pool, t)) && pool.tables_agree());
        // Then the older half goes first, whatever the insertion order: 0..64 before 300..364.
        pool.draw_frame(&frame(400..410));
        assert_eq!((0..64).filter(|&t| mapped(&pool, t)).count(), 54);
        assert!((300..364).all(|t| mapped(&pool, t)));
        assert!((0..10).all(|t| !mapped(&pool, t)), "ties go by tile index");
    }

    #[test]
    fn t28b_g7_wl8_a_reset_pool_draws_like_a_new_one() {
        // 136 tiles, so every tile is in use and the fallback list too.
        let splats: Vec<_> = (0..136).map(|t| wl8_tile_splat(t * 3, t)).collect();
        let mut fresh = Wl8Pool::new(1, 1);
        let cold = fresh.draw_frame(&splats);
        let mut used = Wl8Pool::new(1, 1);
        used.draw_frame(&(0..100).map(|t| wl8_tile_splat(t * 5, 7)).collect::<Vec<_>>());
        used.draw_frame(&splats);
        // Without a reset the mapped tiles stay, which saves the 128 searches of 128 tiles.
        assert_eq!(used.draw_frame(&splats), cold - 128 * 128);
        used.reset();
        assert!(used.tables_agree() && used.ubo.slots.iter().flatten().all(|&p| p == 0xFF));
        assert_eq!(used.draw_frame(&splats), cold);
        assert_eq!((&used.ubo.slots, used.ubo.flags, used.ubo.epoch_rev), (&fresh.ubo.slots, fresh.ubo.flags, fresh.ubo.epoch_rev));
        assert_eq!((&used.rgba, &used.height, used.owner, used.last_use), (&fresh.rgba, &fresh.height, fresh.owner, fresh.last_use));
        assert_eq!((used.frame, used.dirty, used.fallback_len, used.overflow), (fresh.frame, fresh.dirty, 8, 0));
    }

    #[test]
    fn t29_g7_wl8_every_splatted_texel_is_found() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xE718);
        let mut pool = Wl8Pool::new(1, 1);
        let (mut dense_rgba, mut dense_h) = (vec![0u32; 2 * 65_536], vec![0u16; 2 * 65_536]);
        let mut with_fallback = 0;
        for _ in 0..200 {
            let splats: Vec<_> = (0..rng.next_u32() % 120)
                .map(|_| {
                    let [x, z] = [rng.next_u32() % 270, rng.next_u32() % 270].map(|v| v as i32 - 7);
                    let [w, h] = [rng.next_u32() % 20, rng.next_u32() % 6].map(|v| v as i32);
                    Wl8SplatCmd {
                        x0: x,
                        z0: z,
                        x1: x + w,
                        z1: z + h,
                        floor: (rng.next_u32() & 1) as u8,
                        bend_u8: rng.next_u32() as u8,
                        ripple_u8: rng.next_u32() as u8,
                        surf_y: rng.next_u32() as u16,
                    }
                })
                .collect();
            wl8_dense_baseline(&splats, &mut dense_rgba, &mut dense_h);
            pool.draw_frame(&splats);
            with_fallback += usize::from(pool.fallback_len > 0);
            assert!(pool.tables_agree());
            if pool.overflow == 0 {
                assert_eq!(pool.texels_wrong(&dense_rgba, &dense_h), 0);
            }
        }
        assert!(with_fallback > 10, "{with_fallback} frames used the list");
    }

    #[test]
    fn t30_g7_seat_claims_agree_out_of_range_and_on_a_repeat() {
        const SLOTS: usize = 2_048;
        let owned = |s: usize| if s == 7 * 4 + 2 { 5u64 } else { 0 };
        let mut base: Vec<_> = (0..SLOTS)
            .map(|s| BaselineSmartSlot64 {
                owner_actor64: owned(s),
                entity_id: (s / 4) as u32,
                slot_idx: (s % 4) as u8,
                page_epoch: 1,
                ..Default::default()
            })
            .collect();
        let mut v2: Vec<_> = (0..SLOTS)
            .map(|s| SmartObjectSlot16 {
                owner_actor64: owned(s),
                entity_id: (s / 4) as u32,
                slot_idx: (s % 4) as u8,
                flags: 0,
                page_epoch: 1,
            })
            .collect();
        let mut pages = vec![SpatialPageMeta16 { smart_obj_epoch: 1, ..Default::default() }; 32];
        let claim = |actor_id: u64, target_entity: u32, slot_idx: u8, priority: u8| ArbClaim16 {
            actor_id,
            target_entity,
            slot_idx,
            priority,
            fifo_seq: 0,
        };
        let claims = [
            claim(21, 10, 5, 1),
            claim(22, 511, 4, 1),
            claim(23, 512, 0, 1),
            claim(24, u32::MAX, 255, 1),
            // The occupant claims its own seat again, then a stronger rival asks for it.
            claim(5, 7, 2, 1),
            claim(6, 7, 2, 9),
            claim(25, 511, 3, 1),
        ];
        wl3_arbitrate_baseline(&claims, &mut base, &[1; 32], 3, &mut vec![0; SLOTS]);
        wl3_arbitrate_v2(&claims, &mut v2, &mut pages, 3, &mut vec![0; SLOTS]);
        for s in 0..SLOTS {
            let want = match s {
                30 => 5,
                2_047 => 25,
                _ => 0,
            };
            assert_eq!(base[s].owner_actor64, want, "slot {s}");
            assert_eq!(effective_smart_slot_owner(&v2[s], &pages), want, "slot {s}");
        }
    }

    #[test]
    fn t31_g7_grid_baseline_and_lanes_equal_all_pairs() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x6A1D);
        for n in [1usize, 9, 300, 700] {
            let mut agents: Vec<BaselineCrowdAgent64> = (0..n)
                .map(|_| BaselineCrowdAgent64 {
                    x: rng.f32_range(-30.0, 30.0),
                    z: rng.f32_range(-30.0, 30.0),
                    vx: rng.f32_range(-1.8, 1.8),
                    vz: rng.f32_range(-1.8, 1.8),
                    ..Default::default()
                })
                .collect();
            let want = wl2_l5_ttc_reference(&agents);
            let mut grid = CrowdGrid { cell_end: Vec::new(), order: Vec::new() };
            let work = wl2_l5_ttc_baseline(&mut agents, &mut grid);
            assert!(work <= 3 * n as u64 + (n * n) as u64);
            for (a, w) in agents.iter().zip(&want) {
                assert!((a.fx - w[0]).abs() < 0.02 && (a.fz - w[1]).abs() < 0.02, "{n} agents");
            }
            // The 8-wide path on the same agents. No count is a multiple of 8, so each has a padded last lane.
            let column = |f: fn(&BaselineCrowdAgent64) -> f32| agents.iter().map(f).collect::<Vec<f32>>();
            let (mut fx, mut fz) = (vec![f32::NAN; n], vec![f32::NAN; n]);
            wl2_l5_ttc_pres_scratch_v2(
                &column(|a| a.x),
                &column(|a| a.z),
                &column(|a| a.vx),
                &column(|a| a.vz),
                &mut vec![PresCrowdLane128::default(); n.div_ceil(8)],
                &mut vec![0; n],
                &mut vec![0; n],
                &mut vec![0; n],
                &mut [0; 512],
                &mut fx,
                &mut fz,
            );
            for ((x, z), w) in fx.iter().zip(&fz).zip(&want) {
                assert!((x - w[0]).abs() < 0.02 && (z - w[1]).abs() < 0.02, "{n} agents, 8-wide");
            }
        }
    }

    #[test]
    fn t32_g7_portal_cache_rows_come_from_the_graph() {
        let g = AcousticGraph32::build_skyscraper();
        let rooms = g.first_16_rooms();
        // Rooms 0-1-2 are 120 dm and 150 dm apart: 48 + 60 quarter metres, with losses 4 + 5.
        let row = rooms.pareto_row(0).0;
        assert_eq!((row[2][0].dist_q2, row[2][0].loss_db_q1, row[2][0].hops_and_flags & 3), (108, 9, 2));
        // One door at 4 half decibels is open to a whisper; the door 0-7 at 8 is not.
        assert_eq!((row[1][0].hops_and_flags & 4, row[7][0].hops_and_flags & 4), (4, 0));
        // Room 4 is four doors away, and room 8 has no way within three.
        assert!(!row[4][0].is_valid() && !row[8][0].is_valid());
        // Every room lists the same doors as the source graph.
        for u in 0..16 {
            for e in 0..rooms.deg[u] as usize {
                let v = rooms.to[u][e] as usize;
                assert_eq!(g.adj[u][v], (rooms.loss_db_q1[u][e] as u32) << 16 | rooms.dist_dm[u][e] as u32);
            }
        }
    }

    #[test]
    fn t33_g7_digest_covers_every_output() {
        let mut pool = Wl8Pool::new(1, 1);
        pool.draw_frame(&(0..140).map(|t| wl8_tile_splat(t, t)).collect::<Vec<_>>());
        let slots = [SmartObjectSlot16 { owner_actor64: 3, entity_id: 1, slot_idx: 2, flags: 1, page_epoch: 1 }; 2];
        let pages = [SpatialPageMeta16 { smart_obj_epoch: 1, ..Default::default() }];
        let (lean, push, rooms) = ([[0.5f32; 2]; 2], [0.25f32; 2], [[7u32; ROOM_COUNT_DA]; ROOM_COUNT_DA]);
        let out = || G7Output { lean: &lean, push: [&push, &push], slots: &slots, pages: &pages, pool: &pool, rooms: &rooms };
        let h = hash_g7(&out());
        let (mut l, mut p, mut r) = (lean, push, rooms);
        (l[1][1], p[1], r[31][30]) = (0.6, 0.3, 8);
        assert_ne!(hash_g7(&G7Output { lean: &l, ..out() }), h);
        assert_ne!(hash_g7(&G7Output { push: [&p, &push], ..out() }), h);
        assert_ne!(hash_g7(&G7Output { push: [&push, &p], ..out() }), h);
        assert_ne!(hash_g7(&G7Output { rooms: &r, ..out() }), h);
        let edits: [fn(&mut SmartObjectSlot16); 5] = [
            |s| s.owner_actor64 = 4,
            |s| s.entity_id = 2,
            |s| s.slot_idx = 3,
            |s| s.flags = 0,
            |s| s.page_epoch = 2,
        ];
        for edit in edits {
            let mut s = slots;
            edit(&mut s[1]);
            assert_ne!(hash_g7(&G7Output { slots: &s, ..out() }), h);
        }
        let edits: [fn(&mut Wl8Pool); 8] = [
            |p| p.ubo.slots[288][1] = 0,
            |p| p.ubo.flags[9] ^= 1,
            |p| p.rgba[32_767] ^= 1,
            |p| p.height[32_767] ^= 1,
            |p| p.dirty[1] ^= 1,
            |p| p.fallback[11].x1 ^= 1,
            |p| p.fallback[11].surf_y ^= 1,
            |p| p.overflow = 1,
        ];
        for (i, edit) in edits.into_iter().enumerate() {
            let mut q = Wl8Pool::new(1, 1);
            q.draw_frame(&(0..140).map(|t| wl8_tile_splat(t, t)).collect::<Vec<_>>());
            assert_eq!(hash_g7(&G7Output { pool: &q, ..out() }), h);
            edit(&mut q);
            assert_ne!(hash_g7(&G7Output { pool: &q, ..out() }), h, "edit {i}");
        }
    }

    #[test]
    fn t12_g7_wl13_piecewise_log_0_to_265m_and_0xffff_unreachable() {
        // 12.7 m vs 45 m vs 260 m must be strictly distinct (no 25.5 m u8 wrap!)
        let c_near = encode_dist_pwlog(127);
        let c_mid = encode_dist_pwlog(450);
        let c_far = encode_dist_pwlog(2600);
        assert!(c_near < c_mid && c_mid < c_far && c_far < 255);
        assert_eq!(decode_dist_pwlog_dm(c_near), Some(127));
        assert_eq!(decode_dist_pwlog_dm(c_mid), Some(450));
        assert_eq!(decode_dist_pwlog_dm(255), None);
        assert_eq!(pack_acoustic_entry(ACOUSTIC_INF, false), 0xFFFF);
        assert_ne!(pack_acoustic_entry((126 << 16) | 100, true), 0xFFFF);
    }

    #[test]
    fn t13_g7_wl13_incremental_door_open_close_exact_parity() {
        let mut g_fw = AcousticGraph32::build_skyscraper();
        let mut g_inc = g_fw.clone();
        let mut d_fw = [[ACOUSTIC_INF; ROOM_COUNT_DA]; ROOM_COUNT_DA];
        g_fw.full_floyd_warshall(&mut d_fw);
        let mut d_inc = d_fw;

        let seq = [
            (2, 10, ACOUSTIC_INF),
            (6, 14, ACOUSTIC_INF),
            (2, 10, (10 << 16) | 180),
            (10, 11, ACOUSTIC_INF),
            (10, 11, (6 << 16) | 180),
            (6, 14, (14 << 16) | 240),
        ];
        for (u, v, wn) in seq {
            let wo = g_inc.adj[u][v];
            g_fw.adj[u][v] = wn;
            g_fw.adj[v][u] = wn;
            g_inc.adj[u][v] = wn;
            g_inc.adj[v][u] = wn;
            g_fw.full_floyd_warshall(&mut d_fw);
            g_inc.incremental_single_edge(u, v, wo, wn, &mut d_inc);
            assert_eq!(d_fw, d_inc, "mismatch after toggling edge ({u},{v})");
        }
    }

    fn single_wave(k: f64, amp: f64, chop: f64, phi: f64) -> [GerstnerWaveF64; 8] {
        let mut waves = [(0., 0., 0., 0., 0., 0.); 8];
        waves[0] = (k, 0., amp, chop, 0., phi);
        waves
    }

    #[test]
    fn t14_g8_gerstner_50km_rebase_and_0_to_30mps_parity() {
        let (waves, _, _) = make_g8_waves(0.252);
        for speed in [0., 5., 15., 30.] {
            let mut st = PontoonState8::default();
            let mut pred = PontoonPredict20::default();
            for i in 0..3 {
                let tick = 2520 + i;
                let at = [-50_000. + speed * i as f64 * G8_DT, 50_000.];
                let o = [-50_048. + i as f64 * 128., 49_920.];
                let patch = G8Patch::new(o, tick, &waves, BandPolicy::FullBandStress).unwrap();
                let (h, _) = solve_pontoon_newton_v2::<false>(
                    [at[0] - o[0], at[1] - o[1]],
                    [(speed * G8_DT) as f32, 0.],
                    &mut st,
                    &mut pred,
                    &patch,
                    Shore::OPEN,
                    &mut G8Work::default(),
                )
                .unwrap();
                let want = solve_gerstner_f64_oracle(at, tick as f64 * G8_DT, &waves, |_| 1.).0;
                assert!((h as f64 - want).abs() <= 0.0001);
            }
        }
        let w50k = 50_000.123f64;
        assert!((w50k as f32 as f64 - w50k).abs() * 1000. > 1.);
    }

    #[test]
    fn t14b_g8_multi_tick_warm_start_and_soa8_cody_waite() {
        let xs = [-499.73f32, -123.45, -1.25, 0., 17.5, 199.9, 512.125, 793.28];
        let (s, c) = det_sin_cos_soa8(xs);
        for (i, &x) in xs.iter().enumerate() {
            let (sd, cd) = oracle_sc(x as f64);
            assert!((s[i] as f64 - sd).abs() < 1e-6 && (c[i] as f64 - cd).abs() < 1e-6);
        }
        for speed in [0., 5., 15., 30.] {
            let (_, h_err, _) = g8_chain(0.252, speed, 17);
            assert!(h_err <= 0.10);
        }
    }

    #[test]
    fn t15_g8_is7_nonfolding_smoothstep_negative_control() {
        // The separate maxima in the coarse 6 m estimate sum to 1.05.
        // They cannot coincide. The weighted bound peaks at .864 at t=.8.
        assert!(0.75 + 1.2 * 1.5 / 6. > 1.);
        let r = is7_damp_radius(1.2, 0.75).unwrap();
        for i in 0..=200 {
            let t = i as f64 / 200.;
            assert!(0.75 * t * t * (3. - 2. * t) + 1.2 * t * (1. - t) <= 0.86400000001);
            assert!(is7_smoothstep_damping(r * t as f32, r, 1.2, 0.75).2 <= 0.900001);
        }
        // A channel sampled at R/4 gives 52.734375 mm height error at R/8.
        let approx = (1. - f16_bits_to_f32(f32_to_f16_bits(1. - 5. / 32.))) * 0.5;
        assert_eq!(1500. * (approx - 11. / 256.), 52.734375);
    }

    /// Every tick counts for height and offset. Only an already warm
    /// predictor has a start error and a steady-state evaluation rate.
    fn g8_chain(l_target: f64, speed: f64, ticks: usize) -> (f64, f64, f64) {
        let (waves, _, _) = make_g8_waves(l_target);
        let (sa, ca) = det_sin_cos_f64(0.7);
        let (mut start_err, mut h_err, mut evals) = (0.0f64, 0.0f64, 0u64);
        let (mut st, mut pred) = (PontoonState8::default(), PontoonPredict20::default());
        let dx = [speed * ca * G8_DT, speed * sa * G8_DT].map(|v| v as f32);
        for i in 0..ticks {
            let tick = 720 + i as u64;
            let t = tick as f64 * G8_DT;
            let x = [50_020. + speed * ca * (t - 12.), -49_900. + speed * sa * (t - 12.)];
            let o = x.map(|v| det_floor_f64(v / 128. + 0.5) * 128.);
            let patch = G8Patch::new(o, tick, &waves, BandPolicy::FullBandStress).unwrap();
            let local = [0, 1].map(|a| x[a] - o[a]);
            let start = predict_offset(dx, st, pred);
            let mut work = G8Work::default();
            let (h, q) =
                solve_pontoon_newton_v2::<false>(local, dx, &mut st, &mut pred, &patch, Shore::OPEN, &mut work)
                    .unwrap();
            let (want, rest) = solve_gerstner_f64_oracle(x, t, &waves, |_| 1.);
            for j in 0..2 {
                assert!((q[j] + o[j] - rest[j]).abs() < G8_REST);
                assert!((st.d_prev_xz[j] as f64 - (q[j] - local[j])).abs() < 2e-7);
            }
            h_err = h_err.max((h as f64 - want).abs() * 1e3);
            if i > 0 {
                let e = [0, 1].map(|a| start[a] + x[a] - rest[a]);
                start_err = start_err.max(det_sqrt_f64(dot(e, e)));
                evals += work.waves;
            }
        }
        (start_err, h_err, evals as f64 / (ticks - 1) as f64)
    }

    #[test]
    fn t43_g8_cold_zero_predictor_must_earn_its_height() {
        for (k, phi) in [(1.49, 2.), (2.5, 0.93), (3., 2.), (3.16666, 0.6)] {
            let waves = single_wave(k, 0.3, 1., phi);
            let patch = G8Patch::new([0.; 2], 0, &waves, BandPolicy::Cook).unwrap();
            // Monotonicity follows from 0.3*k < 1. Independent bisection.
            let (mut lo, mut hi) = (-0.3, 0.3);
            for _ in 0..64 {
                let mid = (lo + hi) * 0.5;
                if mid + 0.3 * oracle_sc(k * mid + phi).1 < 0. {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let want = 0.3 * oracle_sc(k * hi + phi).0;
            // Replay the previous final extrapolation even when its last
            // update still left a large residual.
            let (mut q, mut old, mut last) = (0., 0., f64::INFINITY);
            for iter in 0..3 {
                let (s, c) = oracle_sc(k * q + phi);
                let r = q + 0.3 * c;
                let delta = -r / (1. - 0.3 * k * s) * if r.abs() > last { 0.5 } else { 1. };
                old = 0.3 * (s + c * k * delta);
                q += delta;
                last = r.abs();
                if iter == 0 && k == 1.49 {
                    assert!((old - want).abs() > 0.009);
                }
            }
            if k == 2.5 {
                assert!((old - want).abs() > 0.00023);
            }
            if k == 3. {
                assert!((old - want).abs() > 0.065);
            }
            let mut work = G8Work::default();
            let (h, q) = solve_pontoon_newton_v2::<false>(
                [0.; 2],
                [0.; 2],
                &mut PontoonState8::default(),
                &mut PontoonPredict20::default(),
                &patch,
                Shore::OPEN,
                &mut work,
            )
            .unwrap();
            assert!((q[0] - hi).abs() < G8_REST && (h as f64 - want).abs() < 0.0001);
            if k == 3. {
                assert_eq!(work.fallback, 1);
            }
            println!("k={k} cold old/new mm {:.6}/{:.6} {work:?}", (old - want) * 1000., (h as f64 - want) * 1000.);
        }
    }

    #[test]
    fn t44_g8_is7_cross_derivative_and_material_velocity() {
        let mut waves = single_wave(1., 0.3, 1., 0.);
        waves[0] = (0., 1., 0.3, 1., 2., 0.);
        let shore = Shore { distance: 6., normal: [1., 0.] };
        let patch = G8Patch::new([0.; 2], 0, &waves, BandPolicy::Cook).unwrap();
        let e = patch.eval([0.; 2], shore);
        assert!((e.j[2] - e.j[1] - 0.0375).abs() < 1e-12);
        let q = [0.5, 0.77];
        let e = patch.eval(q, shore);
        let (slope, velocity) = e.slope_velocity();
        // Independent forward parameterization, in physical (x,y,z) order.
        let point = |x: f64, z: f64, t: f64| {
            let a = (6. + x) / 12.;
            let w = 0.3 * a * a * (3. - 2. * a);
            let (s, c) = oracle_sc(z - 2. * t);
            [x, w * s, z + w * c]
        };
        let eps = 1e-5;
        for (dx, dz, dt) in [(eps, 0., 0.), (0., eps, 0.), (0., 0., eps)] {
            let hi = point(q[0] + dx, q[1] + dz, dt);
            let lo = point(q[0] - dx, q[1] - dz, -dt);
            let diff = [0, 1, 2].map(|j| (hi[j] - lo[j]) / (2. * eps));
            if dt != 0. {
                for i in 0..3 {
                    assert!((diff[i] - velocity[i]).abs() < 1e-8);
                }
            } else {
                let j = usize::from(dz != 0.);
                assert!((diff[0] - e.j[j]).abs() < 1e-8 && (diff[2] - e.j[j + 2]).abs() < 1e-8);
                assert!((diff[1] - e.dh[j]).abs() < 1e-8);
                assert!((diff[1] - dot(slope, [diff[0], diff[2]])).abs() < 1e-8);
            }
        }
    }

    #[test]
    fn t45_g8_phase_is_reduced_before_narrowing() {
        let k = 0.005f64;
        let x = 19999.0f64;
        let hi = k as f32;
        let lo = (k - hi as f64) as f32;
        let naive = hi * x as f32 + lo * x as f32;
        assert!((naive as f64 / k - x).abs() > 0.00097);
        let waves = single_wave(k, 1.5, 0., 0.);
        let want = 1.5 * oracle_sc(k * x).0;
        let got = G8Patch::new([0.; 2], 0, &waves, BandPolicy::Cook).unwrap().eval([x, 0.], Shore::OPEN);
        assert!((got.h - want).abs() < 1e-11);
        assert!((1.5 * oracle_sc(naive as f64).0 - want).abs() > 6e-6);

        // Round-to-nearest remainders computed with 80-place decimal arithmetic
        // on each exact binary64 input: (omega * tick / 60) remainder_near tau.
        for (omega, tick, want) in [
            (2.718281828459045, 75738240000, -0.43584605899169965),
            (31.99999999999999, 137438953471, 0.5416898066452983),
            (-23.125, 75738240000, 1.8344605883576286),
            (32., 137438953472, 1.0750475540411315),
            (3.1, 2160000, -1.9374261238118058),
        ] {
            assert!((tick_phase(omega, tick) - want).abs() < 2e-14);
        }

        // Same 40-year seek with an oblique wave at L = 0.934. The golden
        // offsets come from 180 bisections of s + b cos(theta(x) + |k| s)
        // on [-b, b] in 80-digit decimal arithmetic, then u = k s / |k|.
        let mut waves = [(0., 0., 0., 0., 0., 0.); 8];
        waves[0] = (3.123456789, -6.789123, 0.5, 0.25, 31.99999999999999, -2.125);
        let offset = [-0.03121914279329679, 0.06785770212179345];
        let height = -0.40091290597338856;
        for origin in [[-50_048., 49_920.], [-49_920., 50_048.], [-30_080., 49_920.]] {
            let patch = G8Patch::new(origin, 75_738_240_000, &waves, BandPolicy::Cook).unwrap();
            let x = [-50000.123456 - origin[0], 49999.7654321 - origin[1]];
            let e = patch.eval([x[0] + offset[0], x[1] + offset[1]], Shore::OPEN);
            assert!((e.h - height).abs() < 2e-9);
            for j in 0..2 {
                assert!((e.d[j] + offset[j]).abs() < 2e-9);
            }
            let (actual, _, _) = g8_surface(&patch, x, Shore::OPEN).unwrap();
            assert!((actual - height).abs() < G8_HEIGHT);
        }
    }

    #[test]
    fn t46_g8_directional_cook_tightens_only_when_justified() {
        let mut waves = single_wave(1., 0.45, 1., 0.);
        waves[1] = (0., 1., 0.45, 1., 0., 0.);
        let ortho = SeaBounds::check(&waves, BandPolicy::Cook).unwrap();
        assert!((ortho.radius - 27.).abs() < 1e-12);
        assert!((ortho.l - 0.45).abs() < 2e-10);
        waves[1] = waves[0];
        let parallel = SeaBounds::check(&waves, BandPolicy::Cook).unwrap();
        assert!((parallel.l - 0.90).abs() < 2e-10);
        let iterations = |factor: f64| {
            let mut b = 0.9;
            let mut n = 0;
            while b > 0.00005 {
                b *= factor;
                n += 1;
            }
            n
        };
        assert_eq!([ortho.l, parallel.l, 0.95].map(iterations), [13, 93, 192]);

        // A partial step does not cancel the linear residual.
        let (q_err, h_err) = step_bound([0.001, 0.], [1., 0., 0., 1.], [-0.0005, 0.], ortho);
        assert!(q_err > G8_REST && h_err > G8_HEIGHT);
        let short = SeaBounds::check(&single_wave(8., 0.4, 0., 0.), BandPolicy::Cook).unwrap();
        assert!(short.mh > 25. && short.md < 1e-8);
        assert!(step_bound([0.002, 0.], [1., 0., 0., 1.], [-0.002, 0.], short).1 > G8_HEIGHT);
    }

    #[test]
    fn t47_g8_malformed_cook_and_no_partial_publication() {
        let good = single_wave(1., 0.45, 1., 0.);
        for w in [
            (1., 0., 0.95, 1., 0., 0.),
            (0., 0., 0.1, 1., 0., 0.),
            (9., 0., 0.1, 1., 0., 0.),
            (1., 0., 0.1, 1., f64::NAN, 0.),
            (1., 0., 0.1, 1., 0., f64::INFINITY),
            (1., 0., 0.1, 1., 33., 0.),
            (0.001, 0., 1.5, 3., 0., 0.),
            (4., 0., 1.25, 0., 0., 0.),
        ] {
            let mut bad = good;
            bad[0] = w;
            assert!(SeaBounds::check(&bad, BandPolicy::Cook).is_none());
        }
        assert!(is7_damp_radius(f32::MAX, 0.9).is_none());
        assert!(G8Patch::new([0., 65537.], 0, &good, BandPolicy::Cook).is_none());
        assert!(G8Patch::new([0.; 2], (1 << 37) + 1, &good, BandPolicy::Cook).is_none());
        let patch = G8Patch::new([0.; 2], 0, &good, BandPolicy::Cook).unwrap();
        let stale = PontoonState8 { d_prev_xz: [0.5, 0.25] };
        let prior = PontoonPredict20 { jacobian: [1., 0., 1.], d_dt: [0.1, 0.2] };
        for (x, shore) in [
            (f64::NAN, Shore::OPEN),
            (21001., Shore::OPEN),
            (0., Shore { distance: 1., normal: [1., 1.] }),
            (0., Shore { distance: f64::NAN, normal: [1., 0.] }),
        ] {
            let (mut st, mut pred) = (stale, prior);
            assert!(solve_pontoon_newton_v2::<false>(
                [x, 0.],
                [0.; 2],
                &mut st,
                &mut pred,
                &patch,
                shore,
                &mut G8Work::default()
            )
            .is_none());
            assert_eq!((st, pred), (stale, prior));
        }
        // Worst allowed fallback recurrence, irrespective of the fast path.
        let mut bound = 10.;
        for _ in 0..G8_FALLBACK {
            bound = 0.975 * bound + G8_EVAL;
        }
        assert!(bound < G8_REST && 4.251 * bound + G8_EVAL < G8_HEIGHT);
    }

    #[test]
    fn t48_g8_all_512_nodes_take_bounded_recovery() {
        let waves = single_wave(3., 0.3, 1., 2.);
        let patch = G8Patch::new([0.; 2], 0, &waves, BandPolicy::Cook).unwrap();
        let mut work = G8Work::default();
        let mut worst = 0.0f64;
        for i in 0..G8_NODES {
            let x = [(i as f64 - 256.) / 100000., i as f64 / 4.];
            let (h, _) = solve_pontoon_newton_v2::<false>(
                x,
                [0.; 2],
                &mut PontoonState8::default(),
                &mut PontoonPredict20::default(),
                &patch,
                Shore::OPEN,
                &mut work,
            )
            .unwrap();
            let want = solve_gerstner_f64_oracle(x, 0., &waves, |_| 1.).0;
            worst = worst.max((h as f64 - want).abs());
        }
        println!("all-cold {work:?}, worst {:.6} mm", worst * 1e3);
        assert_eq!(work.fallback, G8_NODES as u64);
        assert!(work.waves <= (G8_NODES * 8 * (4 + G8_FALLBACK)) as u64 && worst < 0.0001);
    }

    #[test]
    fn t49_g8_legal_eight_band_ice_collar_crossing_at_10_hours() {
        let (mut waves, _, _) = make_g8_waves(0.65);
        // Historical stress is deliberately *not* admitted by the visual cook.
        assert!(SeaBounds::check(&waves, BandPolicy::Cook).is_none());
        for wave in &mut waves[4..] {
            wave.2 *= 0.125;
        }
        let sea = SeaBounds::check(&waves, BandPolicy::Cook).unwrap();
        let (mut st, mut pred) = (PontoonState8::default(), PontoonPredict20::default());
        let mut worst = 0.0f64;
        for i in 0..180 {
            let tick = 2160000 + i;
            let origin = if i < 90 { [-50_048., 49_920.] } else { [-49_920., 50_048.] };
            let patch = G8Patch::new(origin, tick, &waves, BandPolicy::Cook).unwrap();
            let shore = Shore { distance: origin[0] + 50_000., normal: [1., 0.] };
            let x = [-50_012. + i as f64 * 0.5, 50_000.];
            let dx = [0.5, 0.];
            let p = [0, 1].map(|j| x[j] - origin[j]);
            let (h, _) =
                solve_pontoon_newton_v2::<false>(p, dx, &mut st, &mut pred, &patch, shore, &mut G8Work::default())
                    .unwrap();
            let want = solve_gerstner_f64_oracle(x, tick as f64 / 60., &waves, |q| {
                let z = ((q[0] + 50_000.) / sea.radius).clamp(0., 1.);
                3. * z * z - 2. * z * z * z
            })
            .0;
            worst = worst.max((h as f64 - want).abs());
            if i <= 24 {
                assert_eq!(h, 0.);
            }
        }
        println!("10-hour crossing worst {:.6} mm", worst * 1e3);
        assert!(worst < 0.0001);
    }

    #[test]
    fn t50_g8_oblique_storm_with_stale_seed_and_zero_chop_ripple() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x8060);
        let (mut st, mut pred) = (PontoonState8::default(), PontoonPredict20::default());
        let mut worst = 0.0f64;
        let mut work = G8Work::default();
        for i in 0..2048 {
            let mut waves = single_wave(3., 0.3, 1., rng.f32_range(-3., 3.) as f64);
            waves[1] = (0.8, 0.6, 0.0499, 1., 1., rng.f32_range(-3., 3.) as f64);
            waves[2] = (0., -8., 0.33, 0., 11., rng.f32_range(-3., 3.) as f64);
            let sea = SeaBounds::check(&waves, BandPolicy::Cook).unwrap();
            let shore = Shore { distance: rng.f32_range(-3., 42.) as f64, normal: [0.6, 0.8] };
            let x = [rng.f32_range(-2., 2.) as f64, rng.f32_range(-2., 2.) as f64];
            let patch = G8Patch::new([0.; 2], i, &waves, BandPolicy::Cook).unwrap();
            if i % 8 == 0 {
                st.d_prev_xz = [5.0, -3.];
            }
            let (h, _) =
                solve_pontoon_newton_v2::<false>(x, [0.3, 0.4], &mut st, &mut pred, &patch, shore, &mut work).unwrap();
            let want = solve_gerstner_f64_oracle(x, i as f64 / 60., &waves, |q| {
                let a = ((shore.distance + 0.6 * q[0] + 0.8 * q[1]) / sea.radius).clamp(0., 1.);
                a * a * (3. - 2. * a)
            })
            .0;
            worst = worst.max((h as f64 - want).abs());
        }
        println!("storm {work:?}, worst {:.6} mm", worst * 1e3);
        assert!(work.picard > 0 && work.fallback > 0 && worst < 0.0001);
    }

    #[test]
    fn t51_g8_quadrant_ties_and_large_negative_phases() {
        let mut worst = 0.0f64;
        for i in -166885..=166885 {
            let tie = (i as f64 + 0.5) * std::f64::consts::FRAC_PI_2;
            for x in [tie, f64::from_bits(tie.to_bits() - 1), f64::from_bits(tie.to_bits() + 1), 0.731 * i as f64] {
                let (a, b) = g8_sin_cos(x);
                let (s, c) = oracle_sc(x);
                worst = worst.max((a - s).abs()).max((b - c).abs());
            }
        }
        println!("quadrant sweep max abs {worst:e}");
        assert!(worst < 1e-10);
    }

    #[test]
    fn t52_g8_restored_first_tick_matches_continuous_state() {
        let (scene, _) = G8Scene::new();
        let mut fast = G8Nodes::new();
        let mut direct = G8Nodes::new();
        for tick in -60..0 {
            g8_tick::<false>(&scene, tick, &mut fast);
            g8_tick::<true>(&scene, tick, &mut direct);
        }
        let mut restored = G8Nodes::new();
        restored.states.copy_from_slice(&fast.states);
        restored.predict.copy_from_slice(&fast.predict);
        for tick in 0..3 {
            let a = g8_tick::<false>(&scene, tick, &mut fast);
            let b = g8_tick::<false>(&scene, tick, &mut restored);
            assert_eq!(a.waves, b.waves);
            assert_eq!(hash_g8(&restored), hash_g8(&fast));
            g8_tick::<true>(&scene, tick, &mut direct);
            for i in 0..G8_NODES {
                assert!((fast.heights[i] - direct.heights[i]).abs() <= 0.000041);
            }
        }
        assert!(g8_surface_control());
    }

    #[test]
    fn t34_g8_predictor_starts_within_a_centimetre_for_1800_ticks() {
        for speed in [0.0, 15.0, 30.0] {
            let (start_err, h_err, evals) = g8_chain(0.252, speed, 1_800);
            println!("{speed} m/s: start {start_err:.5} m, height {h_err:.4} mm, {evals:.2} waves a tick");
            assert!(start_err < 0.01, "{speed} m/s: starts {start_err} m off");
            assert!(h_err <= 0.10, "{speed} m/s: height {h_err} mm off");
            // One look at the 8 waves is the least a tick can cost.
            assert!((8.0..16.0).contains(&evals), "{speed} m/s: {evals} waves a tick");
        }
    }

    #[test]
    fn t35_g8_heights_hold_in_a_steep_sea() {
        for l in [0.45, 0.65] {
            let (_, h_err, evals) = g8_chain(l, 15.0, 600);
            println!("steepness {l}: height {h_err:.4} mm, {evals:.2} waves a tick");
            assert!(h_err <= 0.10, "steepness {l}: height {h_err} mm off");
        }
    }

    #[test]
    fn t36_g8_damp_radius_never_lets_a_sea_fold() {
        for l in (50..95).map(|i| i as f32 * 0.01) {
            for d in [0.0f32, 0.3, 1.0, 1.4, 4.0] {
                let r = is7_damp_radius(d, l).unwrap();
                for i in 0..=200 {
                    let l_eff = is7_smoothstep_damping(r * i as f32 / 200.0, r, d, l).2;
                    assert!(l_eff <= (0.5 * (1.0 + l)).max(0.90) + 1e-6, "steepness {l}, reach {d}: {l_eff}");
                }
            }
        }
        // A cook error, never a radius.
        for (d, l) in [(1.0, 0.95), (1.0, 1.2), (1.0, f32::NAN), (1.0, -0.1), (f32::NAN, 0.5), (f32::INFINITY, 0.5)] {
            assert_eq!(is7_damp_radius(d, l), None, "reach {d}, steepness {l}");
        }
    }

    #[test]
    fn t37_g8_sine_lanes_keep_their_absolute_error() {
        let mut worst = 0.0f64;
        for i in 0..50_000u32 {
            let x = (i as f64 / 25_000.0 - 1.0) * 1e5;
            let xs: [f32; 8] = std::array::from_fn(|k| (x + k as f64 * 0.41) as f32);
            let (s, c) = det_sin_cos_soa8(xs);
            for k in (0..8).filter(|&k| xs[k].abs() <= 1e5) {
                let (sd, cd) = det_sin_cos_f64(xs[k] as f64);
                worst = worst.max((s[k] as f64 - sd).abs()).max((c[k] as f64 - cd).abs());
            }
        }
        assert!(worst <= 1.2e-7, "{worst:e}");
    }

    #[test]
    fn t38_g8_digest_covers_every_output() {
        let mut n = G8Nodes::new();
        n.predict[3].d_dt = [1.0, 2.0];
        let h = hash_g8(&n);
        let edits: [fn(&mut G8Nodes); 8] = [
            |n| n.states[511].d_prev_xz[1] = 0.1,
            |n| n.predict[511].jacobian[2] = 0.1,
            |n| n.predict[0].jacobian[1] = 0.1,
            |n| n.predict[3].d_dt[1] = 2.1,
            |n| n.heights[511] = 0.1,
            |n| n.heights[0] = 0.1,
            |n| n.heave[63] = 0.1,
            |n| n.pitch[63] = 0.1,
        ];
        for (i, edit) in edits.into_iter().enumerate() {
            let mut m = n.clone();
            edit(&mut m);
            assert_ne!(hash_g8(&m), h, "edit {i}");
        }
    }

    #[test]
    fn t16_g8_water_surface_state_4state_at_zero() {
        let dry = classify_water_surface_sample(false, true, false, 0.0, 1.0);
        let liq = classify_water_surface_sample(true, true, false, 0.0, 1.0);
        let frz = classify_water_surface_sample(true, true, true, 0.0, 1.0);
        let unr = classify_water_surface_sample(true, false, false, 0.0, 1.0);
        assert_eq!(dry.state, WaterSurfaceState::Dry);
        assert_eq!(liq.state, WaterSurfaceState::Liquid);
        assert_eq!(frz.state, WaterSurfaceState::Frozen);
        assert_eq!(unr.state, WaterSurfaceState::Unready);
        assert_eq!(dry.surface_y, 0.0);
        assert_eq!(liq.surface_y, 0.0);
    }

    #[test]
    fn t17_g9_froxel_partial_slice_tau4_and_xy_order() {
        let lo = [0u16; 4];
        let hi = [f32_to_f16_bits(1.0 - det_exp_f32(-4.0)), 0, 0, f32_to_f16_bits(4.0)];
        let got = froxel_eval_2edge_tap(lo, hi, 0.5).unwrap();
        assert!((got[0] - 0.864_665).abs() < 2e-3);
        assert!((got[0] - 0.490_842).abs() > 0.3); // Distinct from naive linear!

        // XY exponentiate-before-weighting parity (test_m7_fog_receiver.py)
        let weights = [0.375f32, 0.125, 0.375, 0.125];
        let depths = [0.0f32, 0.125, 1.0, 4.0];
        let mut weighted_sum = 0.0f32;
        for i in 0..4 {
            let hi_i = [f32_to_f16_bits(1.0 - det_exp_f32(-depths[i])), 0, 0, f32_to_f16_bits(depths[i])];
            let val = froxel_eval_2edge_tap(lo, hi_i, 0.5).unwrap()[0];
            weighted_sum += weights[i] * val;
        }
        assert!((weighted_sum - 0.263_207).abs() < 2e-3);
    }

    #[test]
    fn t18_g9_froxel_neg_zero_accepted_and_neg_one_sentinel_rejected() {
        let lo = [0u16; 4];
        // -0.0 in f16 (0x8000) must canonicalize to +0.0 and be accepted
        let hi_nz = [0, 0, 0, 0x8000u16];
        assert!(froxel_eval_2edge_tap(lo, hi_nz, 0.5).is_some());
        // -1.0 invalid sentinel must be rejected
        let hi_n1 = [0, 0, 0, f32_to_f16_bits(-1.0)];
        assert!(froxel_eval_2edge_tap(lo, hi_n1, 0.5).is_none());
        // NaN & > 496.0 must also be rejected
        assert!(froxel_eval_2edge_tap(lo, [0, 0, 0, 0x7E00], 0.5).is_none());
        assert!(froxel_eval_2edge_tap(lo, [0, 0, 0, f32_to_f16_bits(500.0)], 0.5).is_none());
    }

    #[test]
    fn t19_g9_bug_m6_02_sea_plane_character_depth_fix() {
        // Character behind sea (char=8m, sea=4m): water share 1.0 must win (fixes BUG-M6-02!)
        assert_eq!(resolve_fog_receiver_share_v2(16.0, None, Some(4.0), Some(8.0), 0.25), (4.0, 1.0));
        // Character in front of sea (char=2m, sea=4m): character share 0.25 applies
        assert_eq!(resolve_fog_receiver_share_v2(16.0, None, Some(4.0), Some(2.0), 0.25), (2.0, 0.25));
        // Character behind inland lake rest depth
        assert_eq!(resolve_fog_receiver_share_v2(16.0, Some(6.0), Some(4.0), Some(8.0), 0.25), (4.0, 1.0));
    }

    #[test]
    fn t19b_g9_froxel_tile_deactivation_clear_and_transmittance_parity() {
        let mut mask = FroxelActiveMask24::default();
        mask.words[0] = 0b11; // macro-tiles 0 and 1 active
        let mut prev_mask = FroxelActiveMask24::default();
        let mut lamp_mask = [0u8; 144];
        lamp_mask[0] = 1;
        lamp_mask[1] = 1;
        let prev_z = vec![16u8; FOG_W * FOG_H];
        let mut dense_vol = vec![[0.0f32; 4]; DENSE_FOG_W * DENSE_FOG_H * DENSE_FOG_SLICES];
        let mut sparse_vol = vec![[0u16; 4]; FOG_W * FOG_H * FOG_EDGES];

        froxel_dense_baseline(&mut dense_vol, &lamp_mask);
        froxel_sparse_active_v2(&mask, &mut prev_mask, &lamp_mask, &mut sparse_vol, &prev_z);
        assert!(sparse_vol[FOG_EDGES + 16][0] != 0);

        // Verify transmittance & inscatter parity on active tile 1
        let col = 1 * 4 + 1;
        let sb = col * FOG_EDGES;
        let mut tau_v2 = 0.0f32;
        for z in 1..=16usize {
            tau_v2 += f16_bits_to_f32(sparse_vol[sb + z][3]);
        }
        let db = (2 * DENSE_FOG_W + 2 * 4 + 2) * DENSE_FOG_SLICES;
        let mut tau_base = 0.0f32;
        for z in 0..32usize {
            tau_base += dense_vol[db + z][3];
        }
        assert!((det_exp_f32(-tau_v2) - det_exp_f32(-tau_base)).abs() < 1e-3);
        assert!((f16_bits_to_f32(sparse_vol[sb + 16][0]) - dense_vol[db + 31][0]).abs() < 3e-3);

        // Deactivate macro-tile 0 on next frame -> must clear cleanly to 0
        mask.words[0] = 0b10;
        lamp_mask[0] = 0;
        froxel_sparse_active_v2(&mask, &mut prev_mask, &lamp_mask, &mut sparse_vol, &prev_z);
        for dy in 0..4usize {
            for dx in 0..4usize {
                let col_idx = dy * FOG_W + dx;
                let base = col_idx * FOG_EDGES;
                for z in 0..FOG_EDGES {
                    assert_eq!(sparse_vol[base + z], [0, 0, 0, 0], "stale fog in deactivated tile 0");
                }
            }
        }
    }

    #[test]
    fn t20_g9_shelter_128b_super_tile_and_void_cut_parity() {
        let mut plane = vec![0u64; (64 * 16 * 64 * 2) / 64];
        let mut sm = ShelterSuperMask128::default();
        // Building A [0,16) minus courtyard void [4,12) inside super-tile (0,0,0) & (1,0,0)
        let obbs = [
            Wl12Obb32 { min_xyz: [0.0, 0.0, 0.0], is_void: 0, max_xyz: [16.0, 8.0, 8.0], room_id: 1 },
            Wl12Obb32 { min_xyz: [4.0, 0.0, 0.0], is_void: 1, max_xyz: [12.0, 8.0, 8.0], room_id: 1 },
        ];
        shelter_super_set(&mut sm, 0, 2);
        shelter_super_set(&mut sm, 1, 2);
        for cz in 0..8usize {
            for cx in 0..16usize {
                shelter_plane_set(&mut plane, shelter_cell_idx(cx, 1, cz), 2);
            }
        }
        let probes = [[2.0, 1.5, 4.0], [8.0, 1.5, 4.0], [14.0, 1.5, 4.0], [30.0, 1.5, 4.0]];
        let mut ref_o = [false; 4];
        let mut v2_o = [false; 4];
        query_shelter_dense_obbs(&probes, &obbs, &mut ref_o);
        query_shelter_super_v2(&probes, &sm, &plane, &obbs, &mut v2_o);
        assert_eq!(ref_o, [true, false, true, false]);
        assert_eq!(v2_o, ref_o);
    }

    #[test]
    fn t21_g9_wind_50km_tiebreak_and_4500m_shear() {
        let prof = SimWindProfile32 {
            base_wind_q8: [2560, 0, 0],
            gust_amp_q8: 256,
            alt_shear_lut_q8: [256, 320, 384, 448, 512, 576, 640, 768],
            realm_surface_mode: 0,
            weather_rev_lo: 1,
            gust_phase_q16: 0,
            thermal_updraft_q8: 0,
            ekman_veer_q8: 0,
        };
        assert_eq!(prof.sample_wind_q8(-200, false, [0, 0, 0])[0], 2560); // negative alt clamps cleanly to band 0
        assert_eq!(prof.sample_wind_q8(600, false, [0, 0, 0])[0], 3160); // 600/640 of the way to knot 1
        assert_eq!(prof.sample_wind_q8(4500, false, [0, 0, 0])[0], 7680); // held at the last knot
        assert_eq!(SimWindProfile32::from_pod_bytes(&prof.to_pod_bytes()), Some(prof));
        let vac = SimWindProfile32 { realm_surface_mode: 1, ..prof };
        assert_eq!(vac.sample_wind_q8(1000, false, [100, 100, 100]), [0, 0, 0]);
        // Exact D15 L170 +-50 km tie-break vector
        let vols = [
            WindVol64 { center: [-50_000.0 - 1.0, 0.0, 0.0], radius: 4.0, reach: 1.0, zone_id: 10 },
            WindVol64 { center: [-50_000.0 + 1.0, 0.0, 0.0], radius: 4.0, reach: 1.0, zone_id: 20 },
        ];
        assert_eq!(select_top4_wind_volumes([-50_000.0 + 0.001, 0.0, 0.0], &vols)[0].0, 20);
        assert_eq!(select_top4_wind_volumes([-50_000.0 + (1.0 / 33_554_432.0), 0.0, 0.0], &vols)[0].0, 10);
    }

    #[test]
    fn t22_g9_w6_ring_0x8000_open_sky_and_sky_island_clamp() {
        // Negative control: 0x0000 is solid 0.0 m ceiling, 0x8000 is Open Sky!
        assert!(w6_decode_ceiling_m(0x0000, 0.0, -0.5).is_some());
        assert!(w6_decode_ceiling_m(W6_OPEN_SKY_U16, 0.0, -0.5).is_none());
        // +2,500 m BS3 sky island must not shelter 0 m sea-level forest (> 128 m vertical clamp)
        let sky_raw = det_round_rne_i32(2500.0) as u16; // e.g. local roof inside +2500 m slab
        assert!(w6_decode_ceiling_m(sky_raw, 2500.0, 1.0).is_none());
        assert!(w6_decode_ceiling_m(48, 0.0, f32::NAN).is_none());
        assert_eq!(w6_slot_index(-1, -1), w6_slot_index(2, 2)); // Euclidean modulo
    }

    #[test]
    fn t39_g9_w6_low_roof_stays_under_an_island_or_a_tall_roof() {
        let hut = (2.0f32, 2.0, 6.0, 6.0, 3.0);
        let ring_of = |roofs: &[W6Roof]| {
            let mut ring = W6Ring::new();
            assert_eq!(ring.move_to([0, 0], roofs, |_, _| 0.0, |_| 0.0), 9);
            ring
        };
        let island = [hut, (0.0, 0.0, 30.0, 30.0, 2_500.0)];
        let ring = ring_of(&island);
        assert_eq!(ring.ceiling_m([4.5, 1.0, 4.5], &island), Some(3.0));
        // Beside the hut the island is no roof, for the CPU or for the GPU.
        assert_eq!(ring.ceiling_m([20.5, 1.0, 20.5], &island), None);
        assert_eq!(ring.tiles[w6_slot_index(0, 0)][20 * 32 + 20], W6_OPEN_SKY_U16);

        let hall = [hut, (0.0, 0.0, 30.0, 30.0, 150.0)];
        let ring = ring_of(&hall);
        assert_eq!(ring.ceiling_m([4.5, 1.0, 4.5], &hall), Some(3.0));
        // Above the hut only the tall bit finds the 150 m roof.
        assert_eq!(ring.ceiling_m([4.5, 100.0, 4.5], &hall), Some(150.0));
        assert_eq!(ring.ceiling_m([4.5, 151.0, 4.5], &hall), None);
        assert_eq!(ring.tall[w6_slot_index(0, 0)].iter().map(|w| w.count_ones()).sum::<u32>(), 900);

        // Rounded up, so that no drop falls through the top.
        let rough = [(2.0f32, 2.0, 6.0, 6.0, 3.03)];
        assert_eq!(ring_of(&rough).ceiling_m([4.5, 1.0, 4.5], &rough), Some(3.0625));
        // The floor of a terrace 200 m up counts from there, not from the slab.
        let high = [(0.0f32, 0.0, 30.0, 30.0, 210.0), (0.0, 0.0, 30.0, 30.0, 150.0)];
        let mut ring = W6Ring::new();
        ring.move_to([0, 0], &high, |_, _| 200.0, |_| 128.0);
        assert_eq!(ring.ceiling_m([4.5, 201.0, 4.5], &high), Some(210.0));
        // Outside the ring the live query answers, and a position that is not finite is open.
        let far = [(500.0f32, 500.0, 510.0, 510.0, 4.0)];
        assert_eq!(ring_of(&far).ceiling_m([505.0, 1.0, 505.0], &far), Some(4.0));
        for bad in [[f32::NAN, 1.0, 4.5], [4.5, f32::NAN, 4.5], [4.5, 1.0, f32::INFINITY]] {
            assert_eq!(ring_of(&island).ceiling_m(bad, &island), None);
        }
    }

    #[test]
    fn t40_g9_w6_ring_moves_equal_a_full_rebuild() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x3636);
        let roofs: Vec<W6Roof> = (0..400)
            .map(|i| {
                let (x, z) = (rng.f32_range(-150.0, 150.0), rng.f32_range(-150.0, 150.0));
                let y = if i % 5 == 0 { rng.f32_range(140.0, 2_600.0) } else { rng.f32_range(1.0, 120.0) };
                (x, z, x + rng.f32_range(2.0, 25.0), z + rng.f32_range(2.0, 25.0), y)
            })
            .collect();
        let floor = |x: f32, z: f32| (x + z) * 0.05;
        let slab = |c: [i32; 2]| (c[0] + c[1]) as f32;
        let mut ring = W6Ring::new();
        // First fill, one axial step, one diagonal step, no step, a jump.
        for (cell, cooked) in [([0, 0], 9), ([1, 0], 3), ([2, -1], 5), ([2, -1], 0), ([-3, 3], 9)] {
            assert_eq!(ring.move_to(cell, &roofs, floor, slab), cooked, "{cell:?}");
            let mut full = W6Ring::new();
            full.move_to(cell, &roofs, floor, slab);
            full.header.rev = ring.header.rev;
            assert!(ring == full, "{cell:?}");
        }
        assert_eq!(ring.header.rev, 4);
    }

    #[test]
    fn t41_g9_shelter_queries_outside_the_block_are_exact() {
        let room = |min: [f32; 3], max: [f32; 3], is_void: u32| Wl12Obb32 { min_xyz: min, is_void, max_xyz: max, room_id: 0 };
        let obbs = [
            room([0.0, 0.0, 0.0], [8.0, 8.0, 8.0], 0),
            room([100.0, 0.0, 100.0], [102.0, 4.0, 102.0], 0),
            room([40.0, 3.0, 40.0], [55.5, 20.0, 55.25], 0),
            room([44.0, 3.0, 44.0], [50.0, 20.0, 47.5], 1),
        ];
        let (plane, sm) = build_shelter_block(&obbs);
        let mut probes = vec![
            [-5.0f32, 1.0, 4.0],
            [101.0, 1.0, 101.0],
            [f32::NAN, 1.0, 4.0],
            [4.0, f32::NAN, 4.0],
            [4.0, 1.0, f32::INFINITY],
            [63.999, 1.0, 64.0],
            [41.0, 18.0, 41.0],
        ];
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x5E17);
        for _ in 0..20_000 {
            probes.push([rng.f32_range(-20.0, 110.0), rng.f32_range(-5.0, 25.0), rng.f32_range(-20.0, 110.0)]);
        }
        let (mut want, mut got) = (vec![false; probes.len()], vec![false; probes.len()]);
        query_shelter_dense_obbs(&probes, &obbs, &mut want);
        query_shelter_super_v2(&probes, &sm, &plane, &obbs, &mut got);
        assert_eq!(want[..7], [false, true, false, false, false, false, true]);
        assert_eq!(got, want);
    }

    #[test]
    fn t42_g9_digest_covers_every_output() {
        let mut fog = vec![[0u16; 4]; FOG_W * FOG_H * FOG_EDGES];
        let mut active = FroxelActiveMask24 { words: [1, 2, 3] };
        let mut sheltered = vec![false; 64];
        let digest = |f: &[[u16; 4]], a: &FroxelActiveMask24, s: &[bool]| hash_g9(&G9Output { fog: f, active: a, sheltered: s });
        let h = digest(&fog, &active, &sheltered);
        for (i, c) in [(0, 0), (0, 3), (FOG_EDGES * 700 + 11, 1), (FOG_W * FOG_H * FOG_EDGES - 1, 2)] {
            fog[i][c] = 1;
            assert_ne!(digest(&fog, &active, &sheltered), h, "froxel {i} channel {c}");
            fog[i][c] = 0;
        }
        sheltered[63] = true;
        assert_ne!(digest(&fog, &active, &sheltered), h);
        sheltered[63] = false;
        active.words[2] = 1;
        assert_ne!(digest(&fog, &active, &sheltered), h);
    }

    #[test]
    fn t23_all_kernels_g6_to_g9_correct_and_deterministic() {
        let r1 = run_all();
        let r2 = run_all();
        let ids: Vec<&str> = r1.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec!["G6", "G7", "G8", "G9"]);
        for (a, b) in r1.iter().zip(r2.iter()) {
            assert!(a.invariant_ok, "{} invariant failed: {}", a.id, a.notes);
            assert_eq!(
                [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
                [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes],
                "{} counts changed between two runs",
                a.id
            );
            assert_eq!(a.digest, b.digest, "{} digest not deterministic", a.id);
        }
    }

    #[test]
    fn t24_run_by_id_dispatch_and_bounds() {
        assert_eq!(run_by_id("G6").unwrap().id, "G6");
        assert_eq!(run_by_id("G7").unwrap().id, "G7");
        assert_eq!(run_by_id("G8").unwrap().id, "G8");
        assert_eq!(run_by_id("G9").unwrap().id, "G9");
        assert!(run_by_id("G5").is_none());
        assert!(run_by_id("G10").is_none());
    }
}
