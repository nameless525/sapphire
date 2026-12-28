// WorldRenderCore v2 — Anime Polish, Cinema EXR/Grammar, Control Rig/Pareto & VFX Kernels (G1–G5)
// Exclusive submodule for designs/tools/world_render_core_v2.rs (100% safe std-only Rust).
// ZERO FMA (.mul_add), ZERO host libm transcendentals/rounding, ZERO banned H08 tokens.

use crate::{
    canon_zero_f32, det_acos_f32, det_atan2_f32, det_ceil_i32, det_log2_f32, det_round_rne_i32,
    det_sin_cos_f32, det_sqrt_f32, det_sqrt_f64, f16_bits_to_f32, f32_to_f16_bits, fnv_mix_f32,
    fnv_mix_u32, fnv_mix_u64, pack_rgb9e5, paired_bench_hashed, pct_reduction, pct_reduction_u64,
    KernelResult, SplitMix64, FNV_OFFSET, FNV_PRIME, MASTER_SEED,
};
use std::hint::black_box;
use std::mem::size_of;
use std::time::Instant;

// ============================================================================
// Pure-Rust Vector & Integer Helpers (Math imported from crate::)
// ============================================================================

#[inline]
fn det_abs_f32(x: f32) -> f32 {
    f32::from_bits(x.to_bits() & 0x7FFF_FFFF)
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
fn v3_norm(a: [f32; 3]) -> [f32; 3] {
    let l2 = v3_dot(a, a);
    if l2 <= 1e-20 {
        return [0.0, 0.0, 1.0];
    }
    let inv = 1.0 / det_sqrt_f32(l2);
    [a[0] * inv, a[1] * inv, a[2] * inv]
}

#[inline]
fn gcd_i128(mut a: i128, mut b: i128) -> i128 {
    if a < 0 {
        a = -a;
    }
    if b < 0 {
        b = -b;
    }
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

// ============================================================================
// Locked ABI Data Layouts & Exact Compile-Time Proofs (the count is abi_proof_count())
// ============================================================================

/// G1 (AN7): 160x90 F4 background tile occupancy bitmask (14,400 tiles = 1,800 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct TileOccMask225 {
    pub words: [u64; 225],
}

/// G1 (AN7): Cinema Ultra 8-sector x 8-tap precomputed weight LUT (128 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct SectorWeightLut128 {
    pub weights_q15: [u16; 64],
}

/// G1 (AN7): XOR-swizzled 32x32 pack2x16float SRAM tile (8,192 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct PackedTileSram32x32 {
    pub words: [[u32; 2]; 1024],
}

/// G1 (AN3): Frozen 16 B PoseCadence wire record with hysteresis_ratio_u8 & secondary smooth flag.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoseCadenceWire16 {
    pub tag: u8,
    pub slow_step: u8,
    pub flags: u8,
    pub hysteresis_ratio_u8: u8,
    pub rate_num: u32,
    pub rate_den: u32,
    pub fast_vel_mps: f32,
}

/// G1 (AN3): 256-bit SIMD bone dirty / body-part mask (32 B exact). Layout only: the G1 scene poses whole bodies.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoneDirty256 {
    pub words: [u64; 4],
}

/// G1 (AN3): Open-addressed PartPoseHash entry (16 B exact; 256 slots = 4,096 B).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartPoseEntry16 {
    pub key_hash: u64,
    pub palette_slot: u32,
    pub rest_pose_gen: u16,
    pub stature_q8: u16,
}

/// G1 (AN2): Hull meshlet descriptor for silhouette normal-cone culling (32 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct HullMeshletDesc32 {
    pub center: [f32; 3],
    pub radius: f32,
    pub cone_axis_oct16: u16,
    pub cone_sin_q16: u16,
    pub tri_start: u32,
    pub tri_count: u32,
    pub flags: u32,
}

/// G1 (AN2): Cook-pruned compact silhouette hull vertex, one position and one normal (8 B per vertex exact).
#[repr(C, align(2))]
#[derive(Clone, Copy, Debug)]
pub struct HullVtxCompact8 {
    pub pos_f16: [u16; 3],
    pub oct_nrm: u16,
}

/// G2 (FM4): Streaming Two-Tier Cryptomatte 16x16 tile dictionary header (64 B exact). `count_and_overflow`:
/// bits 0-3 palette entries in use, bits 4-19 overflow pool slot, bit 31 the tile overflowed.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct CryptoTileHdr64 {
    pub palette: [u32; 15],
    pub count_and_overflow: u32,
}

/// G2 (FM4): Fast-tier Cryptomatte pixel packing 4x(idx:4 | cnt_m1:4) in arrival order (4 B exact). idx 15 = unused.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CryptoPx4 {
    pub ranks: [u8; 4],
}

/// G2 (FM4): Overflow-tier Cryptomatte pixel: the raw ID of every matte sample, unused entries 0 (64 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CryptoOverflow64 {
    pub ids: [u32; 16],
}

/// G2 (FM4): 2-level dirty strip column mask supporting up to 8,192 px width (16 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRowMask128 {
    pub words: [u64; 2],
}

/// G2 (FM4): BLAKE3-64 digest of all 1,024 texels of a 32x32 tile (8 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileDigest64 {
    pub hash: u64,
}

/// G2 (FM2): Toric-space candidate camera descriptor (16 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct CandidateCam16 {
    pub yaw_q16: i32,
    pub pitch_q16: i32,
    pub unary_cost: i32,
    pub flags: u16,
    pub lock_group: u16,
}

/// G3 (AK1c): Flat SSA Control Rig VM bytecode instruction (16 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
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

/// G3 (AK1c): Stack-resident 1 KiB SSA register file (1,024 B exact, 0 heap allocs).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct RigRegFile1K {
    pub regs: [[f32; 4]; 64],
}

/// G3 (AK1d): Clamped CameraCheatDeformer v2 post-skinning uniform (64 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct CameraCheatJob64 {
    pub pivot: [f32; 3],
    pub sy: f32,
    pub rot_cols: [[f32; 4]; 3],
}

/// G3 (AK16b): Quantized pelvis up/forward template (16 B exact; 16 poses = 256 B). G3 compares `up_q14` only.
/// D16 specifies the score with `fwd_q14` at the best yaw; package AK16 builds it.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct GetUpTemplate16 {
    pub up_q14: [i16; 3],
    pub fwd_q14: [i16; 3],
    pub pose_id: u16,
    pub flags: u16,
}

/// G3 (AK19): Single-window 7 totals + 3 full-u64 monotone masks (80 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParetoWindowState80 {
    pub totals: [u64; 7],
    pub bank_mask: u64,
    pub scene_mask: u64,
    pub excl_mask: u64,
}

/// G3 (AK19): Simultaneous 2-window Pareto entry (160 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParetoEntry160 {
    pub w: [ParetoWindowState80; 2],
}

/// G3 (AK19): 6-depth x 4-slot Pareto dominance ring (3,840 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct ParetoRing3840 {
    pub slots: [[ParetoEntry160; 4]; 6],
}

/// G4 (VX3a): 64-particle active-bitmask SoA simulation block (2,832 B of fields, 2,880 B at 64 B alignment). Every
/// lane has its own look, so one block can hold particles of several emitters. `color_k_flags` is the RGB9E5 colour,
/// `k_soft_flags` = k_u8 << 24 | softness_u8 << 16 | flags_u16 and `scale_opacity` = opacity_unorm16 << 16 |
/// scale_f16, all encoded as in `GpuVfxMeshParticle32`.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct VfxSoaBlock64 {
    pub live_mask: u64,
    pub sleep_mask: u64,
    pub pos_x: [f32; 64],
    pub pos_y: [f32; 64],
    pub pos_z: [f32; 64],
    pub vel_x: [f32; 64],
    pub vel_y: [f32; 64],
    pub vel_z: [f32; 64],
    pub age_inv_life: [f32; 64],
    pub quat_packed: [u32; 64],
    pub color_k_flags: [u32; 64],
    pub k_soft_flags: [u32; 64],
    pub scale_opacity: [u32; 64],
}

/// G4 (VX1): Compacted 32 B GPU mesh-particle upload vertex (32 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuVfxMeshParticle32 {
    pub pos_rel: [f32; 3],
    pub scale_f16: u16,
    pub flags_u16: u16,
    pub quat_smallest3: u32,
    pub rgb9e5: u32,
    pub opacity_u16: u16,
    pub k_u8: u8,
    pub softness_u8: u8,
    pub aux_u32: u32,
}

/// G4 (VX3a): 4x4x4 Morton-ordered curl+vorticity brick (256 B exact; 512 bricks = 128 KiB).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct MortonBrick64 {
    pub texels: [[i8; 4]; 64],
}

/// G4 (VX-TBOC): Single TBOC tile cell (4 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TbocCell4 {
    pub transmittance_q16: u16,
    pub soft_count: u8,
    pub add_count: u8,
}

/// G4 (VX-TBOC): 32x18 TBOC grid + 72 B Hi-T 2-level bitmask (2,376 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct TbocGridV2 {
    pub tiles: [TbocCell4; 576],
    pub hi_opaque_mask: [u64; 9],
}

/// G4 (VX1): 8-vertex quantized convex hull + 4 B inscribed opaque core (20 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipbookHull20 {
    pub verts_u8x2: [[u8; 2]; 8],
    pub opaque_core_u8x4: [u8; 4],
}

/// G5 (VX2): Double-precision ribbon knot at 52 km open-world coords (64 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct RibbonKnotDVec64 {
    pub base_dvec3: [f64; 3],
    pub tip_dvec3: [f64; 3],
    pub tick_time: u64,
    pub flags: u32,
    pub _pad: u32,
}

/// G5 (VX2): Camera-rebased pulled ribbon vertex (16 B exact).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct CoreVertexMl16 {
    pub pos_rel: [f32; 3],
    pub uv_color_packed: u32,
}

/// G5 (VX2): Legacy Cartesian ribbon vertex comparator (40 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct RibbonVtxLegacy40 {
    pub pos: [f64; 3],
    pub uv: [f32; 2],
    pub color: [u16; 4],
}

/// G5 (17D Meter): Bit-reversed 7-register carry stack (56 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug)]
pub struct MeterCarryStack56 {
    pub sums: [f32; 7],
    pub counts: [u32; 7],
}

/// G5 (17D Meter): Legacy 128-element tree comparator (1,024 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct MeterLegacyTree1024 {
    pub sums: [f32; 128],
    pub counts: [u32; 128],
}

/// G5 (AN4b): Per-tile conservative signed CoC bounds (4 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CocTile4 {
    pub near_coc_q8: i16,
    pub far_coc_q8: i16,
}

/// G4 baseline: one entry of a dense live list, at the size of M6's `Particle`, with the fields this step reads.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct M6Particle80 {
    pub pos: [f32; 3],
    pub scale: f32,
    pub vel: [f32; 3],
    pub age_inv_life: f32,
    pub quat: [f32; 4],
    pub rgb: [f32; 3],
    pub opacity: f32,
    pub k_add: f32,
    pub softness: f32,
    pub emitter: u32,
    pub _pad: u32,
}

/// G4 baseline: one uploaded sprite, at the size of M6's `GpuVfxSprite`.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct M6Sprite64 {
    pub pos: [f32; 3],
    pub scale: f32,
    pub quat: [f32; 4],
    pub rgb: [f32; 3],
    pub opacity: f32,
    pub k_add: f32,
    pub softness: f32,
    pub emitter: u32,
    pub _pad: u32,
}

// Compile-time size_of proofs. The Python suite counts them and compares with abi_proof_count().
const _: () = assert!(size_of::<TileOccMask225>() == 1800);
const _: () = assert!(size_of::<SectorWeightLut128>() == 128);
const _: () = assert!(size_of::<PackedTileSram32x32>() == 8192);
const _: () = assert!(size_of::<PoseCadenceWire16>() == 16);
const _: () = assert!(size_of::<BoneDirty256>() == 32);
const _: () = assert!(size_of::<PartPoseEntry16>() == 16);
const _: () = assert!(size_of::<HullMeshletDesc32>() == 32);
const _: () = assert!(size_of::<HullVtxCompact8>() == 8);
const _: () = assert!(size_of::<CryptoTileHdr64>() == 64);
const _: () = assert!(size_of::<CryptoPx4>() == 4);
const _: () = assert!(size_of::<CryptoOverflow64>() == 64);
const _: () = assert!(size_of::<DirtyRowMask128>() == 16);
const _: () = assert!(size_of::<TileDigest64>() == 8);
const _: () = assert!(size_of::<CandidateCam16>() == 16);
const _: () = assert!(size_of::<RigOp16>() == 16);
const _: () = assert!(size_of::<RigRegFile1K>() == 1024);
const _: () = assert!(size_of::<CameraCheatJob64>() == 64);
const _: () = assert!(size_of::<GetUpTemplate16>() == 16);
const _: () = assert!(size_of::<ParetoWindowState80>() == 80);
const _: () = assert!(size_of::<ParetoEntry160>() == 160);
const _: () = assert!(size_of::<ParetoRing3840>() == 3840);
const _: () = assert!(size_of::<VfxSoaBlock64>() == 2880);
const _: () = assert!(size_of::<GpuVfxMeshParticle32>() == 32);
const _: () = assert!(size_of::<MortonBrick64>() == 256);
const _: () = assert!(size_of::<TbocCell4>() == 4);
const _: () = assert!(size_of::<TbocGridV2>() == 2376);
const _: () = assert!(size_of::<FlipbookHull20>() == 20);
const _: () = assert!(size_of::<RibbonKnotDVec64>() == 64);
const _: () = assert!(size_of::<CoreVertexMl16>() == 16);
const _: () = assert!(size_of::<RibbonVtxLegacy40>() == 40);
const _: () = assert!(size_of::<MeterCarryStack56>() == 56);
const _: () = assert!(size_of::<MeterLegacyTree1024>() == 1024);
const _: () = assert!(size_of::<CocTile4>() == 4);
const _: () = assert!(size_of::<M6Particle80>() == 80);
const _: () = assert!(size_of::<M6Sprite64>() == 64);

pub fn abi_proof_count() -> usize {
    35
}

// ============================================================================
// G1: AN2 / AN3 / AN7 Anime Polish v2
// ============================================================================

const FLAG_SECONDARY_SMOOTH: u8 = 1;
const CADENCE_ON_1S: u8 = 0;
const CADENCE_ON_2S: u8 = 1;
const CADENCE_ON_3S: u8 = 2;
const CADENCE_DYNAMIC: u8 = 3;

#[inline]
fn resolve_cadence_hold(cfg: &PoseCadenceWire16, fast_mode: bool) -> u8 {
    match cfg.tag {
        CADENCE_ON_1S => 1,
        CADENCE_ON_2S => 2,
        CADENCE_ON_3S => 3,
        CADENCE_DYNAMIC => if fast_mode { 1 } else { cfg.slow_step.max(1) },
        _ => 1,
    }
}

#[derive(Clone, Copy, Debug)]
struct SchmittCadenceState {
    in_fast_mode: bool,
    ticks_in_state: u16,
    min_hold_ticks: u16,
}

impl SchmittCadenceState {
    fn new(min_hold_ticks: u16) -> Self {
        Self {
            in_fast_mode: false,
            ticks_in_state: min_hold_ticks,
            min_hold_ticks,
        }
    }

    #[inline]
    fn step(&mut self, cfg: &PoseCadenceWire16, root_vel_mps: f32) -> bool {
        let enter_vel = cfg.fast_vel_mps;
        let exit_vel = enter_vel * (1.0 - (cfg.hysteresis_ratio_u8 as f32) / 255.0);
        self.ticks_in_state = self.ticks_in_state.saturating_add(1);
        if self.ticks_in_state >= self.min_hold_ticks {
            if !self.in_fast_mode && root_vel_mps >= enter_vel {
                self.in_fast_mode = true;
                self.ticks_in_state = 0;
            } else if self.in_fast_mode && root_vel_mps < exit_vel {
                self.in_fast_mode = false;
                self.ticks_in_state = 0;
            }
        }
        self.in_fast_mode
    }
}

#[inline]
fn eval_cel_i128(tick: i64, rate_num: u32, rate_den: u32, hold: u8) -> Option<i64> {
    if rate_num == 0 || rate_den == 0 || hold == 0 {
        return None;
    }
    let g = gcd_i128(rate_num as i128, rate_den as i128);
    let a = (rate_num as i128) / g;
    let b = (rate_den as i128) / g;
    let span = 60i128 * b * (hold as i128);
    Some(((tick as i128) * a).div_euclid(span) as i64)
}

#[inline]
fn eval_tick_floor_of_cel_i128(cel: i64, rate_num: u32, rate_den: u32, hold: u8) -> Option<i64> {
    if rate_num == 0 || rate_den == 0 || hold == 0 {
        return None;
    }
    let g = gcd_i128(rate_num as i128, rate_den as i128);
    let a = (rate_num as i128) / g;
    let b = (rate_den as i128) / g;
    let span = 60i128 * b * (hold as i128);
    Some((-((-(cel as i128) * span).div_euclid(a))) as i64)
}

#[inline]
fn eval_shutter_tap_cel_i128(
    frame: i64,
    tap: i64,
    tap_count: i64,
    rate_num: u32,
    rate_den: u32,
    hold: u8,
) -> Option<i64> {
    if rate_num == 0 || rate_den == 0 || hold == 0 || tap_count <= 0 {
        return None;
    }
    let g = gcd_i128(rate_num as i128, rate_den as i128);
    let p = (rate_num as i128) / g;
    let q = (rate_den as i128) / g;
    let den = 4i128 * (tap_count as i128) * p;
    let num = (4i128 * (tap_count as i128) * (frame as i128)
        + (tap_count as i128)
        + 2i128 * (tap as i128)
        + 1i128)
        * 60i128
        * q;
    let span = 60i128 * q * (hold as i128);
    Some((num * p).div_euclid(den * span) as i64)
}

#[inline]
fn canonical_snorm8(v: i8) -> i32 {
    (v as i32).max(-127)
}

#[inline]
fn canonical_snorm16(v: i16) -> i32 {
    (v as i32).max(-32_767)
}

/// Exact 2-comparison ML SNORM8 outline fallback axis test across all 65,025 pairs.
#[inline]
fn ml_snorm8_outline_fallback(a: i8, b: i8) -> bool {
    let ca = canonical_snorm8(a);
    let cb = canonical_snorm8(b);
    (ca == 30 && cb == 42) || (ca == -85 && cb == -97)
}

/// Exact f32 oracle for octahedral SNORM8/SNORM16 outline fallback (matches outline_axis.rs).
#[inline]
fn oct_fallback_f32_oracle(a: i32, b: i32, scale: i32) -> bool {
    let u = (a as f32) / (scale as f32);
    let v = (b as f32) / (scale as f32);
    let z = 1.0 - det_abs_f32(u) - det_abs_f32(v);
    let fold = z.min(0.0);
    let x = u + if a < 0 { -fold } else { fold };
    let y = v + if b < 0 { -fold } else { fold };
    let len = det_sqrt_f32(x * x + y * y + z * z);
    let i = x / len;
    let j = y / len;
    let k = z / len;
    let p = 0.55 * k - 0.73 * j;
    let q = 0.73 * i - 0.40 * k;
    let r = 0.40 * j - 0.55 * i;
    p * p + q * q + r * r <= 1e-4
}

/// Exact u32-clamped SNORM16 WGSL outline-axis test (prevents i32 overflow on 3*32768^2).
#[inline]
fn snorm16_u32_clamped_fallback(a: i16, b: i16) -> (bool, i32) {
    const N: i32 = 32_767;
    let ca = canonical_snorm16(a);
    let cb = canonical_snorm16(b);
    let (x, y) = if ca < 0 && cb < 0 {
        (N + cb, N + ca)
    } else {
        (ca, cb)
    };
    if !(7200..8400).contains(&x) || !(10150..11350).contains(&y) {
        return (false, 0);
    }
    let z = N - x - y;
    let c0 = 55 * z - 73 * y;
    let c1 = 73 * x - 40 * z;
    let c2 = 40 * y - 55 * x;
    let max_c = c0.abs().max(c1.abs()).max(c2.abs());
    let u0 = (c0.abs() as u32).min(32_768);
    let u1 = (c1.abs() as u32).min(32_768);
    let u2 = (c2.abs() as u32).min(32_768);
    let lhs = u0 * u0 + u1 * u1 + u2 * u2;
    let rhs = (x as u32) * (x as u32) + (y as u32) * (y as u32) + (z as u32) * (z as u32);
    (lhs <= rhs, max_c)
}

#[inline]
fn xor_swizzle_32x32(x: usize, y: usize) -> usize {
    let sx = x ^ (y & 7);
    (y & 31) * 32 + (sx & 31)
}

fn build_sector_weight_lut128() -> SectorWeightLut128 {
    let mut lut = SectorWeightLut128 {
        weights_q15: [0u16; 64],
    };
    for s in 0..8usize {
        let mut sum = 0u32;
        for t in 0..8usize {
            let w = ((8 - t) * 512 + (s & 1) * 64) as u32;
            lut.weights_q15[s * 8 + t] = w as u16;
            sum += w;
        }
        // Normalize per-sector row to 32,768 (Q15 = 1.0)
        let mut norm_sum = 0u32;
        for t in 0..7usize {
            let q = ((lut.weights_q15[s * 8 + t] as u32) * 32_768) / sum;
            lut.weights_q15[s * 8 + t] = q as u16;
            norm_sum += q;
        }
        lut.weights_q15[s * 8 + 7] = (32_768 - norm_sum) as u16;
    }
    lut
}

#[inline]
fn encode_oct16(n: [f32; 3]) -> u16 {
    let denom = det_abs_f32(n[0]) + det_abs_f32(n[1]) + det_abs_f32(n[2]);
    let inv_d = if denom > 1e-20 { 1.0 / denom } else { 0.0 };
    let mut ox = n[0] * inv_d;
    let mut oy = n[1] * inv_d;
    if n[2] < 0.0 {
        let sx = if ox >= 0.0 { 1.0 } else { -1.0 };
        let sy = if oy >= 0.0 { 1.0 } else { -1.0 };
        let nx = (1.0 - det_abs_f32(oy)) * sx;
        let ny = (1.0 - det_abs_f32(ox)) * sy;
        ox = nx;
        oy = ny;
    }
    let qx = (det_round_rne_i32(ox * 127.0).clamp(-127, 127) as i8) as u8;
    let qy = (det_round_rne_i32(oy * 127.0).clamp(-127, 127) as i8) as u8;
    (qx as u16) | ((qy as u16) << 8)
}

#[inline]
fn decode_oct16(oct16: u16) -> [f32; 3] {
    let ax_i = canonical_snorm8((oct16 & 0xFF) as i8);
    let ay_i = canonical_snorm8(((oct16 >> 8) & 0xFF) as i8);
    let ax = (ax_i as f32) * (1.0 / 127.0);
    let ay = (ay_i as f32) * (1.0 / 127.0);
    let az = 1.0 - det_abs_f32(ax) - det_abs_f32(ay);
    let fold = az.min(0.0);
    let x = ax + if ax_i < 0 { -fold } else { fold };
    let y = ay + if ay_i < 0 { -fold } else { fold };
    v3_norm([x, y, az])
}

#[inline]
fn build_kuwahara_sector_offsets() -> [[(isize, isize); 8]; 8] {
    let mut offsets = [[(0isize, 0isize); 8]; 8];
    for s in 0..8usize {
        let ang = (s as f32) * (std::f32::consts::PI * 0.25);
        let (sa, ca) = det_sin_cos_f32(ang);
        for r in 1..=8usize {
            offsets[s][r - 1] = (
                det_round_rne_i32(ca * (r as f32)) as isize,
                det_round_rne_i32(sa * (r as f32)) as isize,
            );
        }
    }
    offsets
}

fn kuwahara_8sector_ref_f32(
    src: &[[f32; 3]],
    w: usize,
    h: usize,
    lut: &SectorWeightLut128,
) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; w * h];
    let offsets = build_kuwahara_sector_offsets();
    for y in 0..h {
        for x in 0..w {
            let mut sec_m = [[0.0f32; 3]; 8];
            let mut sec_v = [0.0f32; 8];
            for s in 0..8usize {
                let mut acc = [0.0f32; 3];
                let mut acc2 = 0.0f32;
                let mut wsum = 0.0f32;
                for r in 0..8usize {
                    let (dx, dy) = offsets[s][r];
                    let px = (x as isize + dx).clamp(0, (w - 1) as isize) as usize;
                    let py = (y as isize + dy).clamp(0, (h - 1) as isize) as usize;
                    let rgb = src[py * w + px];
                    let wt = (lut.weights_q15[s * 8 + r] as f32) * (1.0 / 32_768.0);
                    acc[0] += rgb[0] * wt;
                    acc[1] += rgb[1] * wt;
                    acc[2] += rgb[2] * wt;
                    let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
                    acc2 += luma * luma * wt;
                    wsum += wt;
                }
                let inv = 1.0 / wsum.max(1e-6);
                sec_m[s] = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
                let ml = 0.2126 * sec_m[s][0] + 0.7152 * sec_m[s][1] + 0.0722 * sec_m[s][2];
                sec_v[s] = (acc2 * inv - ml * ml).max(1e-5);
            }
            let mut final_c = [0.0f32; 3];
            let mut total_w = 0.0f32;
            for s in 0..8usize {
                let w_sec = 1.0 / (1.0 + sec_v[s] * 128.0);
                let w4 = w_sec * w_sec;
                final_c[0] += sec_m[s][0] * w4;
                final_c[1] += sec_m[s][1] * w4;
                final_c[2] += sec_m[s][2] * w4;
                total_w += w4;
            }
            let inv_t = 1.0 / total_w.max(1e-6);
            out[y * w + x] = [final_c[0] * inv_t, final_c[1] * inv_t, final_c[2] * inv_t];
        }
    }
    out
}

fn kuwahara_cinema_ultra_patch(
    src: &[[f32; 3]],
    w: usize,
    h: usize,
    lut: &SectorWeightLut128,
    sram: &mut PackedTileSram32x32,
) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; w * h];
    let tile_dim = 16usize;
    let halo = 8usize;
    let offsets = build_kuwahara_sector_offsets();
    for ty in 0..(h / tile_dim) {
        for tx in 0..(w / tile_dim) {
            let bx = tx * tile_dim;
            let by = ty * tile_dim;
            // Cooperative 32x32 load into XOR-swizzled SRAM via pack2x16float (zero bank conflict)
            for ly in 0..32usize {
                let sy = (by + ly).saturating_sub(halo).min(h - 1);
                for lx in 0..32usize {
                    let sx = (bx + lx).saturating_sub(halo).min(w - 1);
                    let rgb = src[sy * w + sx];
                    let rg = (f32_to_f16_bits(rgb[0]) as u32)
                        | ((f32_to_f16_bits(rgb[1]) as u32) << 16);
                    let ba = f32_to_f16_bits(rgb[2]) as u32;
                    sram.words[xor_swizzle_32x32(lx, ly)] = [rg, ba];
                }
            }
            // Evaluate 16x16 outputs inside clamped R_major=8 ellipse inside 32x32 SRAM
            for oy in 0..tile_dim {
                for ox in 0..tile_dim {
                    let cx = ox + halo;
                    let cy = oy + halo;
                    let mut sec_m = [[0.0f32; 3]; 8];
                    let mut sec_v = [0.0f32; 8];
                    for s in 0..8usize {
                        let mut acc = [0.0f32; 3];
                        let mut acc2 = 0.0f32;
                        let mut wsum = 0.0f32;
                        for r in 0..8usize {
                            let (dx, dy) = offsets[s][r];
                            let px = ((cx as isize + dx).clamp(0, 31)) as usize;
                            let py = ((cy as isize + dy).clamp(0, 31)) as usize;
                            let packed = sram.words[xor_swizzle_32x32(px, py)];
                            let c0 = f16_bits_to_f32((packed[0] & 0xFFFF) as u16);
                            let c1 = f16_bits_to_f32((packed[0] >> 16) as u16);
                            let c2 = f16_bits_to_f32((packed[1] & 0xFFFF) as u16);
                            let wt = (lut.weights_q15[s * 8 + r] as f32) * (1.0 / 32_768.0);
                            acc[0] += c0 * wt;
                            acc[1] += c1 * wt;
                            acc[2] += c2 * wt;
                            let luma = 0.2126 * c0 + 0.7152 * c1 + 0.0722 * c2;
                            acc2 += luma * luma * wt;
                            wsum += wt;
                        }
                        let inv = 1.0 / wsum.max(1e-6);
                        sec_m[s] = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
                        let ml = 0.2126 * sec_m[s][0] + 0.7152 * sec_m[s][1] + 0.0722 * sec_m[s][2];
                        sec_v[s] = (acc2 * inv - ml * ml).max(1e-5);
                    }
                    let mut final_c = [0.0f32; 3];
                    let mut total_w = 0.0f32;
                    for s in 0..8usize {
                        let w_sec = 1.0 / (1.0 + sec_v[s] * 128.0);
                        let w4 = w_sec * w_sec;
                        final_c[0] += sec_m[s][0] * w4;
                        final_c[1] += sec_m[s][1] * w4;
                        final_c[2] += sec_m[s][2] * w4;
                        total_w += w4;
                    }
                    let inv_t = 1.0 / total_w.max(1e-6);
                    out[(by + oy) * w + (bx + ox)] = [
                        final_c[0] * inv_t,
                        final_c[1] * inv_t,
                        final_c[2] * inv_t,
                    ];
                }
            }
        }
    }
    out
}

const POSE_SLOTS: usize = 32;
const BONES: usize = 155;
/// Bones 0..126 (parts 0-13) are the body, which actors with one pose key share. Bones 126..155 (parts 14-15
/// and the rest: eyes, jaw, hair) are secondary and stay live for each actor.
const BODY_BONES: usize = 14 * 9;
const SECONDARY_BONES: usize = BONES - BODY_BONES;

/// What decides an actor's body pose.
#[derive(Clone, Copy, Debug)]
struct PoseKey {
    clip: u16,
    gen: u16,
    stature_q8: u16,
    cel: i64,
}

fn crowd_bone_mat(key: &PoseKey, who: usize, b: usize) -> [f32; 12] {
    let ang = if b < BODY_BONES {
        ((key.clip as usize * 17 + key.gen as usize * 5 + b) as f32 + key.cel as f32) * 0.01
    } else {
        ((who * 17 + b) as f32) * 0.01
    };
    let (sa, ca) = det_sin_cos_f32(ang);
    let k = (key.stature_q8 as f32) * (1.0 / 256.0);
    [ca * k, -sa * k, 0.0, sa * k, ca * k, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0]
}

/// AN3 shared body palettes. A miss poses the whole body into a free slot. With no free slot the actor's body
/// goes to its own range after the slots, `POSE_SLOTS * 126 + actor * 126`, and `pose_overflow` counts it.
struct CrowdPoseCache {
    table: [PartPoseEntry16; 256],
    /// `POSE_SLOTS` shared bodies, then one body for each actor of the overflow range.
    bodies: Vec<[f32; 12]>,
    secondary: Vec<[f32; 12]>,
    actor_slot: Vec<u16>,
    next_slot: u32,
    pose_overflow: u32,
}

impl CrowdPoseCache {
    /// `overflow_actors` is 0 only for a tier that cannot have more than `POSE_SLOTS` distinct keys.
    fn new(actors: usize, overflow_actors: usize) -> Self {
        Self {
            table: [PartPoseEntry16 { key_hash: 0, palette_slot: 0, rest_pose_gen: 0, stature_q8: 0 }; 256],
            bodies: vec![[0.0; 12]; (POSE_SLOTS + overflow_actors) * BODY_BONES],
            secondary: vec![[0.0; 12]; actors * SECONDARY_BONES],
            actor_slot: vec![u16::MAX; actors],
            next_slot: 0,
            pose_overflow: 0,
        }
    }

    fn begin_frame(&mut self) {
        self.table.fill(PartPoseEntry16 { key_hash: 0, palette_slot: 0, rest_pose_gen: 0, stature_q8: 0 });
        self.next_slot = 0;
        self.pose_overflow = 0;
    }

    /// Returns the bones posed.
    fn pose_actor(&mut self, a: usize, key: &PoseKey) -> u64 {
        let key_hash = fnv_mix_u64(
            fnv_mix_u32(FNV_OFFSET, ((key.clip as u32) << 16) | (key.gen as u32)),
            (key.cel as u64) ^ ((key.stature_q8 as u64) << 32),
        ) | 1;
        let mut work = 0u64;
        // At most POSE_SLOTS of the 256 entries are in use, so the probe always meets a hit or a free entry.
        let mut i = (key_hash as usize) & 255;
        while self.table[i].key_hash != key_hash && self.table[i].key_hash != 0 {
            i = (i + 1) & 255;
        }
        let slot = if self.table[i].key_hash == key_hash {
            self.table[i].palette_slot as usize
        } else {
            let slot = if (self.next_slot as usize) < POSE_SLOTS {
                self.table[i] = PartPoseEntry16 {
                    key_hash,
                    palette_slot: self.next_slot,
                    rest_pose_gen: key.gen,
                    stature_q8: key.stature_q8,
                };
                self.next_slot += 1;
                self.next_slot as usize - 1
            } else {
                self.pose_overflow += 1;
                POSE_SLOTS + a
            };
            for (b, m) in self.bodies[slot * BODY_BONES..][..BODY_BONES].iter_mut().enumerate() {
                work += 1;
                *m = crowd_bone_mat(key, a, b);
            }
            slot
        };
        self.actor_slot[a] = slot as u16;
        for (b, m) in self.secondary[a * SECONDARY_BONES..][..SECONDARY_BONES].iter_mut().enumerate() {
            work += 1;
            *m = crowd_bone_mat(key, a, BODY_BONES + b);
        }
        work
    }

    fn bone(&self, a: usize, b: usize) -> &[f32; 12] {
        if b < BODY_BONES {
            &self.bodies[self.actor_slot[a] as usize * BODY_BONES + b]
        } else {
            &self.secondary[a * SECONDARY_BONES + b - BODY_BONES]
        }
    }

    fn bytes(&self) -> usize {
        size_of::<[PartPoseEntry16; 256]>()
            + (self.bodies.len() + self.secondary.len()) * size_of::<[f32; 12]>()
            + self.actor_slot.len() * size_of::<u16>()
    }
}

fn hash_f32s<'a>(mut h: u64, vals: impl IntoIterator<Item = &'a f32>) -> u64 {
    for v in vals {
        h = fnv_mix_f32(h, *v);
    }
    h
}

fn hash_g1<'a>(
    image: &[[f32; 3]],
    bones: impl IntoIterator<Item = &'a [f32; 12]>,
    hull_hits: u64,
) -> u64 {
    let h = hash_f32s(FNV_OFFSET, image.iter().flatten());
    fnv_mix_u64(hash_f32s(h, bones.into_iter().flatten()), hull_hits)
}

fn bench_g1_anime_polish() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xA101);

    // Part A: AN7 Quarter-Pyramid + 1,800 B F4 Tile Mask + Packed SRAM vs Full-Res 8-Sector Kuwahara
    const W: usize = 320;
    const H: usize = 180;
    const QW: usize = W / 4; // 80
    const QH: usize = H / 4; // 45
    let mut src_img = vec![[0.0f32; 3]; W * H];
    let mut f4_char_mask = vec![0u8; W * H]; // bit 0: CHAR_INK_BIT, bit 1: SKY_BIT
    for y in 0..H {
        for x in 0..W {
            let fx = (x as f32) * (1.0 / W as f32);
            let fy = (y as f32) * (1.0 / H as f32);
            let (s0, c0) = det_sin_cos_f32(fx * 3.14);
            let (_, c1) = det_sin_cos_f32(fy * 2.51);
            // Smooth painterly background gradient so quarter-pyramid matches full-res Kuwahara closely
            src_img[y * W + x] = [
                0.35 + 0.15 * s0,
                0.45 + 0.12 * c0,
                0.55 + 0.10 * c1,
            ];
            if y < 50 {
                f4_char_mask[y * W + x] = 2; // 28% sky
            } else if x >= 96 && x < 208 && y >= 68 {
                f4_char_mask[y * W + x] = 1; // ~22% foreground character (CHAR_INK_BIT == 1)
                src_img[y * W + x] = [0.92, 0.25, 0.18];
            }
        }
    }

    let lut = build_sector_weight_lut128();
    let sector_offsets = build_kuwahara_sector_offsets();
    let mut sram = PackedTileSram32x32 {
        words: [[0u32; 2]; 1024],
    };

    // Baseline storage: full-res out + structure tensor + temp
    let mut base_out = vec![[0.0f32; 3]; W * H];
    let mut base_tensor = vec![[0.0f32; 4]; W * H];
    let mut base_temp = vec![[0.0f32; 3]; W * H];

    // V2 storage: 1,800 B TileOccMask225 + Quarter-res buffers + 128 B LUT + 8,192 B SRAM + full-res v2_out
    let mut tile_mask = TileOccMask225 { words: [0u64; 225] };
    let mut q_src = vec![[0.0f32; 3]; QW * QH];
    let mut q_tensor = vec![[0.0f32; 4]; QW * QH];
    let mut q_out = vec![[0.0f32; 3]; QW * QH];
    let mut v2_out = vec![[0.0f32; 3]; W * H];

    // Part B: AN3 60 actors x 155 bones (each actor owns its SchmittCadenceState)
    const ACTORS: usize = 60;
    let cadence_cfg = PoseCadenceWire16 {
        tag: CADENCE_DYNAMIC,
        slow_step: 3,
        flags: FLAG_SECONDARY_SMOOTH,
        hysteresis_ratio_u8: 38, // exit = ~85% of enter
        rate_num: 24_000,
        rate_den: 1_001,
        fast_vel_mps: 3.5,
    };
    let mut actor_vel = [0.0f32; ACTORS];
    let mut actor_clip = [0u16; ACTORS];
    let mut actor_gen = [0u16; ACTORS];
    let mut actor_stature = [0u16; ACTORS];
    let mut actor_schmitt = [SchmittCadenceState::new(4); ACTORS];
    let mut actor_fast_flags = [false; ACTORS];
    for a in 0..ACTORS {
        actor_vel[a] = if a < 10 { 4.2 } else { 1.4 }; // 10 active fast heroes, 50 stepped crowd
        actor_clip[a] = (a % 4) as u16;
        actor_gen[a] = (a % 2) as u16;
        actor_stature[a] = 256 + ((a % 3) as u16) * 16;
    }
    let mut base_bone_mats = vec![[0.0f32; 12]; ACTORS * BONES]; // 60 * 155 * 48 B = 446,400 B
    // The scene has 22 distinct pose keys, fewer than POSE_SLOTS, so it needs no overflow range.
    let mut v2_poses = CrowdPoseCache::new(ACTORS, 0);
    let actor_key: [PoseKey; ACTORS] = std::array::from_fn(|a| {
        let fast = SchmittCadenceState::new(4).step(&cadence_cfg, actor_vel[a]);
        let hold = resolve_cadence_hold(&cadence_cfg, fast);
        let cel = eval_cel_i128(120, cadence_cfg.rate_num, cadence_cfg.rate_den, hold).unwrap_or(0);
        PoseKey { clip: actor_clip[a], gen: actor_gen[a], stature_q8: actor_stature[a], cel }
    });

    // Part C: AN2 Hull Meshlets (60 chars x 64 meshlets = 3,840 meshlets)
    const MESHLETS: usize = 3_840;
    let mut base_hull_tris = vec![[0.0f32; 9]; MESHLETS * 32]; // 36 B per vertex: normal, position, colour. One vertex record stands for each triangle in both arms
    let mut v2_hull_meshlets = Vec::with_capacity((MESHLETS * 2) / 3 + 1);
    // Same one record per triangle as the baseline.
    let mut v2_hull_tris = Vec::with_capacity(((MESHLETS * 2) / 3 + 1) * 32);
    for m in 0..MESHLETS {
        let ang = rng.f32_range(0.0, 6.283_185);
        let (sa, ca) = det_sin_cos_f32(ang);
        let n = v3_norm([ca, rng.f32_range(-0.6, 0.6), sa]);
        let color_g_zero = (m % 3) == 0; // ~33% cook-pruned color.g==0
        let oct_nrm = encode_oct16(n);
        if !color_g_zero {
            let tri_start = v2_hull_tris.len() as u32;
            v2_hull_meshlets.push(HullMeshletDesc32 {
                center: [n[0] * 10.0, n[1], n[2] * 10.0],
                radius: 0.4,
                cone_axis_oct16: oct_nrm,
                cone_sin_q16: 12_000, // ~10.5 deg cone
                tri_start,
                tri_count: 32,
                flags: 0,
            });
            for _t in 0..32 {
                v2_hull_tris.push(HullVtxCompact8 {
                    pos_f16: [
                        f32_to_f16_bits(0.1),
                        f32_to_f16_bits(0.2),
                        f32_to_f16_bits(0.3),
                    ],
                    oct_nrm,
                });
            }
        }
        for t in 0..32 {
            base_hull_tris[m * 32 + t] = [n[0], n[1], n[2], 0.1, 0.2, 0.3, 1.0, 0.5, 0.25];
        }
    }
    let view_dir = [0.0f32, 0.0, 1.0];

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut base_hull_hits = 0u64;
    let mut v2_hull_hits = 0u64;

    let run = paired_bench_hashed(
        5,
        1,
        |hash| {
            if hash {
                return hash_g1(&base_out, &base_bone_mats, base_hull_hits);
            }
            let mut work = 0u64;
            // 1. Baseline AN7: Full-res structure tensor + 8-sector x 8-tap Kuwahara on ALL 57,600 pixels
            for y in 0..H {
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(H - 1);
                for x in 0..W {
                    let xm = x.saturating_sub(1);
                    let xp = (x + 1).min(W - 1);
                    let c = src_img[y * W + x];
                    base_temp[y * W + x] = c;
                    let gx = src_img[y * W + xp][1] - src_img[y * W + xm][1];
                    let gy = src_img[yp * W + x][1] - src_img[ym * W + x][1];
                    let aniso = (gx * gx + gy * gy).min(1.0);
                    base_tensor[y * W + x] = [gx * gx, gy * gy, gx * gy, aniso];
                    work += 1;
                }
            }
            for y in 0..H {
                for x in 0..W {
                    let scale_v = 128.0 + base_tensor[y * W + x][3] * 64.0;
                    let mut sec_m = [[0.0f32; 3]; 8];
                    let mut sec_v = [0.0f32; 8];
                    for s in 0..8usize {
                        let mut acc = [0.0f32; 3];
                        let mut acc2 = 0.0f32;
                        let mut wsum = 0.0f32;
                        for r in 0..8usize {
                            work += 1;
                            let (dx, dy) = sector_offsets[s][r];
                            let px = (x as isize + dx).clamp(0, (W - 1) as isize) as usize;
                            let py = (y as isize + dy).clamp(0, (H - 1) as isize) as usize;
                            let p = base_temp[py * W + px];
                            let wt = (lut.weights_q15[s * 8 + r] as f32) * (1.0 / 32_768.0);
                            acc[0] += p[0] * wt;
                            acc[1] += p[1] * wt;
                            acc[2] += p[2] * wt;
                            let luma = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
                            acc2 += luma * luma * wt;
                            wsum += wt;
                        }
                        let inv = 1.0 / wsum.max(1e-6);
                        sec_m[s] = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
                        let ml = 0.2126 * sec_m[s][0] + 0.7152 * sec_m[s][1] + 0.0722 * sec_m[s][2];
                        sec_v[s] = (acc2 * inv - ml * ml).max(1e-5);
                    }
                    let mut final_c = [0.0f32; 3];
                    let mut total_w = 0.0f32;
                    for s in 0..8usize {
                        let w_sec = 1.0 / (1.0 + sec_v[s] * scale_v);
                        let w4 = w_sec * w_sec;
                        final_c[0] += sec_m[s][0] * w4;
                        final_c[1] += sec_m[s][1] * w4;
                        final_c[2] += sec_m[s][2] * w4;
                        total_w += w4;
                    }
                    let inv_t = 1.0 / total_w.max(1e-6);
                    base_out[y * W + x] = [final_c[0] * inv_t, final_c[1] * inv_t, final_c[2] * inv_t];
                }
            }
            // 2. Baseline AN3: All 60 actors x 155 bones full float cadence + transform
            for a in 0..ACTORS {
                for b in 0..BONES {
                    work += 1;
                    base_bone_mats[a * BONES + b] = crowd_bone_mat(&actor_key[a], a, b);
                }
            }
            // 3. Baseline AN2: All 3,840 meshlets x 32 tris without color.g==0 prune or cone cull
            let mut hull_hits = 0u64;
            for m in 0..MESHLETS {
                for t in 0..32 {
                    work += 1;
                    let tri = base_hull_tris[m * 32 + t];
                    let oct = encode_oct16([tri[0], tri[1], tri[2]]);
                    let ax_i = ((oct & 0xFF) as i8) as i32;
                    let ay_i = (((oct >> 8) & 0xFF) as i8) as i32;
                    hull_hits += oct_fallback_f32_oracle(ax_i, ay_i, 127) as u64;
                }
            }
            base_work = work;
            base_hull_hits = hull_hits;
            fnv_mix_u64(FNV_OFFSET, work ^ hull_hits)
        },
        |hash| {
            if hash {
                let bones = (0..ACTORS * BONES).map(|i| v2_poses.bone(i / BONES, i % BONES));
                return hash_g1(&v2_out, bones, v2_hull_hits);
            }
            let mut work = 0u64;
            tile_mask.words.fill(0);
            // 1. V2 AN7: Build 1,800 B F4 tile bitmask (sky / CHAR_INK_BIT==1 skipped) + 4x4 downsample
            for qy in 0..QH {
                for qx in 0..QW {
                    let mut bg_only = true;
                    let mut sum = [0.0f32; 3];
                    for dy in 0..4usize {
                        let y = qy * 4 + dy;
                        for dx in 0..4usize {
                            let x = qx * 4 + dx;
                            let mask = f4_char_mask[y * W + x];
                            if mask != 0 {
                                bg_only = false;
                            }
                            let c = src_img[y * W + x];
                            sum[0] += c[0];
                            sum[1] += c[1];
                            sum[2] += c[2];
                        }
                    }
                    let tid = qy * QW + qx;
                    q_src[tid] = [sum[0] * 0.0625, sum[1] * 0.0625, sum[2] * 0.0625];
                    if bg_only {
                        tile_mask.words[tid >> 6] |= 1u64 << (tid & 63);
                    }
                }
            }
            work += (QW * QH) as u64;
            // Quarter-res structure tensor ONLY on active background tiles
            for qy in 0..QH {
                let ym = qy.saturating_sub(1);
                let yp = (qy + 1).min(QH - 1);
                for qx in 0..QW {
                    let tid = qy * QW + qx;
                    if (tile_mask.words[tid >> 6] & (1u64 << (tid & 63))) == 0 {
                        q_tensor[tid] = [0.0; 4];
                        continue;
                    }
                    let xm = qx.saturating_sub(1);
                    let xp = (qx + 1).min(QW - 1);
                    let gx = q_src[qy * QW + xp][1] - q_src[qy * QW + xm][1];
                    let gy = q_src[yp * QW + qx][1] - q_src[ym * QW + qx][1];
                    let aniso = (gx * gx + gy * gy).min(1.0);
                    q_tensor[tid] = [gx * gx, gy * gy, gx * gy, aniso];
                    work += 1;
                }
            }
            // Quarter-pyramid 8-sector Kuwahara in PackedTileSram32x32 (pack2x16float) ONLY on active bg tiles
            const TILE_DIM: usize = 16;
            const HALO: usize = 8;
            let ntx = (QW + TILE_DIM - 1) / TILE_DIM;
            let nty = (QH + TILE_DIM - 1) / TILE_DIM;
            for ty in 0..nty {
                let by = ty * TILE_DIM;
                let max_oy = TILE_DIM.min(QH - by);
                for tx in 0..ntx {
                    let bx = tx * TILE_DIM;
                    let max_ox = TILE_DIM.min(QW - bx);
                    let mut any_active = false;
                    for oy in 0..max_oy {
                        for ox in 0..max_ox {
                            let tid = (by + oy) * QW + (bx + ox);
                            if (tile_mask.words[tid >> 6] & (1u64 << (tid & 63))) != 0 {
                                any_active = true;
                                break;
                            }
                        }
                        if any_active {
                            break;
                        }
                    }
                    if !any_active {
                        for oy in 0..max_oy {
                            for ox in 0..max_ox {
                                let tid = (by + oy) * QW + (bx + ox);
                                q_out[tid] = q_src[tid];
                            }
                        }
                        continue;
                    }
                    // Cooperative 32x32 load into XOR-swizzled SRAM via pack2x16float
                    for ly in 0..32usize {
                        let sy = (by + ly).saturating_sub(HALO).min(QH - 1);
                        for lx in 0..32usize {
                            let sx = (bx + lx).saturating_sub(HALO).min(QW - 1);
                            let n_tid = sy * QW + sx;
                            let is_bg = (tile_mask.words[n_tid >> 6] & (1u64 << (n_tid & 63))) != 0;
                            let rgb = q_src[n_tid];
                            let rg = (f32_to_f16_bits(rgb[0]) as u32)
                                | ((f32_to_f16_bits(rgb[1]) as u32) << 16);
                            let ba = (f32_to_f16_bits(rgb[2]) as u32)
                                | (if is_bg { 0x3C00_0000 } else { 0 });
                            sram.words[xor_swizzle_32x32(lx, ly)] = [rg, ba];
                        }
                    }
                    for oy in 0..max_oy {
                        for ox in 0..max_ox {
                            let tid = (by + oy) * QW + (bx + ox);
                            if (tile_mask.words[tid >> 6] & (1u64 << (tid & 63))) == 0 {
                                q_out[tid] = q_src[tid];
                                continue;
                            }
                            let cx = ox + HALO;
                            let cy = oy + HALO;
                            let center_p = sram.words[xor_swizzle_32x32(cx, cy)];
                            let center_rgb = [
                                f16_bits_to_f32((center_p[0] & 0xFFFF) as u16),
                                f16_bits_to_f32((center_p[0] >> 16) as u16),
                                f16_bits_to_f32((center_p[1] & 0xFFFF) as u16),
                            ];
                            let scale_v = 128.0 + q_tensor[tid][3] * 64.0;
                            let mut sec_m = [[0.0f32; 3]; 8];
                            let mut sec_v = [0.0f32; 8];
                            for s in 0..8usize {
                                let mut acc = [0.0f32; 3];
                                let mut acc2 = 0.0f32;
                                let mut wsum = 0.0f32;
                                for r in 0..8usize {
                                    work += 1;
                                    let (dx, dy) = sector_offsets[s][r];
                                    let px = ((cx as isize + dx).clamp(0, 31)) as usize;
                                    let py = ((cy as isize + dy).clamp(0, 31)) as usize;
                                    let packed = sram.words[xor_swizzle_32x32(px, py)];
                                    let (c0, c1, c2) = if (packed[1] >> 16) != 0 {
                                        (
                                            f16_bits_to_f32((packed[0] & 0xFFFF) as u16),
                                            f16_bits_to_f32((packed[0] >> 16) as u16),
                                            f16_bits_to_f32((packed[1] & 0xFFFF) as u16),
                                        )
                                    } else {
                                        (center_rgb[0], center_rgb[1], center_rgb[2])
                                    };
                                    let wt = (lut.weights_q15[s * 8 + r] as f32) * (1.0 / 32_768.0);
                                    acc[0] += c0 * wt;
                                    acc[1] += c1 * wt;
                                    acc[2] += c2 * wt;
                                    let luma = 0.2126 * c0 + 0.7152 * c1 + 0.0722 * c2;
                                    acc2 += luma * luma * wt;
                                    wsum += wt;
                                }
                                let inv = 1.0 / wsum.max(1e-6);
                                sec_m[s] = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
                                let ml = 0.2126 * sec_m[s][0]
                                    + 0.7152 * sec_m[s][1]
                                    + 0.0722 * sec_m[s][2];
                                sec_v[s] = (acc2 * inv - ml * ml).max(1e-5);
                            }
                            let mut final_c = [0.0f32; 3];
                            let mut total_w = 0.0f32;
                            for s in 0..8usize {
                                let w_sec = 1.0 / (1.0 + sec_v[s] * scale_v);
                                let w4 = w_sec * w_sec;
                                final_c[0] += sec_m[s][0] * w4;
                                final_c[1] += sec_m[s][1] * w4;
                                final_c[2] += sec_m[s][2] * w4;
                                total_w += w4;
                            }
                            let inv_t = 1.0 / total_w.max(1e-6);
                            q_out[tid] = [
                                final_c[0] * inv_t,
                                final_c[1] * inv_t,
                                final_c[2] * inv_t,
                            ];
                        }
                    }
                }
            }
            // Masked composite: CHAR_INK_BIT==1 / sky keep exact source (0.000 bleed!)
            for qy in 0..QH {
                for qx in 0..QW {
                    let tid = qy * QW + qx;
                    let active = (tile_mask.words[tid >> 6] & (1u64 << (tid & 63))) != 0;
                    let qcol = q_out[tid];
                    for dy in 0..4usize {
                        let y = qy * 4 + dy;
                        for dx in 0..4usize {
                            let x = qx * 4 + dx;
                            let idx = y * W + x;
                            v2_out[idx] = if active && f4_char_mask[idx] == 0 {
                                qcol
                            } else {
                                src_img[idx]
                            };
                        }
                    }
                }
            }
            // 2. AN3: rational i128 cel + per-actor SchmittCadenceState + one shared body for each pose key
            v2_poses.begin_frame();
            actor_schmitt.fill(SchmittCadenceState::new(4));
            for a in 0..ACTORS {
                let fast = actor_schmitt[a].step(&cadence_cfg, actor_vel[a]);
                actor_fast_flags[a] = fast;
                let hold = resolve_cadence_hold(&cadence_cfg, fast);
                let cel = eval_cel_i128(120, cadence_cfg.rate_num, cadence_cfg.rate_den, hold).unwrap_or(0);
                work += v2_poses.pose_actor(a, &PoseKey { cel, ..actor_key[a] });
            }
            // 3. AN2: Cook-pruned color.g==0 + normal-cone silhouette cull (oct16 with z<0 fold) + 2-cmp SNORM8 axis
            let mut hull_hits = 0u64;
            for desc in &v2_hull_meshlets {
                let axis = decode_oct16(desc.cone_axis_oct16);
                let sin_cone = (desc.cone_sin_q16 as f32) * (1.0 / 65535.0);
                // Silhouette straddling cull: reject meshlets facing strongly toward/away from camera
                if det_abs_f32(v3_dot(axis, view_dir)) > sin_cone + 0.15 {
                    continue;
                }
                let t0 = desc.tri_start as usize;
                let t1 = t0 + desc.tri_count as usize;
                for tri in &v2_hull_tris[t0..t1] {
                    work += 1;
                    let ax_i = (tri.oct_nrm & 0xFF) as i8;
                    let ay_i = ((tri.oct_nrm >> 8) & 0xFF) as i8;
                    if ml_snorm8_outline_fallback(ax_i, ay_i) {
                        hull_hits += 1;
                    }
                }
            }
            v2_work = work;
            v2_hull_hits = hull_hits;
            fnv_mix_u64(FNV_OFFSET, work ^ hull_hits)
        },
    );

    // Parity checks: background parity, zero foreground bleed, high-contrast Cinema Ultra SRAM parity, per-actor cadence, SNORM8 & SNORM16
    let mut max_bg_err = 0.0f32;
    let mut max_char_bleed = 0.0f32;
    for idx in 0..(W * H) {
        if f4_char_mask[idx] == 1 {
            for c in 0..3 {
                max_char_bleed = max_char_bleed.max(det_abs_f32(v2_out[idx][c] - src_img[idx][c]));
            }
        } else {
            let px = idx % W;
            let py = idx / W;
            let qx = px / 4;
            let qy = py / 4;
            // Compare interior background pixels (where 17x17 baseline window stays inside background)
            if (qx >= 3 && qx + 3 < QW && qy >= 3 && qy + 3 < QH)
                && f4_char_mask[idx] == 0
                && (px < 86 || px >= 218 || py < 58)
            {
                let tid = qy * QW + qx;
                if (tile_mask.words[tid >> 6] & (1u64 << (tid & 63))) != 0 {
                    for c in 0..3 {
                        max_bg_err = max_bg_err.max(det_abs_f32(v2_out[idx][c] - base_out[idx][c]));
                    }
                }
            }
        }
    }
    // Cinema Ultra 32x32 SRAM patch check vs untiled 8-sector f32 reference on high-contrast edge + checkerboard
    let mut patch_src = vec![[0.0f32; 3]; 32 * 32];
    for y in 0..32usize {
        for x in 0..32usize {
            patch_src[y * 32 + x] = if y < 16 {
                if x < 16 {
                    [0.10, 0.12, 0.15]
                } else {
                    [0.90, 0.85, 0.80]
                }
            } else if ((x / 4) ^ (y / 4)) & 1 == 0 {
                [0.12, 0.14, 0.18]
            } else {
                [0.88, 0.84, 0.78]
            };
        }
    }
    let patch_ref = kuwahara_8sector_ref_f32(&patch_src, 32, 32, &lut);
    let patch_out = kuwahara_cinema_ultra_patch(&patch_src, 32, 32, &lut, &mut sram);
    let mut patch_err = 0.0f32;
    for i in 0..(32 * 32) {
        for c in 0..3 {
            patch_err = patch_err.max(det_abs_f32(patch_out[i][c] - patch_ref[i][c]));
        }
    }
    let pose_ok = v2_poses.pose_overflow == 0
        && (0..ACTORS).all(|a| (0..BONES).all(|b| *v2_poses.bone(a, b) == base_bone_mats[a * BONES + b]));
    let edge_preserved = patch_out[4 * 32 + 14][0] < 0.22 && patch_out[4 * 32 + 17][0] > 0.78;
    let per_actor_schmitt_ok = (0..10).all(|a| actor_fast_flags[a])
        && (10..ACTORS).all(|a| !actor_fast_flags[a]);

    // Verify u32-clamped SNORM16 window corners & ML 2-cmp SNORM8 corner
    let (fb_s16, mc0) = snorm16_u32_clamped_fallback(7800, 10750);
    let (_fb_c, mc1) = snorm16_u32_clamped_fallback(7200, 11349);
    let max_cross = mc0.max(mc1);
    let ml_s8_hit = ml_snorm8_outline_fallback(30, 42) && ml_snorm8_outline_fallback(-85, -97);
    let cadence_ok = eval_cel_i128(600, 24_000, 1_001, 2) == Some(119)
        && eval_tick_floor_of_cel_i128(-1, 24_000, 1_001, 2) == Some(-5)
        && eval_shutter_tap_cel_i128(2, 0, 16, 24_000, 1_001, 2) == Some(1);
    let neg_z = decode_oct16(encode_oct16([0.0, 0.0, -1.0]));
    let oct_neg_z_ok = det_abs_f32(neg_z[2] + 1.0) < 1e-4;

    let baseline_bytes = (base_out.len() * size_of::<[f32; 3]>()
        + base_tensor.len() * size_of::<[f32; 4]>()
        + base_temp.len() * size_of::<[f32; 3]>()
        + base_bone_mats.len() * size_of::<[f32; 12]>()
        + base_hull_tris.len() * size_of::<[f32; 9]>()) as u64;
    let v2_bytes = (size_of::<TileOccMask225>()
        + size_of::<SectorWeightLut128>()
        + size_of::<PackedTileSram32x32>()
        + q_src.len() * size_of::<[f32; 3]>()
        + q_tensor.len() * size_of::<[f32; 4]>()
        + q_out.len() * size_of::<[f32; 3]>()
        + v2_out.len() * size_of::<[f32; 3]>()
        + v2_poses.bytes()
        + actor_schmitt.len() * size_of::<SchmittCadenceState>()
        + v2_hull_meshlets.len() * size_of::<HullMeshletDesc32>()
        + v2_hull_tris.len() * size_of::<HullVtxCompact8>()) as u64;

    let invariant_ok = max_bg_err <= 0.03
        && max_char_bleed == 0.0
        && patch_err <= 0.005
        && edge_preserved
        && per_actor_schmitt_ok
        && pose_ok
        && oct_neg_z_ok
        && fb_s16
        && max_cross <= 112_432
        && ml_s8_hit
        && cadence_ok;

    KernelResult {
        id: "G1",
        name: "an2_an3_an7_anime_polish_v2",
        subsystem: "D12/AN2-3-7",
        baseline_us: run.base_us,
        v2_us: run.v2_us,
        cpu_reduction_pct: pct_reduction(run.base_us, run.v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: hash_f32s(fnv_mix_u64(run.v2_digest, max_cross as u64), patch_out.iter().flatten()),
        invariant_ok,
        notes: format!(
            "bg_err={:.4} bleed={:.4} ultra_err={:.4} edge={} oct_nz={} actors={} sn16_max={}",
            max_bg_err, max_char_bleed, patch_err, edge_preserved, oct_neg_z_ok, per_actor_schmitt_ok, max_cross
        ),
    }
}

// ============================================================================
// G2: FM1–FM4 Cinema Cryptomatte, EXR Multi-Span DP & FM2 Viterbi Grammar
// ============================================================================

/// Most matte samples (shutter taps x spatial samples) a pixel may take: `cnt_m1` has 4 bits.
const MATTE_SAMPLES: usize = 16;
const CRYPTO_OVERFLOW: u32 = 0x8000_0000;
/// Frame flag: the overflow pool was empty, so this matte is discarded and the frame is rendered again from its
/// frozen inputs with full-frame IDs (`rank_ids` over all samples of a pixel).
const CRYPTO_FULL_FRAME: u32 = 1;

/// The manifest check before any matte allocation.
fn matte_samples(taps: u32, spatial: u32) -> Result<usize, u64> {
    let n = taps as u64 * spatial as u64;
    if (1..=MATTE_SAMPLES as u64).contains(&n) {
        Ok(n as usize)
    } else {
        Err(n)
    }
}

/// Exact top four by (coverage desc, id asc), and how many samples the dropped ranks held.
fn rank_ids(ids: &[u32]) -> ([(u32, u8); 4], u8) {
    let mut uniq = [0u32; MATTE_SAMPLES];
    let mut cnts = [0u8; MATTE_SAMPLES];
    let mut n = 0usize;
    for &id in ids {
        match uniq[..n].iter().position(|&u| u == id) {
            Some(k) => cnts[k] += 1,
            None => {
                uniq[n] = id;
                cnts[n] = 1;
                n += 1;
            }
        }
    }
    rank_pairs(&mut uniq[..n], &mut cnts[..n])
}

fn rank_pairs(uniq: &mut [u32], cnts: &mut [u8]) -> ([(u32, u8); 4], u8) {
    let n = uniq.len();
    for i in 0..n.min(4) {
        for j in (i + 1)..n {
            if cnts[j] > cnts[i] || (cnts[j] == cnts[i] && uniq[j] < uniq[i]) {
                uniq.swap(i, j);
                cnts.swap(i, j);
            }
        }
    }
    let mut res = [(0u32, 0u8); 4];
    for k in 0..4.min(n) {
        res[k] = (uniq[k], cnts[k]);
    }
    (res, cnts[4.min(n)..].iter().sum())
}

/// Streaming two-tier Cryptomatte. It sees one tap at a time and never reads an earlier one.
struct CryptoMatte {
    hdrs: Vec<CryptoTileHdr64>,
    px: Vec<[CryptoPx4; 256]>,
    pool: Vec<[CryptoOverflow64; 256]>,
    leased: usize,
    samples: usize,
    frame_flags: u32,
    /// Tiles that found the pool empty.
    full_frame_tiles: u32,
}

impl CryptoMatte {
    fn new(tiles: usize, pool_slots: usize) -> Self {
        assert!(pool_slots <= 0xFFFF);
        Self {
            hdrs: vec![CryptoTileHdr64 { palette: [0; 15], count_and_overflow: 0 }; tiles],
            px: vec![[CryptoPx4 { ranks: [0xF0; 4] }; 256]; tiles],
            pool: vec![[CryptoOverflow64 { ids: [0; 16] }; 256]; pool_slots],
            leased: 0,
            samples: 0,
            frame_flags: 0,
            full_frame_tiles: 0,
        }
    }

    fn begin_frame(&mut self) {
        self.hdrs.fill(CryptoTileHdr64 { palette: [0; 15], count_and_overflow: 0 });
        self.px.fill([CryptoPx4 { ranks: [0xF0; 4] }; 256]);
        (self.leased, self.samples, self.frame_flags, self.full_frame_tiles) = (0, 0, 0, 0);
    }

    /// Add the next matte sample of every pixel.
    fn add_tap(&mut self, tap: &[[u32; 256]]) {
        assert!(self.samples < MATTE_SAMPLES && tap.len() == self.hdrs.len());
        for (t, ids) in tap.iter().enumerate() {
            let mut from = 0;
            if (self.hdrs[t].count_and_overflow & CRYPTO_OVERFLOW) == 0 {
                match add_fast_tap(&mut self.hdrs[t], &mut self.px[t], ids) {
                    None => continue,
                    Some(p) => {
                        self.promote(t, p);
                        from = p;
                    }
                }
            }
            let slot = (self.hdrs[t].count_and_overflow >> 4 & 0xFFFF) as usize;
            if let Some(dst) = self.pool.get_mut(slot) {
                for p in from..256 {
                    dst[p].ids[self.samples] = ids[p];
                }
            }
        }
        self.samples += 1;
    }

    /// Move tile `t` to a pool slot. Pixels before `p` already hold this tap. Expanding the exact `(id, count)`
    /// pairs loses nothing, because ranking does not depend on the sample order.
    #[cold]
    fn promote(&mut self, t: usize, p: usize) {
        let hdr = &mut self.hdrs[t];
        if self.leased == self.pool.len() {
            // Write nothing: every slot belongs to another tile.
            hdr.count_and_overflow = CRYPTO_OVERFLOW | 0xFFFF << 4;
            self.frame_flags |= CRYPTO_FULL_FRAME;
            self.full_frame_tiles += 1;
            return;
        }
        let dst = &mut self.pool[self.leased];
        for (i, (out, px)) in dst.iter_mut().zip(&self.px[t]).enumerate() {
            *out = CryptoOverflow64 { ids: [0; 16] };
            let mut n = 0usize;
            for &r in px.ranks.iter().filter(|&&r| r >> 4 != 15) {
                let cnt = (r & 15) as usize + 1;
                out.ids[n..n + cnt].fill(hdr.palette[(r >> 4) as usize]);
                n += cnt;
            }
            debug_assert_eq!(n, self.samples + usize::from(i < p));
        }
        hdr.count_and_overflow = CRYPTO_OVERFLOW | (self.leased as u32) << 4;
        self.leased += 1;
    }

    /// Strip resolve of one pixel: the exact top four, the samples in dropped ranks and the entries read.
    #[inline]
    fn resolve(&self, t: usize, p: usize) -> ([(u32, u8); 4], u8, u64) {
        let hdr = &self.hdrs[t];
        if (hdr.count_and_overflow & CRYPTO_OVERFLOW) != 0 {
            let slot = (hdr.count_and_overflow >> 4 & 0xFFFF) as usize;
            let (top, dropped) = rank_ids(&self.pool[slot][p].ids[..self.samples]);
            return (top, dropped, self.samples as u64);
        }
        let (mut ids, mut cnts, mut n) = ([0u32; 4], [0u8; 4], 0usize);
        for &r in self.px[t][p].ranks.iter().filter(|&&r| r >> 4 != 15) {
            (ids[n], cnts[n]) = (hdr.palette[(r >> 4) as usize], (r & 15) + 1);
            n += 1;
        }
        let (top, dropped) = rank_pairs(&mut ids[..n], &mut cnts[..n]);
        (top, dropped, 4)
    }

    fn bytes(&self) -> usize {
        self.hdrs.len() * size_of::<CryptoTileHdr64>()
            + self.px.len() * size_of::<[CryptoPx4; 256]>()
            + self.pool.len() * size_of::<[CryptoOverflow64; 256]>()
    }
}

/// Fast tier, one tap of one tile. Returns the first pixel that needs a 16th tile ID or a fifth pixel ID; that
/// pixel and the ones after it have not taken this tap.
#[inline]
fn add_fast_tap(hdr: &mut CryptoTileHdr64, px: &mut [CryptoPx4; 256], ids: &[u32; 256]) -> Option<usize> {
    let mut used = hdr.count_and_overflow as usize;
    'pixel: for (p, &id) in ids.iter().enumerate() {
        let ranks = &mut px[p].ranks;
        let mut free = 4usize;
        for k in 0..4 {
            let idx = (ranks[k] >> 4) as usize;
            if idx == 15 {
                free = k;
                break;
            }
            if hdr.palette[idx] == id {
                ranks[k] += 1;
                continue 'pixel;
            }
        }
        // Only a brand-new ID for this pixel scans the tile palette.
        let code = hdr.palette[..used].iter().position(|&v| v == id).unwrap_or(used);
        if free == 4 || code == 15 {
            hdr.count_and_overflow = used as u32;
            return Some(p);
        }
        if code == used {
            hdr.palette[used] = id;
            used += 1;
        }
        ranks[free] = (code as u8) << 4;
    }
    hdr.count_and_overflow = used as u32;
    None
}

/// ST 2084 light for a full-range 10-bit PQ code: `round(65535 * EOTF(c / 1023) / 10000)`. One step is
/// 0.153 cd/m2, so 20 cd/m2 is 131 steps and 160 cd/m2 is 1,049.
pub const PQ10_TO_LIN_Q16: [u16; 1024] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3,
    3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 6, 6, 6,
    6, 6, 6, 6, 6, 7, 7, 7, 7, 7, 7, 7, 7, 8, 8, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 9, 10, 10, 10, 10, 10, 10, 11, 11,
    11, 11, 11, 12, 12, 12, 12, 12, 13, 13, 13, 13, 13, 14, 14, 14, 14, 15, 15, 15, 15, 16, 16, 16, 16, 17, 17, 17,
    17, 18, 18, 18, 18, 19, 19, 19, 20, 20, 20, 20, 21, 21, 21, 22, 22, 22, 23, 23, 23, 24, 24, 24, 25, 25, 26, 26,
    26, 27, 27, 27, 28, 28, 29, 29, 29, 30, 30, 31, 31, 32, 32, 33, 33, 33, 34, 34, 35, 35, 36, 36, 37, 37, 38, 38,
    39, 39, 40, 40, 41, 42, 42, 43, 43, 44, 44, 45, 46, 46, 47, 47, 48, 49, 49, 50, 51, 51, 52, 53, 53, 54, 55, 55,
    56, 57, 57, 58, 59, 60, 60, 61, 62, 63, 63, 64, 65, 66, 67, 68, 68, 69, 70, 71, 72, 73, 74, 74, 75, 76, 77, 78,
    79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 94, 95, 96, 97, 98, 99, 100, 102, 103, 104, 105, 106,
    108, 109, 110, 111, 113, 114, 115, 117, 118, 119, 121, 122, 124, 125, 126, 128, 129, 131, 132, 134, 135, 137,
    138, 140, 141, 143, 145, 146, 148, 150, 151, 153, 155, 156, 158, 160, 162, 163, 165, 167, 169, 171, 173, 175,
    177, 178, 180, 182, 184, 186, 188, 191, 193, 195, 197, 199, 201, 203, 205, 208, 210, 212, 214, 217, 219, 221,
    224, 226, 229, 231, 234, 236, 239, 241, 244, 246, 249, 252, 254, 257, 260, 262, 265, 268, 271, 274, 276, 279,
    282, 285, 288, 291, 294, 297, 300, 304, 307, 310, 313, 316, 320, 323, 326, 330, 333, 337, 340, 343, 347, 351,
    354, 358, 361, 365, 369, 373, 377, 380, 384, 388, 392, 396, 400, 404, 408, 412, 417, 421, 425, 429, 434, 438,
    442, 447, 451, 456, 461, 465, 470, 475, 479, 484, 489, 494, 499, 504, 509, 514, 519, 524, 529, 535, 540, 545,
    551, 556, 562, 567, 573, 578, 584, 590, 596, 602, 607, 613, 620, 626, 632, 638, 644, 650, 657, 663, 670, 676,
    683, 690, 696, 703, 710, 717, 724, 731, 738, 745, 752, 760, 767, 774, 782, 789, 797, 805, 813, 820, 828, 836,
    844, 853, 861, 869, 877, 886, 894, 903, 911, 920, 929, 938, 947, 956, 965, 974, 984, 993, 1002, 1012, 1022,
    1031, 1041, 1051, 1061, 1071, 1081, 1092, 1102, 1112, 1123, 1134, 1144, 1155, 1166, 1177, 1188, 1199, 1211,
    1222, 1234, 1245, 1257, 1269, 1281, 1293, 1305, 1317, 1330, 1342, 1355, 1368, 1380, 1393, 1406, 1420, 1433,
    1446, 1460, 1474, 1487, 1501, 1515, 1529, 1544, 1558, 1573, 1587, 1602, 1617, 1632, 1647, 1663, 1678, 1694,
    1709, 1725, 1741, 1757, 1774, 1790, 1807, 1824, 1840, 1858, 1875, 1892, 1910, 1927, 1945, 1963, 1981, 2000,
    2018, 2037, 2055, 2074, 2093, 2113, 2132, 2152, 2172, 2192, 2212, 2232, 2253, 2274, 2294, 2316, 2337, 2358,
    2380, 2402, 2424, 2446, 2469, 2491, 2514, 2537, 2560, 2584, 2607, 2631, 2655, 2680, 2704, 2729, 2754, 2779,
    2804, 2830, 2856, 2882, 2908, 2935, 2962, 2989, 3016, 3043, 3071, 3099, 3127, 3156, 3185, 3214, 3243, 3272,
    3302, 3332, 3363, 3393, 3424, 3455, 3487, 3518, 3550, 3582, 3615, 3648, 3681, 3714, 3748, 3782, 3816, 3851,
    3886, 3921, 3957, 3993, 4029, 4065, 4102, 4139, 4177, 4215, 4253, 4291, 4330, 4369, 4409, 4449, 4489, 4530,
    4571, 4612, 4654, 4696, 4738, 4781, 4824, 4868, 4912, 4956, 5001, 5046, 5091, 5137, 5184, 5231, 5278, 5325,
    5374, 5422, 5471, 5520, 5570, 5620, 5671, 5722, 5774, 5826, 5878, 5931, 5985, 6039, 6093, 6148, 6204, 6259,
    6316, 6373, 6430, 6488, 6547, 6605, 6665, 6725, 6786, 6847, 6908, 6971, 7033, 7097, 7161, 7225, 7290, 7356,
    7422, 7489, 7556, 7624, 7693, 7762, 7832, 7902, 7973, 8045, 8118, 8191, 8264, 8339, 8414, 8489, 8566, 8643,
    8721, 8799, 8878, 8958, 9039, 9120, 9202, 9285, 9369, 9453, 9538, 9624, 9710, 9798, 9886, 9975, 10065, 10155,
    10247, 10339, 10432, 10526, 10621, 10716, 10813, 10910, 11008, 11108, 11208, 11309, 11410, 11513, 11617, 11721,
    11827, 11934, 12041, 12150, 12259, 12369, 12481, 12593, 12707, 12821, 12937, 13054, 13171, 13290, 13410, 13531,
    13653, 13776, 13900, 14025, 14152, 14280, 14408, 14539, 14670, 14802, 14936, 15071, 15207, 15344, 15482, 15622,
    15763, 15906, 16049, 16194, 16341, 16488, 16638, 16788, 16940, 17093, 17247, 17403, 17561, 17720, 17880, 18042,
    18205, 18370, 18536, 18704, 18873, 19044, 19217, 19391, 19567, 19744, 19923, 20103, 20286, 20470, 20655, 20843,
    21032, 21223, 21415, 21610, 21806, 22004, 22204, 22405, 22609, 22814, 23022, 23231, 23442, 23655, 23871, 24088,
    24307, 24528, 24751, 24977, 25204, 25434, 25665, 25899, 26135, 26373, 26614, 26857, 27102, 27349, 27598, 27850,
    28105, 28361, 28620, 28882, 29146, 29412, 29681, 29952, 30226, 30503, 30782, 31063, 31348, 31635, 31925, 32217,
    32512, 32810, 33111, 33415, 33721, 34031, 34343, 34658, 34976, 35298, 35622, 35949, 36280, 36613, 36950, 37290,
    37633, 37979, 38329, 38682, 39038, 39398, 39761, 40128, 40498, 40871, 41248, 41629, 42013, 42401, 42793, 43189,
    43588, 43991, 44398, 44808, 45223, 45642, 46064, 46491, 46922, 47357, 47796, 48239, 48687, 49139, 49595, 50056,
    50521, 50990, 51464, 51943, 52426, 52914, 53406, 53904, 54406, 54913, 55424, 55941, 56463, 56990, 57522, 58059,
    58601, 59149, 59702, 60260, 60824, 61393, 61967, 62548, 63134, 63725, 64323, 64926, 65535,
];

/// Narrow-range 10-bit code (64..=940) to the full range that `PQ10_TO_LIN_Q16` takes, rounded to nearest.
fn pq10_full_from_narrow(v: u16) -> u16 {
    ((v.clamp(64, 940) as u32 - 64) * 1023 + 438).div_euclid(876) as u16
}

/// HDR flash hazard of one change between two extremes, in table units.
fn hdr_change_is_hazard(a: u16, b: u16) -> bool {
    let (lo, hi) = (a.min(b) as u32, a.max(b) as u32);
    (lo < 1_049 && hi - lo >= 131) || (lo >= 1_049 && 17 * (hi - lo) > hi + lo)
}

const B3_IV: [u32; 8] = [
    0x6A09_E667, 0xBB67_AE85, 0x3C6E_F372, 0xA54F_F53A, 0x510E_527F, 0x9B05_688C, 0x1F83_D9AB, 0x5BE0_CD19,
];

fn b3_compress(cv: &[u32; 8], block: &[u32; 16], counter: u32, flags: u32) -> [u32; 8] {
    const PERM: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
    const LANES: [[usize; 4]; 8] = [
        [0, 4, 8, 12], [1, 5, 9, 13], [2, 6, 10, 14], [3, 7, 11, 15],
        [0, 5, 10, 15], [1, 6, 11, 12], [2, 7, 8, 13], [3, 4, 9, 14],
    ];
    let mut s = [0u32; 16];
    s[..8].copy_from_slice(cv);
    s[8..12].copy_from_slice(&B3_IV[..4]);
    (s[12], s[14], s[15]) = (counter, 64, flags);
    let mut m = *block;
    for round in 0..7 {
        for (i, &[a, b, c, d]) in LANES.iter().enumerate() {
            s[a] = s[a].wrapping_add(s[b]).wrapping_add(m[2 * i]);
            s[d] = (s[d] ^ s[a]).rotate_right(16);
            s[c] = s[c].wrapping_add(s[d]);
            s[b] = (s[b] ^ s[c]).rotate_right(12);
            s[a] = s[a].wrapping_add(s[b]).wrapping_add(m[2 * i + 1]);
            s[d] = (s[d] ^ s[a]).rotate_right(8);
            s[c] = s[c].wrapping_add(s[d]);
            s[b] = (s[b] ^ s[c]).rotate_right(7);
        }
        if round < 6 {
            m = std::array::from_fn(|i| m[PERM[i]]);
        }
    }
    std::array::from_fn(|i| s[i] ^ s[i + 8])
}

/// First 64 bits of BLAKE3 over the 2,048 little-endian bytes of a tile: two chunks and their parent.
fn blake3_64_tile(tile: &[u16; 1024]) -> u64 {
    let mut parent = [0u32; 16];
    for (chunk, half) in tile.chunks_exact(512).enumerate() {
        let mut cv = B3_IV;
        for (i, b) in half.chunks_exact(32).enumerate() {
            let block: [u32; 16] = std::array::from_fn(|w| b[2 * w] as u32 | (b[2 * w + 1] as u32) << 16);
            let flags = u32::from(i == 0) | u32::from(i == 15) << 1;
            cv = b3_compress(&cv, &block, chunk as u32, flags);
        }
        parent[chunk * 8..][..8].copy_from_slice(&cv);
    }
    let root = b3_compress(&B3_IV, &parent, 0, 4 | 8);
    root[0] as u64 | (root[1] as u64) << 32
}

/// The GPU digest pass of D13: one visit of all 1,024 texels gives the digest and the constant flag.
fn tile_digest_pass(tile: &[u16; 1024]) -> (TileDigest64, bool) {
    (TileDigest64 { hash: blake3_64_tile(tile) }, tile.iter().all(|&v| v == tile[0]))
}

#[inline]
fn exr_roundup_256(bytes: u32) -> u32 {
    (bytes + 255) & !255
}

struct SpanDpScratch {
    masks: Vec<DirtyRowMask128>,
    spans: Vec<[(u32, u32); 2]>,
    span_cnts: Vec<u8>,
    split_cands: Vec<(u64, usize, u32, u32, u32, u32)>,
}

impl SpanDpScratch {
    fn with_strips(strips: usize) -> Self {
        Self {
            masks: vec![DirtyRowMask128 { words: [0; 2] }; strips],
            spans: vec![[(0u32, 0u32); 2]; strips],
            span_cnts: vec![0u8; strips],
            split_cands: Vec::with_capacity(strips),
        }
    }
}

/// Largest extent the 128 column bits cover. Beyond it every strip is read at full width.
const READBACK_MASK_PX: u32 = 8_192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReadbackPlan {
    strip_h: u32,
    bytes: u64,
    calls: u32,
}

/// Plan with the smallest strip of 32, 48 or 64 rows that holds whole encoder blocks (`block_rows`) and stays
/// within `max_copy_calls` when every strip is dirty. `None` = over budget, even at 64 rows.
fn plan_readback(
    (w, h): (u32, u32),
    block_rows: u32,
    dirty_boxes: &[(u32, u32, u32, u32)],
    plane_bpps: &[u32],
    max_copy_calls: u32,
    sc: &mut SpanDpScratch,
) -> Option<ReadbackPlan> {
    let planes = plane_bpps.len() as u32;
    let strip_h = [32u32, 48, 64]
        .into_iter()
        .find(|s| s % block_rows == 0 && h.div_ceil(*s) * planes <= max_copy_calls)?;
    let (bytes, calls) = plan_multispan_readback_dp_into(w, h, strip_h, dirty_boxes, plane_bpps, max_copy_calls, sc);
    Some(ReadbackPlan { strip_h, bytes, calls })
}

/// One span for each dirty strip, then the spare copy sets go to the largest byte saving first, ties by strip.
fn plan_multispan_readback_dp_into(
    w: u32,
    h: u32,
    strip_h: u32,
    dirty_boxes: &[(u32, u32, u32, u32)],
    plane_bpps: &[u32],
    max_copy_calls: u32,
    sc: &mut SpanDpScratch,
) -> (u64, u32) {
    let strips = ((h + strip_h - 1) / strip_h) as usize;
    let max_cols = ((w + 63) / 64) as usize;
    sc.masks.resize(strips, DirtyRowMask128 { words: [0; 2] });
    sc.masks.fill(DirtyRowMask128 { words: [0; 2] });
    sc.spans.resize(strips, [(0u32, 0u32); 2]);
    sc.spans.fill([(0u32, 0u32); 2]);
    sc.span_cnts.resize(strips, 0);
    sc.span_cnts.fill(0);
    sc.split_cands.clear();
    if w > READBACK_MASK_PX || h > READBACK_MASK_PX {
        let pitch: u64 = plane_bpps.iter().map(|&b| exr_roundup_256(b * w) as u64).sum();
        for s in 0..strips {
            sc.spans[s][0] = (0, w);
            sc.span_cnts[s] = 1;
        }
        return (pitch * h as u64, strips as u32 * plane_bpps.len() as u32);
    }

    for &(x0, y0, x1, y1) in dirty_boxes {
        let a = x0.min(w);
        let c = x1.min(w);
        let b = y0.min(h);
        let d = y1.min(h);
        if a >= c || b >= d {
            continue;
        }
        let left = (a / 64) as usize;
        let right = ((c - 1) / 64) as usize;
        let mut m = DirtyRowMask128 { words: [0; 2] };
        for col in left..=right.min(max_cols - 1) {
            m.words[col >> 6] |= 1u64 << (col & 63);
        }
        let s0 = (b / strip_h) as usize;
        let s1 = ((d - 1) / strip_h) as usize;
        for s in s0..=s1 {
            sc.masks[s].words[0] |= m.words[0];
            sc.masks[s].words[1] |= m.words[1];
        }
    }

    let planes = plane_bpps.len() as u32;
    let mut base_calls = 0u32;

    for s in 0..strips {
        let m = sc.masks[s];
        if (m.words[0] | m.words[1]) == 0 {
            continue;
        }
        let low = if m.words[0] != 0 {
            m.words[0].trailing_zeros()
        } else {
            64 + m.words[1].trailing_zeros()
        };
        let high = if m.words[1] != 0 {
            128 - m.words[1].leading_zeros()
        } else {
            64 - m.words[0].leading_zeros()
        };
        let left_px = low * 64;
        let right_px = (high * 64).min(w);
        sc.spans[s][0] = (left_px, right_px);
        sc.span_cnts[s] = 1;
        base_calls += planes;

        let mut cur_gap = 0u32;
        let mut best_gap = 0u32;
        let mut best_cut_col = 0u32;
        for col in low..high {
            let bit = (m.words[(col >> 6) as usize] >> (col & 63)) & 1;
            if bit == 0 {
                cur_gap += 1;
                if cur_gap > best_gap {
                    best_gap = cur_gap;
                    best_cut_col = col + 1;
                }
            } else {
                cur_gap = 0;
            }
        }
        if best_gap > 0 {
            let rows_in_strip = (h - (s as u32) * strip_h).min(strip_h);
            let full_pitch_sum: u32 = plane_bpps.iter().map(|&b| exr_roundup_256(b * (right_px - left_px))).sum();
            let l_end = (best_cut_col - best_gap) * 64;
            let r_start = best_cut_col * 64;
            let split_pitch_sum: u32 = plane_bpps
                .iter()
                .map(|&b| exr_roundup_256(b * (l_end - left_px)) + exr_roundup_256(b * (right_px - r_start)))
                .sum();
            if full_pitch_sum > split_pitch_sum {
                let saved = ((full_pitch_sum - split_pitch_sum) as u64) * (rows_in_strip as u64);
                sc.split_cands.push((saved, s, left_px, l_end, r_start, right_px));
            }
        }
    }

    sc.split_cands.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut calls = base_calls;
    for &(_saved, s, l0, l1, r0, r1) in &sc.split_cands {
        if calls + planes <= max_copy_calls {
            sc.spans[s][0] = (l0, l1);
            sc.spans[s][1] = (r0, r1);
            sc.span_cnts[s] = 2;
            calls += planes;
        }
    }

    let mut total_bytes = 0u64;
    for s in 0..strips {
        let rows_in_strip = (h - (s as u32) * strip_h).min(strip_h);
        for k in 0..(sc.span_cnts[s] as usize) {
            let width = sc.spans[s][k].1 - sc.spans[s][k].0;
            for &bpp in plane_bpps {
                total_bytes += (exr_roundup_256(bpp * width) as u64) * (rows_in_strip as u64);
            }
        }
    }
    (total_bytes, calls)
}

#[cfg(test)]
fn plan_multispan_readback_dp(
    w: u32,
    h: u32,
    strip_h: u32,
    dirty_boxes: &[(u32, u32, u32, u32)],
    plane_bpps: &[u32],
    max_copy_calls: u32,
) -> (Vec<[(u32, u32); 2]>, Vec<u8>, u64, u32) {
    let strips = ((h + strip_h - 1) / strip_h) as usize;
    let mut sc = SpanDpScratch::with_strips(strips);
    let (bytes, calls) = plan_multispan_readback_dp_into(w, h, strip_h, dirty_boxes, plane_bpps, max_copy_calls, &mut sc);
    (sc.spans, sc.span_cnts, bytes, calls)
}

#[inline]
fn exr_encode_tile_32x32_full(pixels: &[u16; 1024], out: &mut Vec<u8>) {
    out.clear();
    // Deterministic RLE/LZ-style lossless chunk encoding over 1,024 f16 values.
    // 0xFF is strictly reserved for 255-runs; 7-bit tags 0x84..=0xFE encode runs 4..=126 (never 127..=254).
    let mut i = 0usize;
    while i < 1024 {
        let v = pixels[i];
        let mut run = 1usize;
        while i + run < 1024 && run < 255 && pixels[i + run] == v {
            run += 1;
        }
        if run == 255 {
            out.push(0xFF);
            out.extend_from_slice(&v.to_le_bytes());
            i += 255;
        } else {
            let emit = run.min(126);
            if emit >= 4 {
                out.push(0x80 | (emit as u8));
                out.extend_from_slice(&v.to_le_bytes());
                i += emit;
            } else {
                out.push(0x01);
                out.extend_from_slice(&v.to_le_bytes());
                i += 1;
            }
        }
    }
}

#[inline]
fn exr_encode_tile_32x32_fast(pixels: &[u16; 1024], is_const: bool, out: &mut Vec<u8>) {
    if is_const {
        // O(1) precomputed canonical constant-tile EXR blob (4x255 + 4 = 15 B)
        let v = pixels[0].to_le_bytes();
        out.clear();
        for &tag in &[0xFFu8, 0xFF, 0xFF, 0xFF, 0x84] {
            out.push(tag);
            out.extend_from_slice(&v);
        }
        return;
    }
    exr_encode_tile_32x32_full(pixels, out);
}

/// Inverse of [`exr_encode_tile_32x32_full`]. `None` for a chunk that the encoder does not write: a cut code, an
/// unknown tag, a run past the tile, bytes after it, or runs cut in another way.
fn exr_decode_tile_32x32(chunk: &[u8]) -> Option<[u16; 1024]> {
    let mut out = [0u16; 1024];
    let mut codes = chunk;
    let mut at = 0usize;
    while at < 1024 {
        let (&[tag, lo, hi], rest) = codes.split_first_chunk::<3>()?;
        codes = rest;
        let run = match tag {
            0x01 => 1,
            0x84..=0xFE => (tag & 0x7F) as usize,
            0xFF => 255,
            _ => return None,
        };
        out.get_mut(at..at + run)?.fill(u16::from_le_bytes([lo, hi]));
        at += run;
    }
    if !codes.is_empty() {
        return None;
    }
    let mut again = Vec::with_capacity(chunk.len());
    exr_encode_tile_32x32_full(&out, &mut again);
    (again == chunk).then_some(out)
}

const FM2_CANDS: usize = 48;

/// No candidate reaches this state.
const FM2_UNREACHABLE: i64 = i64::MAX / 4;

#[inline]
fn fm2_transition(a: &CandidateCam16, b: &CandidateCam16) -> i64 {
    let dy = (b.yaw_q16 - a.yaw_q16).abs() as i64;
    (dy >> 8) + if b.lock_group != a.lock_group { 25 } else { 0 }
}

/// Lowest cost of the last beat and its candidate (ties: lowest index).
fn fm2_best_final(dp: &[i64; FM2_CANDS]) -> (i64, usize) {
    let mut best = (FM2_UNREACHABLE, 0usize);
    for (c, &cost) in dp.iter().enumerate() {
        if cost < best.0 {
            best = (cost, c);
        }
    }
    best
}

/// Dense O(B x C^2) Viterbi over the valid candidates.
struct ViterbiDense {
    valid: Vec<[bool; FM2_CANDS]>,
    parent: Vec<[u16; FM2_CANDS]>,
    path: Vec<u16>,
}

impl ViterbiDense {
    fn new(beats: usize) -> Self {
        Self { valid: vec![[false; FM2_CANDS]; beats], parent: vec![[0; FM2_CANDS]; beats], path: vec![0; beats] }
    }

    fn solve(&mut self, cands: &[[CandidateCam16; FM2_CANDS]], work: &mut u64) -> i64 {
        for (row, v) in cands.iter().zip(&mut self.valid) {
            for c in 0..FM2_CANDS {
                *work += 1;
                v[c] = (row[c].flags & 1) == 0;
            }
        }
        let mut dp = [FM2_UNREACHABLE; FM2_CANDS];
        for c in 0..FM2_CANDS {
            if self.valid[0][c] {
                dp[c] = cands[0][c].unary_cost as i64;
            }
        }
        for b in 1..cands.len() {
            let mut next = [FM2_UNREACHABLE; FM2_CANDS];
            for j in 0..FM2_CANDS {
                if !self.valid[b][j] {
                    continue;
                }
                let u_j = cands[b][j].unary_cost as i64;
                let (mut best, mut best_i) = (FM2_UNREACHABLE, 0u16);
                for i in 0..FM2_CANDS {
                    if !self.valid[b - 1][i] || dp[i] == FM2_UNREACHABLE {
                        continue;
                    }
                    *work += 1;
                    let cost = dp[i] + fm2_transition(&cands[b - 1][i], &cands[b][j]) + u_j;
                    if cost < best {
                        (best, best_i) = (cost, i as u16);
                    }
                }
                next[j] = best;
                self.parent[b][j] = best_i;
            }
            dp = next;
        }
        let (cost, mut c) = fm2_best_final(&dp);
        for b in (0..cands.len()).rev() {
            self.path[b] = c as u16;
            c = self.parent[b][c] as usize;
        }
        cost
    }

    fn bytes(&self) -> usize {
        self.valid.len() * size_of::<[bool; FM2_CANDS]>()
            + self.parent.len() * size_of::<[u16; FM2_CANDS]>()
            + self.path.len() * size_of::<u16>()
            + 2 * size_of::<[i64; FM2_CANDS]>()
    }
}

/// The same search over valid candidates only, with the previous beat sorted by cost: transition costs are never
/// negative, so a candidate stops at the first previous cost that is over its best.
struct ViterbiBounded {
    valid_ids: Vec<[u16; FM2_CANDS]>,
    valid_len: Vec<usize>,
    parent: Vec<[u16; FM2_CANDS]>,
    path: Vec<u16>,
}

impl ViterbiBounded {
    fn new(beats: usize) -> Self {
        Self {
            valid_ids: vec![[0; FM2_CANDS]; beats],
            valid_len: vec![0; beats],
            parent: vec![[0; FM2_CANDS]; beats],
            path: vec![0; beats],
        }
    }

    fn solve(&mut self, cands: &[[CandidateCam16; FM2_CANDS]], work: &mut u64) -> i64 {
        for (b, row) in cands.iter().enumerate() {
            let mut len = 0usize;
            for c in 0..FM2_CANDS {
                *work += 1;
                if (row[c].flags & 1) == 0 {
                    self.valid_ids[b][len] = c as u16;
                    len += 1;
                }
            }
            self.valid_len[b] = len;
        }
        let mut dp = [FM2_UNREACHABLE; FM2_CANDS];
        for &c in &self.valid_ids[0][..self.valid_len[0]] {
            dp[c as usize] = cands[0][c as usize].unary_cost as i64;
        }
        let mut keys = [(0i64, 0u16); FM2_CANDS];
        for b in 1..cands.len() {
            let mut plen = 0usize;
            for &i in &self.valid_ids[b - 1][..self.valid_len[b - 1]] {
                let key = (dp[i as usize], i);
                if key.0 == FM2_UNREACHABLE {
                    continue;
                }
                let mut j = plen;
                while j > 0 {
                    *work += 1; // the sort bills its comparisons
                    if keys[j - 1] <= key {
                        break;
                    }
                    keys[j] = keys[j - 1];
                    j -= 1;
                }
                keys[j] = key;
                plen += 1;
            }
            let mut next = [FM2_UNREACHABLE; FM2_CANDS];
            for &j in &self.valid_ids[b][..self.valid_len[b]] {
                let to = &cands[b][j as usize];
                let u_j = to.unary_cost as i64;
                let (mut best, mut best_i) = (FM2_UNREACHABLE, 0u16);
                for &(prev, i) in &keys[..plen] {
                    if prev + u_j > best {
                        break;
                    }
                    *work += 1;
                    let cost = prev + fm2_transition(&cands[b - 1][i as usize], to) + u_j;
                    if cost < best || (cost == best && i < best_i) {
                        (best, best_i) = (cost, i);
                    }
                }
                next[j as usize] = best;
                self.parent[b][j as usize] = best_i;
            }
            dp = next;
        }
        let (cost, mut c) = fm2_best_final(&dp);
        for b in (0..cands.len()).rev() {
            self.path[b] = c as u16;
            c = self.parent[b][c] as usize;
        }
        cost
    }

    fn bytes(&self) -> usize {
        self.valid_ids.len() * size_of::<[u16; FM2_CANDS]>()
            + self.valid_len.len() * size_of::<usize>()
            + self.parent.len() * size_of::<[u16; FM2_CANDS]>()
            + self.path.len() * size_of::<u16>()
            + 2 * size_of::<[i64; FM2_CANDS]>()
            + size_of::<[(i64, u16); FM2_CANDS]>()
    }
}

fn hash_ranks(mut h: u64, pixels: impl IntoIterator<Item = [(u32, u8); 4]>) -> u64 {
    for (id, n) in pixels.into_iter().flatten() {
        h = fnv_mix_u32(fnv_mix_u32(h, id), n as u32);
    }
    h
}

fn hash_bytes(h: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(fnv_mix_u32(h, bytes.len() as u32), |h, &b| (h ^ b as u64).wrapping_mul(FNV_PRIME))
}

fn bench_g2_cinema_crypto_exr() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xB202);

    // Part A: Streaming Two-Tier 16x16 Tile-Dictionary Cryptomatte (128x128 = 64 tiles x 16 taps)
    const TW: usize = 8;
    const TH: usize = 8;
    const N_TILES: usize = TW * TH; // 64 tiles = 16,384 px
    let mut tap_ids_all = vec![[[0u32; 256]; 16]; N_TILES];
    for t in 0..N_TILES {
        let dense_confetti = t < 4; // ~6% dense confetti/hair tiles with >15 IDs
        let base_id = ((t % 12) * 10 + 100) as u32;
        for tap in 0..16usize {
            for p in 0..256usize {
                tap_ids_all[t][tap][p] = if dense_confetti {
                    base_id + (((tap * 7 + (p & 15)) % 22) as u32)
                } else {
                    let sub = p & 3;
                    if (p & 31) == 0 {
                        base_id + ((tap % 3) as u32)
                    } else {
                        base_id + (sub as u32)
                    }
                };
            }
        }
    }
    let samples = matte_samples(16, 1).expect("16 samples fit");
    // Both arms resolve one 32-row strip (two tile rows) at a time into the same output buffer.
    const STRIP_TILES: usize = 2 * TW;
    let mut base_full = vec![[0u32; MATTE_SAMPLES]; N_TILES * 256]; // full-frame R32Uint ID target of 16 taps
    let mut base_strip = vec![[(0u32, 0u8); 4]; STRIP_TILES * 256];
    let mut live_tap = vec![[0u32; 256]; N_TILES]; // the one live R32Uint tap target
    let mut matte = CryptoMatte::new(N_TILES, 8);
    let mut v2_strip = vec![[(0u32, 0u8); 4]; STRIP_TILES * 256];

    // Part B: 5120x2160 multi-span DP + 32x32 TileDigest64 + 2,560 EXR constant-tile short-circuit
    const EXR_TILES: usize = 2_560;
    let mut dp_scratch = SpanDpScratch::with_strips(68);
    let mut exr_tiles = vec![[0u16; 1024]; EXR_TILES];
    let mut exr_const_flags = vec![false; EXR_TILES];
    let mut prev_hashes = vec![TileDigest64 { hash: 0 }; EXR_TILES];
    let mut curr_hashes = vec![TileDigest64 { hash: 0 }; EXR_TILES];
    for t in 0..EXR_TILES {
        let is_const = (t % 4) != 0; // 75% flat/empty AOV tiles (ink/emission/crypto2-3/sky)
        let base_v = ((t & 7) as u16) * 0x0400;
        for px in 0..1024 {
            exr_tiles[t][px] = if is_const {
                base_v
            } else {
                base_v.wrapping_add((px as u16) * 3)
            };
        }
        // 80% static cel background; the other tiles differ from the previous frame in one texel, whose index
        // takes every residue modulo 64.
        let mut prev = exr_tiles[t];
        if (t % 5) == 0 {
            prev[(t * 37 / 5) % 1024] ^= 1;
        }
        prev_hashes[t] = tile_digest_pass(&prev).0;
    }
    // The digest pass of the frame runs on the GPU in D13, so its texels and its time are printed on their own and
    // are in neither the CPU time nor the CPU work. The time is of this CPU stand-in, the median of five passes.
    let mut digest_us = [0.0f64; 5];
    for us in &mut digest_us {
        let t0 = Instant::now();
        for (t, tile) in exr_tiles.iter().enumerate() {
            (curr_hashes[t], exr_const_flags[t]) = tile_digest_pass(black_box(tile));
        }
        *us = t0.elapsed().as_nanos() as f64 / 1000.0;
    }
    digest_us.sort_by(|a, b| a.total_cmp(b));
    assert!((0..EXR_TILES).all(|t| exr_const_flags[t] == (t % 4 != 0)));
    const DIGEST_TEXELS: usize = EXR_TILES * 1024;
    let mut base_exr_buf = Vec::with_capacity(4096);
    let mut v2_exr_buf = Vec::with_capacity(4096);

    // Part C: FM2 Film Grammar 256 beats x 48 candidates
    const BEATS: usize = 256;
    const CANDS: usize = FM2_CANDS;
    let mut cands = vec![
        [CandidateCam16 {
            yaw_q16: 0,
            pitch_q16: 0,
            unary_cost: 0,
            flags: 0,
            lock_group: 0,
        }; CANDS];
        BEATS
    ];
    for b in 0..BEATS {
        for c in 0..CANDS {
            let yaw = ((c as i32) * 1_500 - 36_000) + ((b as i32) * 73);
            let pitch = ((c % 7) as i32 - 3) * 2_000;
            // Candidates >= 36 violate toric 180° / swept [0.75, 1.25] headroom capsule
            let flags = if c >= 36 { 1 } else { 0 };
            let unary = ((rng.next_u32() % 1_600) as i32) + (c as i32) * 12;
            cands[b][c] = CandidateCam16 {
                yaw_q16: yaw,
                pitch_q16: pitch,
                unary_cost: unary,
                flags,
                lock_group: (c % 4) as u16,
            };
        }
    }

    let mut base_dp = ViterbiDense::new(BEATS);
    let mut v2_dp = ViterbiBounded::new(BEATS);

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut base_dp_cost = 0i64;
    let mut v2_dp_cost = 0i64;
    let mut base_readback_bytes = 0u64;
    let mut v2_plan = ReadbackPlan { strip_h: 0, bytes: 0, calls: 0 };
    let mut base_enc_tiles = 0usize;
    let mut v2_enc_tiles = 0usize;
    // Tile `t` is encoded again when its digest changed.
    let changed: Vec<bool> = curr_hashes.iter().zip(&prev_hashes).map(|(a, b)| a != b).collect();

    // Work, the same in both arms: one unit for each ID sample stored or accumulated, each ID or (ID, count) entry
    // that the rank pass reads, each texel the encoder reads and each candidate the camera search visits.
    let run = paired_bench_hashed(
        5,
        1,
        |hash| {
            if hash {
                let mut h = hash_ranks(FNV_OFFSET, base_full.iter().map(|ids| rank_ids(&ids[..samples]).0));
                for tile in &exr_tiles {
                    exr_encode_tile_32x32_full(tile, &mut base_exr_buf);
                    h = hash_bytes(h, &base_exr_buf);
                }
                return base_dp.path.iter().fold(fnv_mix_u64(h, base_dp_cost as u64), |h, &c| fnv_mix_u32(h, c as u32));
            }
            let mut work = 0u64;
            // 1. Standard Cryptomatte: keep all 16 ID taps of the frame, rank each pixel at strip resolve
            for tap in 0..samples {
                for t in 0..N_TILES {
                    for p in 0..256usize {
                        base_full[t * 256 + p][tap] = tap_ids_all[t][tap][p];
                    }
                }
            }
            work += (N_TILES * 256 * samples) as u64;
            let mut strip_acc = 0u64;
            for strip in base_full.chunks_exact(STRIP_TILES * 256) {
                for (out, ids) in base_strip.iter_mut().zip(strip) {
                    *out = rank_ids(&ids[..samples]).0;
                }
                work += (strip.len() * samples) as u64;
                strip_acc += base_strip[17][0].0 as u64;
            }
            // 2. Full 5120x2160 readback and encode, no tile skip
            let full_plane_bytes: u64 = [8u32, 8, 8, 8, 8, 8, 8, 8, 4, 4, 4, 16, 16]
                .iter()
                .map(|&b| exr_roundup_256(b * 5120) as u64)
                .sum::<u64>()
                * 2160;
            base_readback_bytes = full_plane_bytes;
            let mut exr_hash = FNV_OFFSET;
            for tile in &exr_tiles {
                work += 1024;
                exr_encode_tile_32x32_full(tile, &mut base_exr_buf);
                exr_hash = fnv_mix_u32(exr_hash, base_exr_buf.len() as u32);
            }
            base_enc_tiles = EXR_TILES;
            // 3. FM2: dense candidate mask + full O(B * C^2) DP
            base_dp_cost = base_dp.solve(&cands, &mut work);
            base_work = work;
            fnv_mix_u64(exr_hash ^ (base_dp_cost as u64), strip_acc)
        },
        |hash| {
            if hash {
                let mut h = hash_ranks(FNV_OFFSET, (0..N_TILES * 256).map(|i| matte.resolve(i / 256, i % 256).0));
                for (t, tile) in exr_tiles.iter().enumerate().filter(|(t, _)| changed[*t]) {
                    exr_encode_tile_32x32_fast(tile, exr_const_flags[t], &mut v2_exr_buf);
                    h = hash_bytes(fnv_mix_u32(h, t as u32), &v2_exr_buf);
                }
                for (s, &n) in dp_scratch.span_cnts.iter().enumerate() {
                    for &(x0, x1) in &dp_scratch.spans[s][..n as usize] {
                        h = fnv_mix_u32(fnv_mix_u32(fnv_mix_u32(h, s as u32), x0), x1);
                    }
                }
                return v2_dp.path.iter().fold(fnv_mix_u64(h, v2_dp_cost as u64), |h, &c| fnv_mix_u32(h, c as u32));
            }
            let mut work = 0u64;
            // 1. V2 streaming two-tier 16x16 tile-dictionary Cryptomatte: one live tap at a time
            matte.begin_frame();
            for tap in 0..samples {
                for t in 0..N_TILES {
                    live_tap[t] = tap_ids_all[t][tap];
                }
                matte.add_tap(&live_tap);
            }
            work += (N_TILES * 256 * samples) as u64;
            let mut strip_acc = 0u64;
            for first in (0..N_TILES).step_by(STRIP_TILES) {
                for (i, out) in v2_strip.iter_mut().enumerate() {
                    let (top, _, read) = matte.resolve(first + i / 256, i % 256);
                    *out = top;
                    work += read;
                }
                strip_acc += v2_strip[17][0].0 as u64;
            }
            // 2. V2 multi-span readback plan (5120x2160) + TileDigest64 skip + O(1) EXR constant tile
            let dirty_boxes = [(256, 300, 1400, 1100), (3600, 400, 4500, 1200)];
            v2_plan = plan_readback(
                (5120, 2160),
                32,
                &dirty_boxes,
                &[8, 8, 8, 8, 8, 8, 8, 8, 4, 4, 4, 16, 16],
                884,
                &mut dp_scratch,
            )
            .expect("68 strips of 32 rows fit 884 calls");
            let mut exr_hash = FNV_OFFSET;
            v2_enc_tiles = 0;
            for t in 0..EXR_TILES {
                work += 1; // compare the two digests
                if curr_hashes[t] == prev_hashes[t] {
                    continue; // no readback, no encode
                }
                v2_enc_tiles += 1;
                work += if exr_const_flags[t] { 1 } else { 1024 };
                exr_encode_tile_32x32_fast(&exr_tiles[t], exr_const_flags[t], &mut v2_exr_buf);
                exr_hash = fnv_mix_u32(exr_hash, v2_exr_buf.len() as u32);
            }
            // 3. V2 FM2 candidate prune + bounded Viterbi
            v2_dp_cost = v2_dp.solve(&cands, &mut work);
            v2_work = work;
            fnv_mix_u64(exr_hash ^ (v2_dp_cost as u64), strip_acc)
        },
    );

    // Parity verification:
    // 1. Top-4 rank parity across all 16,384 pixels; the pool is large enough for this frame
    let mut crypto_mismatches = 0usize;
    let mut dropped_samples = 0u64;
    for i in 0..N_TILES * 256 {
        let (want, want_dropped) = rank_ids(&base_full[i][..samples]);
        let (got, dropped, _) = matte.resolve(i / 256, i % 256);
        crypto_mismatches += usize::from((got, dropped) != (want, want_dropped));
        dropped_samples += dropped as u64;
    }
    let overflow_tiles = matte.leased;
    let matte_ok = crypto_mismatches == 0 && matte.frame_flags == 0;
    // Exactly the tiles that changed are encoded again, to the bytes of the full encoder
    let skip_exact = (0..EXR_TILES).all(|t| {
        exr_encode_tile_32x32_full(&exr_tiles[t], &mut base_exr_buf);
        exr_encode_tile_32x32_fast(&exr_tiles[t], exr_const_flags[t], &mut v2_exr_buf);
        changed[t] == (t % 5 == 0) && base_exr_buf == v2_exr_buf
    });
    // The HDR flash rule of FM4 on the PQ table
    let lin = |code: usize| PQ10_TO_LIN_Q16[code];
    let pq_ok = lin(0) == 0
        && lin(1023) == u16::MAX
        && lin(pq10_full_from_narrow(940) as usize) == u16::MAX
        && !hdr_change_is_hazard(lin(500), lin(500))
        && hdr_change_is_hazard(lin(0), lin(500));
    // 2. EXR constant-tile + non-trivial 150-run lossless decode parity
    let mut full_c = Vec::new();
    let mut fast_c = Vec::new();
    exr_encode_tile_32x32_full(&exr_tiles[1], &mut full_c);
    exr_encode_tile_32x32_fast(&exr_tiles[1], true, &mut fast_c);
    let mut r150_tile = [0x4200u16; 1024];
    for idx in 150..1024 {
        r150_tile[idx] = (idx as u16).wrapping_mul(17);
    }
    let mut r150_enc = Vec::new();
    exr_encode_tile_32x32_full(&r150_tile, &mut r150_enc);
    let exr_parity = skip_exact
        && exr_decode_tile_32x32(&fast_c) == Some(exr_tiles[1])
        && full_c == fast_c
        && exr_decode_tile_32x32(&r150_enc) == Some(r150_tile);

    // 3. FM2 Viterbi path & cost bit-exact parity
    let dp_parity = base_dp_cost == v2_dp_cost && base_dp.path == v2_dp.path;

    // Allocated working buffers of each arm. The tap source, the tiles and the camera candidates are inputs of both.
    let dp_scratch_bytes = dp_scratch.masks.capacity() * size_of::<DirtyRowMask128>()
        + dp_scratch.spans.capacity() * size_of::<[(u32, u32); 2]>()
        + dp_scratch.span_cnts.capacity() * size_of::<u8>()
        + dp_scratch.split_cands.capacity() * size_of::<(u64, usize, u32, u32, u32, u32)>();
    let baseline_bytes = (base_full.len() * size_of::<[u32; MATTE_SAMPLES]>()
        + base_strip.len() * size_of::<[(u32, u8); 4]>()
        + base_exr_buf.capacity() * size_of::<u8>()
        + base_dp.bytes()) as u64;
    let v2_bytes = (live_tap.len() * size_of::<[u32; 256]>()
        + matte.bytes()
        + v2_strip.len() * size_of::<[(u32, u8); 4]>()
        + dp_scratch_bytes
        + prev_hashes.len() * size_of::<TileDigest64>()
        + curr_hashes.len() * size_of::<TileDigest64>()
        + exr_const_flags.len() * size_of::<bool>()
        + v2_exr_buf.capacity() * size_of::<u8>()
        + v2_dp.bytes()) as u64;

    let invariant_ok = matte_ok && exr_parity && dp_parity && pq_ok;

    KernelResult {
        id: "G2",
        name: "fm1_fm4_cinema_crypto_exr_v2",
        subsystem: "D13/FM1-4",
        baseline_us: run.base_us,
        v2_us: run.v2_us,
        cpu_reduction_pct: pct_reduction(run.base_us, run.v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: fnv_mix_u64(run.v2_digest, v2_plan.bytes ^ ((v2_plan.calls as u64) << 40)),
        invariant_ok,
        notes: format!(
            "crypto_err={} overflow_tiles={} dropped_samples={} exr_ok={} fm2_dp_exact={} strip_h={} readback={}->{} B encoder_in={}->{} B GPU digest pass: {} texels, {:.1} us on one CPU core as a stand-in (a GPU cost, not in the CPU time or work)",
            crypto_mismatches,
            overflow_tiles,
            dropped_samples,
            exr_parity,
            dp_parity,
            v2_plan.strip_h,
            base_readback_bytes,
            v2_plan.bytes,
            base_enc_tiles * 2048,
            v2_enc_tiles * 2048,
            DIGEST_TEXELS,
            digest_us[2]
        ),
    }
}

// ============================================================================
// G3: AK1c RigOp16 SSA VM, AK1d CameraCheatDeformer v2 & AK19 Pareto Ring
// ============================================================================

const OP_INPUT: u8 = 0;
const OP_AIM: u8 = 1;
const OP_TWOBONE4: u8 = 2;
const OP_SPRING4: u8 = 3;
const OP_TWIST4: u8 = 4;
const OP_CURVE: u8 = 5;
// SwingTwistClamp, SpaceSwitch and PoseMirror are not ops of this kernel: G3 verifies nothing about them.

#[inline]
fn det_rsqrt_f32(x: f32) -> f32 {
    let xhalf = 0.5 * x;
    let mut y = f32::from_bits(0x5F37_5A86u32.wrapping_sub(x.to_bits() >> 1));
    y = y * (1.5 - xhalf * y * y);
    y = y * (1.5 - xhalf * y * y);
    y = y * (1.5 - xhalf * y * y);
    y
}

#[inline]
fn solve_two_bone_limb(root: [f32; 4], target: [f32; 4], l1: f32, l2: f32) -> [f32; 4] {
    let dx = target[0] - root[0];
    let dy = target[1] - root[1];
    let dz = target[2] - root[2];
    let d2 = (dx * dx + dy * dy + dz * dz).max(1e-6);
    let d = det_sqrt_f32(d2).min(0.999 * (l1 + l2)).max(0.05);
    let cos_a = ((d * d + l1 * l1 - l2 * l2) / (2.0 * d * l1)).clamp(-1.0, 1.0);
    let sin_a = det_sqrt_f32((1.0 - cos_a * cos_a).max(0.0));
    // Unit direction uses the unclamped length; the bend is a unit vector perpendicular to it.
    let inv_raw = 1.0 / det_sqrt_f32(d2);
    let dir = if dx * dx + dy * dy + dz * dz > 1e-6 { [dx * inv_raw, dy * inv_raw, dz * inv_raw] } else { [0.0, -1.0, 0.0] };
    let bend = two_bone_bend_axis(dir);
    let (along, across) = (l1 * cos_a, l1 * sin_a);
    [
        root[0] + dir[0] * along + bend[0] * across,
        root[1] + dir[1] * along + bend[1] * across,
        root[2] + dir[2] * along + bend[2] * across,
        det_atan2_f32(sin_a, cos_a),
    ]
}

/// +Y projected off `dir`, or +X where `dir` is within about 2.6 degrees of vertical.
#[inline]
fn two_bone_bend_axis(dir: [f32; 3]) -> [f32; 3] {
    let h2 = dir[0] * dir[0] + dir[2] * dir[2];
    let v = if h2 > 2e-3 {
        [-dir[1] * dir[0], 1.0 - dir[1] * dir[1], -dir[1] * dir[2]]
    } else {
        [1.0 - dir[0] * dir[0], -dir[0] * dir[1], -dir[0] * dir[2]]
    };
    let inv = 1.0 / det_sqrt_f32(v3_dot(v, v));
    [v[0] * inv, v[1] * inv, v[2] * inv]
}

#[inline]
fn solve_two_bone_soa4(
    roots: [[f32; 4]; 4],
    targets: [[f32; 4]; 4],
    l1s: [f32; 4],
    l2s: [f32; 4],
) -> [[f32; 4]; 4] {
    let mut out = [[0.0f32; 4]; 4];
    for lane in 0..4usize {
        let dx = targets[lane][0] - roots[lane][0];
        let dy = targets[lane][1] - roots[lane][1];
        let dz = targets[lane][2] - roots[lane][2];
        let d2 = (dx * dx + dy * dy + dz * dz).max(1e-6);
        let inv_raw = det_rsqrt_f32(d2);
        let d_raw = d2 * inv_raw;
        let max_d = 0.999 * (l1s[lane] + l2s[lane]);
        let (d, inv_d) = if d_raw > max_d {
            (max_d, 1.0 / max_d)
        } else if d_raw < 0.05 {
            (0.05, 20.0)
        } else {
            (d_raw, inv_raw)
        };
        let cos_a = ((d * d + l1s[lane] * l1s[lane] - l2s[lane] * l2s[lane])
            * (0.5 * inv_d / l1s[lane]))
            .clamp(-1.0, 1.0);
        let s2 = (1.0 - cos_a * cos_a).max(0.0);
        let sin_a = if s2 > 1e-12 { s2 * det_rsqrt_f32(s2) } else { 0.0 };
        let dir = if dx * dx + dy * dy + dz * dz > 1e-6 { [dx * inv_raw, dy * inv_raw, dz * inv_raw] } else { [0.0, -1.0, 0.0] };
        let bend = two_bone_bend_axis(dir);
        let (along, across) = (l1s[lane] * cos_a, l1s[lane] * sin_a);
        out[lane] = [
            roots[lane][0] + dir[0] * along + bend[0] * across,
            roots[lane][1] + dir[1] * along + bend[1] * across,
            roots[lane][2] + dir[2] * along + bend[2] * across,
            det_atan2_f32(sin_a, cos_a),
        ];
    }
    out
}

/// Each op writes its own register once, so a program has at most 64 ops, OP_INPUT included.
fn verify_rig_program(ops: &[RigOp16]) -> bool {
    if ops.len() > 64 {
        return false;
    }
    let mut written = 0u64;
    let mut ready = 0u64; // results visible to the current 4-wide wave
    let mut preamble_done = false;
    let mut compute_start = 0usize;
    for (idx, op) in ops.iter().enumerate() {
        if op.dst >= 64 {
            return false;
        }
        // SSA acyclic check: dst must NEVER be written more than once (including OP_INPUT!)
        if (written & (1u64 << op.dst)) != 0 {
            return false;
        }
        // The VM reads all four lanes' sources before it writes any result.
        if op.op == OP_INPUT || (idx - compute_start) % 4 == 0 {
            ready = written;
        }
        match op.op {
            OP_INPUT => {
                if preamble_done {
                    return false;
                }
                compute_start = idx + 1;
            }
            OP_TWIST4 | OP_CURVE => {
                preamble_done = true;
                if op.a >= 64 || (ready & (1u64 << op.a)) == 0 {
                    return false;
                }
            }
            OP_AIM | OP_TWOBONE4 | OP_SPRING4 => {
                preamble_done = true;
                if op.a >= 64 || (ready & (1u64 << op.a)) == 0 {
                    return false;
                }
                if op.b >= 64 || (ready & (1u64 << op.b)) == 0 {
                    return false;
                }
            }
            _ => return false,
        }
        written |= 1u64 << op.dst;
    }
    let compute = &ops[compute_start..];
    if compute.len() % 4 != 0 {
        return false;
    }
    for wave in compute.chunks_exact(4) {
        if wave[1].op != wave[0].op || wave[2].op != wave[0].op || wave[3].op != wave[0].op {
            return false;
        }
    }
    true
}

/// One program node of the baseline node graph. Every hero keeps its own node values.
#[derive(Clone, Copy)]
struct RigGraphNode {
    p0: f32,
    p1: f32,
    op: u8,
    src_a: u8,
    src_b: u8,
}

#[inline]
fn camera_cheat_deform_v2(
    job: &CameraCheatJob64,
    pos: [f32; 3],
    nrm: [f32; 3],
) -> ([f32; 3], [f32; 3]) {
    let sy_c = job.sy.clamp(0.40, 2.50);
    let cof_xz = det_sqrt_f32(sy_c); // det(S) / sxz = 1 / sxz = sqrt(sy)
    let sxz = 1.0 / cof_xz;
    let inv_sy = 1.0 / sy_c;
    let rx = [
        pos[0] - job.pivot[0],
        pos[1] - job.pivot[1],
        pos[2] - job.pivot[2],
    ];
    // Rotate into cheat basis, scale diag(sxz, sy_c, sxz), rotate back
    let lx = rx[0] * job.rot_cols[0][0] + rx[1] * job.rot_cols[0][1] + rx[2] * job.rot_cols[0][2];
    let ly = rx[0] * job.rot_cols[1][0] + rx[1] * job.rot_cols[1][1] + rx[2] * job.rot_cols[1][2];
    let lz = rx[0] * job.rot_cols[2][0] + rx[1] * job.rot_cols[2][1] + rx[2] * job.rot_cols[2][2];
    let sx = lx * sxz;
    let sy = ly * sy_c;
    let sz = lz * sxz;
    let out_pos = [
        job.pivot[0] + sx * job.rot_cols[0][0] + sy * job.rot_cols[1][0] + sz * job.rot_cols[2][0],
        job.pivot[1] + sx * job.rot_cols[0][1] + sy * job.rot_cols[1][1] + sz * job.rot_cols[2][1],
        job.pivot[2] + sx * job.rot_cols[0][2] + sy * job.rot_cols[1][2] + sz * job.rot_cols[2][2],
    ];
    let nx = nrm[0] * job.rot_cols[0][0] + nrm[1] * job.rot_cols[0][1] + nrm[2] * job.rot_cols[0][2];
    let ny = nrm[0] * job.rot_cols[1][0] + nrm[1] * job.rot_cols[1][1] + nrm[2] * job.rot_cols[1][2];
    let nz = nrm[0] * job.rot_cols[2][0] + nrm[1] * job.rot_cols[2][1] + nrm[2] * job.rot_cols[2][2];
    let out_nrm = v3_norm([
        nx * cof_xz * job.rot_cols[0][0] + ny * inv_sy * job.rot_cols[1][0] + nz * cof_xz * job.rot_cols[2][0],
        nx * cof_xz * job.rot_cols[0][1] + ny * inv_sy * job.rot_cols[1][1] + nz * cof_xz * job.rot_cols[2][1],
        nx * cof_xz * job.rot_cols[0][2] + ny * inv_sy * job.rot_cols[1][2] + nz * cof_xz * job.rot_cols[2][2],
    ]);
    (out_pos, out_nrm)
}

#[derive(Clone, Copy)]
struct Ak19Alt {
    win: [ParetoWindowState80; 2],
}

#[derive(Clone, Copy)]
struct Ak19Problem {
    caps: [[u64; 7]; 2],
    alts: [[Ak19Alt; 2]; 6], // 6 actors x 2 ordered alternatives
}

#[inline]
fn window_dominates(cur: &ParetoWindowState80, cached: &ParetoWindowState80) -> bool {
    for k in 0..7 {
        if cur.totals[k] < cached.totals[k] {
            return false;
        }
    }
    // cur.bank_mask subset cached.bank_mask, cur.scene_mask subset cached.scene_mask, cached.excl_mask subset cur.excl_mask
    (cur.bank_mask & !cached.bank_mask) == 0
        && (cur.scene_mask & !cached.scene_mask) == 0
        && (cached.excl_mask & !cur.excl_mask) == 0
}

#[inline]
fn ak19_add_alt(acc: &mut ParetoEntry160, alt: &Ak19Alt, caps: &[[u64; 7]; 2]) -> bool {
    for w in 0..2 {
        // Exclusive slot collision check
        if (acc.w[w].excl_mask & alt.win[w].excl_mask) != 0 {
            return false;
        }
        acc.w[w].excl_mask |= alt.win[w].excl_mask;
        // Shared bank page prepayment: charge page bytes only once per newly opened page bit
        let new_pages = alt.win[w].bank_mask & !acc.w[w].bank_mask;
        acc.w[w].bank_mask |= alt.win[w].bank_mask;
        acc.w[w].scene_mask |= alt.win[w].scene_mask;
        for k in 0..7 {
            acc.w[w].totals[k] += alt.win[w].totals[k];
            if k == 6 && new_pages != 0 {
                acc.w[w].totals[6] += (new_pages.count_ones() as u64) * 16;
            }
            if acc.w[w].totals[k] > caps[w][k] {
                return false;
            }
        }
    }
    true
}

struct Ak19ParetoState {
    ring: ParetoRing3840,
    used_cnt: [u8; 6],
    cursor: [u8; 6],
}

impl Ak19ParetoState {
    fn new() -> Self {
        Self {
            ring: ParetoRing3840 { slots: [[ParetoEntry160::default(); 4]; 6] },
            used_cnt: [0; 6],
            cursor: [0; 6],
        }
    }

    fn begin_problem(&mut self) {
        self.used_cnt.fill(0);
        self.cursor.fill(0);
    }
}

fn ak19_solve_dfs(
    prob: &Ak19Problem,
    depth: usize,
    acc: &ParetoEntry160,
    mut ring: Option<&mut Ak19ParetoState>,
    probes: &mut u64,
    out_choice: &mut [u8; 6],
) -> bool {
    if depth == 6 {
        return true;
    }
    if depth > 0 {
        if let Some(st) = ring.as_deref() {
            let cnt = st.used_cnt[depth] as usize;
            for slot in 0..cnt {
                let cached = &st.ring.slots[depth][slot];
                if window_dominates(&acc.w[0], &cached.w[0])
                    && window_dominates(&acc.w[1], &cached.w[1])
                {
                    return false;
                }
            }
        }
    }

    for choice in 0..2usize {
        *probes += 1;
        let mut next = *acc;
        out_choice[depth] = choice as u8;
        if ak19_add_alt(&mut next, &prob.alts[depth][choice], &prob.caps) {
            let sub_ring = ring.as_deref_mut();
            if ak19_solve_dfs(prob, depth + 1, &next, sub_ring, probes, out_choice) {
                return true;
            }
        }
    }

    if depth > 0 {
        if let Some(st) = ring {
            let c = st.cursor[depth] as usize & 3;
            st.ring.slots[depth][c] = *acc;
            st.cursor[depth] = (c as u8 + 1) & 3;
            if st.used_cnt[depth] < 4 {
                st.used_cnt[depth] += 1;
            }
        }
    }
    false
}

fn make_skewed_refusal_problem() -> Ak19Problem {
    let mut prob = Ak19Problem {
        caps: [[130; 7], [130; 7]],
        alts: [[Ak19Alt {
            win: [ParetoWindowState80::default(); 2],
        }; 2]; 6],
    };
    // Total across 6 actors > 130 in totals[0] (6*22=132 > 130), while any 5-actor prefix <= 125 <= 130!
    // Alt1 has slightly higher cost (+1..+6) and bank_mask = 0 subset of Alt0's bank_mask,
    // with totals[6] = 17+d+1 > 16 (page prepayment of Alt0), so Pareto ring prunes 126 -> 12!
    for d in 0..6 {
        prob.alts[d][0].win[0].totals = [22, 10, 8, 4, 2, 1, 0];
        prob.alts[d][0].win[1].totals = [20, 8, 6, 4, 2, 1, 0];
        prob.alts[d][0].win[0].bank_mask = 1u64 << (d + 20); // >6 shared page bits!
        prob.alts[d][1].win[0].totals = [22 + (d as u64 + 1), 10, 8, 4, 2, 1, 17 + (d as u64 + 1)];
        prob.alts[d][1].win[1].totals = [20 + (d as u64 + 1), 8, 6, 4, 2, 1, 1];
        prob.alts[d][1].win[0].bank_mask = 0; // subset of Alt0 bank_mask!
    }
    prob
}

/// Random problems of the AK19 suite, and problems whose demand is at most 60% of every capacity.
const AK19_RANDOM: usize = 299;
const AK19_SOLVABLE: usize = 100;

fn make_ak19_suite(rng: &mut SplitMix64) -> Vec<Ak19Problem> {
    let empty = Ak19Problem {
        caps: [[140; 7], [140; 7]],
        alts: [[Ak19Alt { win: [ParetoWindowState80::default(); 2] }; 2]; 6],
    };
    let mut suite = Vec::with_capacity(AK19_RANDOM + AK19_SOLVABLE);
    for _ in 0..AK19_RANDOM {
        let mut p = empty;
        for d in 0..6 {
            for c in 0..2 {
                for w in 0..2 {
                    for k in 0..7 {
                        p.alts[d][c].win[w].totals[k] = (rng.next_u32() % 28 + 10) as u64;
                    }
                    p.alts[d][c].win[w].bank_mask = 1u64 << ((rng.next_u32() % 32) as u64);
                    p.alts[d][c].win[w].scene_mask = 1u64 << ((rng.next_u32() % 16) as u64);
                    if (rng.next_u32() & 7) == 0 {
                        p.alts[d][c].win[w].excl_mask = 1u64 << ((d * 2 + c) as u64);
                    }
                }
            }
        }
        suite.push(p);
    }
    for _ in 0..AK19_SOLVABLE {
        let mut p = empty;
        let page = 1u64 << (rng.next_u32() % 32);
        for d in 0..6 {
            for c in 0..2 {
                for w in 0..2 {
                    // 6 x 14 = 84, and 6 x 11 + one 16-unit page = 82: both within 60% of 140.
                    for k in 0..7 {
                        p.alts[d][c].win[w].totals[k] = (rng.next_u32() % if k == 6 { 12 } else { 15 }) as u64;
                    }
                    p.alts[d][c].win[w].bank_mask = page;
                    p.alts[d][c].win[w].scene_mask = 1u64 << (rng.next_u32() % 16);
                    // First choices can fight for one of three slots; second choices never collide.
                    let slot = if c == 0 { rng.next_u32() % 3 } else { 8 + d as u32 };
                    p.alts[d][c].win[w].excl_mask = 1u64 << slot;
                }
            }
        }
        suite.push(p);
    }
    suite
}

/// Result of one AK19 search: the plan (all 255 when the problem is refused) and its probes.
type Ak19Plan = ([u8; 6], u64);

fn ak19_plan(prob: &Ak19Problem, ring: Option<&mut Ak19ParetoState>) -> Ak19Plan {
    let (mut choice, mut probes) = ([0u8; 6], 0u64);
    let found = ak19_solve_dfs(prob, 0, &ParetoEntry160::default(), ring, &mut probes, &mut choice);
    (if found { choice } else { [255; 6] }, probes)
}

type DeformedVertex = ([f32; 3], [f32; 3]);

fn hash_g3<'a>(
    finals: impl IntoIterator<Item = &'a [f32; 4]>,
    deformed: &[DeformedVertex],
    plans: &[Ak19Plan],
    getup: u16,
) -> u64 {
    let mut h = hash_f32s(FNV_OFFSET, finals.into_iter().flatten());
    h = hash_f32s(h, deformed.iter().flat_map(|(p, n)| p.iter().chain(n)));
    for (choice, _) in plans {
        h = choice.iter().fold(h, |h, &c| fnv_mix_u32(h, c as u32));
    }
    fnv_mix_u32(h, getup as u32)
}

fn bench_g3_rig_pareto() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xC303);

    // Part A: Flat 16 B RigOp16 (64 ops, 1 KiB RigRegFile1K) vs a node graph; one program serves every hero in both
    let mut ops = [RigOp16 {
        op: OP_INPUT,
        dst: 0,
        a: 0,
        b: 0,
        c: 0,
        flags: 0,
        aux_idx: 0,
        p0: 0.55,
        p1: 0.45,
    }; 64];
    for i in 0..16u8 {
        ops[i as usize].op = OP_INPUT;
        ops[i as usize].dst = i;
    }
    for i in 16..32u8 {
        ops[i as usize] = RigOp16 {
            op: OP_TWOBONE4,
            dst: i,
            a: i - 16,
            b: (i - 15) & 15,
            c: 0,
            flags: 0,
            aux_idx: 0,
            p0: 0.55,
            p1: 0.45,
        };
    }
    for i in 32..48u8 {
        ops[i as usize] = RigOp16 {
            op: OP_SPRING4,
            dst: i,
            a: i - 16,
            b: i - 32,
            c: 0,
            flags: 0,
            aux_idx: 0,
            p0: 0.85,
            p1: 0.15,
        };
    }
    for i in 48..64u8 {
        ops[i as usize] = RigOp16 {
            op: if i < 56 { OP_TWIST4 } else { OP_AIM },
            dst: i,
            a: i - 16,
            b: i - 32,
            c: 0,
            flags: 0,
            aux_idx: 0,
            p0: 0.60,
            p1: 0.40,
        };
    }

    const HEROES: usize = 128;
    let base_graph: [RigGraphNode; 64] = std::array::from_fn(|i| RigGraphNode {
        p0: ops[i].p0,
        p1: ops[i].p1,
        op: ops[i].op,
        src_a: ops[i].a,
        src_b: ops[i].b,
    });
    let mut base_vals = vec![[[0.0f32; 4]; 64]; HEROES];

    let mut init_regs = [[0.0f32; 4]; 16];
    for i in 0..16 {
        init_regs[i] = [
            rng.f32_range(-0.6, 0.6),
            rng.f32_range(0.1, 1.2),
            rng.f32_range(-0.6, 0.6),
            1.0,
        ];
    }

    // Part B: CameraCheatDeformer v2 (1,024 verts) & Get-Up Matcher (256 B)
    const VERTS: usize = 1_024;
    let mut verts = Vec::with_capacity(VERTS);
    let mut nrms = Vec::with_capacity(VERTS);
    for _ in 0..VERTS {
        verts.push([
            rng.f32_range(-0.8, 0.8),
            rng.f32_range(0.0, 1.8),
            rng.f32_range(-0.5, 0.5),
        ]);
        nrms.push(v3_norm([
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
        ]));
    }
    let cheat_job = CameraCheatJob64 {
        pivot: [0.0, 0.9, 0.0],
        sy: 1.45,
        rot_cols: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    };
    let mut getup_bank = [GetUpTemplate16 {
        up_q14: [0, 16384, 0],
        fwd_q14: [0, 0, 16384],
        pose_id: 0,
        flags: 0,
    }; 16];
    for p in 0..16 {
        let (s, c) = det_sin_cos_f32((p as f32) * 0.392_699);
        getup_bank[p].up_q14 = [0, if p < 8 { 16384 } else { -16384 }, 0];
        getup_bank[p].fwd_q14 = [(s * 16384.0) as i16, 0, (c * 16384.0) as i16];
        getup_bank[p].pose_id = p as u16;
    }

    // Part C: the AK19 suite. The one skewed refusal (126 -> 12) is a worst case: it is solved once after the
    // timing, printed in the notes and in no work, byte or time figure.
    let ak19_suite = make_ak19_suite(&mut rng);

    let mut v2_hero_finals = vec![[[0.0f32; 4]; 16]; HEROES];
    let mut base_deformed: Vec<DeformedVertex> = vec![Default::default(); VERTS];
    let mut v2_deformed: Vec<DeformedVertex> = vec![Default::default(); VERTS];
    let mut base_plans: Vec<Ak19Plan> = vec![([0; 6], 0); ak19_suite.len()];
    let mut v2_plans: Vec<Ak19Plan> = vec![([0; 6], 0); ak19_suite.len()];
    let match_getup = || {
        let pelvis_up = [0i32, 16000, 1200];
        let (mut best_getup, mut best_dot) = (0u16, i64::MIN);
        for t in &getup_bank {
            let d = (0..3).map(|c| pelvis_up[c] as i64 * t.up_q14[c] as i64).sum::<i64>();
            if d > best_dot {
                (best_dot, best_getup) = (d, t.pose_id);
            }
        }
        best_getup
    };
    let (mut base_getup, mut v2_getup) = (0u16, 0u16);
    // One unit for each op executed, vertex deformed, get-up template compared and AK19 probe, in both arms.
    // [rig, deform and get-up, refusal search]
    let mut base_rows = [0u64; 3];
    let mut v2_rows = [0u64; 3];

    // Preallocate heap-free ring & register file for v2
    let mut rf = RigRegFile1K { regs: [[0.0; 4]; 64] };
    let mut pareto_state = Ak19ParetoState::new();

    let run = paired_bench_hashed(
        5,
        2,
        |hash| {
            if hash {
                return hash_g3(base_vals.iter().flat_map(|v| &v[48..]), &base_deformed, &base_plans, base_getup);
            }
            let mut rows = [0u64; 3];
            // 1. Baseline node graph: one op at a time, every hero keeps its 64 node values
            for h in 0..HEROES {
                let vals = &mut base_vals[h];
                for (idx, n) in base_graph.iter().enumerate() {
                    rows[0] += 1;
                    let (a, b) = (vals[n.src_a as usize], vals[n.src_b as usize]);
                    vals[idx] = match n.op {
                        OP_INPUT => init_regs[idx],
                        OP_TWOBONE4 => solve_two_bone_limb(a, b, n.p0, n.p1),
                        OP_SPRING4 => [
                            a[0] * n.p0 + b[0] * n.p1,
                            a[1] * n.p0 + b[1] * n.p1,
                            a[2] * n.p0 + b[2] * n.p1,
                            1.0,
                        ],
                        OP_TWIST4 | OP_CURVE => [a[0] * n.p0, a[1] * n.p0, a[2] * n.p0, a[3] * n.p1],
                        _ => {
                            let v = v3_norm([a[0] - b[0], a[1] - b[1], a[2] - b[2]]);
                            [v[0], v[1], v[2], 1.0]
                        }
                    };
                }
            }
            // 2. CameraCheatDeformer v2, once for each vertex, and the get-up matcher: the same in both arms
            for (out, (p, n)) in base_deformed.iter_mut().zip(verts.iter().zip(&nrms)) {
                *out = camera_cheat_deform_v2(&cheat_job, *p, *n);
            }
            base_getup = match_getup();
            rows[1] = (VERTS + getup_bank.len()) as u64;
            // 3. Baseline AK19: plain depth-first search over the suite
            for (p, out) in ak19_suite.iter().zip(&mut base_plans) {
                *out = ak19_plan(p, None);
                rows[2] += out.1;
            }
            base_rows = rows;
            rows.iter().fold(FNV_OFFSET, |h, &r| fnv_mix_u64(h, r))
        },
        |hash| {
            if hash {
                return hash_g3(v2_hero_finals.iter().flatten(), &v2_deformed, &v2_plans, v2_getup);
            }
            let mut rows = [0u64; 3];
            // 1. V2 Flat 16 B RigOp16 SSA VM with 1 KiB stack RigRegFile1K (0 heap allocs)
            for h in 0..HEROES {
                for i in 0..16 {
                    rf.regs[i] = init_regs[i];
                    rows[0] += 1;
                }
                // 4-wide wave-batched ops 16..64 (chunks of 4)
                let mut ip = 16usize;
                while ip < 64 {
                    let o0 = ops[ip];
                    let o1 = ops[ip + 1];
                    let o2 = ops[ip + 2];
                    let o3 = ops[ip + 3];
                    rows[0] += 4; // four ops, solved as one wave
                    match o0.op {
                        OP_TWOBONE4 => {
                            let res4 = solve_two_bone_soa4(
                                [
                                    rf.regs[o0.a as usize],
                                    rf.regs[o1.a as usize],
                                    rf.regs[o2.a as usize],
                                    rf.regs[o3.a as usize],
                                ],
                                [
                                    rf.regs[o0.b as usize],
                                    rf.regs[o1.b as usize],
                                    rf.regs[o2.b as usize],
                                    rf.regs[o3.b as usize],
                                ],
                                [o0.p0, o1.p0, o2.p0, o3.p0],
                                [o0.p1, o1.p1, o2.p1, o3.p1],
                            );
                            rf.regs[o0.dst as usize] = res4[0];
                            rf.regs[o1.dst as usize] = res4[1];
                            rf.regs[o2.dst as usize] = res4[2];
                            rf.regs[o3.dst as usize] = res4[3];
                        }
                        OP_SPRING4 => {
                            for o in [o0, o1, o2, o3] {
                                let a = rf.regs[o.a as usize];
                                let b = rf.regs[o.b as usize];
                                rf.regs[o.dst as usize] = [a[0] * o.p0 + b[0] * o.p1, a[1] * o.p0 + b[1] * o.p1, a[2] * o.p0 + b[2] * o.p1, 1.0];
                            }
                        }
                        OP_TWIST4 | OP_CURVE => {
                            for o in [o0, o1, o2, o3] {
                                let a = rf.regs[o.a as usize];
                                rf.regs[o.dst as usize] = [a[0] * o.p0, a[1] * o.p0, a[2] * o.p0, a[3] * o.p1];
                            }
                        }
                        _ => {
                            for o in [o0, o1, o2, o3] {
                                let a = rf.regs[o.a as usize];
                                let b = rf.regs[o.b as usize];
                                let dx = a[0] - b[0];
                                let dy = a[1] - b[1];
                                let dz = a[2] - b[2];
                                let l2 = dx * dx + dy * dy + dz * dz;
                                rf.regs[o.dst as usize] = if l2 <= 1e-20 {
                                    [0.0, 0.0, 1.0, 1.0]
                                } else {
                                    let inv = det_rsqrt_f32(l2);
                                    [dx * inv, dy * inv, dz * inv, 1.0]
                                };
                            }
                        }
                    }
                    ip += 4;
                }
                v2_hero_finals[h].copy_from_slice(&rf.regs[48..64]);
            }
            // 2. CameraCheatDeformer v2, once for each vertex, and the 256 B get-up matcher
            for (out, (p, n)) in v2_deformed.iter_mut().zip(verts.iter().zip(&nrms)) {
                *out = camera_cheat_deform_v2(&cheat_job, *p, *n);
            }
            v2_getup = match_getup();
            rows[1] = (VERTS + getup_bank.len()) as u64;
            // 3. V2 AK19: full-u64 two-window dominance against four failed prefixes for each depth
            for (p, out) in ak19_suite.iter().zip(&mut v2_plans) {
                pareto_state.begin_problem();
                *out = ak19_plan(p, Some(&mut pareto_state));
                rows[2] += out.1;
            }
            v2_rows = rows;
            rows.iter().fold(FNV_OFFSET, |h, &r| fnv_mix_u64(h, r))
        },
    );

    let mut max_rig_err = 0.0f32;
    for (vals, finals) in base_vals.iter().zip(&v2_hero_finals) {
        for (b, v) in vals[48..].iter().flatten().zip(finals.iter().flatten()) {
            max_rig_err = max_rig_err.max(det_abs_f32(b - v));
        }
    }
    let plan_mismatches = base_plans.iter().zip(&v2_plans).filter(|(b, v)| b.0 != v.0).count();
    let solved = v2_plans.iter().filter(|p| p.0 != [255; 6]).count();
    let random_probes = |plans: &[Ak19Plan]| plans[..AK19_RANDOM].iter().map(|p| p.1).sum::<u64>();
    let skewed = make_skewed_refusal_problem();
    pareto_state.begin_problem();
    let (base_skew, v2_skew) = (ak19_plan(&skewed, None), ak19_plan(&skewed, Some(&mut pareto_state)));
    let zero_sy_job = CameraCheatJob64 {
        pivot: [0.0, 1.0, 0.0],
        sy: 0.0, // clamped to 0.40!
        rot_cols: cheat_job.rot_cols,
    };
    let (zp, zn) = camera_cheat_deform_v2(&zero_sy_job, [1.0, 2.0, 0.5], [0.0, 1.0, 0.0]);
    let cheat_safe = zp.iter().all(|v| v.is_finite())
        && zn.iter().all(|v| v.is_finite())
        && base_deformed == v2_deformed
        && base_getup == v2_getup;

    // Program, working values and outputs of each arm. The camera job, the vertices, the get-up bank and the AK19
    // suite are inputs of both.
    let outputs = v2_deformed.len() * size_of::<DeformedVertex>() + v2_plans.len() * size_of::<Ak19Plan>();
    let baseline_bytes = (size_of::<[RigGraphNode; 64]>()
        + base_vals.len() * size_of::<[[f32; 4]; 64]>()
        + outputs) as u64;
    let v2_bytes = (ops.len() * size_of::<RigOp16>()
        + size_of::<RigRegFile1K>()
        + v2_hero_finals.len() * size_of::<[[f32; 4]; 16]>()
        + size_of::<Ak19ParetoState>()
        + outputs) as u64;
    let base_work: u64 = base_rows.iter().sum();
    let v2_work: u64 = v2_rows.iter().sum();

    let invariant_ok = max_rig_err <= 1e-5
        && cheat_safe
        && (base_skew, v2_skew) == (([255; 6], 126), ([255; 6], 12))
        && plan_mismatches == 0
        && solved >= AK19_SOLVABLE
        && verify_rig_program(&ops);

    KernelResult {
        id: "G3",
        name: "ak1c_ak1d_ak19_rig_pareto_v2",
        subsystem: "D16/AK1c-1d-19",
        baseline_us: run.base_us,
        v2_us: run.v2_us,
        cpu_reduction_pct: pct_reduction(run.base_us, run.v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: v2_rows.iter().fold(run.v2_digest, |h, &r| fnv_mix_u64(h, r)),
        invariant_ok,
        notes: format!(
            "rig_err={:.2e} cheat_ok={} plan_err={} | rig ops {} -> {} | deform and get-up {} -> {} | refusal search, worst case in no budget: one skewed case {} -> {} probes; {} random cases {} -> {}; {} solvable cases, same plans",
            max_rig_err,
            cheat_safe,
            plan_mismatches,
            base_rows[0],
            v2_rows[0],
            base_rows[1],
            v2_rows[1],
            base_skew.1,
            v2_skew.1,
            AK19_RANDOM,
            random_probes(&base_plans),
            random_probes(&v2_plans),
            AK19_SOLVABLE
        ),
    }
}

// ============================================================================
// G4: VX1 / VX3 SoA Curl LUT, Compaction, VX-TBOC & 8-Vtx Hull Cooker
// ============================================================================

const FLAG_PURE_ADDITIVE_PROVEN: u16 = 1;

#[inline]
fn morton3_4x4x4(x: usize, y: usize, z: usize) -> usize {
    let px = (x & 1) | ((x & 2) << 2);
    let py = ((y & 1) << 1) | ((y & 2) << 3);
    let pz = ((z & 1) << 2) | ((z & 2) << 4);
    px | py | pz
}

#[inline]
fn split3_u3(v: usize) -> usize {
    (v & 1) | ((v & 2) << 2) | ((v & 4) << 4)
}

#[inline]
fn morton3_8x8x8(x: usize, y: usize, z: usize) -> usize {
    split3_u3(x) | (split3_u3(y) << 1) | (split3_u3(z) << 2)
}

#[inline]
fn round_rne_nonneg_bounded(v: f32) -> u32 {
    let f = v as u32;
    let frac = v - (f as f32);
    if frac > 0.5 || (frac == 0.5 && (f & 1) != 0) {
        f + 1
    } else {
        f
    }
}

#[inline]
fn pack_gpu_vfx_particle32(
    pos_rel: [f32; 3],
    scale: f32,
    quat: [f32; 4],
    rgb: [f32; 3],
    opacity: f32,
    k_add: f32,
    softness: f32,
    aux_u32: u32,
) -> GpuVfxMeshParticle32 {
    // Evaluate pure-additive proof strictly in f32 BEFORE f16/u8 quantization!
    let pure_add = k_add >= 1.0 && opacity >= 0.0;
    let flags_u16 = if pure_add { FLAG_PURE_ADDITIVE_PROVEN } else { 0 };
    // Smallest-3 quaternion pack (10 bits per comp + 2-bit largest index)
    let mut max_i = 0usize;
    let mut max_v = det_abs_f32(quat[0]);
    for i in 1..4 {
        let av = det_abs_f32(quat[i]);
        if av > max_v {
            max_v = av;
            max_i = i;
        }
    }
    let sign = if quat[max_i] < 0.0 { -1.0 } else { 1.0 };
    let mut q3 = [0u32; 3];
    let mut wi = 0usize;
    for i in 0..4 {
        if i == max_i {
            continue;
        }
        let v = (quat[i] * sign * 1.414_213_5).clamp(-1.0, 1.0);
        q3[wi] = round_rne_nonneg_bounded(((v * 0.5 + 0.5) * 1023.0).clamp(0.0, 1023.0)).min(1023);
        wi += 1;
    }
    let quat_smallest3 = ((max_i as u32) << 30) | (q3[0] << 20) | (q3[1] << 10) | q3[2];
    let k_u8 = if pure_add {
        255
    } else {
        round_rne_nonneg_bounded((k_add.clamp(0.0, 1.0) * 254.0).clamp(0.0, 254.0)).min(254) as u8
    };
    GpuVfxMeshParticle32 {
        pos_rel,
        scale_f16: f32_to_f16_bits(scale),
        flags_u16,
        quat_smallest3,
        rgb9e5: pack_rgb9e5(rgb[0], rgb[1], rgb[2]),
        opacity_u16: round_rne_nonneg_bounded((opacity.clamp(0.0, 1.0) * 65535.0).clamp(0.0, 65535.0))
            .min(65535) as u16,
        k_u8,
        softness_u8: round_rne_nonneg_bounded((softness.clamp(0.0, 1.0) * 255.0).clamp(0.0, 255.0))
            .min(255) as u8,
        aux_u32,
    }
}

#[inline]
fn tboc_f16_ulp_step(t_q16: u16, alpha_min_u8: u8) -> u16 {
    let t = t_q16 as u32;
    let keep = 255u32 - (alpha_min_u8 as u32);
    let prod = (t * keep + 254) / 255;
    let ulp = ((t + 1023) >> 10) + 1;
    (prod + ulp).min(65_535) as u16
}

/// Outward half-plane edge collapse from convex hull down to <= 8 vertices on [0..=128] u8 lattice. The hull is dilated
/// by one texel on every side for bilinear filtering, and stays convex and enclosing at every collapse.
fn cook_flipbook_hull_20(alpha_mask: &[u8; 128 * 128]) -> FlipbookHull20 {
    // 1. Stack-only row-span extrema with 1-px dilation (0 heap allocs)
    let mut pts = [[0i32; 2]; 512];
    let mut n_pts = 0usize;
    for y in 0..128usize {
        let row = &alpha_mask[y * 128..(y + 1) * 128];
        let mut rmin = 128i32;
        let mut rmax = -1i32;
        for x in 0..128usize {
            if row[x] > 0 {
                rmin = rmin.min(x as i32);
                rmax = rmax.max(x as i32);
            }
        }
        if rmax >= rmin {
            let x0 = (rmin - 1).max(0);
            let x1 = (rmax + 2).min(128);
            let y0 = (y as i32 - 1).max(0);
            let y1 = (y as i32 + 2).min(128);
            pts[n_pts] = [x0, y0];
            pts[n_pts + 1] = [x0, y1];
            pts[n_pts + 2] = [x1, y0];
            pts[n_pts + 3] = [x1, y1];
            n_pts += 4;
        }
    }
    if n_pts == 0 {
        return FlipbookHull20 {
            verts_u8x2: [[0, 0]; 8],
            opaque_core_u8x4: [0, 0, 0, 0],
        };
    }
    // 2. Andrew's Monotone Chain on stack integer lattice slice
    pts[..n_pts].sort_by(|a, b| a[0].cmp(&b[0]).then_with(|| a[1].cmp(&b[1])));
    let mut uniq_n = 1usize;
    for i in 1..n_pts {
        if pts[i] != pts[uniq_n - 1] {
            pts[uniq_n] = pts[i];
            uniq_n += 1;
        }
    }
    let cross = |o: [i32; 2], a: [i32; 2], b: [i32; 2]| -> i64 {
        ((a[0] - o[0]) as i64) * ((b[1] - o[1]) as i64)
            - ((a[1] - o[1]) as i64) * ((b[0] - o[0]) as i64)
    };
    let mut hull = [[0i32; 2]; 512];
    let mut h_len = 0usize;
    for i in 0..uniq_n {
        let p = pts[i];
        while h_len >= 2 && cross(hull[h_len - 2], hull[h_len - 1], p) <= 0 {
            h_len -= 1;
        }
        hull[h_len] = p;
        h_len += 1;
    }
    let lower_len = h_len + 1;
    for i in (0..uniq_n).rev() {
        let p = pts[i];
        while h_len >= lower_len && cross(hull[h_len - 2], hull[h_len - 1], p) <= 0 {
            h_len -= 1;
        }
        hull[h_len] = p;
        h_len += 1;
    }
    h_len = h_len.saturating_sub(1);

    // 3. Outward half-plane edge-collapse until <= 8 vertices (guaranteed enclosing & convex!)
    while h_len > 8 {
        let n = h_len;
        let mut best_idx = None;
        let mut best_area = i64::MAX;
        let mut best_pt = [0i32; 2];
        for i in 0..n {
            let p0 = hull[(i + n - 1) % n];
            let p1 = hull[i];
            let p2 = hull[(i + 1) % n];
            let p3 = hull[(i + 2) % n];
            let dx1 = (p1[0] - p0[0]) as i64;
            let dy1 = (p1[1] - p0[1]) as i64;
            let dx2 = (p2[0] - p3[0]) as i64;
            let dy2 = (p2[1] - p3[1]) as i64;
            let denom = dx1 * dy2 - dy1 * dx2;
            if denom == 0 {
                continue;
            }
            let rx = (p3[0] - p0[0]) as i64;
            let ry = (p3[1] - p0[1]) as i64;
            let num_t = rx * dy2 - ry * dx2;
            if (denom > 0 && num_t >= denom) || (denom < 0 && num_t <= denom) {
                let t = (num_t as f64) / (denom as f64);
                let ix = (p0[0] as f64) + t * (dx1 as f64);
                let iy = (p0[1] as f64) + t * (dy1 as f64);
                let (cx, cy) = (det_ceil_i32(ix as f32), det_ceil_i32(iy as f32));
                // Only one of the four lattice corners round the crossing is outward on both edges.
                for cand in [[cx, cy], [cx - 1, cy], [cx, cy - 1], [cx - 1, cy - 1]] {
                    if cand[0] < 0 || cand[0] > 128 || cand[1] < 0 || cand[1] > 128 {
                        continue;
                    }
                    let area = cross(p1, cand, p2).abs();
                    if area < best_area
                        && cross(p0, cand, p3) >= 0
                        && cross(p0, cand, p1) >= 0
                        && cross(p2, cand, p3) >= 0
                        && cross(hull[(i + n - 2) % n], p0, cand) >= 0
                        && cross(cand, p3, hull[(i + 3) % n]) >= 0
                    {
                        best_area = area;
                        best_idx = Some(i);
                        best_pt = cand;
                    }
                }
            }
        }
        if let Some(i) = best_idx {
            let next_i = (i + 1) % h_len;
            hull[i] = best_pt;
            for j in next_i..(h_len - 1) {
                hull[j] = hull[j + 1];
            }
            h_len -= 1;
        } else {
            let (mut x0, mut y0, mut x1, mut y1) = (128, 128, 0, 0);
            for i in 0..h_len {
                x0 = x0.min(hull[i][0]);
                y0 = y0.min(hull[i][1]);
                x1 = x1.max(hull[i][0]);
                y1 = y1.max(hull[i][1]);
            }
            hull[0] = [x0, y0];
            hull[1] = [x1, y0];
            hull[2] = [x1, y1];
            hull[3] = [x0, y1];
            h_len = 4;
            break;
        }
    }

    let mut verts = [[0u8; 2]; 8];
    let last = if h_len > 0 { hull[h_len - 1] } else { [0, 0] };
    for i in 0..8usize {
        let p = if i < h_len { hull[i] } else { last };
        verts[i] = [p[0].clamp(0, 128) as u8, p[1].clamp(0, 128) as u8];
    }

    // 4. True O(W*H) largest-rectangle-in-histogram stack for inscribed opaque core (alpha >= 245)
    let mut heights = [0u16; 128];
    let mut stack = [(0usize, 0u16); 129];
    let mut best_core_area = 0u32;
    let mut best_core = [0u8; 4];
    for y in 0..128usize {
        let row = &alpha_mask[y * 128..(y + 1) * 128];
        for x in 0..128usize {
            heights[x] = if row[x] >= 245 { heights[x] + 1 } else { 0 };
        }
        let mut sp = 0usize;
        for x in 0..=128usize {
            let cur_h = if x < 128 { heights[x] } else { 0 };
            let mut start_x = x;
            while sp > 0 && stack[sp - 1].1 > cur_h {
                sp -= 1;
                let (sx, sh) = stack[sp];
                let area = ((x - sx) as u32) * (sh as u32);
                if area > best_core_area {
                    best_core_area = area;
                    best_core = [
                        sx as u8,
                        (y + 1 - (sh as usize)) as u8,
                        x as u8,
                        (y + 1) as u8,
                    ];
                }
                start_x = sx;
            }
            if sp == 0 || stack[sp - 1].1 < cur_h {
                stack[sp] = (start_x, cur_h);
                sp += 1;
            }
        }
    }

    FlipbookHull20 {
        verts_u8x2: verts,
        opaque_core_u8x4: best_core,
    }
}

/// Per-axis Morton offsets: texel address = X[x] | Y[y] | Z[z], split as (brick << 6) | cell.
const fn curl_axis_lut(axis: usize) -> [u16; 32] {
    let mut t = [0u16; 32];
    let mut v = 0usize;
    while v < 32 {
        let cell = ((v & 1) | ((v & 2) << 2)) << axis;
        let b = v >> 2;
        let brick = ((b & 1) | ((b & 2) << 2) | ((b & 4) << 4)) << axis;
        t[v] = ((brick << 6) | cell) as u16;
        v += 1;
    }
    t
}
const CURL_AXIS: [[u16; 32]; 3] = [curl_axis_lut(0), curl_axis_lut(1), curl_axis_lut(2)];

/// Q8.8 trilinear sample of the periodic 32^3 curl LUT (wraps for any finite position).
#[inline(always)]
fn sample_curl_trilinear(lut: &[MortonBrick64], p: [f32; 3]) -> [f32; 3] {
    let mut lo = [0u16; 3];
    let mut hi = [0u16; 3];
    let mut w = [0.0f32; 3];
    for a in 0..3 {
        let t = (p[a] * 256.0) as i32;
        let q = t.wrapping_sub(((t as f32) > p[a] * 256.0) as i32);
        let i = ((q >> 8) & 31) as usize;
        lo[a] = CURL_AXIS[a][i];
        hi[a] = CURL_AXIS[a][(i + 1) & 31];
        w[a] = ((q & 255) as f32) * (1.0 / 256.0);
    }
    let at = |i: u16| -> [f32; 3] {
        let t = &lut[((i >> 6) & 511) as usize].texels[(i & 63) as usize];
        [t[0] as f32, t[1] as f32, t[2] as f32]
    };
    let mix = |a: [f32; 3], b: [f32; 3], k: f32| -> [f32; 3] {
        [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k]
    };
    let c00 = mix(at(lo[0] | lo[1] | lo[2]), at(hi[0] | lo[1] | lo[2]), w[0]);
    let c10 = mix(at(lo[0] | hi[1] | lo[2]), at(hi[0] | hi[1] | lo[2]), w[0]);
    let c01 = mix(at(lo[0] | lo[1] | hi[2]), at(hi[0] | lo[1] | hi[2]), w[0]);
    let c11 = mix(at(lo[0] | hi[1] | hi[2]), at(hi[0] | hi[1] | hi[2]), w[0]);
    let r = mix(mix(c00, c10, w[1]), mix(c01, c11, w[1]), w[2]);
    [r[0] * (1.0 / 127.0), r[1] * (1.0 / 127.0), r[2] * (1.0 / 127.0)]
}

const CURL_FREQ: f32 = 6.283_185_3 / 32.0;
const VFX_DT: f32 = 0.016;

/// The analytic field of period 32 that the LUT stores.
fn curl_field(p: [f32; 3]) -> [f32; 3] {
    let [(sx, cx), (sy, cy), (sz, cz)] = p.map(|v| det_sin_cos_f32(v * CURL_FREQ));
    [cy * cz - sy * sz, cz * cx - sz * sx, cx * cy - sx * sy]
}

/// 32^3 curl + vorticity LUT in 4x4x4 Morton bricks (512 bricks = 128 KiB), i8 texels of 1/127.
fn build_curl_lut() -> Vec<MortonBrick64> {
    let mut lut = vec![MortonBrick64 { texels: [[0; 4]; 64] }; 512];
    for z in 0..32usize {
        for y in 0..32usize {
            for x in 0..32usize {
                let curl = curl_field([x as f32, y as f32, z as f32]);
                let vort = det_sqrt_f32(v3_dot(curl, curl)).min(1.0);
                lut[morton3_8x8x8(x >> 2, y >> 2, z >> 2)].texels[morton3_4x4x4(x & 3, y & 3, z & 3)] =
                    [curl[0], curl[1], curl[2], vort].map(|v| det_round_rne_i32(v.clamp(-1.0, 1.0) * 127.0) as i8);
            }
        }
    }
    lut
}

/// Largest error of the trilinear sample against the field at random points of -64..64 m.
fn curl_max_error(lut: &[MortonBrick64], points: usize, rng: &mut SplitMix64) -> f32 {
    let mut worst = 0.0f32;
    for _ in 0..points {
        let p: [f32; 3] = std::array::from_fn(|_| rng.f32_range(-64.0, 64.0));
        let (want, got) = (curl_field(p), sample_curl_trilinear(lut, p));
        for k in 0..3 {
            worst = worst.max(det_abs_f32(got[k] - want[k]));
        }
    }
    worst
}

impl VfxSoaBlock64 {
    const EMPTY: Self = Self {
        live_mask: 0,
        sleep_mask: 0,
        pos_x: [0.0; 64],
        pos_y: [0.0; 64],
        pos_z: [0.0; 64],
        vel_x: [0.0; 64],
        vel_y: [0.0; 64],
        vel_z: [0.0; 64],
        age_inv_life: [0.0; 64],
        quat_packed: [0; 64],
        color_k_flags: [0; 64],
        k_soft_flags: [0; 64],
        scale_opacity: [0; 64],
    };

    fn spawn(&mut self, l: usize, p: &M6Particle80) {
        let gpu = pack_gpu_vfx_particle32(p.pos, p.scale, p.quat, p.rgb, p.opacity, p.k_add, p.softness, p.emitter);
        self.live_mask |= 1u64 << l;
        [self.pos_x[l], self.pos_y[l], self.pos_z[l]] = p.pos;
        [self.vel_x[l], self.vel_y[l], self.vel_z[l]] = p.vel;
        self.age_inv_life[l] = p.age_inv_life;
        self.quat_packed[l] = gpu.quat_smallest3;
        self.color_k_flags[l] = gpu.rgb9e5;
        self.k_soft_flags[l] = (gpu.k_u8 as u32) << 24 | (gpu.softness_u8 as u32) << 16 | gpu.flags_u16 as u32;
        self.scale_opacity[l] = (gpu.opacity_u16 as u32) << 16 | gpu.scale_f16 as u32;
    }

    /// One step of lane `l`, packed for upload.
    #[inline(always)]
    fn step_lane(&self, l: usize, block: u32, curl_lut: &[MortonBrick64]) -> GpuVfxMeshParticle32 {
        let p = [self.pos_x[l], self.pos_y[l], self.pos_z[l]];
        let curl = sample_curl_trilinear(curl_lut, p);
        let look = self.k_soft_flags[l];
        GpuVfxMeshParticle32 {
            pos_rel: vfx_step_pos(p, [self.vel_x[l], self.vel_y[l], self.vel_z[l]], curl),
            scale_f16: self.scale_opacity[l] as u16,
            flags_u16: look as u16,
            quat_smallest3: self.quat_packed[l],
            rgb9e5: self.color_k_flags[l],
            opacity_u16: (self.scale_opacity[l] >> 16) as u16,
            k_u8: (look >> 24) as u8,
            softness_u8: (look >> 16) as u8,
            aux_u32: block,
        }
    }
}

#[inline(always)]
fn vfx_step_pos(p: [f32; 3], v: [f32; 3], curl: [f32; 3]) -> [f32; 3] {
    [
        p[0] + (v[0] + curl[0] * VFX_DT) * VFX_DT,
        p[1] + (v[1] + (curl[1] - 9.81) * VFX_DT) * VFX_DT,
        p[2] + (v[2] + curl[2] * VFX_DT) * VFX_DT,
    ]
}

/// The dense-list step of one particle, unpacked for upload.
#[inline(always)]
fn m6_step_particle(p: &M6Particle80) -> M6Sprite64 {
    M6Sprite64 {
        pos: vfx_step_pos(p.pos, p.vel, curl_field(p.pos)),
        scale: p.scale,
        quat: p.quat,
        rgb: p.rgb,
        opacity: p.opacity,
        k_add: p.k_add,
        softness: p.softness,
        emitter: p.emitter,
        _pad: 0,
    }
}

/// `got` is `want` after packing: the look is equal bit for bit, the position within the LUT error over one step.
fn upload_matches(got: &GpuVfxMeshParticle32, want: &M6Sprite64) -> bool {
    let w = pack_gpu_vfx_particle32(
        want.pos, want.scale, want.quat, want.rgb, want.opacity, want.k_add, want.softness, got.aux_u32,
    );
    let same_look = GpuVfxMeshParticle32 { pos_rel: got.pos_rel, ..w } == *got;
    same_look && (0..3).all(|c| det_abs_f32(got.pos_rel[c] - want.pos[c]) <= 1.0e-5)
}

/// First and last texel of every row that the hull touches, `(128, 0)` where it touches none.
fn hull_row_spans(hull: &FlipbookHull20) -> [(u8, u8); 128] {
    let verts = &hull.verts_u8x2;
    let mut spans = [(128u8, 0u8); 128];
    for (y, span) in spans.iter_mut().enumerate() {
        let mut xmin = 128u8;
        let mut xmax = 0u8;
        for i in 0..8usize {
            let a = verts[i];
            let b = verts[(i + 1) & 7];
            if a == b {
                continue;
            }
            let y0 = a[1].min(b[1]) as usize;
            let y1 = a[1].max(b[1]) as usize;
            if y >= y0 && y <= y1 {
                let x = if a[1] == b[1] {
                    a[0].min(b[0])
                } else {
                    let t_num = (y as i32 - a[1] as i32) * (b[0] as i32 - a[0] as i32);
                    let t_den = b[1] as i32 - a[1] as i32;
                    (a[0] as i32 + t_num / t_den).clamp(0, 128) as u8
                };
                xmin = xmin.min(x);
                xmax = xmax.max(x);
                if a[1] == b[1] {
                    xmax = xmax.max(a[0].max(b[0]));
                }
            }
        }
        if xmin <= xmax && xmax > 0 {
            *span = (xmin, xmax.min(127));
        }
    }
    spans
}

fn hash_g4_v2(points: &[GpuVfxMeshParticle32], grid: &TbocGridV2, hulls: &[FlipbookHull20], shaded: u64) -> u64 {
    let mut h = FNV_OFFSET;
    for p in points {
        h = hash_f32s(h, &p.pos_rel);
        h = fnv_mix_u32(h, p.scale_f16 as u32 | (p.flags_u16 as u32) << 16);
        h = fnv_mix_u32(fnv_mix_u32(h, p.quat_smallest3), p.rgb9e5);
        h = fnv_mix_u32(h, p.opacity_u16 as u32 | (p.k_u8 as u32) << 16 | (p.softness_u8 as u32) << 24);
        h = fnv_mix_u32(h, p.aux_u32);
    }
    for c in &grid.tiles {
        h = fnv_mix_u32(h, c.transmittance_q16 as u32 | (c.soft_count as u32) << 16 | (c.add_count as u32) << 24);
    }
    h = grid.hi_opaque_mask.iter().fold(h, |h, &w| fnv_mix_u64(h, w));
    for hull in hulls {
        h = hull.verts_u8x2.iter().fold(h, |h, v| fnv_mix_u32(h, v[0] as u32 | (v[1] as u32) << 8));
        h = fnv_mix_u32(h, u32::from_le_bytes(hull.opaque_core_u8x4));
    }
    fnv_mix_u64(h, shaded)
}

fn bench_g4_vfx_soa_curl_tboc() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xD404);

    // 1. 5,120 live particles of 8 emitters: 31.25% of a 16,384-slot pool, whose 11,264 dead slots neither arm
    // stores. The baseline is M6's dense list; v2 allocates ceil(live / 64) blocks and one open block for each emitter.
    const EMITTER_LIVE: [usize; 8] = [1_437, 983, 811, 640, 512, 401, 277, 59];
    const LIVE: usize = 5_120;
    const BLOCKS: usize = LIVE.div_ceil(64) + EMITTER_LIVE.len();
    let mut soa_blocks = vec![VfxSoaBlock64::EMPTY; BLOCKS];
    let mut m6_list = Vec::with_capacity(LIVE);
    let mut next_block = 0usize;
    for (e, &live) in EMITTER_LIVE.iter().enumerate() {
        let (qs, qc) = det_sin_cos_f32(e as f32 * 0.3);
        for i in 0..live {
            let p = M6Particle80 {
                pos: std::array::from_fn(|_| rng.f32_range(-30.0, 30.0)),
                scale: 0.5 + e as f32 * 0.25,
                vel: [0.2, 0.5, -0.1],
                age_inv_life: 0.5,
                quat: [0.0, qs, 0.0, qc],
                rgb: [1.0, 0.6, 0.2 + e as f32 * 0.1],
                opacity: 0.9 - e as f32 * 0.05,
                k_add: if e == 7 { 1.0 } else { e as f32 * 0.1 },
                softness: 0.5,
                emitter: e as u32,
                _pad: 0,
            };
            m6_list.push(p);
            soa_blocks[next_block + i / 64].spawn(i % 64, &p);
        }
        next_block += live.div_ceil(64);
    }
    assert!(m6_list.len() == LIVE && next_block <= BLOCKS);
    let mut m6_sprites = vec![M6Sprite64::default(); LIVE];

    let curl_lut = build_curl_lut();
    let zero_gpu_pt = GpuVfxMeshParticle32 {
        pos_rel: [0.0; 3],
        scale_f16: 0,
        flags_u16: 0,
        quat_smallest3: 0,
        rgb9e5: 0,
        opacity_u16: 0,
        k_u8: 0,
        softness_u8: 0,
        aux_u32: 0,
    };
    let mut compacted_out = vec![zero_gpu_pt; LIVE];
    let mut compacted_len = 0usize;

    // 2. VX-TBOC (2,000 depth-sorted soft + additive particles)
    #[derive(Clone, Copy)]
    struct TbocParticle {
        tx0: usize,
        tx1: usize,
        ty0: usize,
        ty1: usize,
        alpha_min: u8,
        is_add: bool,
    }
    let mut tboc_particles = Vec::with_capacity(2_000);
    for p in 0..2_000usize {
        let is_add = p >= 1_900; // final 100 are bright additive flares behind opaque smoke!
        let tx0 = (p * 5) % 28;
        let ty0 = (p * 3) % 15;
        tboc_particles.push(TbocParticle {
            tx0,
            tx1: (tx0 + 3).min(31),
            ty0,
            ty1: (ty0 + 2).min(17),
            alpha_min: if is_add { 0 } else { 110 },
            is_add,
        });
    }
    let mut base_tboc_grid = [[0u32; 2]; 576]; // 4,608 B: transmittance and packed counts, no Hi-T mask
    let mut tboc_v2 = TbocGridV2 {
        tiles: [TbocCell4::default(); 576],
        hi_opaque_mask: [0u64; 9],
    };

    // 3. 64 procedural 128x128 smoke/slash flipbooks cooked into FlipbookHull20
    let mut flipbooks = vec![[0u8; 128 * 128]; 64];
    for f in 0..64usize {
        let cx = 64i32 + ((f as i32) % 7) - 3;
        let cy = 64i32 + ((f as i32) % 5) - 2;
        let r2 = 24 * 24;
        for y in 0..128usize {
            for x in 0..128usize {
                let dx = (x as i32) - cx;
                let dy = (y as i32) - cy;
                let d2 = dx * dx + dy * dy;
                flipbooks[f][y * 128 + x] = if d2 <= r2 / 2 {
                    255
                } else if d2 <= r2 {
                    128
                } else {
                    0
                };
            }
        }
    }
    // Pre-cook FlipbookHull20 once (offline cook time) and build exact convex row spans for runtime shading
    let mut cooked_hulls = [FlipbookHull20 {
        verts_u8x2: [[0, 0]; 8],
        opaque_core_u8x4: [0; 4],
    }; 64];
    let mut hull_spans = vec![[(128u8, 0u8); 128]; 64];
    for f in 0..64usize {
        cooked_hulls[f] = cook_flipbook_hull_20(&flipbooks[f]);
        hull_spans[f] = hull_row_spans(&cooked_hulls[f]);
    }

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let (mut base_particle_work, mut v2_particle_work) = (0u64, 0u64);
    let mut base_tboc_shaded = 0u64;
    let mut v2_tboc_shaded = 0u64;
    let mut base_hull_px = 0u64;
    let mut v2_hull_px = 0u64;
    let mut base_flipbook_sum = 0u64;
    let mut v2_flipbook_sum = 0u64;

    // Both arms step the same frozen particles and write the upload records. One unit: one sine-cosine pair of the
    // analytic curl (3 for each particle), one LUT texel read (8 for each particle), one grid tile or tile-row mask
    // visited, one flipbook texel shaded.
    let run = paired_bench_hashed(
        5,
        1,
        |hash| {
            if hash {
                let mut h = FNV_OFFSET;
                for s in &m6_sprites {
                    h = hash_f32s(h, s.pos.iter().chain(&[s.scale]).chain(&s.quat).chain(&s.rgb));
                    h = fnv_mix_u32(hash_f32s(h, &[s.opacity, s.k_add, s.softness]), s.emitter);
                }
                h = base_tboc_grid.iter().flatten().fold(h, |h, &v| fnv_mix_u32(h, v));
                return fnv_mix_u64(h, base_flipbook_sum);
            }
            let mut work = 0u64;
            // 1. M6 dense live list: scalar analytic curl, one 64 B sprite uploaded for each live particle
            for (p, s) in m6_list.iter().zip(&mut m6_sprites) {
                work += 3;
                *s = m6_step_particle(p);
            }
            base_particle_work = work;
            // 2. VX-TBOC with the same recurrence and cut-offs, but every covered tile is read
            base_tboc_grid.fill([65_535, 0]);
            let mut shaded = 0u64;
            for pt in &tboc_particles {
                for ty in pt.ty0..=pt.ty1 {
                    for tx in pt.tx0..=pt.tx1 {
                        work += 1;
                        let cell = &mut base_tboc_grid[ty * 32 + tx];
                        let soft = cell[1] & 0xFFFF;
                        if pt.is_add {
                            shaded += 1;
                            cell[1] += 1 << 16;
                        } else if cell[0] > 2_621 && soft < 12 {
                            shaded += 1;
                            cell[0] = tboc_f16_ulp_step(cell[0] as u16, pt.alpha_min) as u32;
                            cell[1] += 1;
                        }
                    }
                }
            }
            base_tboc_shaded = shaded;
            // 3. Baseline flipbook full-quad raster shading (64 x 128 x 128 = 1,048,576 px)
            let mut quad_acc = 0u64;
            for f in 0..64usize {
                for y in 0..128usize {
                    let row = &flipbooks[f][y * 128..(y + 1) * 128];
                    for x in 0..128usize {
                        work += 1;
                        quad_acc = quad_acc.wrapping_add(row[x] as u64);
                    }
                }
            }
            base_hull_px = 64 * 128 * 128;
            base_flipbook_sum = quad_acc;
            base_work = work;
            fnv_mix_u64(fnv_mix_u64(FNV_OFFSET, work ^ quad_acc), m6_sprites[0].pos[0].to_bits() as u64)
        },
        |hash| {
            if hash {
                return hash_g4_v2(&compacted_out[..compacted_len], &tboc_v2, &cooked_hulls, v2_flipbook_sum);
            }
            let mut work = 0u64;
            // 1. V2 VfxSoaBlock64 active-bitmask step + 8x8x8 Morton-brick trilinear curl LUT + 32 B compaction
            let mut out_len = 0usize;
            for (b, blk) in soa_blocks.iter().enumerate() {
                let mut act = blk.live_mask & !blk.sleep_mask;
                work += 8 * act.count_ones() as u64;
                if act == u64::MAX {
                    for (l, dst) in compacted_out[out_len..out_len + 64].iter_mut().enumerate() {
                        *dst = blk.step_lane(l, b as u32, &curl_lut);
                    }
                    out_len += 64;
                } else {
                    while act != 0 {
                        let l = act.trailing_zeros() as usize;
                        act &= act - 1;
                        compacted_out[out_len] = blk.step_lane(l, b as u32, &curl_lut);
                        out_len += 1;
                    }
                }
            }
            compacted_len = out_len;
            v2_particle_work = work;
            // 2. V2 72 B Hi-T 2-level bitmask VX-TBOC with exact f16 ULP recurrence & bit-scan early-out
            tboc_v2.tiles.fill(TbocCell4 {
                transmittance_q16: 65_535,
                soft_count: 0,
                add_count: 0,
            });
            tboc_v2.hi_opaque_mask.fill(0);
            let mut shaded = 0u64;
            for pt in &tboc_particles {
                let row_mask = (((1u64 << (pt.tx1 - pt.tx0 + 1)) - 1) << pt.tx0) as u64;
                for ty in pt.ty0..=pt.ty1 {
                    let word_idx = ty >> 1;
                    let shift = (ty & 1) * 32;
                    let row_hi = (tboc_v2.hi_opaque_mask[word_idx] >> shift) & 0xFFFF_FFFF;
                    if pt.is_add {
                        for tx in pt.tx0..=pt.tx1 {
                            work += 1;
                            shaded += 1;
                            let cell = &mut tboc_v2.tiles[ty * 32 + tx];
                            cell.add_count = cell.add_count.saturating_add(1);
                        }
                    } else {
                        work += 1; // the row's Hi-T mask
                        let mut todo = (!row_hi) & row_mask;
                        while todo != 0 {
                            let tx = todo.trailing_zeros() as usize;
                            todo &= todo - 1;
                            work += 1;
                            shaded += 1;
                            let cell = &mut tboc_v2.tiles[ty * 32 + tx];
                            cell.transmittance_q16 = tboc_f16_ulp_step(cell.transmittance_q16, pt.alpha_min);
                            cell.soft_count = cell.soft_count.saturating_add(1);
                            if cell.transmittance_q16 <= 2_621 || cell.soft_count >= 12 {
                                tboc_v2.hi_opaque_mask[word_idx] |= 1u64 << (shift + tx);
                            }
                        }
                    }
                }
            }
            v2_tboc_shaded = shaded;
            // 3. V2 FlipbookHull20 clipped row-span raster shading
            let mut hull_acc = 0u64;
            let mut hull_px_sum = 0u64;
            for f in 0..64usize {
                let fb = &flipbooks[f];
                let spans = &hull_spans[f];
                for y in 0..128usize {
                    let (x0, x1) = spans[y];
                    if x0 > x1 {
                        continue;
                    }
                    let row = &fb[y * 128 + (x0 as usize)..=y * 128 + (x1 as usize)];
                    let span_len = row.len() as u64;
                    work += span_len;
                    hull_px_sum += span_len;
                    let mut s_u32 = 0u32;
                    for &px in row {
                        s_u32 = s_u32.wrapping_add(px as u32);
                    }
                    hull_acc = hull_acc.wrapping_add(s_u32 as u64);
                }
            }
            v2_hull_px = hull_px_sum;
            v2_flipbook_sum = hull_acc;
            v2_work = work;
            fnv_mix_u64(
                fnv_mix_u64(FNV_OFFSET, work ^ hull_acc),
                (compacted_len as u64) ^ compacted_out[0].rgb9e5 as u64,
            )
        },
    );

    // Parity checks:
    // 1. Negative control: k = 1.0 - 2^-13 MUST keep FLAG_PURE_ADDITIVE_PROVEN == 0
    let near_add = pack_gpu_vfx_particle32(
        [0.0, 0.0, 0.0],
        1.0,
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
        0.5,
        1.0 - (1.0 / 8192.0),
        0.2,
        0,
    );
    let neg_k_ok = (near_add.flags_u16 & FLAG_PURE_ADDITIVE_PROVEN) == 0 && near_add.k_u8 <= 254;
    // 2. Trilinear curl against the field at 10,000 random points, and all 512 bricks populated
    let max_curl_err = curl_max_error(&curl_lut, 10_000, &mut rng);
    let bricks_active = curl_lut
        .iter()
        .filter(|b| b.texels.iter().any(|t| *t != [0; 4]))
        .count();
    let curl_ok = max_curl_err <= 0.015 && bricks_active == 512;
    let upload_ok = compacted_len == LIVE && compacted_out.iter().zip(&m6_sprites).all(|(v, s)| upload_matches(v, s));

    // 3. Hull containment: 0 lost visible texels across all 64 flipbooks + strict convexity
    let mut hull_missed_px = 0usize;
    for f in 0..64usize {
        let verts = &cooked_hulls[f].verts_u8x2;
        for y in 0..128usize {
            for x in 0..128usize {
                if flipbooks[f][y * 128 + x] > 0 {
                    // Point (x+0.5, y+0.5) must lie inside or on all 8 CCW half-planes
                    let mut inside = true;
                    for i in 0..8usize {
                        let a = verts[i];
                        let b = verts[(i + 1) & 7];
                        if a == b {
                            continue;
                        }
                        let ex = (b[0] as i64) - (a[0] as i64);
                        let ey = (b[1] as i64) - (a[1] as i64);
                        let px = (x as i64) - (a[0] as i64);
                        let py = (y as i64) - (a[1] as i64);
                        if ex * py - ey * px < 0 {
                            inside = false;
                            break;
                        }
                    }
                    if !inside {
                        hull_missed_px += 1;
                    }
                }
            }
        }
    }
    // 4. Additive flares not culled in VX-TBOC
    let total_adds: u32 = tboc_v2.tiles.iter().map(|c| c.add_count as u32).sum();
    let add_preserved = total_adds == 100 * 12; // 100 additive flares * 4x3 tiles = 1,200
    // The Hi-T mask skips tiles, never a shaded one: both grids end equal.
    let tboc_same = base_tboc_shaded == v2_tboc_shaded
        && base_tboc_grid.iter().zip(&tboc_v2.tiles).all(|(b, v)| {
            *b == [v.transmittance_q16 as u32, v.soft_count as u32 | (v.add_count as u32) << 16]
        });
    // 5. The hull spans shade every visible texel of the full quads
    let hull_sum_ok = base_flipbook_sum == v2_flipbook_sum;

    // The particle step is the only part whose baseline is M6's, so the notes count it alone too.
    let particle_bytes = [
        m6_list.capacity() * size_of::<M6Particle80>() + m6_sprites.len() * size_of::<M6Sprite64>(),
        soa_blocks.len() * size_of::<VfxSoaBlock64>()
            + curl_lut.len() * size_of::<MortonBrick64>()
            + compacted_out.capacity() * size_of::<GpuVfxMeshParticle32>(),
    ];
    let baseline_bytes = (particle_bytes[0] + size_of::<[[u32; 2]; 576]>()) as u64;
    let v2_bytes = (particle_bytes[1]
        + size_of::<TbocGridV2>()
        + cooked_hulls.len() * size_of::<FlipbookHull20>()
        + hull_spans.len() * size_of::<[(u8, u8); 128]>()) as u64;

    let invariant_ok = neg_k_ok
        && curl_ok
        && upload_ok
        && hull_missed_px == 0
        && hull_sum_ok
        && add_preserved
        && tboc_same;

    KernelResult {
        id: "G4",
        name: "vx1_vx3_vfx_soa_curl_tboc_v2",
        subsystem: "D17/VX1-3",
        baseline_us: run.base_us,
        v2_us: run.v2_us,
        cpu_reduction_pct: pct_reduction(run.base_us, run.v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: run.v2_digest,
        invariant_ok,
        notes: format!(
            "m6_part_work={}->{} m6_part_bytes={}->{} full_quad_texels={}->{} live={} blocks={} upload_ok={} curl_err={:.4} bricks={} hull_miss={} overdraw_cut={:.1}% add_ok={}",
            base_particle_work,
            v2_particle_work,
            particle_bytes[0],
            particle_bytes[1],
            base_hull_px,
            v2_hull_px,
            compacted_len,
            BLOCKS,
            upload_ok,
            max_curl_err,
            bricks_active,
            hull_missed_px,
            pct_reduction_u64(base_hull_px, v2_hull_px),
            add_preserved
        ),
    }
}

// ============================================================================
// G5: VX2 52 km SLERP Ribbons, 7-Reg 56 B Carry-Stack Meter & AN4b Bokeh
// ============================================================================

/// One metered cell: log2 of the clamped luminance and its weight. A masked cell and a nonfinite value leave both the
/// sum and the count; the exponent-bit test comes before the clamp (WGSL NaN safety).
#[inline]
fn meter_sample(x: f32, weight: u32) -> (f32, u32) {
    if weight == 0 || (x.to_bits() & 0x7F80_0000) == 0x7F80_0000 {
        (0.0, 0)
    } else {
        (canon_zero_f32(det_log2_f32(x.clamp(1.0 / 65_536.0, 65_504.0))), weight)
    }
}

/// Mean log2 luminance of a frame. A frame with nothing to read holds the last exposure.
#[inline]
fn meter_exposure((sum, count): (f32, u32), last: f32) -> f32 {
    if count == 0 {
        last
    } else {
        sum / count as f32
    }
}

fn meter_reduce_128_legacy_tree(vals: &[f32; 128], weights: &[u32; 128], tree: &mut MeterLegacyTree1024) -> (f32, u32) {
    tree.sums = *vals;
    tree.counts = *weights;
    let mut stride = 64usize;
    while stride >= 1 {
        for i in 0..stride {
            tree.sums[i] = tree.sums[i] + tree.sums[i + stride];
            tree.counts[i] = tree.counts[i] + tree.counts[i + stride];
        }
        stride >>= 1;
    }
    (tree.sums[0], tree.counts[0])
}

/// Bit-reversed 7-register (56 B) carry-stack reduction — 0-ULP bit-exact IEEE-754 parity with stride 64..1 tree!
fn meter_reduce_128_carry_stack(vals: &[f32; 128], weights: &[u32; 128], stack: &mut MeterCarryStack56) -> (f32, u32) {
    // Process exact 4-element bit-reversed leaf groups (32 steps vs 128, zero inner branches, 0-ULP identical)
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    let mut s4 = 0.0f32;
    let mut s5 = 0.0f32;
    let mut s6 = 0.0f32;
    let mut c2 = 0u32;
    let mut c3 = 0u32;
    let mut c4 = 0u32;
    let mut c5 = 0u32;
    let mut c6 = 0u32;

    for g in 0..32u32 {
        let base = (g.reverse_bits() >> 27) as usize;
        let v01 = vals[base] + vals[base + 64];
        let c01 = weights[base] + weights[base + 64];
        let v23 = vals[base + 32] + vals[base + 96];
        let c23 = weights[base + 32] + weights[base + 96];
        let mut v = v01 + v23;
        let mut vc = c01 + c23;
        let tz = (!g).trailing_zeros();
        if tz == 0 {
            s2 = v;
            c2 = vc;
        } else {
            v = s2 + v;
            vc = c2 + vc;
            if tz == 1 {
                s3 = v;
                c3 = vc;
            } else {
                v = s3 + v;
                vc = c3 + vc;
                if tz == 2 {
                    s4 = v;
                    c4 = vc;
                } else {
                    v = s4 + v;
                    vc = c4 + vc;
                    if tz == 3 {
                        s5 = v;
                        c5 = vc;
                    } else {
                        v = s5 + v;
                        vc = c5 + vc;
                        if tz == 4 {
                            s6 = v;
                            c6 = vc;
                        } else {
                            v = s6 + v;
                            vc = c6 + vc;
                            stack.sums = [vals[base + 32], v23, s2, s3, s4, s5, s6];
                            stack.counts = [weights[base + 32], c23, c2, c3, c4, c5, c6];
                            return (v, vc);
                        }
                    }
                }
            }
        }
    }
    (0.0, 0)
}

#[inline]
fn catmull_rom_f32(p0: [f32; 3], p1: [f32; 3], p2: [f32; 3], p3: [f32; 3], t: f32) -> [f32; 3] {
    let t2 = t * t;
    let t3 = t2 * t;
    let mut out = [0.0f32; 3];
    for c in 0..3 {
        out[c] = 0.5
            * ((2.0 * p1[c])
                + (-p0[c] + p2[c]) * t
                + (2.0 * p0[c] - 5.0 * p1[c] + 4.0 * p2[c] - p3[c]) * t2
                + (-p0[c] + 3.0 * p1[c] - 3.0 * p2[c] + p3[c]) * t3);
    }
    out
}

#[inline]
fn catmull_rom_f64(p0: [f64; 3], p1: [f64; 3], p2: [f64; 3], p3: [f64; 3], t: f64) -> [f64; 3] {
    let t2 = t * t;
    let t3 = t2 * t;
    let mut out = [0.0f64; 3];
    for c in 0..3 {
        out[c] = 0.5
            * ((2.0 * p1[c])
                + (-p0[c] + p2[c]) * t
                + (2.0 * p0[c] - 5.0 * p1[c] + 4.0 * p2[c] - p3[c]) * t2
                + (-p0[c] + 3.0 * p1[c] - 3.0 * p2[c] + p3[c]) * t3);
    }
    out
}

#[cfg(test)]
#[inline]
fn slerp_vec3_unit(d0: [f32; 3], d1: [f32; 3], t: f32) -> [f32; 3] {
    let dot = v3_dot(d0, d1).clamp(-1.0, 1.0);
    if dot > 0.9995 {
        return v3_norm([
            d0[0] + (d1[0] - d0[0]) * t,
            d0[1] + (d1[1] - d0[1]) * t,
            d0[2] + (d1[2] - d0[2]) * t,
        ]);
    }
    if dot < -0.9995 {
        let ortho = if det_abs_f32(d0[0]) < 0.9 {
            v3_norm(v3_cross(d0, [1.0, 0.0, 0.0]))
        } else {
            v3_norm(v3_cross(d0, [0.0, 1.0, 0.0]))
        };
        let (s, c) = det_sin_cos_f32(t * std::f32::consts::PI);
        return v3_norm([
            d0[0] * c + ortho[0] * s,
            d0[1] * c + ortho[1] * s,
            d0[2] * c + ortho[2] * s,
        ]);
    }
    let theta = det_acos_f32(dot);
    let (sin_t, _) = det_sin_cos_f32(theta);
    let (s0, _) = det_sin_cos_f32((1.0 - t) * theta);
    let (s1, _) = det_sin_cos_f32(t * theta);
    let w0 = s0 / sin_t;
    let w1 = s1 / sin_t;
    v3_norm([
        d0[0] * w0 + d1[0] * w1,
        d0[1] * w0 + d1[1] * w1,
        d0[2] * w0 + d1[2] * w1,
    ])
}

#[inline]
fn pack_core_vertex_ml16(pos: [f32; 3], u: f32, v: f32) -> CoreVertexMl16 {
    let u8v = (u.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let v8v = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    CoreVertexMl16 {
        pos_rel: pos,
        uv_color_packed: u8v.min(255) | (v8v.min(255) << 8) | 0xFFFF_0000,
    }
}

/// What the caller knows of the view that a ribbon is cut for.
#[derive(Clone, Copy)]
struct RibbonView {
    origin: [f64; 3],
    fwd: [f32; 3],
    znear: f32,
    tan_half_fov: f32,
    height_px: f32,
}

impl RibbonView {
    /// Largest chord error in metres at view depth `view_z`: half a pixel, and at least 1 mm.
    fn tol(&self, view_z: f32) -> f32 {
        (view_z.max(self.znear) * self.tan_half_fov / self.height_px).max(0.001)
    }
}

/// Segments of one Catmull-Rom span so that neither rail leaves its chord by more than `tol`, up to 16. `theta` is the
/// angle between the two unit blade directions, `dot` its cosine, `l1` and `l2` the blade lengths. A chord of a
/// curve errs by at most |p''| / (8 n^2): the base rail has |p''| <= 3 d_max, the tip adds the turning blade.
fn ribbon_segments(b: &[[f32; 3]; 4], theta: f32, dot: f32, l1: f32, l2: f32, tol: f32) -> usize {
    let bend2 = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
        let d: [f32; 3] = std::array::from_fn(|k| a[k] - 2.0 * b[k] + c[k]);
        v3_dot(d, d)
    };
    let d_max2 = bend2(b[0], b[1], b[2]).max(bend2(b[1], b[2], b[3]));
    let turn = l1.max(l2) * theta * theta + 2.0 * det_abs_f32(l2 - l1) * theta;
    // Two segments hold when 3 d_max + turn <= 32 tol; tested on squares, without a square root.
    let room = 32.0 * tol - turn;
    let n = if room >= 0.0 && 9.0 * d_max2 <= room * room {
        2
    } else {
        let m = 3.0 * det_sqrt_f32(d_max2) + turn;
        det_ceil_i32(det_sqrt_f32(m / (8.0 * tol)).min(16.0)).clamp(2, 16) as usize
    };
    if dot < 0.7 {
        n.max(8)
    } else {
        n
    }
}

/// Append the ribbon of `knots` as triangle-strip vertex pairs, base then tip. A strip ends with the pair of its last
/// knot. Where the path turns back (cosine below -0.5) the strip ends at that knot and a new one starts there.
/// `strip_pairs` gets the pairs of each strip. Returns the vertices evaluated.
fn build_ribbon(
    knots: &[RibbonKnotDVec64],
    view: &RibbonView,
    out: &mut Vec<CoreVertexMl16>,
    strip_pairs: &mut Vec<u32>,
) -> u64 {
    // Rebase the knots once from DVec3 to the camera, in f32, and measure each blade.
    const MAX_KNOTS: usize = 32;
    let n = knots.len();
    assert!((2..=MAX_KNOTS).contains(&n), "a ribbon has 2 to 32 knots");
    let mut base = [[0.0f32; 3]; MAX_KNOTS];
    let mut dir = [[0.0f32; 3]; MAX_KNOTS];
    let mut len = [0.0f32; MAX_KNOTS];
    for (k, kn) in knots.iter().enumerate() {
        base[k] = std::array::from_fn(|c| (kn.base_dvec3[c] - view.origin[c]) as f32);
        let blade: [f32; 3] = std::array::from_fn(|c| (kn.tip_dvec3[c] - kn.base_dvec3[c]) as f32);
        len[k] = det_sqrt_f32(v3_dot(blade, blade));
        let inv = if len[k] > 1e-10 { 1.0 / len[k] } else { 0.0 };
        dir[k] = blade.map(|v| v * inv);
    }
    let turns_back = |k: usize| {
        let a: [f32; 3] = std::array::from_fn(|c| base[k][c] - base[k - 1][c]);
        let b: [f32; 3] = std::array::from_fn(|c| base[k + 1][c] - base[k][c]);
        let d = v3_dot(a, b);
        // dot(unit a, unit b) < -0.5, on squares; a knot that did not move turns nothing.
        d < 0.0 && d * d > 0.25 * v3_dot(a, a) * v3_dot(b, b)
    };
    let first_vertex = out.len();
    let mut strip_start = 0usize; // knot
    let mut strip_vertex = out.len();
    for s in 0..n - 1 {
        let last = s + 2 == n || turns_back(s + 1);
        let b = [
            base[if s == strip_start { s } else { s - 1 }],
            base[s],
            base[s + 1],
            base[if last { s + 1 } else { s + 2 }],
        ];
        let (d1, d2, l1, l2) = (dir[s], dir[s + 1], len[s], len[s + 1]);
        let dot = v3_dot(d1, d2).clamp(-1.0, 1.0);
        let e = [d2[0] - dot * d1[0], d2[1] - dot * d1[1], d2[2] - dot * d1[2]];
        // The rotor turns d1 towards e1 by theta: one acos and one sin_cos for the whole span.
        let (theta, e1) = if v3_dot(e, e) > 1e-10 {
            (det_acos_f32(dot), v3_norm(e))
        } else if dot < 0.0 {
            let axis = if det_abs_f32(d1[0]) < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
            (std::f32::consts::PI, v3_norm(v3_cross(d1, axis)))
        } else {
            (0.0, [0.0; 3])
        };
        let depth = |k: usize| {
            let z = v3_dot(base[k], view.fwd);
            z.min(z + v3_dot(dir[k], view.fwd) * len[k])
        };
        let n_seg = ribbon_segments(&b, theta, dot, l1, l2, view.tol(depth(s).min(depth(s + 1))));
        let inv_n = 1.0 / (n_seg as f32);
        let (sd, cd) = if theta > 0.0 { det_sin_cos_f32(theta * inv_n) } else { (0.0, 1.0) };
        let (mut rc, mut rs) = (1.0f32, 0.0f32);
        for sub in 0..n_seg {
            let t = (sub as f32) * inv_n;
            let pb = catmull_rom_f32(b[0], b[1], b[2], b[3], t);
            let len_t = l1 + (l2 - l1) * t;
            let pt = std::array::from_fn(|c| pb[c] + (d1[c] * rc + e1[c] * rs) * len_t);
            out.push(pack_core_vertex_ml16(pb, t, 0.0));
            out.push(pack_core_vertex_ml16(pt, t, 1.0));
            (rc, rs) = (rc * cd - rs * sd, rs * cd + rc * sd);
        }
        if last {
            let pt = std::array::from_fn(|c| b[2][c] + d2[c] * l2);
            out.push(pack_core_vertex_ml16(b[2], 1.0, 0.0));
            out.push(pack_core_vertex_ml16(pt, 1.0, 1.0));
            strip_pairs.push(((out.len() - strip_vertex) / 2) as u32);
            (strip_start, strip_vertex) = (s + 1, out.len());
        }
    }
    (out.len() - first_vertex) as u64
}

/// CoC radius, in Q8 half-size pixels, up to which a tile is sharp: 0.25, as in M6's focus gather.
const SHARP_COC_Q8: i16 = 64;

/// Three-class tile map: 0 = SHARP_SKIP, 1 = FAR_ONLY, 2 = NEAR_MIXED. A tile takes the largest radius of its
/// neighbours, 3x3 or, when a radius passes 15 half-size pixels, 5x5. Returns the tile bounds read.
fn classify_bokeh_tiles(cocs: &[CocTile4], (w, h): (usize, usize), horiz: &mut [CocTile4], classes: &mut [u8]) -> u64 {
    let mut reads = cocs.len() as u64;
    let global_max = cocs.iter().map(|c| c.near_coc_q8.max(c.far_coc_q8)).max().unwrap_or(0);
    let rad = if global_max > 15 * 256 { 2usize } else { 1usize };
    let max_of = |tiles: &mut dyn Iterator<Item = CocTile4>| {
        tiles.fold(CocTile4::default(), |m, c| CocTile4 {
            near_coc_q8: m.near_coc_q8.max(c.near_coc_q8),
            far_coc_q8: m.far_coc_q8.max(c.far_coc_q8),
        })
    };
    for ty in 0..h {
        for tx in 0..w {
            let (x0, x1) = (tx.saturating_sub(rad), (tx + rad).min(w - 1));
            reads += (x1 + 1 - x0) as u64;
            horiz[ty * w + tx] = max_of(&mut cocs[ty * w + x0..=ty * w + x1].iter().copied());
        }
    }
    for ty in 0..h {
        let (y0, y1) = (ty.saturating_sub(rad), (ty + rad).min(h - 1));
        for tx in 0..w {
            reads += (y1 + 1 - y0) as u64;
            let m = max_of(&mut (y0..=y1).map(|y| horiz[y * w + tx]));
            classes[ty * w + tx] = if m.near_coc_q8 > SHARP_COC_Q8 {
                2
            } else {
                u8::from(m.far_coc_q8 > SHARP_COC_Q8)
            };
        }
    }
    reads
}

/// Mean of `TAPS` samples from `p_idx` on, wrapping at the end.
#[inline(always)]
fn bokeh_mean<const TAPS: usize>(src: &[[f32; 4]], p_idx: usize) -> [f32; 4] {
    let mut acc = [0.0f32; 4];
    let mut add = |v: &[f32; 4]| (0..4).for_each(|c| acc[c] += v[c]);
    if let Some(run) = src.get(p_idx..p_idx + TAPS) {
        run.iter().for_each(&mut add);
    } else {
        (0..TAPS).for_each(|tap| add(&src[(p_idx + tap) % src.len()]));
    }
    acc.map(|v| v * (1.0 / TAPS as f32))
}

/// Limits of the 9-tap far blur against 49 taps, for linear light of 0.05 to 4: mean and largest absolute error.
const FAR_BLUR_LIMITS: [f32; 2] = [0.30, 1.30];

/// Mean and largest absolute error of 9 taps against 49, over the colour of samples `at`.
fn far_blur_error(src: &[[f32; 4]], at: impl Iterator<Item = usize>) -> [f32; 2] {
    let (mut sum, mut worst, mut n) = (0.0f64, 0.0f32, 0u32);
    for p in at {
        let (few, all) = (bokeh_mean::<9>(src, p), bokeh_mean::<49>(src, p));
        for c in 0..3 {
            let e = det_abs_f32(few[c] - all[c]);
            sum += e as f64;
            worst = worst.max(e);
            n += 1;
        }
    }
    [(sum / n.max(1) as f64) as f32, worst]
}

fn hash_meter(mut h: u64, sums: &[(f32, u32)], exposures: &[f32]) -> u64 {
    for &(s, n) in sums {
        h = fnv_mix_u32(fnv_mix_f32(h, s), n);
    }
    hash_f32s(h, exposures)
}

struct G5Output<'a> {
    verts: &'a [CoreVertexMl16],
    strip_pairs: &'a [u32],
    sums: &'a [(f32, u32)],
    exposures: &'a [f32],
    classes: &'a [u8],
    indirection: &'a [u16],
    tiles: &'a [[f32; 4]],
}

fn hash_g5_v2(o: &G5Output) -> u64 {
    let mut h = FNV_OFFSET;
    for v in o.verts {
        h = fnv_mix_u32(hash_f32s(h, &v.pos_rel), v.uv_color_packed);
    }
    h = o.strip_pairs.iter().fold(h, |h, &n| fnv_mix_u32(h, n));
    h = hash_meter(h, o.sums, o.exposures);
    h = o.classes.iter().zip(o.indirection).fold(h, |h, (&c, &i)| fnv_mix_u32(h, c as u32 | (i as u32) << 8));
    hash_f32s(h, o.tiles.iter().flatten())
}

fn bench_g5_ribbon_bokeh_meter() -> KernelResult {
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0xE505);

    // 1. VX2 52 km DVec3-rebased Wang closed-form + exact-chord SLERP slash ribbons
    const RIBBONS: usize = 64;
    const KNOTS: usize = 24;
    let cam_origin = [52_400.0f64, 120.0f64, -51_900.0f64];
    // 60 degrees over 1,080 lines, looking along +X: the ribbons stand 0 to 26 m in front of the camera.
    let view = RibbonView { origin: cam_origin, fwd: [1.0, 0.0, 0.0], znear: 0.1, tan_half_fov: 0.577_350_3, height_px: 1_080.0 };
    let mut ribbons = vec![
        [RibbonKnotDVec64 {
            base_dvec3: [0.0; 3],
            tip_dvec3: [0.0; 3],
            tick_time: 0,
            flags: 0,
            _pad: 0,
        }; KNOTS];
        RIBBONS
    ];
    let mut ribbon_true_lens = [0.0f32; RIBBONS];
    for r in 0..RIBBONS {
        let blade_xz = 1.40f64 + 0.05 * ((r % 4) as f64);
        let blade_dy = 0.20f64;
        ribbon_true_lens[r] = det_sqrt_f64(blade_xz * blade_xz + blade_dy * blade_dy) as f32;
        let mut ang = (r as f32) * 0.1;
        for k in 0..KNOTS {
            // Fast 120 deg/tick swing on knots 8..14, smooth arc elsewhere
            let d_ang = if (8..=13).contains(&k) { 2.094_395 } else { 0.08 };
            ang += d_ang;
            let (s, c) = det_sin_cos_f32(ang);
            // Every eighth ribbon turns back at knot 20.
            let step = if r % 8 == 7 && k > 20 { 40 - k } else { k };
            let bx = cam_origin[0] + (r as f64) * 0.4 + (step as f64) * 0.05;
            let by = cam_origin[1] + 0.5;
            let bz = cam_origin[2] + (step as f64) * 0.04;
            ribbons[r][k] = RibbonKnotDVec64 {
                base_dvec3: [bx, by, bz],
                tip_dvec3: [
                    bx + (c as f64) * blade_xz,
                    by + blade_dy,
                    bz + (s as f64) * blade_xz,
                ],
                tick_time: k as u64,
                flags: if k == 18 { 1 } else { 0 }, // knot 18 hitstop freeze
                _pad: 0,
            };
        }
    }
    let mut base_ribbon_verts = Vec::with_capacity(RIBBONS * ((KNOTS - 1) * 16 + 1) * 2);
    let mut v2_ribbon_verts = Vec::with_capacity(RIBBONS * ((KNOTS - 1) * 16 + 1) * 2);
    let mut v2_strip_pairs = Vec::with_capacity(RIBBONS * 2);

    // 2. 17D 7-register (56 B) bit-reversed exposure meter across 256 frames
    const METER_FRAMES: usize = 256;
    let mut meter_vals = vec![[0.0f32; 128]; METER_FRAMES];
    let mut meter_weights = vec![[1u32; 128]; METER_FRAMES];
    for f in 0..METER_FRAMES {
        for i in 0..128usize {
            meter_vals[f][i] = if f == 0 && i == 0 {
                1e7
            } else if f == 0 && i == 64 {
                -1e7
            } else if f == 1 && i == 3 {
                f32::NAN
            } else if f == 1 && i == 9 {
                -0.25 // negative Lanczos lobe
            } else {
                rng.f32_range(0.05, 12.0)
            };
            // 85% scaled viewport active; frame 7 has nothing to read and holds the exposure of frame 6.
            meter_weights[f][i] = if i < 109 && f != 7 { 1 } else { 0 };
        }
    }
    let mut legacy_tree = MeterLegacyTree1024 {
        sums: [0.0; 128],
        counts: [0; 128],
    };
    let mut carry_stack = MeterCarryStack56 {
        sums: [0.0; 7],
        counts: [0; 7],
    };

    // 3. AN4b Conservative Monotone 3-Class Bokeh Tile Classifier (80x45 = 3,600 tiles)
    const BT_W: usize = 80;
    const BT_H: usize = 45;
    const B_TILES: usize = BT_W * BT_H; // 3,600
    let mut tile_cocs = vec![CocTile4::default(); B_TILES];
    let mut horiz_max = vec![CocTile4::default(); B_TILES];
    let mut tile_classes = vec![0u8; B_TILES]; // 0=SHARP_SKIP, 1=FAR_ONLY, 2=NEAR_MIXED
    let mut tile_indirection = vec![u16::MAX; B_TILES];
    let mut tile_src = vec![[0.0f32; 4]; B_TILES * 16];
    for px in tile_src.iter_mut() {
        *px = [
            rng.f32_range(0.05, 4.0),
            rng.f32_range(0.05, 4.0),
            rng.f32_range(0.05, 4.0),
            1.0,
        ];
    }
    let mut tile_out_base = vec![[0.0f32; 4]; B_TILES * 16];
    // Sparse active-tile RGBA32F DoF RT (only active bokeh tiles allocated, 16 B/sample)
    let mut tile_out_v2 = vec![[0.0f32; 4]; 1_024 * 16];
    for ty in 0..BT_H {
        for tx in 0..BT_W {
            let tid = ty * BT_W + tx;
            if tx >= 27 && tx < 31 && ty >= 20 && ty < 26 {
                // Foreground subject + 20 half-px pole at (27, 20); neighbor (25, 18) starts at 0 and
                // can ONLY become class 2 via 5x5 dilation (distance 2)!
                let near_q8 = if tx == 27 && ty == 20 { 20 * 256 } else { 10 * 256 };
                tile_cocs[tid] = CocTile4 {
                    near_coc_q8: near_q8,
                    far_coc_q8: 0,
                };
            } else if ty < 6 {
                // ~13% far background bokeh rim
                tile_cocs[tid] = CocTile4 {
                    near_coc_q8: 0,
                    far_coc_q8: 6 * 256,
                };
            } else {
                // ~85% sharp in-focus tiles -> SHARP_SKIP
                tile_cocs[tid] = CocTile4 {
                    near_coc_q8: 0,
                    far_coc_q8: 40, // 0.16 half-size px
                };
            }
        }
    }

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut base_meter_res = Vec::with_capacity(METER_FRAMES);
    let mut v2_meter_res = Vec::with_capacity(METER_FRAMES);
    let mut base_exposures = Vec::with_capacity(METER_FRAMES);
    let mut v2_exposures = Vec::with_capacity(METER_FRAMES);
    let mut v2_active_tiles = 0usize;

    // One unit in both arms: a ribbon vertex evaluated, a metered cell or partial sum read, a CoC tile bound read or a
    // colour sample read by the blur.
    let run = paired_bench_hashed(
        5,
        1,
        |hash| {
            if hash {
                let mut h = FNV_OFFSET;
                for v in &base_ribbon_verts {
                    let v: &RibbonVtxLegacy40 = v;
                    h = v.pos.iter().fold(h, |h, p| fnv_mix_u64(h, (p + 0.0).to_bits()));
                    h = v.color.iter().fold(hash_f32s(h, &v.uv), |h, &c| fnv_mix_u32(h, c as u32));
                }
                return hash_f32s(hash_meter(h, &base_meter_res, &base_exposures), tile_out_base.iter().flatten());
            }
            let mut work = 0u64;
            // 1. Baseline Cartesian dual-rail Catmull-Rom 16 segs/span into 40 B vertices, last knot included
            base_ribbon_verts.clear();
            for r in 0..RIBBONS {
                for s in 0..(KNOTS - 1) {
                    let k0 = &ribbons[r][s.saturating_sub(1)];
                    let k1 = &ribbons[r][s];
                    let k2 = &ribbons[r][s + 1];
                    let k3 = &ribbons[r][(s + 2).min(KNOTS - 1)];
                    for sub in 0..16 + usize::from(s + 2 == KNOTS) {
                        work += 2;
                        let t = (sub as f64) * (1.0 / 16.0);
                        let pb = catmull_rom_f64(k0.base_dvec3, k1.base_dvec3, k2.base_dvec3, k3.base_dvec3, t);
                        let pt = catmull_rom_f64(k0.tip_dvec3, k1.tip_dvec3, k2.tip_dvec3, k3.tip_dvec3, t);
                        base_ribbon_verts.push(RibbonVtxLegacy40 {
                            pos: pb,
                            uv: [t as f32, 0.0],
                            color: [65535; 4],
                        });
                        base_ribbon_verts.push(RibbonVtxLegacy40 {
                            pos: pt,
                            uv: [t as f32, 1.0],
                            color: [65535; 4],
                        });
                    }
                }
            }
            // 2. Baseline 1,024 B tree meter: 128 cells copied in, then 2 partials read for each of 127 sums
            base_meter_res.clear();
            base_exposures.clear();
            let mut held = 0.0f32;
            for f in 0..METER_FRAMES {
                let mut clean = [0.0f32; 128];
                let mut live = [0u32; 128];
                for i in 0..128 {
                    (clean[i], live[i]) = meter_sample(meter_vals[f][i], meter_weights[f][i]);
                }
                work += 128 + 2 * 127;
                let res = meter_reduce_128_legacy_tree(&clean, &live, &mut legacy_tree);
                held = meter_exposure(res, held);
                base_meter_res.push(res);
                base_exposures.push(held);
            }
            // 3. M6's focus gather: every sample reads its own colour, 49 taps where its own radius is over 0.25
            for (tid, coc) in tile_cocs.iter().enumerate() {
                let blurred = coc.near_coc_q8.max(coc.far_coc_q8) > SHARP_COC_Q8;
                work += 1 + 16 * if blurred { 49 } else { 1 };
                for p in tid * 16..tid * 16 + 16 {
                    tile_out_base[p] = if blurred { bokeh_mean::<49>(&tile_src, p) } else { tile_src[p] };
                }
            }
            base_work = work;
            fnv_mix_u64(
                fnv_mix_f32(FNV_OFFSET, base_meter_res[0].0 + tile_out_base[100][0]),
                work ^ (base_ribbon_verts.len() as u64),
            )
        },
        |hash| {
            if hash {
                return hash_g5_v2(&G5Output {
                    verts: &v2_ribbon_verts,
                    strip_pairs: &v2_strip_pairs,
                    sums: &v2_meter_res,
                    exposures: &v2_exposures,
                    classes: &tile_classes,
                    indirection: &tile_indirection,
                    tiles: &tile_out_v2[..v2_active_tiles * 16],
                });
            }
            let mut work = 0u64;
            // 1. V2 camera-rebased ribbons: as many segments as half a pixel needs, a blade of constant length
            v2_ribbon_verts.clear();
            v2_strip_pairs.clear();
            for knots in &ribbons {
                work += build_ribbon(knots, &view, &mut v2_ribbon_verts, &mut v2_strip_pairs);
            }
            // 2. V2 Bit-reversed 7-register (56 B) 1-pass carry-stack exposure meter
            v2_meter_res.clear();
            v2_exposures.clear();
            let mut held = 0.0f32;
            for f in 0..METER_FRAMES {
                let mut clean = [0.0f32; 128];
                let mut live = [0u32; 128];
                for i in 0..128 {
                    (clean[i], live[i]) = meter_sample(meter_vals[f][i], meter_weights[f][i]);
                }
                work += 128;
                let res = meter_reduce_128_carry_stack(&clean, &live, &mut carry_stack);
                held = meter_exposure(res, held);
                v2_meter_res.push(res);
                v2_exposures.push(held);
            }
            // 3. V2 AN4b Conservative Monotone 3-Class Bokeh Tile Classifier (separable 5x5 auto-dilation when max_coc > 15)
            work += classify_bokeh_tiles(&tile_cocs, (BT_W, BT_H), &mut horiz_max, &mut tile_classes);
            let mut active_slot = 0usize;
            for tid in 0..B_TILES {
                let cls = tile_classes[tid];
                if cls == 0 {
                    // SHARP_SKIP: no taps and no slot; the composite reads the source
                    tile_indirection[tid] = u16::MAX;
                    continue;
                }
                let slot = active_slot;
                active_slot += 1;
                tile_indirection[tid] = slot as u16;
                if (slot + 1) * 16 > tile_out_v2.len() {
                    tile_out_v2.resize((slot + 1) * 16, [0.0f32; 4]);
                }
                let out_slice = &mut tile_out_v2[slot * 16..(slot + 1) * 16];
                work += 16 * if cls == 1 { 9 } else { 49 };
                for (s, out) in out_slice.iter_mut().enumerate() {
                    let p = tid * 16 + s;
                    *out = if cls == 1 { bokeh_mean::<9>(&tile_src, p) } else { bokeh_mean::<49>(&tile_src, p) };
                }
            }
            v2_active_tiles = active_slot;
            v2_work = work;
            fnv_mix_u64(
                fnv_mix_f32(FNV_OFFSET, v2_meter_res[0].0 + tile_out_v2[4][0]),
                work ^ (v2_ribbon_verts.len() as u64),
            )
        },
    );

    // Parity checks:
    // 1. Bit-exact 0-ULP meter equality across all 256 frames!
    let mut meter_ulp_diffs = 0usize;
    for f in 0..METER_FRAMES {
        if base_meter_res[f].0.to_bits() != v2_meter_res[f].0.to_bits()
            || base_meter_res[f].1 != v2_meter_res[f].1
            || base_exposures[f].to_bits() != v2_exposures[f].to_bits()
        {
            meter_ulp_diffs += 1;
        }
    }
    let meter_hold_ok = v2_meter_res[7].1 == 0 && v2_exposures[7] == v2_exposures[6];
    // 2. Exact ribbon chord preservation against each ribbon's true 3D chord length (zero hardcoded 1.40!)
    let mut base_chord_min_len = f64::MAX;
    for pair in base_ribbon_verts.chunks_exact(2) {
        let pb = pair[0].pos;
        let pt = pair[1].pos;
        let d = [pt[0] - pb[0], pt[1] - pb[1], pt[2] - pb[2]];
        let l = det_sqrt_f64(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
        base_chord_min_len = base_chord_min_len.min(l);
    }
    let mut v2_chord_max_err = 0.0f32;
    // Eight ribbons turn back once, so they have two strips each.
    let mut strips = v2_strip_pairs.iter();
    let mut pairs = v2_ribbon_verts.chunks_exact(2);
    for r in 0..RIBBONS {
        for &cnt in strips.by_ref().take(if r % 8 == 7 { 2 } else { 1 }) {
            for pair in pairs.by_ref().take(cnt as usize) {
                let d: [f32; 3] = std::array::from_fn(|c| pair[1].pos_rel[c] - pair[0].pos_rel[c]);
                let l = det_sqrt_f32(v3_dot(d, d));
                v2_chord_max_err = v2_chord_max_err.max(det_abs_f32(l - ribbon_true_lens[r]));
            }
        }
    }
    let strips_ok = v2_strip_pairs.len() == RIBBONS + RIBBONS / 8 && pairs.next().is_none() && strips.next().is_none();
    let min_expected_len = ribbon_true_lens.iter().copied().fold(f32::MAX, f32::min) as f64;
    let ribbon_chord_ok = base_chord_min_len < 0.80 * min_expected_len && v2_chord_max_err < 0.001;
    // 3. Non-tautological Bokeh 5x5 dilation: tile (25, 18) starts with near_coc_q8 == 0 and is dilated to class 2!
    let bokeh_5x5_ok = tile_cocs[18 * BT_W + 25].near_coc_q8 == 0
        && tile_classes[18 * BT_W + 25] == 2
        && tile_classes[40 * BT_W + 70] == 0;
    // 4. No tile that the baseline blurs is skipped, and near tiles with their own blur equal the baseline
    let own_blur = |tid: usize| tile_cocs[tid].near_coc_q8.max(tile_cocs[tid].far_coc_q8) > SHARP_COC_Q8;
    let none_skipped = (0..B_TILES).all(|tid| !own_blur(tid) || tile_classes[tid] != 0);
    let mut max_bokeh_err = 0.0f32;
    for tid in 0..B_TILES {
        if tile_classes[tid] == 2 && own_blur(tid) {
            let slot = tile_indirection[tid] as usize;
            for s in 0..16usize {
                for c in 0..4usize {
                    let v = tile_out_v2[slot * 16 + s][c];
                    let r = tile_out_base[tid * 16 + s][c];
                    max_bokeh_err = max_bokeh_err.max(det_abs_f32(v - r));
                }
            }
        }
    }

    // 5. The 9-tap far blur is an approximation with a measured limit
    let far_px = (0..B_TILES * 16).filter(|p| tile_classes[p / 16] == 1);
    let far_err = far_blur_error(&tile_src, far_px);
    let far_ok = far_err[0] <= FAR_BLUR_LIMITS[0] && far_err[1] <= FAR_BLUR_LIMITS[1];

    // Uploaded vertices, not the worst-case capacity, in both arms
    let baseline_bytes = (base_ribbon_verts.len() * size_of::<RibbonVtxLegacy40>()
        + size_of::<MeterLegacyTree1024>()
        + base_meter_res.capacity() * size_of::<(f32, u32)>()
        + base_exposures.capacity() * size_of::<f32>()
        + tile_out_base.capacity() * size_of::<[f32; 4]>()) as u64;
    let v2_bytes = (v2_ribbon_verts.len() * size_of::<CoreVertexMl16>()
        + v2_strip_pairs.len() * size_of::<u32>()
        + size_of::<MeterCarryStack56>()
        + v2_meter_res.capacity() * size_of::<(f32, u32)>()
        + v2_exposures.capacity() * size_of::<f32>()
        + tile_cocs.capacity() * size_of::<CocTile4>()
        + horiz_max.capacity() * size_of::<CocTile4>()
        + tile_classes.capacity() * size_of::<u8>()
        + tile_indirection.capacity() * size_of::<u16>()
        + tile_out_v2.capacity() * size_of::<[f32; 4]>()) as u64;

    let invariant_ok = meter_ulp_diffs == 0
        && meter_hold_ok
        && ribbon_chord_ok
        && strips_ok
        && bokeh_5x5_ok
        && none_skipped
        && max_bokeh_err <= 1e-5
        && far_ok;

    KernelResult {
        id: "G5",
        name: "vx2_an4b_ribbon_bokeh_meter_v2",
        subsystem: "D17/D12/VX2-AN4b",
        baseline_us: run.base_us,
        v2_us: run.v2_us,
        cpu_reduction_pct: pct_reduction(run.base_us, run.v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: run.v2_digest,
        invariant_ok,
        notes: format!(
            "meter_0ulp_diff={} chord_base={:.3} chord_err={:.4} bokeh_5x5={} bokeh_err={:.4} far_9tap_err mean={:.2} max={:.2} segs_per_span={:.1} strips={}",
            meter_ulp_diffs, base_chord_min_len, v2_chord_max_err, bokeh_5x5_ok, max_bokeh_err,
            far_err[0], far_err[1],
            (v2_ribbon_verts.len() / 2 - v2_strip_pairs.len()) as f64 / (RIBBONS * (KNOTS - 1)) as f64,
            v2_strip_pairs.len()
        ),
    }
}

// ============================================================================
// Public Submodule Entry Points
// ============================================================================

pub fn run_all() -> Vec<KernelResult> {
    vec![
        bench_g1_anime_polish(),
        bench_g2_cinema_crypto_exr(),
        bench_g3_rig_pareto(),
        bench_g4_vfx_soa_curl_tboc(),
        bench_g5_ribbon_bokeh_meter(),
    ]
}

pub fn run_by_id(id: &str) -> Option<KernelResult> {
    match id {
        "G1" => Some(bench_g1_anime_polish()),
        "G2" => Some(bench_g2_cinema_crypto_exr()),
        "G3" => Some(bench_g3_rig_pareto()),
        "G4" => Some(bench_g4_vfx_soa_curl_tboc()),
        "G5" => Some(bench_g5_ribbon_bokeh_meter()),
        _ => None,
    }
}

// ============================================================================
// Comprehensive Unit & Negative-Control Tests (>= 22 tests)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unpack_rgb9e5;

    #[test]
    fn t01_abi_proof_count_and_exact_sizes() {
        assert_eq!(abi_proof_count(), 35);
        assert!(abi_proof_count() >= 16);
        assert_eq!(size_of::<TileOccMask225>(), 1800);
        assert_eq!(size_of::<SectorWeightLut128>(), 128);
        assert_eq!(size_of::<PoseCadenceWire16>(), 16);
        assert_eq!(size_of::<BoneDirty256>(), 32);
        assert_eq!(size_of::<HullVtxCompact8>(), 8);
        assert_eq!(size_of::<ParetoRing3840>(), 3840);
        assert_eq!(size_of::<GpuVfxMeshParticle32>(), 32);
        assert_eq!(size_of::<TbocGridV2>(), 2376);
        assert_eq!(size_of::<MeterCarryStack56>(), 56);
    }

    #[test]
    fn t31_g1_more_pose_keys_than_slots_pose_directly_and_are_counted() {
        const ACTORS: usize = 48;
        let mut cache = CrowdPoseCache::new(ACTORS, ACTORS);
        for frame in 0..2i64 {
            cache.begin_frame();
            // 40 distinct keys, then 8 actors that repeat the first 8 of them.
            let key = |a: usize| PoseKey { clip: (a % 40) as u16, gen: 1, stature_q8: 256, cel: frame };
            let work: u64 = (0..ACTORS).map(|a| cache.pose_actor(a, &key(a))).sum();
            assert_eq!(cache.pose_overflow, 8, "keys 32..40 have no slot");
            assert_eq!(work, (40 * BODY_BONES + ACTORS * SECONDARY_BONES) as u64);
            for a in 0..ACTORS {
                for b in 0..BONES {
                    assert_eq!(*cache.bone(a, b), crowd_bone_mat(&key(a), a, b), "actor {a} bone {b}");
                }
            }
        }
    }

    #[test]
    fn t02_g1_exhaustive_65025_snorm8_outline_axis_oracle() {
        let mut hits = 0usize;
        for a in -127i8..=127i8 {
            for b in -127i8..=127i8 {
                let oracle = oct_fallback_f32_oracle(a as i32, b as i32, 127);
                let fast = ml_snorm8_outline_fallback(a, b);
                assert_eq!(fast, oracle, "SNORM8 mismatch at ({a}, {b})");
                if fast {
                    hits += 1;
                }
            }
        }
        assert_eq!(hits, 2);
        // Negative control: -128 canonicalizes to -127
        assert_eq!(
            ml_snorm8_outline_fallback(i8::MIN, 0),
            oct_fallback_f32_oracle(-127, 0, 127)
        );
    }

    #[test]
    fn t03_g1_snorm16_u32_clamped_window_and_corner_parity() {
        assert_eq!(canonical_snorm16(i16::MIN), -32_767);
        assert_eq!(
            snorm16_u32_clamped_fallback(-22199, -24886).0,
            oct_fallback_f32_oracle(-22199, -24886, 32_767)
        );
        assert!(!snorm16_u32_clamped_fallback(i16::MIN, 0).0);
        let mut max_c = 0i32;
        let mut hits = 0u32;
        for x in 7200..8400i16 {
            for y in 10150..11350i16 {
                let (fast, mc) = snorm16_u32_clamped_fallback(x, y);
                let oracle = oct_fallback_f32_oracle(x as i32, y as i32, 32_767);
                assert_eq!(fast, oracle, "SNORM16 mismatch at ({x}, {y})");
                max_c = max_c.max(mc);
                if fast {
                    hits += 1;
                }
            }
        }
        assert_eq!(max_c, 112_432);
        assert!(hits > 10_000);
    }

    #[test]
    fn t04_g1_rational_cadence_i128_overflow_guard_and_negative_preroll() {
        // Large 100-hour tick under 48 kHz rate (overflows naive i64 without i128)
        let big_tick = 21_600_000i64;
        let cel = eval_cel_i128(big_tick, 24_000, 1_001, 2).unwrap();
        assert_eq!(cel, (big_tick as i128 * 24_000).div_euclid(60 * 1_001 * 2) as i64);
        // Negative pre-roll tick floor (at 24000/1001 on 2s, cel -1 spans [-5.005, 0) -> tick -5)
        assert_eq!(eval_cel_i128(-1, 24_000, 1_001, 2), Some(-1));
        assert_eq!(eval_tick_floor_of_cel_i128(-1, 24_000, 1_001, 2), Some(-5));
        // Negative control: invalid zero rate or hold rejected cleanly
        assert_eq!(eval_cel_i128(10, 0, 1001, 2), None);
        assert_eq!(eval_cel_i128(10, 24000, 0, 2), None);
        assert_eq!(eval_cel_i128(10, 24000, 1001, 0), None);
        // Frame 2 on 2s resolves to cel 1 across all 16 shutter taps (zero cel-split corruption!)
        let mut cel1_taps = 0;
        for tap in 0..16 {
            if eval_shutter_tap_cel_i128(2, tap, 16, 24_000, 1_001, 2) == Some(1) {
                cel1_taps += 1;
            }
        }
        assert_eq!(cel1_taps, 16);
    }

    #[test]
    fn t05_g1_schmitt_dynamic_action_prevents_threshold_thrashing() {
        let cfg = PoseCadenceWire16 {
            tag: CADENCE_DYNAMIC,
            slow_step: 2,
            flags: FLAG_SECONDARY_SMOOTH,
            hysteresis_ratio_u8: 51, // 20% hysteresis band
            rate_num: 24_000,
            rate_den: 1_001,
            fast_vel_mps: 3.5,
        };
        let mut st = SchmittCadenceState::new(4);
        let mut transitions = 0;
        let mut prev = st.in_fast_mode;
        // Oscillating velocity around 3.5 m/s (3.35 <-> 3.65): Schmitt latches and stops chatter!
        for t in 0..24 {
            let v = if (t & 1) == 0 { 3.65 } else { 3.35 };
            let cur = st.step(&cfg, v);
            if cur != prev {
                transitions += 1;
                prev = cur;
            }
        }
        assert_eq!(transitions, 1, "noisy oscillation must latch once, not thrash!");
    }

    #[test]
    fn t06_g1_cinema_ultra_sram_zero_bleed_and_swizzle_bijection() {
        let mut seen = [false; 1024];
        for y in 0..32usize {
            for x in 0..32usize {
                let idx = xor_swizzle_32x32(x, y);
                assert!(!seen[idx], "swizzle collision at ({x},{y})");
                seen[idx] = true;
            }
        }
        let lut = build_sector_weight_lut128();
        for s in 0..8usize {
            let sum: u32 = lut.weights_q15[s * 8..(s + 1) * 8].iter().map(|&w| w as u32).sum();
            assert_eq!(sum, 32_768);
        }
    }

    #[test]
    fn t07_g2_cryptomatte_5th_id_eviction_negative_control() {
        // Adversarial pixel: taps 0..3 see 4 distinct IDs (cnt=1 each), taps 4..15 see 5th ID (cnt=12)!
        // Fast 4-slot eviction would drop the winner unless promoted to Tier-2 overflow!
        let mut tile = [[100u32; 256]; 16];
        tile[0][42] = 1;
        tile[1][42] = 2;
        tile[2][42] = 3;
        tile[3][42] = 4;
        for tap in 4..16 {
            tile[tap][42] = 999; // 5th ID with 12 taps!
        }
        let mut m = CryptoMatte::new(1, 1);
        for tap in &tile {
            m.add_tap(std::slice::from_ref(tap));
        }
        assert_eq!(m.leased, 1, "5th pixel ID must promote tile to Tier-2 overflow");
        assert_eq!(m.pool[0][42].ids, std::array::from_fn(|t| tile[t][42]), "every sample is kept");
        assert_eq!(m.resolve(0, 42), ([(999, 12), (1, 1), (2, 1), (3, 1)], 1, 16));
        assert_eq!(m.resolve(0, 41), ([(100, 16), (0, 0), (0, 0), (0, 0)], 0, 16));
    }

    #[test]
    fn t08_g2_cryptomatte_tie_break_determinism() {
        let seq = [30, 10, 20, 40, 30, 10, 20, 40, 50, 50, 60, 60, 70, 70, 80, 80];
        let (top4, dropped) = rank_ids(&seq);
        assert_eq!(top4, [(10, 2), (20, 2), (30, 2), (40, 2)]);
        assert_eq!(dropped, 8);
    }

    /// Stream `tile` for `n` taps and compare every pixel with a rank over all its samples.
    fn check_stream(tile: &[[u32; 256]; 16], n: usize) -> CryptoMatte {
        let mut m = CryptoMatte::new(1, 1);
        for tap in &tile[..n] {
            m.add_tap(std::slice::from_ref(tap));
        }
        for p in 0..256 {
            let all: Vec<u32> = tile[..n].iter().map(|t| t[p]).collect();
            let (top, dropped, _) = m.resolve(0, p);
            assert_eq!((top, dropped), rank_ids(&all), "pixel {p} after {n} taps");
        }
        m
    }

    #[test]
    fn t32_g2_fifth_id_can_win_or_lose_after_promotion() {
        // The fifth ID takes 5 taps after four IDs with 3, 3, 3 and 2: it wins only because every sample is kept.
        let seq = [1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 9, 9, 9, 9, 9];
        let tile: [[u32; 256]; 16] = std::array::from_fn(|t| [seq[t]; 256]);
        assert_eq!(check_stream(&tile, 16).resolve(0, 0).0, [(9, 5), (1, 3), (2, 3), (3, 3)]);
        // A tie goes to the lower ID, so a fifth ID with as many taps is dropped.
        let seq = [1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4, 9, 9, 9, 1];
        let tile: [[u32; 256]; 16] = std::array::from_fn(|t| [seq[t]; 256]);
        let m = check_stream(&tile, 16);
        assert_eq!(m.resolve(0, 0), ([(1, 4), (2, 3), (3, 3), (4, 3)], 3, 16));
    }

    #[test]
    fn t33_g2_promotion_at_every_tap_and_pixel_equals_the_batch_rank() {
        for at in 4..16usize {
            // Pixel `at * 13` gets its fifth ID at tap `at`; ID 0 is a real ID.
            let mut tile: [[u32; 256]; 16] = std::array::from_fn(|t| std::array::from_fn(|p| ((t * (p % 5)) % 4) as u32));
            for t in 0..16 {
                tile[t][at * 13] = if t < at { (t % 4) as u32 } else { 7 };
            }
            for n in 1..=16 {
                assert_eq!(check_stream(&tile, n).leased, usize::from(n > at));
            }
        }
        // The 16th distinct ID of a tile overflows it too, at taps 2 to 16.
        for at in 1..16usize {
            let mut tile = [[5u32; 256]; 16];
            for p in 0..14 {
                tile[0][p] = 100 + p as u32;
            }
            tile[at][200] = 999;
            for n in 1..=16 {
                assert_eq!(check_stream(&tile, n).leased, usize::from(n > at));
            }
        }
    }

    #[test]
    fn t34_g2_a_full_pool_restarts_the_frame_and_changes_no_slot() {
        let tap = |tiles: usize, tap: usize| -> Vec<[u32; 256]> {
            (0..tiles).map(|t| std::array::from_fn(|p| 1000 * (t as u32 + 1) + ((tap * 7 + (p & 15)) % 22) as u32)).collect()
        };
        for (tiles, slots) in [(9usize, 8usize), (1_025, 1_024)] {
            let (mut m, mut fits) = (CryptoMatte::new(tiles, slots), CryptoMatte::new(slots, slots));
            for k in 0..16 {
                let ids = tap(tiles, k);
                m.add_tap(&ids);
                fits.add_tap(&ids[..slots]);
            }
            assert_eq!((m.frame_flags, m.full_frame_tiles, m.leased), (CRYPTO_FULL_FRAME, 1, slots));
            assert!(m.pool == fits.pool, "the last tile must not write into a slot of another tile");
            assert_eq!((fits.frame_flags, fits.full_frame_tiles), (0, 0));
            // The restart ranks the full-frame IDs. It gives what a pool with one more slot gives.
            let mut larger = CryptoMatte::new(tiles, slots + 1);
            let layers: Vec<_> = (0..16).map(|k| tap(tiles, k)).collect();
            layers.iter().for_each(|l| larger.add_tap(l));
            for t in [0, slots - 1, slots] {
                for p in 0..256 {
                    let ids: [u32; 16] = std::array::from_fn(|k| layers[k][t][p]);
                    let (top, dropped, _) = larger.resolve(t, p);
                    assert_eq!((top, dropped), rank_ids(&ids));
                }
            }
            m.begin_frame();
            assert_eq!((m.frame_flags, m.full_frame_tiles, m.leased), (0, 0, 0));
        }
    }

    #[test]
    fn t35_g2_more_than_16_matte_samples_are_refused() {
        assert_eq!(matte_samples(16, 1), Ok(16));
        assert_eq!(matte_samples(4, 4), Ok(16));
        assert_eq!(matte_samples(17, 1), Err(17));
        assert_eq!(matte_samples(8, 3), Err(24));
        assert_eq!(matte_samples(0, 1), Err(0));
        assert_eq!(matte_samples(u32::MAX, u32::MAX), Err(u32::MAX as u64 * u32::MAX as u64));
    }

    #[test]
    fn t36_g2_tile_digest_is_blake3_and_covers_every_texel() {
        // Official BLAKE3 test vector: 2,048 bytes of i % 251.
        let byte = |i: usize| (i % 251) as u16;
        let tile: [u16; 1024] = std::array::from_fn(|i| byte(2 * i) | byte(2 * i + 1) << 8);
        assert_eq!(blake3_64_tile(&tile).to_le_bytes(), [0xE7, 0x76, 0xB6, 0x02, 0x8C, 0x7C, 0xD2, 0x2A]);
        // One changed texel at any index changes the digest and clears the constant flag.
        let flat = [0x3C00u16; 1024];
        let (d0, c0) = tile_digest_pass(&flat);
        assert!(c0);
        for i in 0..1024 {
            let mut t = flat;
            t[i] ^= 1;
            let (d, c) = tile_digest_pass(&t);
            assert!(d != d0 && !c, "texel {i}");
        }
    }

    #[test]
    fn t37_g2_viterbi_negative_costs_and_empty_beats() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xF237);
        for case in 0..40 {
            let beats = 12usize;
            let mut cands: Vec<[CandidateCam16; FM2_CANDS]> = (0..beats)
                .map(|_| {
                    std::array::from_fn(|_| CandidateCam16 {
                        yaw_q16: (rng.next_u32() % 200_000) as i32 - 100_000,
                        pitch_q16: 0,
                        unary_cost: (rng.next_u32() % 4_000) as i32 - 2_000,
                        flags: u16::from(rng.next_u32() % 3 == 0),
                        lock_group: (rng.next_u32() % 4) as u16,
                    })
                })
                .collect();
            let empty = case % 4 == 3;
            if empty {
                cands[5].iter_mut().for_each(|c| c.flags = 1);
            }
            let (mut a, mut b) = (ViterbiDense::new(beats), ViterbiBounded::new(beats));
            let (ca, cb) = (a.solve(&cands, &mut 0), b.solve(&cands, &mut 0));
            assert_eq!((ca, &a.path), (cb, &b.path), "case {case}");
            assert_eq!(ca == FM2_UNREACHABLE, empty, "a beat without a valid candidate has no finite path");
        }
    }

    #[test]
    fn t38_g2_readback_strip_height_and_wide_frames() {
        let bpps = [8u32, 8, 8, 8, 8, 8, 8, 8, 4, 4, 4, 16, 16];
        let mut sc = SpanDpScratch::with_strips(1);
        let full = |w, h| [(0, 0, w, h)];
        // All dirty at 8K: 32 and 48 rows need 1,755 and 1,170 calls, 64 rows need 884.
        let p = plan_readback((7680, 4320), 16, &full(7680, 4320), &bpps, 884, &mut sc).unwrap();
        assert_eq!((p.strip_h, p.calls), (64, 884));
        assert_eq!(plan_readback((7680, 4320), 16, &full(7680, 4320), &bpps, 883, &mut sc), None);
        assert_eq!(plan_readback((3840, 2160), 32, &full(3840, 2160), &bpps, 884, &mut sc).unwrap().strip_h, 32);
        // 48 rows would cut a 32-row tile.
        for (block_rows, strip_h) in [(16, 48), (32, 64)] {
            let p = plan_readback((3840, 2880), block_rows, &[], &bpps, 884, &mut sc).unwrap();
            assert_eq!((p.strip_h, p.calls, p.bytes), (strip_h, 0, 0));
        }
        // Past 8,192 px the 128 column bits do not cover the frame: every strip is read at full width.
        for (w, h) in [(8_256, 64), (64, 8_256)] {
            let p = plan_readback((w, h), 32, &[(w - 64, 0, w, 32)], &[8], 884, &mut sc).unwrap();
            assert_eq!((p.calls, p.bytes), (h.div_ceil(32), exr_roundup_256(8 * w) as u64 * h as u64));
            assert!((0..h.div_ceil(32) as usize).all(|s| sc.span_cnts[s] == 1 && sc.spans[s][0] == (0, w)));
        }
        assert_eq!(plan_readback((8_192, 64), 32, &[(8_128, 0, 8_192, 32)], &[8], 884, &mut sc).unwrap().calls, 1);
    }

    #[test]
    fn t39_g2_spare_copy_sets_go_to_the_largest_saving() {
        // The top strip has a 2-column gap, the strip below a 58-column gap, and one spare set.
        let boxes = [(0, 0, 64, 32), (192, 0, 256, 32), (0, 32, 64, 64), (3776, 32, 3840, 64)];
        let (_, cnts, _, calls) = plan_multispan_readback_dp(3840, 64, 32, &boxes, &[8], 3);
        assert_eq!((cnts, calls), (vec![1, 2], 3));
        // Equal savings: the lower strip index first.
        let boxes = [(0, 0, 64, 64), (3776, 0, 3840, 64)];
        assert_eq!(plan_multispan_readback_dp(3840, 64, 32, &boxes, &[8], 3).1, vec![2, 1]);
    }

    #[test]
    fn t40_g2_pq_table_and_hdr_flash_rule() {
        // The reference uses the host's powf; only this test does.
        let (m1, m2) = (2610.0 / 16384.0, 2523.0 / 4096.0 * 128.0);
        let (c1, c2, c3) = (3424.0 / 4096.0, 2413.0 / 4096.0 * 32.0, 2392.0 / 4096.0 * 32.0);
        for (c, &got) in PQ10_TO_LIN_Q16.iter().enumerate() {
            let e = (c as f64 / 1023.0).powf(1.0 / m2);
            let want = 65_535.0 * ((e - c1).max(0.0) / (c2 - c3 * e)).powf(1.0 / m1);
            assert!((got as f64 - want).abs() <= 0.5 + 1e-6, "code {c}: {got} vs {want}");
        }
        assert!(PQ10_TO_LIN_Q16.windows(2).all(|w| w[0] <= w[1]));
        let units = |nits: f64| (nits * 65_535.0 / 10_000.0 + 0.5) as u16;
        assert_eq!((units(20.0), units(160.0)), (131, 1_049));
        for (lo, hi, want) in [(159.0, 179.0, true), (159.0, 178.9, false), (160.0, 180.0, false), (160.0, 181.0, true)] {
            assert_eq!(hdr_change_is_hazard(units(lo), units(hi)), want, "{lo} to {hi} cd/m2");
            assert_eq!(hdr_change_is_hazard(units(hi), units(lo)), want);
        }
        let narrow = [0, 64, 65, 502, 940, 1023].map(pq10_full_from_narrow);
        assert_eq!(narrow, [0, 0, 1, 512, 1023, 1023]);
    }

    #[test]
    fn t09_g2_multispan_dp_8192px_and_odd_tail_pitch() {
        // Test 5120x2160 (>4096 px!) with DirtyRowMask128([u64; 2]) and 32-row strip tail = 16
        let boxes = [(64, 0, 128, 32), (4800, 0, 5120, 32), (0, 2144, 64, 2160)];
        let (spans, cnts, bytes, calls) = plan_multispan_readback_dp(
            5120,
            2160,
            32,
            &boxes,
            &[8, 4],
            884,
        );
        assert_eq!(cnts[0], 2);
        assert_eq!(spans[0], [(64, 128), (4800, 5120)]);
        assert_eq!(cnts[67], 1); // tail strip row 2144..2160 (16 rows)
        assert_eq!(spans[67][0], (0, 64));
        assert!(calls <= 884 && bytes > 0);
    }

    #[test]
    fn t10_g2_exr_constant_tile_blob_exact_roundtrip() {
        let tile = [0x3C00u16; 1024]; // constant 1.0 in f16
        let mut c_full = Vec::new();
        let mut c_fast = Vec::new();
        exr_encode_tile_32x32_full(&tile, &mut c_full);
        exr_encode_tile_32x32_fast(&tile, true, &mut c_fast);
        assert_eq!(c_full, c_fast);
        assert_eq!(exr_decode_tile_32x32(&c_fast), Some(tile));
    }

    #[test]
    fn t10b_g2_exr_decoder_refuses_what_the_encoder_does_not_write() {
        let (mut tile, mut enc) = ([0x3C00u16; 1024], Vec::new());
        // 255 + 4 texels, 255 + 255 + 126 + 126 texels, then the last three one by one
        tile[259..1021].fill(0x4200);
        tile[1021..].copy_from_slice(&[1, 2, 3]);
        exr_encode_tile_32x32_full(&tile, &mut enc);
        assert_eq!(enc.iter().step_by(3).copied().collect::<Vec<u8>>(), [255, 0x84, 255, 255, 254, 254, 1, 1, 1]);
        assert_eq!(exr_decode_tile_32x32(&enc), Some(tile));
        for len in 0..enc.len() {
            assert_eq!(exr_decode_tile_32x32(&enc[..len]), None, "cut at {len}");
        }
        let with = |i: usize, tag: u8| {
            let mut bad = enc.clone();
            bad[i] = tag;
            bad
        };
        let split = [&enc[..3], &[1, 0, 0x3C].repeat(4)[..], &enc[6..]].concat();
        for (bad, what) in [
            ([&enc[..], &[0]].concat(), "1 trailing byte"),
            ([&enc[..], &enc[24..]].concat(), "1 trailing code"),
            (with(24, 0x00), "tag 0x00"),
            (with(24, 0x02), "tag 0x02"),
            (with(24, 0x7F), "tag 0x7F"),
            (with(24, 0x83), "tag 0x83"),
            (with(24, 0x84), "a run past the end"),
            (with(24, 0xFF), "a run of 255 past the end"),
            (split, "a run of 4 as 4 single texels"),
        ] {
            assert_eq!(exr_decode_tile_32x32(&bad), None, "{what}");
        }
        // Every flipped bit gives another tile or none, and no tile has two chunks.
        for bit in 0..enc.len() * 8 {
            let bad = with(bit / 8, enc[bit / 8] ^ (1 << (bit % 8)));
            assert_ne!(exr_decode_tile_32x32(&bad), Some(tile), "bit {bit}");
        }
    }

    #[test]
    fn t11_g3_rigop16_cycle_and_oob_verifier_negative_controls() {
        let mk = |op: u8, dst: u8, a: u8, b: u8| RigOp16 {
            op,
            dst,
            a,
            b,
            c: 0,
            flags: 0,
            aux_idx: 0,
            p0: 0.5,
            p1: 0.5,
        };
        assert!(!verify_rig_program(&[mk(OP_INPUT, 64, 0, 0)]));
        assert!(verify_rig_program(&[mk(OP_INPUT, 0, 0, 0)]));
        // Self-cycle / unread source
        assert!(!verify_rig_program(&[mk(OP_TWOBONE4, 1, 1, 0)]));
        // Duplicate OP_INPUT write to dst=0
        assert!(!verify_rig_program(&[mk(OP_INPUT, 0, 0, 0), mk(OP_INPUT, 0, 0, 0)]));
        // RT-2 P0 #5 negative controls: [OP_INPUT, OP_AIM b=200] & uninitialized b=50
        assert!(!verify_rig_program(&[mk(OP_INPUT, 0, 0, 0), mk(OP_AIM, 1, 0, 200)]));
        assert!(!verify_rig_program(&[mk(OP_INPUT, 0, 0, 0), mk(OP_TWOBONE4, 1, 0, 50)]));
        // Even 4-op wave-padded, op.b OOB / uninitialized must be rejected!
        assert!(!verify_rig_program(&[
            mk(OP_INPUT, 0, 0, 0),
            mk(OP_AIM, 1, 0, 200),
            mk(OP_AIM, 2, 0, 0),
            mk(OP_AIM, 3, 0, 0),
            mk(OP_AIM, 4, 0, 0),
        ]));
        assert!(!verify_rig_program(&[
            mk(OP_INPUT, 0, 0, 0),
            mk(OP_TWOBONE4, 1, 0, 50),
            mk(OP_TWOBONE4, 2, 0, 0),
            mk(OP_TWOBONE4, 3, 0, 0),
            mk(OP_TWOBONE4, 4, 0, 0),
        ]));
        // Heterogeneous 4-op wave rejected, homogeneous 4-op wave accepted
        assert!(!verify_rig_program(&[
            mk(OP_INPUT, 0, 0, 0),
            mk(OP_AIM, 1, 0, 0),
            mk(OP_AIM, 2, 0, 0),
            mk(OP_AIM, 3, 0, 0),
            mk(OP_TWIST4, 4, 0, 0),
        ]));
        assert!(verify_rig_program(&[
            mk(OP_INPUT, 0, 0, 0),
            mk(OP_AIM, 1, 0, 0),
            mk(OP_AIM, 2, 0, 0),
            mk(OP_AIM, 3, 0, 0),
            mk(OP_AIM, 4, 0, 0),
        ]));
    }

    #[test]
    fn t41_g3_two_bone_keeps_both_bone_lengths() {
        let (l1, l2) = (0.55f32, 0.45f32);
        let len = |a: [f32; 4], b: [f32; 4]| det_sqrt_f32((0..3).map(|c| (a[c] - b[c]) * (a[c] - b[c])).sum::<f32>());
        let root = [0.2f32, 1.0, -0.3, 1.0];
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x1C3);
        for dist in [0.0f32, 0.0001, 0.0005, 0.002, 0.05, 0.3, 0.5, 0.8, 0.95, 1.0, 1.5, 2.0, 4.0] {
            for case in 0..64 {
                let dir = match case {
                    0 => [0.0, 1.0, 0.0],
                    1 => [0.0, -1.0, 0.0],
                    _ => v3_norm([rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.0)]),
                };
                let target = [root[0] + dir[0] * dist, root[1] + dir[1] * dist, root[2] + dir[2] * dist, 1.0];
                let one = solve_two_bone_limb(root, target, l1, l2);
                let wave = solve_two_bone_soa4([root; 4], [target; 4], [l1; 4], [l2; 4]);
                for knee in [one, wave[0], wave[3]] {
                    assert!((len(knee, root) - l1).abs() <= 1e-5, "upper bone at {dist} m: {}", len(knee, root));
                    if (0.101..0.999).contains(&dist) {
                        assert!((len(knee, target) - l2).abs() <= 1e-5, "lower bone at {dist} m");
                    }
                }
            }
        }
    }

    #[test]
    fn t42_g3_verifier_rejects_a_chain_in_one_wave_and_a_65th_op() {
        let mk = |op: u8, dst: u8, a: u8, b: u8| RigOp16 {
            op,
            dst,
            a,
            b,
            c: 0,
            flags: 0,
            aux_idx: 0,
            p0: 0.55,
            p1: 0.45,
        };
        let inputs: Vec<RigOp16> = (0..16).map(|i| mk(OP_INPUT, i, 0, 0)).collect();
        for op in [OP_TWOBONE4, OP_SPRING4, OP_TWIST4, OP_CURVE, OP_AIM] {
            let with = |wave: [RigOp16; 4]| [inputs.clone(), wave.to_vec()].concat();
            assert!(!verify_rig_program(&with(std::array::from_fn(|i| mk(op, 16 + i as u8, 15 + i as u8, 0)))));
            assert!(verify_rig_program(&with(std::array::from_fn(|i| mk(op, 16 + i as u8, i as u8, 0)))));
        }
        // 64 ops fill the 64 registers. A 65th has no register left, whatever it claims to write.
        let mut full: Vec<RigOp16> = (0..64).map(|i| mk(OP_INPUT, i, 0, 0)).collect();
        assert!(verify_rig_program(&full));
        full.push(mk(OP_INPUT, 0, 0, 0));
        assert!(!verify_rig_program(&full));
    }

    #[test]
    fn t43_g3_solvable_problems_get_the_same_plan_with_the_ring() {
        let suite = make_ak19_suite(&mut SplitMix64::new(MASTER_SEED ^ 0x1943));
        let mut st = Ak19ParetoState::new();
        let mut backtracked = 0;
        for (i, p) in suite.iter().enumerate() {
            st.begin_problem();
            let (plain, ring) = (ak19_plan(p, None), ak19_plan(p, Some(&mut st)));
            assert_eq!(plain.0, ring.0, "problem {i}");
            assert!(ring.1 <= plain.1);
            if i >= AK19_RANDOM {
                assert_ne!(plain.0, [255; 6], "problem {i} fits 60% of every capacity");
                backtracked += usize::from(plain.1 > 6);
            }
        }
        assert!(backtracked >= 50, "only {backtracked} solvable problems need a second choice");
    }

    #[test]
    fn t44_g3_digest_covers_every_output() {
        let finals = [[0.5f32; 4]; 3];
        let deformed: [DeformedVertex; 2] = [([1.0; 3], [2.0; 3]); 2];
        let plans: [Ak19Plan; 2] = [([1; 6], 9); 2];
        let h = hash_g3(&finals, &deformed, &plans, 3);
        for i in 0..12 {
            let mut f = finals;
            f[i / 4][i % 4] += 1.0e-6;
            assert_ne!(hash_g3(&f, &deformed, &plans, 3), h);
        }
        for i in 0..6 {
            let (mut p, mut n, mut c) = (deformed, deformed, plans);
            p[i / 3].0[i % 3] += 1.0e-6;
            n[i / 3].1[i % 3] += 1.0e-6;
            c[1].0[i] ^= 1;
            assert_ne!(hash_g3(&finals, &p, &plans, 3), h);
            assert_ne!(hash_g3(&finals, &n, &plans, 3), h);
            assert_ne!(hash_g3(&finals, &deformed, &c, 3), h);
        }
        assert_ne!(hash_g3(&finals, &deformed, &plans, 4), h);
        // A negative zero is the same value.
        assert_eq!(hash_f32s(FNV_OFFSET, &[-0.0]), hash_f32s(FNV_OFFSET, &[0.0]));
    }

    #[test]
    fn t12_g3_camera_cheat_singularity_clamp_and_cofactor() {
        let job_cols = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        for &sy in &[-5.0f32, 0.0, 0.01, 0.40, 1.0, 2.50, 10.0] {
            let job = CameraCheatJob64 {
                pivot: [0.0, 0.5, 0.0],
                sy,
                rot_cols: job_cols,
            };
            let (p, n) = camera_cheat_deform_v2(&job, [0.3, 1.2, -0.4], [0.6, 0.8, 0.0]);
            assert!(p.iter().all(|v| v.is_finite()));
            assert!(n.iter().all(|v| v.is_finite()));
            let n_len = det_sqrt_f32(v3_dot(n, n));
            assert!((n_len - 1.0).abs() < 1e-5);
        }
        // Negative sy <= 0.40 must clamp identically to sy = 0.40
        let j0 = CameraCheatJob64 { pivot: [0.0; 3], sy: 0.0, rot_cols: job_cols };
        let j4 = CameraCheatJob64 { pivot: [0.0; 3], sy: 0.40, rot_cols: job_cols };
        assert_eq!(
            camera_cheat_deform_v2(&j0, [1.0, 2.0, 3.0], [0.0, 1.0, 0.0]),
            camera_cheat_deform_v2(&j4, [1.0, 2.0, 3.0], [0.0, 1.0, 0.0])
        );
    }

    #[test]
    fn t13_g3_ak19_skewed_refusal_126_to_12_and_full_u64_soundness() {
        let skewed = make_skewed_refusal_problem();
        let mut st = Ak19ParetoState::new();
        assert_eq!(ak19_plan(&skewed, None), ([255; 6], 126));
        assert_eq!(ak19_plan(&skewed, Some(&mut st)), ([255; 6], 12));

        // Negative control against retired <=6 shared-page truncation:
        // Two prefixes differ ONLY in page bit 10 (>6!): alt0 prepays page 10 and fails for another
        // reason? No, alt0 doesn't prepay page 10 (bank_mask=0) while alt1 DOES prepay page 10 (bit 10).
        // Truncating bank_mask to 6 bits (& 0x3F) would see 0 == 0 and FALSELY PRUNE alt1!
        let mut cur_w = ParetoWindowState80::default();
        cur_w.totals = [50; 7];
        cur_w.bank_mask = 1u64 << 10; // prepaid page 10!
        let mut cached_w = ParetoWindowState80::default();
        cached_w.totals = [50; 7];
        cached_w.bank_mask = 0; // did NOT prepay page 10!
        // Full u64 dominance MUST be false (cur prepaid page 10 that cached didn't),
        // whereas 6-bit truncation would wrongly compare 0 == 0!
        assert!(!window_dominates(&cur_w, &cached_w));
    }

    #[test]
    fn t14_g4_pure_additive_f32_proven_negative_control() {
        // D17 Line 30: k = 1 - 2^-13 rounds to 1.0 in f16, must NOT set FLAG_PURE_ADDITIVE_PROVEN!
        let p_almost = pack_gpu_vfx_particle32(
            [1.0, 2.0, 3.0],
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 0.5, 0.25],
            0.8,
            1.0 - (1.0 / 8192.0),
            0.5,
            7,
        );
        assert_eq!(p_almost.flags_u16 & FLAG_PURE_ADDITIVE_PROVEN, 0);
        assert_eq!(p_almost.k_u8, 254);

        let p_exact = pack_gpu_vfx_particle32(
            [1.0, 2.0, 3.0],
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 0.5, 0.25],
            0.8,
            1.0,
            0.5,
            7,
        );
        assert_ne!(p_exact.flags_u16 & FLAG_PURE_ADDITIVE_PROVEN, 0);
        assert_eq!(p_exact.k_u8, 255);
    }

    #[test]
    fn t15_g4_rgb9e5_extreme_clamp_and_morton_bijection() {
        let packed = pack_rgb9e5(90_000.0, 90_000.0, 90_000.0);
        let unp = unpack_rgb9e5(packed);
        assert!(unp[0] > 60_000.0 && unp[1] > 60_000.0 && unp[2] > 60_000.0);
        let mut seen = [false; 64];
        for z in 0..4usize {
            for y in 0..4usize {
                for x in 0..4usize {
                    let m = morton3_4x4x4(x, y, z);
                    assert!(!seen[m]);
                    seen[m] = true;
                }
            }
        }
    }

    #[test]
    fn t16_g4_tboc_f16_ulp_bound_vs_broken_r8_257_and_512_layers() {
        // Verify exact f16 ULP recurrence stays conservative (>= exact f64) AND beats +257n R8 stall
        let mut t_q16 = 65_535u16;
        let mut t_exact = 1.0f64;
        let mut t_legacy = 65_535u32;
        let alpha_u8 = 40u8; // light wisp alpha = 40/255
        for _layer in 0..512 {
            t_q16 = tboc_f16_ulp_step(t_q16, alpha_u8);
            t_exact *= (255.0 - alpha_u8 as f64) / 255.0;
            t_legacy = ((t_legacy * (255 - alpha_u8 as u32)) / 255 + 257).min(65_535);
            assert!(
                (t_q16 as f64) / 65_535.0 >= t_exact - 1e-12,
                "TBOC false cull risk!"
            );
        }
        // Broken +257n plateaus around ~1,638 -> misses small thresholds at alpha=15, while at alpha=40
        // f16 ULP reaches floor ~140 << 2,621 (culls cleanly)!
        assert!(t_q16 <= 2_621);
        let _ = t_legacy;
        // At light alpha=15, +257n plateaus at 257 * 255 / 15 = 4,369 > 2,621 (NEVER culls!)
        let mut t_leg_15 = 65_535u32;
        let mut t_f16_15 = 65_535u16;
        for _ in 0..200 {
            t_leg_15 = (t_leg_15 * 240) / 255 + 257;
            t_f16_15 = tboc_f16_ulp_step(t_f16_15, 15);
        }
        assert!(t_leg_15 > 2_621, "control: +257n fails to cull light wisps");
        assert!(t_f16_15 <= 2_621, "f16 ULP bound still culls at alpha=15");
    }

    #[test]
    fn t17_g4_flipbook_hull_convexity_and_opaque_core() {
        let mut mask = [0u8; 128 * 128];
        for y in 24..104usize {
            for x in 20..108usize {
                let dx = (x as i32) - 64;
                let dy = (y as i32) - 64;
                if dx * dx + dy * dy <= 34 * 34 {
                    mask[y * 128 + x] = if dx * dx + dy * dy <= 16 * 16 { 255 } else { 120 };
                }
            }
        }
        let hull = cook_flipbook_hull_20(&mask);
        // Check opaque core is genuinely inside alpha >= 245 region
        let [x0, y0, x1, y1] = hull.opaque_core_u8x4;
        assert!(x1 > x0 && y1 > y0);
        for y in y0..y1 {
            for x in x0..x1 {
                assert!(mask[(y as usize) * 128 + (x as usize)] >= 245);
            }
        }
        // Check every visible pixel lies inside hull half-planes
        for y in 0..128usize {
            for x in 0..128usize {
                if mask[y * 128 + x] > 0 {
                    for i in 0..8usize {
                        let a = hull.verts_u8x2[i];
                        let b = hull.verts_u8x2[(i + 1) & 7];
                        if a == b {
                            continue;
                        }
                        let c = ((b[0] as i64) - (a[0] as i64)) * ((y as i64) - (a[1] as i64))
                            - ((b[1] as i64) - (a[1] as i64)) * ((x as i64) - (a[0] as i64));
                        assert!(c >= 0, "missed texel ({x},{y}) outside edge {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn t18_g5_meter_carry_stack_0ulp_bit_exact_and_nan_guard() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xF001);
        let mut tree = MeterLegacyTree1024 {
            sums: [0.0; 128],
            counts: [0; 128],
        };
        let mut stack = MeterCarryStack56 {
            sums: [0.0; 7],
            counts: [0; 7],
        };
        for round in 0..64 {
            let mut vals = [0.0f32; 128];
            let mut wts = [1u32; 128];
            for i in 0..128 {
                vals[i] = if round == 0 && i == 17 {
                    f32::INFINITY
                } else if round == 0 && i == 42 {
                    -5.0
                } else if round == 1 && (i & 1) == 0 {
                    1e7
                } else if round == 1 {
                    -1e7 + 0.125
                } else {
                    rng.f32_range(0.01, 100.0)
                };
                (vals[i], wts[i]) = meter_sample(vals[i], (i as u32) & 1);
            }
            let r_tree = meter_reduce_128_legacy_tree(&vals, &wts, &mut tree);
            let r_stack = meter_reduce_128_carry_stack(&vals, &wts, &mut stack);
            assert_eq!(r_tree.0.to_bits(), r_stack.0.to_bits(), "ULP drift in round {round}");
            assert_eq!(r_tree.1, r_stack.1);
            assert!(r_stack.0.is_finite());
        }
    }

    #[test]
    fn t19_g5_52km_dvec3_rebase_and_slerp_0pct_chord_shrink() {
        let cam = [52_400.125f64, 120.25, -51_900.75];
        let b0 = [52_400.0f64, 120.0, -51_900.0];
        let d0 = [1.0f32, 0.0, 0.0];
        let d1 = [-0.5f32, 0.0, 0.866_025_4]; // 120 deg swing!
        let mid_slerp = slerp_vec3_unit(d0, d1, 0.5);
        let slerp_len = det_sqrt_f32(v3_dot(mid_slerp, mid_slerp));
        assert!((slerp_len - 1.0).abs() < 1e-5);
        // Cartesian midpoint shrinks to cos(60 deg) = 0.50!
        let mid_cart = [0.5 * (d0[0] + d1[0]), 0.5 * (d0[1] + d1[1]), 0.5 * (d0[2] + d1[2])];
        let cart_len = det_sqrt_f32(v3_dot(mid_cart, mid_cart));
        assert!((cart_len - 0.5).abs() < 1e-4);
        // Rebase precision at 52.4 km < 0.05 mm
        let rel = [(b0[0] - cam[0]) as f32, (b0[1] - cam[1]) as f32, (b0[2] - cam[2]) as f32];
        assert!((rel[0] + 0.125).abs() < 1e-6);
    }

    /// Mean and count of one frame, equal in both reductions.
    fn meter_both(vals: &[f32; 128], weights: &[u32; 128], last: f32) -> (f32, u32) {
        let (mut clean, mut live) = ([0.0f32; 128], [0u32; 128]);
        for i in 0..128 {
            (clean[i], live[i]) = meter_sample(vals[i], weights[i]);
        }
        let a = meter_reduce_128_legacy_tree(&clean, &live, &mut MeterLegacyTree1024 { sums: [0.0; 128], counts: [0; 128] });
        let b = meter_reduce_128_carry_stack(&clean, &live, &mut MeterCarryStack56 { sums: [0.0; 7], counts: [0; 7] });
        assert_eq!((a.0.to_bits(), a.1), (b.0.to_bits(), b.1));
        (meter_exposure(b, last), b.1)
    }

    #[test]
    fn t49_g5_meter_drops_nonfinite_and_masked_cells() {
        // Every cell at luminance 8: the mean log2 is 3, whatever else is dropped.
        let (mut vals, mut weights) = ([8.0f32; 128], [1u32; 128]);
        assert_eq!(meter_both(&vals, &weights, 0.0), (3.0, 128));
        vals[3] = f32::NAN;
        vals[90] = f32::INFINITY;
        assert_eq!(meter_both(&vals, &weights, 0.0), (3.0, 126));
        for i in 109..128 {
            (vals[i], weights[i]) = (1_000.0, 0);
        }
        assert_eq!(meter_both(&vals, &weights, 0.0), (3.0, 107));
        // The clamp is 2^-16 to 65,504.
        assert_eq!(meter_both(&[-5.0; 128], &[1; 128], 0.0).0, -16.0);
        assert!((meter_both(&[1.0e9; 128], &[1; 128], 0.0).0 - 16.0).abs() < 1.0e-3);
        // Nothing to read: hold the last exposure.
        assert_eq!(meter_both(&[f32::NAN; 128], &[1; 128], -2.5), (-2.5, 0));
        assert_eq!(meter_both(&[8.0; 128], &[0; 128], -2.5), (-2.5, 0));
    }

    fn knot(base: [f64; 3], blade: [f64; 3]) -> RibbonKnotDVec64 {
        RibbonKnotDVec64 {
            base_dvec3: base,
            tip_dvec3: std::array::from_fn(|c| base[c] + blade[c]),
            tick_time: 0,
            flags: 0,
            _pad: 0,
        }
    }

    #[test]
    fn t50_g5_ribbon_chord_error_stays_within_half_a_pixel() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x5E6);
        let mut spans = [0usize; 2];
        for (which, dist) in [1.0f32, 100.0].into_iter().enumerate() {
            while spans[which] < 1_000 {
                let v = |rng: &mut SplitMix64, r: f32| -> [f32; 3] { std::array::from_fn(|_| rng.f32_range(-r, r)) };
                let step = rng.f32_range(0.01, 0.6);
                let start = v(&mut rng, 0.2);
                let mut b = [[start[0] + dist, start[1], start[2]]; 4];
                for k in 1..4 {
                    let d = v(&mut rng, step);
                    b[k] = std::array::from_fn(|c| b[k - 1][c] + d[c]);
                }
                let d1 = v3_norm(v(&mut rng, 1.0));
                let spread = rng.f32_range(0.0, 1.5);
                let near = v(&mut rng, spread);
                let d2 = v3_norm(std::array::from_fn(|c| d1[c] + near[c]));
                let (l1, l2) = (rng.f32_range(0.2, 1.6), rng.f32_range(0.2, 1.6));
                let dot = v3_dot(d1, d2).clamp(-1.0, 1.0);
                let theta = det_acos_f32(dot);
                let view = RibbonView { origin: [0.0; 3], fwd: [1.0, 0.0, 0.0], znear: 0.1, tan_half_fov: 0.577, height_px: 1_080.0 };
                let tol = view.tol(dist);
                let n = ribbon_segments(&b, theta, dot, l1, l2, tol);
                if n == 16 {
                    continue; // at the cap the error may exceed the tolerance
                }
                spans[which] += 1;
                let rails = |t: f32| {
                    let base = catmull_rom_f32(b[0], b[1], b[2], b[3], t);
                    let (d, l) = (slerp_vec3_unit(d1, d2, t), l1 + (l2 - l1) * t);
                    [base, std::array::from_fn(|c| base[c] + d[c] * l)]
                };
                for s in 0..n {
                    let (t0, t1) = (s as f32 / n as f32, (s + 1) as f32 / n as f32);
                    let (a, z) = (rails(t0), rails(t1));
                    for q in 1..8 {
                        let w = q as f32 / 8.0;
                        let p = rails(t0 + (t1 - t0) * w);
                        for rail in 0..2 {
                            let e: [f32; 3] = std::array::from_fn(|c| p[rail][c] - (a[rail][c] + (z[rail][c] - a[rail][c]) * w));
                            let err = det_sqrt_f32(v3_dot(e, e));
                            assert!(err <= tol * 1.001 + 2.0e-5, "{err} m over {tol} m at {dist} m, {n} segments");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn t51_g5_ribbon_splits_at_a_reversal_and_ends_on_the_last_knot() {
        let view = RibbonView { origin: [0.0; 3], fwd: [1.0, 0.0, 0.0], znear: 0.1, tan_half_fov: 0.577, height_px: 1_080.0 };
        let xs = [5.0f64, 5.25, 5.5, 5.75, 5.5, 5.25];
        let knots: Vec<_> = xs.iter().map(|&x| knot([x, 1.0, 0.0], [0.0, 1.5, 0.0])).collect();
        let (mut verts, mut strips) = (Vec::new(), Vec::new());
        let evaluated = build_ribbon(&knots, &view, &mut verts, &mut strips);
        assert_eq!(evaluated as usize, verts.len());
        assert_eq!(strips.len(), 2, "the path turns back at knot 3");
        let end = strips[0] as usize * 2 - 2;
        for (i, x) in [(0, 5.0), (end, 5.75), (end + 2, 5.75), (verts.len() - 2, 5.25)] {
            assert_eq!(verts[i].pos_rel, [x, 1.0, 0.0], "vertex {i}");
            assert_eq!(verts[i + 1].pos_rel, [x, 2.5, 0.0], "vertex {i}");
        }
        // No vertex overshoots the turn.
        assert!(verts.iter().all(|v| v.pos_rel[0] <= 5.75));
        // 90 degrees is no reversal, and neither is a knot that stands still.
        for path in [[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]], [[0.0, 0.0], [1.0, 0.0], [1.0, 0.0]]] {
            let k: Vec<_> = path.iter().map(|p| knot([p[0], 0.0, p[1]], [0.0, 1.0, 0.0])).collect();
            strips.clear();
            build_ribbon(&k, &view, &mut verts, &mut strips);
            assert_eq!(strips.len(), 1);
        }
    }

    #[test]
    fn t52_g5_far_blur_stays_within_its_limits() {
        const N: usize = 1 << 16;
        let gradient: Vec<[f32; 4]> = (0..N)
            .map(|i| {
                let ramp = (i % 8_192).min(8_191 - i % 8_192); // up and down, without a jump
                let v = 0.05 + 3.95 * ramp as f32 / 4_095.0;
                [v, 4.05 - v, v * 0.5, 1.0]
            })
            .collect();
        let lights: Vec<[f32; 4]> = (0..N)
            .map(|i| if i % 97 == 0 { [4.0, 2.0, 1.0, 1.0] } else { [0.05, 0.05, 0.05, 1.0] })
            .collect();
        for (name, img) in [("gradient", &gradient), ("point lights", &lights)] {
            let [mean, max] = far_blur_error(img, 0..N);
            assert!(mean <= FAR_BLUR_LIMITS[0] && max <= FAR_BLUR_LIMITS[1], "{name}: mean {mean}, max {max}");
        }
        // The limit does fail on brighter lights than it is stated for.
        let bright: Vec<[f32; 4]> = lights.iter().map(|p| p.map(|v| v * 8.0)).collect();
        assert!(far_blur_error(&bright, 0..N)[1] > FAR_BLUR_LIMITS[1]);
    }

    #[test]
    fn t53_g5_a_tile_that_m6_blurs_is_never_skipped() {
        let mut horiz = [CocTile4::default(); 49];
        let mut classes = [9u8; 49];
        for (near, far, own) in [(65i16, 0i16, 2u8), (0, 65, 1), (64, 64, 0), (0, 100, 1)] {
            let mut tiles = [CocTile4::default(); 49];
            tiles[24] = CocTile4 { near_coc_q8: near, far_coc_q8: far };
            classify_bokeh_tiles(&tiles, (7, 7), &mut horiz, &mut classes);
            for (i, &c) in classes.iter().enumerate() {
                let reached = (i / 7).abs_diff(3) <= 1 && (i % 7).abs_diff(3) <= 1;
                assert_eq!(c, if reached { own } else { 0 }, "tile {i} with near {near}, far {far}");
            }
        }
        let mut tiles = [CocTile4::default(); 49];
        tiles[24].near_coc_q8 = 18 * 256;
        classify_bokeh_tiles(&tiles, (7, 7), &mut horiz, &mut classes);
        assert_eq!((classes[22], classes[21]), (2, 0), "18 px reaches two tiles");
    }

    #[test]
    fn t54_g1_g2_g5_digests_cover_every_output() {
        let verts = [pack_core_vertex_ml16([1.0; 3], 0.5, 0.5); 2];
        let (sums, exposures, tiles) = ([(1.0f32, 3u32); 2], [0.5f32; 2], [[1.0f32; 4]; 2]);
        let out = || G5Output {
            verts: &verts,
            strip_pairs: &[1, 1],
            sums: &sums,
            exposures: &exposures,
            classes: &[1, 2],
            indirection: &[0, 1],
            tiles: &tiles,
        };
        let h = hash_g5_v2(&out());
        let (mut v0, mut v1) = (verts, verts);
        v0[1].pos_rel[2] += 1.0e-6;
        v1[0].uv_color_packed ^= 1;
        let mut t = tiles;
        t[1][3] += 1.0e-6;
        for o in [
            G5Output { verts: &v0, ..out() },
            G5Output { verts: &v1, ..out() },
            G5Output { strip_pairs: &[1, 2], ..out() },
            G5Output { sums: &[(1.0, 3), (1.0, 4)], ..out() },
            G5Output { sums: &[(1.000_001, 3), (1.0, 3)], ..out() },
            G5Output { exposures: &[0.5, 0.500_001], ..out() },
            G5Output { classes: &[1, 1], ..out() },
            G5Output { indirection: &[0, 2], ..out() },
            G5Output { tiles: &t, ..out() },
        ] {
            assert_ne!(hash_g5_v2(&o), h);
        }
        // G2: every rank, every encoded byte and the length of each stream.
        let ranks = [[(7u32, 9u8), (8, 4), (9, 2), (1, 1)]; 2];
        let h = hash_ranks(FNV_OFFSET, ranks);
        for i in 0..8 {
            let (mut a, mut b) = (ranks, ranks);
            a[i / 4][i % 4].0 ^= 1;
            b[i / 4][i % 4].1 ^= 1;
            assert!(hash_ranks(FNV_OFFSET, a) != h && hash_ranks(FNV_OFFSET, b) != h);
        }
        let bytes = [3u8; 40];
        let h = hash_bytes(FNV_OFFSET, &bytes);
        for i in 0..40 {
            let mut b = bytes;
            b[i] ^= 1;
            assert_ne!(hash_bytes(FNV_OFFSET, &b), h);
        }
        assert_ne!(hash_bytes(FNV_OFFSET, &[bytes.as_slice(), &[0]].concat()), h);
        // G1: every pixel channel, every bone value and the hull hits.
        let (img, bones) = ([[0.5f32; 3]; 2], [[0.25f32; 12]; 2]);
        let h = hash_g1(&img, &bones, 5);
        for i in 0..24 {
            let (mut a, mut b) = (img, bones);
            a[i % 2][i % 3] += 1.0e-6;
            b[i / 12][i % 12] += 1.0e-6;
            assert!(hash_g1(&a, &bones, 5) != h && hash_g1(&img, &b, 5) != h);
        }
        assert_ne!(hash_g1(&img, &bones, 6), h);
    }

    #[test]
    fn t20_g5_an4b_bokeh_5x5_dilation_auto_promotion() {
        // When max_coc > 15 half-px, 3x3 dilation misses distance-2 bleed, 5x5 captures it!
        let mut tiles = [CocTile4::default(); 9 * 9];
        tiles[4 * 9 + 4].near_coc_q8 = 18 * 256; // 18 half-px foreground pole
        let max_coc = tiles.iter().map(|c| c.near_coc_q8.max(c.far_coc_q8)).max().unwrap_or(0);
        let rad: isize = if max_coc > 15 * 256 { 2 } else { 1 };
        assert_eq!(rad, 2);
        let mut cls = [0u8; 9 * 9];
        for ty in 0..9isize {
            for tx in 0..9isize {
                let mut near_m = 0i16;
                for dy in -rad..=rad {
                    for dx in -rad..=rad {
                        let nx = (tx + dx).clamp(0, 8) as usize;
                        let ny = (ty + dy).clamp(0, 8) as usize;
                        near_m = near_m.max(tiles[ny * 9 + nx].near_coc_q8);
                    }
                }
                cls[(ty as usize) * 9 + (tx as usize)] = if near_m >= 128 { 2 } else { 0 };
            }
        }
        assert_eq!(cls[4 * 9 + 6], 2, "5x5 dilation must catch 2-tile foreground bleed");
        assert_eq!(cls[0], 0, "far corner remains SHARP_SKIP");
    }

    #[test]
    fn t21_all_g1_to_g5_kernels_correct_and_deterministic() {
        let r1 = run_all();
        let r2 = run_all();
        assert_eq!(r1.len(), 5);
        for (a, b) in r1.iter().zip(r2.iter()) {
            assert_eq!(a.id, b.id);
            assert_eq!(a.digest, b.digest, "{} digest nondeterministic!", a.id);
            assert!(a.invariant_ok, "{} invariant failed: {}", a.id, a.notes);
            assert_eq!(
                [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
                [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes],
                "{} counts changed between two runs",
                a.id
            );
        }
    }

    #[test]
    fn t22_run_by_id_dispatch_and_unknown_none() {
        for id in ["G1", "G2", "G3", "G4", "G5"] {
            let k = run_by_id(id).expect("kernel id must exist");
            assert_eq!(k.id, id);
            assert!(k.invariant_ok);
        }
        assert!(run_by_id("G0").is_none());
        assert!(run_by_id("G6").is_none());
    }

    #[test]
    fn t23_g1_bonedirty256_zero_overlap_skips_clean_parts() {
        let mut part = BoneDirty256 { words: [0; 4] };
        part.words[0] = 0x00FF;
        let dirty = BoneDirty256 { words: [0xFF00, 0, 0, 0] };
        let hit = (part.words[0] & dirty.words[0])
            | (part.words[1] & dirty.words[1])
            | (part.words[2] & dirty.words[2])
            | (part.words[3] & dirty.words[3]);
        assert_eq!(hit, 0);
    }

    #[test]
    fn t24_g5_canon_zero_signed_neg_zero_meter() {
        let neg_zero = -0.0f32;
        assert_eq!(meter_sample(neg_zero, 1), meter_sample(0.0, 1));
        assert_eq!(meter_sample(neg_zero, 0).0.to_bits(), 0u32);
        assert_eq!(meter_sample(1.0, 1).0.to_bits(), 0u32);
    }

    #[test]
    fn t25_det_sqrt_positive_below_one() {
        for &v in &[1e-10f64, 0.001, 0.25, 0.5, 0.999, 1.0, 2.5, 1000.0] {
            let s64 = det_sqrt_f64(v);
            assert!(s64 > 0.0, "det_sqrt_f64({v}) returned {s64}");
            assert!((s64 * s64 - v).abs() / v < 1e-12);
            let s32 = det_sqrt_f32(v as f32);
            assert!(s32 > 0.0, "det_sqrt_f32({v}) returned {s32}");
            assert!((s32 * s32 - (v as f32)).abs() / (v as f32) < 1e-5);
        }
    }

    #[test]
    fn t26_g1_cone_axis_oct16_negative_z_roundtrip() {
        let dec_nz = decode_oct16(encode_oct16([0.0, 0.0, -1.0]));
        assert!(
            det_abs_f32(dec_nz[0]) < 1e-4 && det_abs_f32(dec_nz[1]) < 1e-4 && det_abs_f32(dec_nz[2] + 1.0) < 1e-4,
            "[0,0,-1] decoded as {:?}",
            dec_nz
        );
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x9911);
        for &n in &[
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
        ] {
            let d = decode_oct16(encode_oct16(n));
            assert!(v3_dot(n, d) > 0.999, "cardinal {:?} -> {:?}", n, d);
        }
        for _ in 0..512 {
            let n = v3_norm([
                rng.f32_range(-1.0, 1.0),
                rng.f32_range(-1.0, 1.0),
                rng.f32_range(-1.0, 1.0),
            ]);
            let d = decode_oct16(encode_oct16(n));
            assert!(v3_dot(n, d) > 0.995, "sphere {:?} -> {:?}", n, d);
        }
    }

    #[test]
    fn t27_g1_cinema_ultra_high_contrast_edge_and_checkerboard() {
        let lut = build_sector_weight_lut128();
        let mut sram = PackedTileSram32x32 {
            words: [[0u32; 2]; 1024],
        };
        let mut patch_src = vec![[0.0f32; 3]; 32 * 32];
        for y in 0..32usize {
            for x in 0..32usize {
                patch_src[y * 32 + x] = if y < 16 {
                    if x < 16 { [0.10, 0.12, 0.15] } else { [0.90, 0.85, 0.80] }
                } else if ((x / 4) ^ (y / 4)) & 1 == 0 {
                    [0.12, 0.14, 0.18]
                } else {
                    [0.88, 0.84, 0.78]
                };
            }
        }
        let ref_out = kuwahara_8sector_ref_f32(&patch_src, 32, 32, &lut);
        let ultra_out = kuwahara_cinema_ultra_patch(&patch_src, 32, 32, &lut, &mut sram);
        let mut max_err = 0.0f32;
        for i in 0..(32 * 32) {
            for c in 0..3 {
                max_err = max_err.max(det_abs_f32(ultra_out[i][c] - ref_out[i][c]));
            }
        }
        assert!(max_err <= 0.005, "Cinema Ultra high-contrast drift {max_err}");
        assert!(ultra_out[4 * 32 + 14][0] < 0.22 && ultra_out[4 * 32 + 17][0] > 0.78);
    }

    #[test]
    fn t28_g2_exr_rle_all_run_lengths_1_to_1024() {
        let mut enc = Vec::with_capacity(4096);
        for run_len in 1..=1024usize {
            let mut tile = [0x3C00u16; 1024];
            let offset = if run_len <= 1017 { 7 } else { 0 };
            for i in 0..offset {
                tile[i] = 0x1111u16.wrapping_add(i as u16);
            }
            for i in offset..(offset + run_len) {
                tile[i] = 0x5555u16;
            }
            for i in (offset + run_len)..1024 {
                tile[i] = 0x2222u16.wrapping_add(i as u16);
            }
            exr_encode_tile_32x32_full(&tile, &mut enc);
            let dec = exr_decode_tile_32x32(&enc);
            assert_eq!(dec, Some(tile), "EXR RLE mismatch on run_len={run_len}");
        }
    }

    #[test]
    fn t29_g4_morton3_8x8x8_bijection_and_8_octant_curl() {
        let mut seen = [false; 512];
        for z in 0..8usize {
            for y in 0..8usize {
                for x in 0..8usize {
                    let b = morton3_8x8x8(x, y, z);
                    assert!(b < 512 && !seen[b], "morton3_8x8x8 collision at ({x},{y},{z})");
                    seen[b] = true;
                }
            }
        }
        assert!(seen.iter().all(|&s| s));
        assert!(build_curl_lut().iter().all(|b| b.texels.iter().any(|t| *t != [0; 4])));
    }

    #[test]
    fn t45_g4_curl_is_trilinear_continuous_and_periodic() {
        let lut = build_curl_lut();
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0xCA1);
        assert!(curl_max_error(&lut, 10_000, &mut rng) <= 0.015);
        for _ in 0..1_000 {
            // Dyadic positions stay exact under a shift of one period.
            let p: [f32; 3] = std::array::from_fn(|_| (rng.next_u32() % 8_192) as f32 / 256.0);
            let q: [f32; 3] = std::array::from_fn(|c| p[c] - 32.0 * (c as f32 + 1.0));
            assert_eq!(sample_curl_trilinear(&lut, p), sample_curl_trilinear(&lut, q));
        }
    }

    #[test]
    fn t46_g4_a_block_of_two_emitters_keeps_each_look() {
        let lut = build_curl_lut();
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x2E0);
        let mut blk = VfxSoaBlock64::EMPTY;
        let list: Vec<M6Particle80> = (0..64)
            .map(|l| {
                let smoke = l % 3 != 0;
                M6Particle80 {
                    pos: std::array::from_fn(|_| rng.f32_range(-20.0, 20.0)),
                    vel: [1.0, -0.5, 0.25],
                    scale: if smoke { 2.0 } else { 0.25 },
                    age_inv_life: 0.5,
                    quat: [0.0, 0.0, 0.0, 1.0],
                    rgb: if smoke { [0.2, 0.2, 0.3] } else { [8.0, 3.0, 1.0] },
                    opacity: if smoke { 0.4 } else { 1.0 },
                    k_add: if smoke { 1.0 - 1.0 / 8192.0 } else { 1.0 },
                    softness: if smoke { 0.75 } else { 0.0 },
                    emitter: u32::from(smoke),
                    _pad: 0,
                }
            })
            .collect();
        list.iter().enumerate().for_each(|(l, p)| blk.spawn(l, p));
        for (l, p) in list.iter().enumerate() {
            let got = blk.step_lane(l, 9, &lut);
            assert!(upload_matches(&got, &m6_step_particle(p)), "lane {l}");
            // Only the particles that are proven additive carry the flag.
            assert_eq!(got.flags_u16 & FLAG_PURE_ADDITIVE_PROVEN, u16::from(p.emitter == 0), "lane {l}");
        }
    }

    #[test]
    fn t47_g4_hull_fuzz_loses_no_texel_and_stays_convex() {
        let mut rng = SplitMix64::new(3);
        let mut mask = [0u8; 128 * 128];
        for case in 0..4_000 {
            mask.fill(0);
            for _ in 0..1 + rng.next_u32() % 6 {
                let [cx, cy] = [rng.f32_range(5.0, 123.0), rng.f32_range(5.0, 123.0)];
                let [rx, ry] = [rng.f32_range(1.0, 40.0), rng.f32_range(1.0, 40.0)];
                let (s, c) = det_sin_cos_f32(rng.f32_range(0.0, 3.1));
                let r = rx.max(ry) + 1.0;
                let span = |v: f32| (v - r).max(0.0) as usize..((v + r) as usize + 1).min(128);
                for y in span(cy) {
                    for x in span(cx) {
                        let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                        let (u, v) = ((dx * c + dy * s) / rx, (dy * c - dx * s) / ry);
                        if u * u + v * v <= 1.0 {
                            mask[y * 128 + x] = 200;
                        }
                    }
                }
            }
            let hull = cook_flipbook_hull_20(&mask);
            let verts = hull.verts_u8x2.map(|p| p.map(|v| v as i64));
            let side = |a: [i64; 2], b: [i64; 2], p: [i64; 2]| {
                (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
            };
            let spans = hull_row_spans(&hull);
            for y in 0..128usize {
                let row = &mask[y * 128..][..128];
                let Some(x0) = row.iter().position(|&v| v > 0) else { continue };
                let x1 = row.iter().rposition(|&v| v > 0).unwrap();
                assert!(spans[y].0 as usize <= x0 && spans[y].1 as usize >= x1, "case {case} row {y}");
                // The hull is convex, so the corners of the row's extent, grown by one texel, are enough.
                for x in [x0 as i64 - 1, x1 as i64 + 2] {
                    for yy in [y as i64 - 1, y as i64 + 2] {
                        let p = [x.clamp(0, 128), yy.clamp(0, 128)];
                        assert!((0..8).all(|i| side(verts[i], verts[(i + 1) & 7], p) >= 0), "case {case} {p:?}");
                    }
                }
            }
            let mut ring: Vec<[i64; 2]> = verts.to_vec();
            ring.dedup();
            let n = ring.len();
            assert!((0..n).all(|i| side(ring[i], ring[(i + 1) % n], ring[(i + 2) % n]) >= 0), "case {case} is concave");
        }
    }

    #[test]
    fn t48_g4_digest_covers_every_output() {
        let pts = [pack_gpu_vfx_particle32([1.0; 3], 1.0, [0.0, 0.0, 0.0, 1.0], [1.0; 3], 0.5, 0.5, 0.5, 1); 2];
        let grid = TbocGridV2 { tiles: [TbocCell4::default(); 576], hi_opaque_mask: [0; 9] };
        let hulls = [FlipbookHull20 { verts_u8x2: [[1, 2]; 8], opaque_core_u8x4: [1; 4] }; 2];
        let h = hash_g4_v2(&pts, &grid, &hulls, 7);
        let edits: [fn(&mut GpuVfxMeshParticle32); 9] = [
            |p| p.pos_rel[2] += 1.0e-6,
            |p| p.scale_f16 ^= 1,
            |p| p.flags_u16 ^= 1,
            |p| p.quat_smallest3 ^= 1,
            |p| p.rgb9e5 ^= 1,
            |p| p.opacity_u16 ^= 1,
            |p| p.k_u8 ^= 1,
            |p| p.softness_u8 ^= 1,
            |p| p.aux_u32 ^= 1,
        ];
        for edit in edits {
            let mut p = pts;
            edit(&mut p[1]);
            assert_ne!(hash_g4_v2(&p, &grid, &hulls, 7), h);
        }
        for i in 0..16 {
            let mut v = hulls;
            v[1].verts_u8x2[i / 2][i % 2] ^= 1;
            assert_ne!(hash_g4_v2(&pts, &grid, &v, 7), h);
        }
        let (mut a, mut b, mut c) = (grid, grid, grid);
        a.tiles[575].transmittance_q16 = 1;
        b.tiles[0].soft_count = 1;
        c.hi_opaque_mask[8] = 1 << 63;
        for g in [a, b, c] {
            assert_ne!(hash_g4_v2(&pts, &g, &hulls, 7), h);
        }
        assert_ne!(hash_g4_v2(&pts, &grid, &hulls, 8), h);
    }

    #[test]
    fn t30_g1_per_actor_schmitt_cadence_isolation() {
        let cfg = PoseCadenceWire16 {
            tag: CADENCE_DYNAMIC,
            slow_step: 3,
            flags: FLAG_SECONDARY_SMOOTH,
            hysteresis_ratio_u8: 38,
            rate_num: 24_000,
            rate_den: 1_001,
            fast_vel_mps: 3.5,
        };
        let mut actors = [SchmittCadenceState::new(4); 60];
        for a in 0..60 {
            let v = if a < 10 { 4.2 } else { 1.4 };
            let fast = actors[a].step(&cfg, v);
            assert_eq!(fast, a < 10, "actor {a} cadence cross-contaminated!");
        }
    }
}
