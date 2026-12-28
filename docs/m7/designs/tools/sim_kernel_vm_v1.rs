#![forbid(unsafe_code)]
//! Sapphire M7 — `SapphireKernelIr v1` / `SimKernelVM` / `KernelAot` & L5 `StageJobs`
//! Standalone Safe-Rust Qualification, Determinism, ABI & Benchmark Suite (`K1`–`K6`).
//!
//! Zero external crates (`std` only, `#![forbid(unsafe_code)]`). Compiles offline with:
//!   rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/sim_kernel_vm_v1.rs
//!
//! Six gates (`SC7`–`SC11`, `S126`–`S128`, Exit `66`):
//!   K1  l4_seeker_boid_compute_v1       L4 4,096 + tail 4,051 SeekerState48; W=1..8, KernelAot and the scalar baseline agree
//!   K2  l4_hot_near_coop_rollback_v1    One table: 64 hot rows predicted 8 ticks (SZV-512 v2.1 records) + 4,032 confirmed_only;
//!                                       peers of depth 0 and 8 agree over 1,000 ticks under either session command cap
//!   K3  l5_stage_visual_parallel_v1     L5 8,192 + tail 8,147 StageParticle32, StageCmd32 + ST8 clamp, batches of 24 slabs, G8
//!   K4  verifier_and_ugc_dos_redteam_v1 O(N) bytecode verifier (77 controls) + clamp_canonical + 60-tick quarantine
//!   K5  cross_isa_fp_edge_matrix_v1     Canonical VMIN/VMAX, VCVT_SAT, zero-libm floor/ceil/trunc/round, minimax trig, Philox vectors
//!   K6  abi_and_scratch_memory_proofs_v1 Compile-time #[repr(C)] ABI proofs + 85.25 KiB ML radix + 35.0 KiB 4x RF + StructRef64 dom iso
//!
//! CLI flags:
//!   --text (default)   Human-readable scorecard table
//!   --json             Machine-readable JSON report
//!   --gate <K1..K6>    Run a single gate
//!   --check-abi        Verify all compile-time #[repr(C)] layout & scratch proofs

use std::hint::black_box;
use std::mem::{align_of, size_of};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

// ============================================================================
// 1. Canonical ABI Constants & Compile-Time #[repr(C)] Proofs (Gate K6)
// ============================================================================

pub const CHUNK_LANES: usize = 64;
pub const NUM_FREGS: usize = 32;
pub const NUM_MREGS: usize = 8;
pub const MAX_LOOP_DEPTH: usize = 4;
pub const MAX_LOOP_ITERS: u8 = 64;
pub const MAX_OPS_PER_KERNEL: usize = 2048;
pub const MAX_PROBE_OPS_PER_CHUNK: u8 = 64;
pub const MAX_UNIFORMS: u8 = 32;
pub const MAX_REDUCE_SLOTS: u8 = 8; // format limit; v1 has 3 i64 slots (dst 0..=2) and one f32 tree sum (dst 0), declared as the fourth

pub const L4_NUM_CHUNKS: usize = 64;
pub const L4_NUM_ENTITIES: usize = L4_NUM_CHUNKS * CHUNK_LANES; // 4,096
pub const L4_TAIL_ENTITIES: usize = 4051; // 63 full chunks + 19 active lanes in chunk 63
pub const L4_MAX_CMDS_PER_CHUNK_DA: usize = 128;
pub const L4_MAX_CMDS_PER_CHUNK_MC: usize = 64;
pub const L4_MAX_TOTAL_CMDS_DA: usize = L4_NUM_CHUNKS * L4_MAX_CMDS_PER_CHUNK_DA; // 8,192

pub const L5_NUM_CHUNKS: usize = 128;
pub const L5_NUM_CHUNKS_MC: usize = 64; // 4,096 particles, 128 KiB StageSoaArena
pub const L5_BATCH_CHUNKS_MC: usize = 24; // slabs drained in chunk order between batches
pub const L5_NUM_PARTICLES: usize = L5_NUM_CHUNKS * CHUNK_LANES; // 8,192
pub const L5_TAIL_PARTICLES: usize = 8147; // 127 full chunks + 19 active lanes in chunk 127
pub const L5_MAX_CMDS_PER_CHUNK: usize = 64;

/// Capabilities word of a `.smod v2` manifest (D32): bit 0 `has_wasm`, bit 1 `has_rule_ir`, bit 2 `has_sim_kernel`.
/// A community kernel ships only there, with bit 2 set. App Store and Google Play builds refuse bit 2 in the
/// loader, before any kernel reaches the verifier.
pub const SMOD_CAP_HAS_SIM_KERNEL: u64 = 1 << 2;
pub const SMOD_CAPS_KNOWN: u64 = 0b111;
/// `has_sim_kernel` in `UgcHeader256`. It is assigned and refused on every channel, because `.sapphireugc v2`
/// holds data only. It admits no kernel.
pub const UGC_HEADER_HAS_SIM_KERNEL: u64 = 1 << 61;
/// Desktop mask of `UgcHeader256`. The store mask adds bit 61.
pub const SAP_MOD06_FORBIDDEN_MASK: u64 = 0xC008_0500_0007_0000u64;

pub const COMPUTE_FUEL_MC: u32 = 24_000;
pub const COMPUTE_FUEL_DA: u32 = 64_000;
pub const UGC_FUEL_MC: u32 = 4_096;
pub const UGC_FUEL_DA: u32 = 12_288;
pub const STAGE_FUEL_MC: u32 = 16_384;
pub const STAGE_FUEL_DA: u32 = 98_304;
pub const QUARANTINE_TICKS: u64 = 60;

// SkernelHeader64 flags
pub const SKRN_FLAG_HAS_AOT_SYM: u16 = 1 << 0;
pub const SKRN_FLAG_CONFIRMED_ONLY: u16 = 1 << 1;
pub const SKRN_FLAG_USES_SPATIAL: u16 = 1 << 2;
pub const SKRN_FLAG_USES_RNG: u16 = 1 << 3;
pub const SKRN_FLAG_IS_STAGE_L5: u16 = 1 << 4;
pub const SKRN_FLAG_DOUBLE_BUFFERED_RW: u16 = 1 << 5;
pub const SKRN_FLAG_OVERFLOW_FAIL_DET: u16 = 1 << 6;

// L4 SimCmd32 Phase 4a allowlist (strictly < 0x8000; >= 0x8000 reserved/SO6 banned!)
pub const SIM_CMD_AOE_DAMAGE: u16 = 0x0001;
pub const SIM_CMD_SEEKER_LOCK: u16 = 0x0002;
pub const SIM_CMD_PHASE4A_MAX: u16 = 0x00FF;
pub const SIM_CMD_SO6_FORBIDDEN: u16 = 0x8001;

// L5 StageCmd32 closed 8-op allowlist (+0 WebGPU PSOs, 0 L4 &mut Simulation)
pub const STG_MESH_INSTANCE: u16 = 0x0001;
pub const STG_MESH_VIS_LOD: u16 = 0x0002;
pub const STG_VFX_SPAWN_PARTICLE: u16 = 0x0003;
pub const STG_VFX_PARAM_SET: u16 = 0x0004;
pub const STG_DECAL_SPAWN: u16 = 0x0005;
pub const STG_LIGHT_UPDATE: u16 = 0x0006;
pub const STG_MAT_PARAM: u16 = 0x0007;
pub const STG_DEBUG_PRIM: u16 = 0x0008;
pub const STG_MAT_PARAM_ID_MAX: u32 = 27;
pub const STG_MAT_PARAM_ID_SHIFT: u32 = 8; // StageCmd32.flags bits 8..=12
pub const STG_FLAG_ST8_CHECKED: u16 = 1 << 0;

/// The built-in schemas: one table struct per layer and the world table `ws/citizens_hot`. The verifier
/// refuses any other hash.
pub const SCHEMA_L4_SEEKER: u64 = 0x5A99_0002_0000_0001;
pub const SCHEMA_L5_PARTICLE: u64 = 0x5A99_0005_0000_0002;
pub const SCHEMA_WORLD_CITIZENS_HOT: u64 = 0x5A99_0002_0000_0003;

/// Lane masks of a schema: bit `n` is lane (or world column) `n`.
struct SchemaLanes {
    load_f32: u64,
    load_u32: u64,
    read_only: bool,
}

/// `None` for an unknown hash and for a schema of the other layer. Every world table belongs to L4.
fn schema_lanes(hash: u64, is_l5: bool) -> Option<SchemaLanes> {
    match (hash, is_l5) {
        (SCHEMA_L4_SEEKER, false) => Some(SchemaLanes { load_f32: 0x7FF, load_u32: 1 << 11, read_only: false }),
        (SCHEMA_L5_PARTICLE, true) => Some(SchemaLanes { load_f32: 0x7F, load_u32: 1 << 7, read_only: false }),
        // hunger_q8 u8, energy_q8 u8, mood_q15 i16, wealth_q16 i32, district_id u16, entity_id u32
        (SCHEMA_WORLD_CITIZENS_HOT, false) => Some(SchemaLanes { load_f32: 0, load_u32: 0x3F, read_only: true }),
        _ => None,
    }
}

fn has_lane(lanes: u64, col: u8) -> bool {
    lanes.checked_shr(u32::from(col)).unwrap_or(0) & 1 != 0
}

/// Philox key domain of kernel jobs. The host XORs it into the world seed with the job ID in the high
/// half, so no kernel job shares a key with scripts (domain 0), native simulation or another job.
pub const KERNEL_PHILOX_DOMAIN: u64 = 0x4B45_524E_564D_5F31;

pub const fn kernel_job_stream(job_id: u32) -> u64 {
    KERNEL_PHILOX_DOMAIN ^ ((job_id as u64) << 32)
}

/// Exact 64-byte `SKRN` container header (D35 section 5.8).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkernelHeader64 {
    pub magic: [u8; 4],
    pub version: u16,
    pub flags: u16,
    pub kernel_id_hash: u64,
    pub schema_bundle_hash: u64,
    pub required_grants_mask: u32,
    pub static_worst_fuel_per_chunk: u32,
    pub chunk_fuel_cap: u32,
    pub aot_fn_id: u32,
    pub code_blake3_prefix: u64,
    pub op_count: u16,
    pub bb_count: u16,
    pub max_cmds_per_chunk_mc: u16,
    pub max_cmds_per_chunk_da: u16,
    pub table_slot_count: u8,
    pub uniform_count: u8,
    pub reduce_slot_count: u8,
    pub max_loop_depth: u8,
    pub max_probe_ops_per_chunk: u8,
    pub max_vregs_used: u8,
    pub max_mregs_used: u8,
    pub reserved_zero: u8,
}

/// Exact 16-byte structured loop frame (`align(8)` — P0-5 fix).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoopFrame16 {
    pub start_pc: u16,
    pub end_pc: u16,
    pub remaining: u16,
    pub frame_id: u16,
    pub saved_active: u64,
}

/// Exact 8,960-byte (`8.750 KiB`, `70 x 128 B` cache lines) L1D-resident register file.
#[repr(C, align(64))]
#[derive(Clone)]
pub struct VmRegisterFile {
    pub vregs: [[u32; CHUNK_LANES]; NUM_FREGS],
    pub m_bits: [u64; NUM_MREGS],
    pub m_bytes: [[u8; CHUNK_LANES]; NUM_MREGS],
    pub loop_stack: [LoopFrame16; MAX_LOOP_DEPTH],
    pub uniforms: [u32; 32],
}

impl Default for VmRegisterFile {
    fn default() -> Self {
        Self {
            vregs: [[0u32; CHUNK_LANES]; NUM_FREGS],
            m_bits: [0u64; NUM_MREGS],
            m_bytes: [[0u8; CHUNK_LANES]; NUM_MREGS],
            loop_stack: [LoopFrame16::default(); MAX_LOOP_DEPTH],
            uniforms: [0u32; 32],
        }
    }
}

/// Exact 8-byte fixed-width `SapphireKernelIr v1` instruction.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelOp8 {
    pub op: u8,
    pub dst: u8,
    pub a: u8,
    pub b: u8,
    pub imm32: u32,
}

impl KernelOp8 {
    #[inline(always)]
    pub const fn new(op: u8, dst: u8, a: u8, b: u8, imm32: u32) -> Self {
        Self { op, dst, a, b, imm32 }
    }
}

/// Exact 32-byte L4 simulation command wire struct (`align(16)`).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SimCmd32 {
    pub target_id: u32,
    pub src_chunk: u16,
    pub lane_seq: u16,
    pub kind: u16,
    pub flags: u16,
    pub val0: f32,
    pub val1: f32,
    pub px: f32,
    pub py: f32,
    pub pz: f32,
}

/// Exact 32-byte L5 presentation command wire struct (`align(16)`).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StageCmd32 {
    pub op: u16,
    pub flags: u16,
    pub target_id: u32,
    pub sort_key: u32,
    pub px: f32,
    pub py: f32,
    pub pz: f32,
    pub aux0: u32,
    pub aux1: u32,
}

/// Exact 8-byte `LUTAG 9` cursor separating L4 (`dom=0`) vs L5 (`dom=1`) tables.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StructRef64(pub u64);

impl StructRef64 {
    #[inline(always)]
    pub const fn pack(dom_l5: bool, table_id: u16, schema_id: u16, gen: u16, row_idx: u32) -> Self {
        let d = if dom_l5 { 1u64 } else { 0u64 };
        let bits = (d << 63)
            | (((table_id as u64) & 0x7FFF) << 48)
            | (((schema_id as u64) & 0x0FFF) << 36)
            | (((gen as u64) & 0x0FFF) << 24)
            | ((row_idx as u64) & 0x00FF_FFFF);
        Self(bits)
    }

    #[inline(always)]
    pub const fn is_stage_l5(self) -> bool {
        (self.0 >> 63) != 0
    }

    #[inline(always)]
    pub const fn table_id(self) -> u16 {
        ((self.0 >> 48) & 0x7FFF) as u16
    }

    #[inline(always)]
    pub const fn row_idx(self) -> u32 {
        (self.0 & 0x00FF_FFFF) as u32
    }
}

/// Exact 8-byte zero-scratch-copy radix sort key (`[target_key:48 | chunk:6 | local:10]`).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SortKey64(pub u64);

impl SortKey64 {
    #[inline(always)]
    pub const fn pack(key32: u32, chunk: u16, local: u16) -> Self {
        Self(((key32 as u64) << 16) | (((chunk as u64) & 0x3F) << 10) | ((local as u64) & 0x3FF))
    }

    #[inline(always)]
    pub const fn key32(self) -> u32 {
        (self.0 >> 16) as u32
    }

    #[inline(always)]
    pub const fn chunk(self) -> usize {
        ((self.0 >> 10) & 0x3F) as usize
    }

    #[inline(always)]
    pub const fn local(self) -> usize {
        (self.0 & 0x3FF) as usize
    }
}

/// Exact 48-byte L4 seeker entity value struct (`11 x f32 + 1 x u32`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeekerState48 {
    pub pos_x: f32,
    pub pos_y: f32,
    pub pos_z: f32,
    pub vel_x: f32,
    pub vel_y: f32,
    pub vel_z: f32,
    pub hp: f32,
    pub armor: f32,
    pub penetration: f32,
    pub speed_limit: f32,
    pub threat_acc: f32,
    pub entity_id: u32,
}

/// Exact 32-byte L5 visual flock/VFX particle value struct (`7 x f32 + 1 x u32`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StageParticle32 {
    pub pos_x: f32,
    pub pos_y: f32,
    pub pos_z: f32,
    pub vel_x: f32,
    pub vel_y: f32,
    pub vel_z: f32,
    pub phase: f32,
    pub particle_id: u32,
}

// Compile-time ABI layout proofs (checked by test_m7_sim_kernel_vm.py!)
const _: () = assert!(size_of::<SkernelHeader64>() == 64);
const _: () = assert!(align_of::<SkernelHeader64>() == 8);
const _: () = assert!(size_of::<LoopFrame16>() == 16);
const _: () = assert!(align_of::<LoopFrame16>() == 8);
const _: () = assert!(size_of::<VmRegisterFile>() == 8960);
const _: () = assert!(align_of::<VmRegisterFile>() == 64);
const _: () = assert!(size_of::<KernelOp8>() == 8);
const _: () = assert!(align_of::<KernelOp8>() == 4);
const _: () = assert!(size_of::<SimCmd32>() == 32);
const _: () = assert!(align_of::<SimCmd32>() == 16);
const _: () = assert!(size_of::<StageCmd32>() == 32);
const _: () = assert!(align_of::<StageCmd32>() == 16);
const _: () = assert!(size_of::<StructRef64>() == 8);
const _: () = assert!(align_of::<StructRef64>() == 8);
const _: () = assert!(size_of::<SortKey64>() == 8);
const _: () = assert!(align_of::<SortKey64>() == 8);
const _: () = assert!(size_of::<SeekerState48>() == 48);
const _: () = assert!(size_of::<StageParticle32>() == 32);

// Compile-time ML SimScratch packing proofs (P0-3 & P0-5):
const ML_4_LANE_RF_BYTES: usize = 4 * size_of::<VmRegisterFile>(); // 35,840 B (35.0 KiB)
const ML_DISPATCH_LEASE_BYTES: usize = 3 * 16 * 1024; // 49,152 B (48.0 KiB = 3p)
const ML_RADIX_SLAB_BYTES: usize = 16 * (64 * size_of::<SimCmd32>() + 128); // 34,816 B (34.0 KiB)
const ML_RADIX_MERGED_BYTES: usize = 1024 * size_of::<SimCmd32>(); // 32,768 B (32.0 KiB)
const ML_RADIX_KEYS_BYTES: usize = 2 * 1024 * size_of::<SortKey64>(); // 16,384 B (16.0 KiB)
const ML_RADIX_META_BYTES: usize = 3328; // 3.25 KiB (hist + partials + status)
const ML_RADIX_TOTAL_BYTES: usize =
    ML_RADIX_SLAB_BYTES + ML_RADIX_MERGED_BYTES + ML_RADIX_KEYS_BYTES + ML_RADIX_META_BYTES; // 87,296 B (85.25 KiB)
const ML_RECEIPT_LEASE_BYTES: usize = 8 * 16 * 1024; // 131,072 B (128.0 KiB = 8p)
// MobileCompact jobs of 17..=64 chunks: 16 slabs reused per batch, one accumulator, one key array,
// 64 chunk reductions. The 8p lease is shared with the single-batch layout above, never added to it.
const MC_BATCH_CHUNKS: usize = 16;
const MC_JOB_CMDS: usize = 2_048;
const MC_MULTI_BYTES: usize = ML_RADIX_SLAB_BYTES
    + MC_JOB_CMDS * (size_of::<SimCmd32>() + size_of::<u64>())
    + L4_NUM_CHUNKS * size_of::<ChunkReduction>();
const _: () = assert!(MC_MULTI_BYTES <= ML_RECEIPT_LEASE_BYTES && MC_JOB_CMDS <= 1 << 16);

const _: () = assert!(ML_4_LANE_RF_BYTES == 35_840);
const _: () = assert!(ML_4_LANE_RF_BYTES <= ML_DISPATCH_LEASE_BYTES);
const _: () = assert!(ML_RADIX_TOTAL_BYTES == 87_296);
const _: () = assert!(ML_RADIX_TOTAL_BYTES <= ML_RECEIPT_LEASE_BYTES);
// StageSoaArena: 32 B per particle. StageJobScratch: one slab per chunk of a batch plus 4 register files.
const _: () = assert!(size_of::<StageParticle32>() == 32 && size_of::<StageCmdSlab>() == 2_176);
const _: () = assert!(L5_NUM_CHUNKS_MC * CHUNK_LANES * 32 == 128 * 1024);
const _: () = assert!(L5_NUM_PARTICLES * 32 <= 1024 * 1024);
const _: () = assert!(L5_BATCH_CHUNKS_MC * size_of::<StageCmdSlab>() + ML_4_LANE_RF_BYTES == 88_064);
const _: () = assert!(L5_BATCH_CHUNKS_MC * size_of::<StageCmdSlab>() + ML_4_LANE_RF_BYTES <= 96 * 1024);
const _: () = assert!(L5_NUM_CHUNKS * size_of::<StageCmdSlab>() + ML_4_LANE_RF_BYTES == 314_368);
const _: () = assert!(L5_NUM_CHUNKS * size_of::<StageCmdSlab>() + ML_4_LANE_RF_BYTES <= 384 * 1024);

// ============================================================================
// 2. Cross-ISA G2 Deterministic Zero-FMA & Zero-libm Math + Philox4x32-10 (K5)
// ============================================================================

const QNAN_F32_BITS: u32 = 0x7FC0_0000;
const DEADBAND_2M52_F32_BITS: u32 = 0x2580_0000; // exact normal f32: 2^-52

#[inline(always)]
pub fn canon_f32(v: f32) -> f32 {
    if v.is_nan() {
        f32::from_bits(QNAN_F32_BITS)
    } else if v == 0.0f32 {
        0.0f32
    } else {
        v
    }
}

#[inline(always)]
pub fn canon_f32_bits(v: f32) -> u32 {
    canon_f32(v).to_bits()
}

/// Canonical compare-select min (`NaN -> +qNaN`, `±0.0 -> +0.0`, identical ARM64<->x86-64).
#[inline(always)]
pub fn det_min_f32(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::from_bits(QNAN_F32_BITS)
    } else if a < b {
        canon_f32(a)
    } else {
        canon_f32(b)
    }
}

/// Canonical compare-select max (`NaN -> +qNaN`, `±0.0 -> +0.0`, identical ARM64<->x86-64).
#[inline(always)]
pub fn det_max_f32(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::from_bits(QNAN_F32_BITS)
    } else if a > b {
        canon_f32(a)
    } else {
        canon_f32(b)
    }
}

/// Pure bit-exact IEEE-754 `trunc(f32)` with ZERO `libm` calls on any target.
#[inline(always)]
pub fn det_trunc_f32(x: f32) -> f32 {
    let bits = x.to_bits();
    let exp_raw = ((bits >> 23) & 0xFF) as i32;
    if exp_raw == 0xFF {
        return canon_f32(x); // Inf or NaN
    }
    let exp = exp_raw - 127;
    if exp < 0 {
        return 0.0f32; // |x| < 1.0 -> canonical +0.0
    }
    if exp >= 23 {
        return canon_f32(x); // already an exact integer
    }
    let frac_mask = (1u32 << (23 - exp)) - 1;
    canon_f32(f32::from_bits(bits & !frac_mask))
}

/// Pure bit-exact IEEE-754 `floor(f32)` with ZERO `libm` calls on any target.
#[inline(always)]
pub fn det_floor_f32(x: f32) -> f32 {
    if x.is_nan() {
        return f32::from_bits(QNAN_F32_BITS);
    }
    let t = det_trunc_f32(x);
    if x < t {
        canon_f32(t - 1.0f32)
    } else {
        t
    }
}

/// Pure bit-exact IEEE-754 `ceil(f32)` with ZERO `libm` calls on any target.
#[inline(always)]
pub fn det_ceil_f32(x: f32) -> f32 {
    if x.is_nan() {
        return f32::from_bits(QNAN_F32_BITS);
    }
    let t = det_trunc_f32(x);
    if x > t {
        canon_f32(t + 1.0f32)
    } else {
        t
    }
}

/// Pure bit-exact IEEE-754 `round_ties_even(f32)` with ZERO `libm` calls on any target.
#[inline(always)]
pub fn det_round_ties_even_f32(x: f32) -> f32 {
    let bits = x.to_bits();
    let abs_bits = bits & 0x7FFF_FFFF;
    if abs_bits >= 0x4B00_0000 {
        // |x| >= 2^23 or Inf/NaN
        return canon_f32(x);
    }
    let sign = bits & 0x8000_0000;
    let magic = f32::from_bits(sign | 0x4B00_0000); // ±2^23
    // Strict IEEE round-to-nearest-even via (x + magic) - magic (zero libm, zero FMA!)
    let rounded = (x + magic) - magic;
    canon_f32(rounded)
}

/// Canonical `2^-52` deadband flush (`|x| < 2^-52 -> +0.0`).
#[inline(always)]
pub fn det_deadband_2m52_f32(x: f32) -> f32 {
    if x.is_nan() {
        f32::from_bits(QNAN_F32_BITS)
    } else if (x.to_bits() & 0x7FFF_FFFF) < DEADBAND_2M52_F32_BITS {
        0.0f32
    } else {
        canon_f32(x)
    }
}

/// Cross-ISA saturating `f32 -> i32` conversion (`NaN -> 0`, clamps to `[i32::MIN, i32::MAX]`).
#[inline(always)]
pub fn det_cvt_f32_i32_sat(x: f32) -> i32 {
    if x.is_nan() {
        0
    } else if x <= -2_147_483_648.0f32 {
        i32::MIN
    } else if x >= 2_147_483_648.0f32 {
        i32::MAX
    } else {
        det_trunc_f32(x) as i32
    }
}

/// Largest |x| the f32 reduction handles at full accuracy, and largest |x| with a defined sine.
pub const TRIG_F32_REDUCTION_MAX: f32 = 128.0;
pub const TRIG_DOMAIN_MAX: f32 = 268_435_456.0; // 2^28

/// Pure-Rust zero-FMA Cody-Waite + minimax `(sin, cos)` in `f32` (zero `libm`!).
#[inline(always)]
pub fn det_sin_cos_f32(x: f32) -> (f32, f32) {
    let ax = if x < 0.0 { -x } else { x };
    let (q, r) = if ax <= TRIG_F32_REDUCTION_MAX {
        // Cody-Waite reduction modulo pi/2 using exact non-FMA split constants
        const FRAC_2_PI: f32 = 0.636_619_75f32;
        const PIO2_HI: f32 = 1.570_785_5f32; // exact upper bits of pi/2
        const PIO2_LO: f32 = 1.080_433_4e-5f32; // residual
        let qf = det_round_ties_even_f32(x * FRAC_2_PI);
        (det_cvt_f32_i32_sat(qf), (x - qf * PIO2_HI) - qf * PIO2_LO)
    } else if ax <= TRIG_DOMAIN_MAX {
        // Same reduction in f64 (non-FMA): 25-bit high part times a 28-bit quotient is exact
        const FRAC_2_PI: f64 = 6.366_197_723_675_813_82e-1;
        const PIO2_HI: f64 = 1.570_796_310_901_641_845_70;
        const PIO2_LO: f64 = 1.589_325_477_352_819_669_16e-8;
        const ROUND: f64 = 6_755_399_441_055_744.0; // 1.5 * 2^52
        let xd = f64::from(x);
        let qd = (xd * FRAC_2_PI + ROUND) - ROUND;
        (qd as i32, ((xd - qd * PIO2_HI) - qd * PIO2_LO) as f32)
    } else {
        let nan = f32::from_bits(QNAN_F32_BITS); // NaN, infinity or |x| > 2^28
        return (nan, nan);
    };
    let r2 = r * r;

    // Minimax sin(r) on [-pi/4, pi/4]: r * (1 + r2 * (-1/6 + r2 * (1/120 + r2 * (-1/5040))))
    let sp = -1.983_953_4e-4f32 * r2 + 8.333_331_5e-3f32;
    let sp = sp * r2 - 1.666_666_7e-1f32;
    let s = r + r * (r2 * sp);

    // Minimax cos(r) on [-pi/4, pi/4]: 1 + r2 * (-1/2 + r2 * (1/24 + r2 * (-1/720 + r2 * 1/40320)))
    let cp = 2.443_315_7e-5f32 * r2 - 1.388_731_6e-3f32;
    let cp = cp * r2 + 4.166_664_6e-2f32;
    let cp = cp * r2 - 0.5f32;
    let c = 1.0f32 + r2 * cp;

    match q & 3 {
        0 => (canon_f32(s), canon_f32(c)),
        1 => (canon_f32(c), canon_f32(-s)),
        2 => (canon_f32(-s), canon_f32(-c)),
        _ => (canon_f32(-c), canon_f32(s)),
    }
}

#[inline(always)]
pub fn det_sin_f32(x: f32) -> f32 {
    det_sin_cos_f32(x).0
}

#[inline(always)]
pub fn det_cos_f32(x: f32) -> f32 {
    det_sin_cos_f32(x).1
}

/// Pure-Rust zero-FMA octant-reduced minimax `atan2(y, x)` in `f32` (zero `libm`!).
#[inline(always)]
pub fn det_atan2_f32(y: f32, x: f32) -> f32 {
    if y.is_nan() || x.is_nan() {
        return f32::from_bits(QNAN_F32_BITS);
    }
    if x == 0.0f32 && y == 0.0f32 {
        return 0.0f32;
    }
    const PI: f32 = 3.141_592_7f32;
    const FRAC_PI_2: f32 = 1.570_796_4f32;

    let ax = if x < 0.0f32 { -x } else { x };
    let ay = if y < 0.0f32 { -y } else { y };
    let swap = ay > ax;
    let t = if swap { ax / ay } else { ay / ax };
    let t2 = t * t;

    // Minimax approximation for atan(t) on [0, 1] (max err < 2e-6, zero FMA)
    let mut p = 0.002_866_225_7f32;
    p = p * t2 - 0.016_165_737f32;
    p = p * t2 + 0.042_909_614f32;
    p = p * t2 - 0.075_289_64f32;
    p = p * t2 + 0.106_562_64f32;
    p = p * t2 - 0.142_088_99f32;
    p = p * t2 + 0.199_935_5f32;
    p = p * t2 - 0.333_331_47f32;
    let mut r = t + t * (t2 * p);

    if swap {
        r = FRAC_PI_2 - r;
    }
    if x < 0.0f32 {
        r = PI - r;
    }
    if y < 0.0f32 {
        r = -r;
    }
    canon_f32(r)
}

/// Official Salmon et al. (2011) `Philox4x32-10` counter-based PRNG (matched to D35 KATs).
#[inline(always)]
pub fn philox4x32_10(mut ctr: [u32; 4], mut key: [u32; 2]) -> [u32; 4] {
    const MUL0: u64 = 0xD251_1F53;
    const MUL1: u64 = 0xCD9E_8D57;
    const WEYL0: u32 = 0x9E37_79B9;
    const WEYL1: u32 = 0xBB67_AE85;

    for _ in 0..10 {
        let p0 = (ctr[0] as u64).wrapping_mul(MUL0);
        let p1 = (ctr[2] as u64).wrapping_mul(MUL1);
        let hi0 = (p0 >> 32) as u32;
        let lo0 = p0 as u32;
        let hi1 = (p1 >> 32) as u32;
        let lo1 = p1 as u32;

        ctr = [hi1 ^ ctr[1] ^ key[0], lo1, hi0 ^ ctr[3] ^ key[1], lo0];
        key[0] = key[0].wrapping_add(WEYL0);
        key[1] = key[1].wrapping_add(WEYL1);
    }
    ctr
}

/// Convert `Philox4x32-10` lane output `u32` into uniform `[0.0, 1.0)` `f32`.
#[inline(always)]
pub fn philox_unit_f32(ctr: [u32; 4], key: [u32; 2]) -> f32 {
    let r = philox4x32_10(ctr, key)[0];
    ((r >> 8) as f32) * (1.0f32 / 16_777_216.0f32)
}

// ============================================================================
// 3. `SapphireKernelIr v1` Opcodes & Single-Pass O(N) Verifier (Gate K4)
// ============================================================================

pub const OP_HALT: u8 = 0x00;
pub const OP_VFUEL_BLOCK: u8 = 0x01;
pub const OP_VLOAD_F32: u8 = 0x02;
pub const OP_VSTORE_F32: u8 = 0x03;
pub const OP_VLOAD_U32: u8 = 0x04;
pub const OP_VSPLAT_UNIFORM: u8 = 0x05;
pub const OP_VSPLAT_IMM: u8 = 0x06;
pub const OP_VADD_F32: u8 = 0x10;
pub const OP_VSUB_F32: u8 = 0x11;
pub const OP_VMUL_F32: u8 = 0x12;
pub const OP_VDIV_F32: u8 = 0x13;
pub const OP_VMIN_F32: u8 = 0x14;
pub const OP_VMAX_F32: u8 = 0x15;
pub const OP_VSQRT_F32: u8 = 0x16;
pub const OP_VRCP_SQRT_F32: u8 = 0x17;
pub const OP_VADD_U: u8 = 0x18;
pub const OP_VSUB_U: u8 = 0x19;
pub const OP_VRSUB_U: u8 = 0x1A;
pub const OP_VMUL_U: u8 = 0x1B;
pub const OP_VRDIV_U: u8 = 0x1C;
pub const OP_VMIN_IMM: u8 = 0x1D;
pub const OP_VMAX_ZERO: u8 = 0x1E;
pub const OP_VSIN_F32: u8 = 0x20;
pub const OP_VCOS_F32: u8 = 0x21;
pub const OP_VATAN2_F32: u8 = 0x22;
pub const OP_VFLOOR_F32: u8 = 0x23;
pub const OP_VCEIL_F32: u8 = 0x24;
pub const OP_VTRUNC_F32: u8 = 0x25;
pub const OP_VROUND_EVEN_F32: u8 = 0x26;
pub const OP_VDEADBAND_2M52: u8 = 0x27;
pub const OP_VCVT_F32_I32_SAT: u8 = 0x28; // the I32 result has no consumer in v1: no I32 math, compare, store or emit
pub const OP_VPHILOX_U32: u8 = 0x29;
pub const OP_VPHILOX_UNIT_F32: u8 = 0x2A;
pub const OP_VCMP_LT: u8 = 0x2C;
pub const OP_VCMP_LT_U: u8 = 0x2D;
pub const OP_VCMP_LT_IMM: u8 = 0x2E;
pub const OP_VCMP_GT_IMM: u8 = 0x2F;
pub const OP_VMASK_AND: u8 = 0x30;
pub const OP_VSELECT: u8 = 0x31;
pub const OP_VSELECT_ZERO: u8 = 0x32;
pub const OP_VLOOP_BEGIN: u8 = 0x33;
pub const OP_VLOOP_END: u8 = 0x34;
pub const OP_VSKIP_IF_MASK_ZERO: u8 = 0x35;
// 2-word op (followed by 0x3F AUX_PAYLOAD); a<=29, dst<=30. Despite the name it queries no spatial index:
// it returns the distance sqrt(d2 + U_EPS) from each lane to the uniform point U_TX..U_TZ, and 1.0 when
// d2 <= radius * radius, else 0.0. d2 is (dx * dx + dy * dy) + dz * dz with one f32 rounding per operation; another
// order changes hits at the radius. Equality is a hit, so a lane at the radius hits unless d2 rounds above
// radius * radius. U_EPS plays no part in it, and a negative radius never hits.
// 0x37..=0x39 are kept free for real spatial queries and are rejected.
pub const OP_VSPATIAL_PROBE_DIST: u8 = 0x36;
pub const OP_VREDUCE_SUM_I64: u8 = 0x3A;
pub const OP_VREDUCE_COUNT_MASK: u8 = 0x3B;
pub const OP_VREDUCE_TREE_SUM_F32: u8 = 0x3C;
pub const OP_VEMIT_SIM_CMD: u8 = 0x3D; // 2-word op (followed by 0x3F AUX_PAYLOAD)
pub const OP_VEMIT_STAGE_CMD: u8 = 0x3E; // 2-word op (followed by 0x3F AUX_PAYLOAD)
pub const OP_AUX_PAYLOAD: u8 = 0x3F;

const fn op_bit(op: u8) -> u128 {
    1u128 << (if op < 127 { op } else { 127 })
}

const fn op_set(ops: &[u8]) -> u128 {
    let mut set = 0u128;
    let mut i = 0;
    while i < ops.len() {
        set |= op_bit(ops[i]);
        i += 1;
    }
    set
}

/// Every opcode that `execute_l5_chunk_vm` runs. The verifier admits no other opcode in an L5 kernel.
pub const L5_OPS: u128 = op_set(&[
    OP_HALT, OP_VFUEL_BLOCK, OP_VLOAD_F32, OP_VLOAD_U32, OP_VSTORE_F32, OP_VADD_F32, OP_VADD_U, OP_VMUL_U,
    OP_VSIN_F32, OP_VCOS_F32, OP_VPHILOX_UNIT_F32, OP_VCMP_GT_IMM, OP_VEMIT_STAGE_CMD, OP_AUX_PAYLOAD,
]);

/// Every opcode that `execute_l4_chunk_vm` runs.
pub const L4_OPS: u128 = op_set(&[
    OP_HALT, OP_VFUEL_BLOCK, OP_VLOAD_F32, OP_VSTORE_F32, OP_VLOAD_U32, OP_VSPLAT_UNIFORM, OP_VSPLAT_IMM,
    OP_VADD_F32, OP_VSUB_F32, OP_VMUL_F32, OP_VDIV_F32, OP_VMIN_F32, OP_VMAX_F32, OP_VSQRT_F32, OP_VRCP_SQRT_F32,
    OP_VADD_U, OP_VSUB_U, OP_VRSUB_U, OP_VMUL_U, OP_VRDIV_U, OP_VMIN_IMM, OP_VMAX_ZERO, OP_VSIN_F32, OP_VCOS_F32,
    OP_VATAN2_F32, OP_VFLOOR_F32, OP_VCEIL_F32, OP_VTRUNC_F32, OP_VROUND_EVEN_F32, OP_VDEADBAND_2M52,
    OP_VCVT_F32_I32_SAT, OP_VPHILOX_U32, OP_VPHILOX_UNIT_F32, OP_VCMP_LT, OP_VCMP_LT_U, OP_VCMP_LT_IMM,
    OP_VCMP_GT_IMM, OP_VMASK_AND, OP_VSELECT, OP_VSELECT_ZERO, OP_VLOOP_BEGIN, OP_VLOOP_END, OP_VSKIP_IF_MASK_ZERO,
    OP_VSPATIAL_PROBE_DIST, OP_VREDUCE_SUM_I64, OP_VREDUCE_COUNT_MASK, OP_VREDUCE_TREE_SUM_F32, OP_VEMIT_SIM_CMD,
    OP_AUX_PAYLOAD,
]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegType {
    Uninit,
    F32,
    U32,
    I32,
}

// One incoming state per forward jump target, allocated off-step only for kernels with VSKIP.
// A register is definitely of type T iff its bit survives intersection in plane T. Two
// different initialized types must meet at Uninit, just like a missing definition.
#[derive(Clone, Copy, Default)]
struct SkipJoin {
    types: [u32; 3],
    masks: u8,
    frame: u8,
    pending: bool,
}

const _: () = assert!(size_of::<SkipJoin>() == 16 && NUM_FREGS == 32 && NUM_MREGS == 8);

impl SkipJoin {
    const TYPES: [RegType; 3] = [RegType::F32, RegType::U32, RegType::I32];

    fn meet(&mut self, frame: u16, regs: &[RegType; NUM_FREGS], masks: &[bool; NUM_MREGS]) -> Result<(), VerifyError> {
        // Frame IDs are single-byte instruction operands. Frame zero denotes the root.
        if !self.pending {
            *self = Self { types: [u32::MAX; 3], masks: u8::MAX, frame: frame as u8, pending: true };
        } else if u16::from(self.frame) != frame {
            return Err(VerifyError::SkipCrossFrameId);
        }
        let mut types = [0u32; 3];
        for (i, ty) in regs.iter().enumerate() {
            match ty {
                RegType::F32 => types[0] |= 1 << i,
                RegType::U32 => types[1] |= 1 << i,
                RegType::I32 => types[2] |= 1 << i,
                RegType::Uninit => {}
            }
        }
        for (dst, incoming) in self.types.iter_mut().zip(types) {
            *dst &= incoming;
        }
        for (i, &init) in masks.iter().enumerate() {
            if !init {
                self.masks &= !(1 << i);
            }
        }
        Ok(())
    }

    fn restore(&self, regs: &mut [RegType; NUM_FREGS], masks: &mut [bool; NUM_MREGS]) {
        regs.fill(RegType::Uninit);
        for (ty, mut bits) in Self::TYPES.into_iter().zip(self.types) {
            while bits != 0 {
                regs[bits.trailing_zeros() as usize] = ty;
                bits &= bits - 1;
            }
        }
        for (i, init) in masks.iter_mut().enumerate() {
            *init = self.masks & (1 << i) != 0;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifyError {
    BadMagicOrVersion,
    OpCountOutOfBounds,
    InvalidOpcode(u8),
    OrphanAuxPayload,
    MissingAuxPayload,
    JumpIntoAuxPayload,
    RegOutOfBounds,
    UninitializedReg(u8),
    RegTypeMismatch(u8),
    MultiRegProbeSpanOob,
    MaskOutOfBounds,
    LoopDepthOrItersExceeded,
    LoopMismatch,
    SkipCrossFrameId,
    FuelArithmeticOverflow,
    RwFuelCapMismatch,
    FailDetWithoutDoubleBuffer,
    SpatialProbeBannedInL5,
    ForbiddenSo6Command,
    L5EmitsL4Command,
    L4EmitsL5Command,
    InvalidStageCommandOp,
    UgcExceedsQuota,
    McCommandFootprint,
    UgcMissingKernelCapability,
    UnknownSmodCapability,
    MissingHalt,
    ForgedFuelBlock,
    DuplicateLoopFrameId,
    ColOutOfBounds,
    TableSlotOutOfBounds,
    InvalidFloatImmediate,
    CodeAfterHalt,
    UnknownHeaderFlag,
    ReservedByteNotZero,
    AotSymbolMismatch,
    UnknownSchema,
    ReadOnlyTable,
    TableCount,
    BasicBlockCount,
    // A header field above its format limit or below what the instructions use
    VregCount,
    MregCount,
    UniformCount,
    ReduceSlotCount,
    LoopDepth,
    CommandCap,
    ProbeOpCap,
    ChunkCount,
    InsufficientFuel,
    CommandScratch,
    MissingGrant,
    Unconfirmed,
}

/// Canonical per-opcode fuel weight enforced independently by `verify_kernel()` (anti-forgery).
pub fn op_fuel_weight(op: u8) -> u32 {
    match op {
        OP_HALT | OP_VFUEL_BLOCK | OP_AUX_PAYLOAD | OP_VLOOP_END => 0,
        OP_VLOAD_F32 | OP_VLOAD_U32 | OP_VSTORE_F32 | OP_VDIV_F32 | OP_VRDIV_U | OP_VSQRT_F32 | OP_VRCP_SQRT_F32
        | OP_VREDUCE_TREE_SUM_F32 | OP_VREDUCE_COUNT_MASK => 2,
        OP_VMIN_F32 | OP_VMAX_F32 | OP_VMIN_IMM | OP_VMAX_ZERO | OP_VCMP_LT | OP_VCMP_LT_U | OP_VCMP_LT_IMM
        | OP_VCMP_GT_IMM | OP_VSELECT | OP_VSELECT_ZERO | OP_VROUND_EVEN_F32 | OP_VSPATIAL_PROBE_DIST => 4,
        OP_VFLOOR_F32 | OP_VCEIL_F32 | OP_VTRUNC_F32 | OP_VCVT_F32_I32_SAT | OP_VREDUCE_SUM_I64
        | OP_VEMIT_SIM_CMD | OP_VEMIT_STAGE_CMD => 10,
        OP_VATAN2_F32 => 11,
        OP_VSIN_F32 | OP_VCOS_F32 => 27,
        OP_VPHILOX_U32 | OP_VPHILOX_UNIT_F32 => 36,
        _ => 1,
    }
}

/// Rejects NaN, ±Inf, and `-0.0` (`0x8000_0000`) in bytecode float immediates.
#[inline]
fn check_canon_f32_imm(bits: u32) -> Result<(), VerifyError> {
    let f = f32::from_bits(bits);
    if f.is_nan() || f.is_infinite() || bits == 0x8000_0000 {
        Err(VerifyError::InvalidFloatImmediate)
    } else {
        Ok(())
    }
}

/// Populates every `OP_VFUEL_BLOCK` with the exact `op_fuel_weight()` sum of its basic block
/// and returns the exact loop-multiplied worst-case static fuel per chunk.
pub fn fill_bb_fuel_blocks(ops: &mut [KernelOp8]) -> u32 {
    let mut bb_fuel_pc: Option<usize> = None;
    let mut bb_weight: u32 = 0;
    let mut mult_stack: Vec<u32> = Vec::new();
    let mut cur_mult: u32 = 1;
    let mut total_worst: u32 = 0;

    let mut pc = 0usize;
    while pc < ops.len() {
        let op = ops[pc].op;
        match op {
            OP_VFUEL_BLOCK => {
                if let Some(fpc) = bb_fuel_pc {
                    ops[fpc].imm32 = bb_weight;
                    total_worst += bb_weight * cur_mult;
                }
                bb_fuel_pc = Some(pc);
                bb_weight = 0;
            }
            OP_VLOOP_BEGIN => {
                bb_weight += op_fuel_weight(op);
                if let Some(fpc) = bb_fuel_pc.take() {
                    ops[fpc].imm32 = bb_weight;
                    total_worst += bb_weight * cur_mult;
                }
                bb_weight = 0;
                let iters = ops[pc].b as u32;
                mult_stack.push(iters);
                cur_mult *= iters;
            }
            OP_VLOOP_END => {
                if let Some(fpc) = bb_fuel_pc.take() {
                    ops[fpc].imm32 = bb_weight;
                    total_worst += bb_weight * cur_mult;
                }
                bb_weight = 0;
                if let Some(iters) = mult_stack.pop() {
                    cur_mult /= iters;
                }
            }
            OP_VSKIP_IF_MASK_ZERO => {
                bb_weight += op_fuel_weight(op);
                if let Some(fpc) = bb_fuel_pc.take() {
                    ops[fpc].imm32 = bb_weight;
                    total_worst += bb_weight * cur_mult;
                }
                bb_weight = 0;
            }
            OP_HALT => {
                if let Some(fpc) = bb_fuel_pc.take() {
                    ops[fpc].imm32 = bb_weight;
                    total_worst += bb_weight * cur_mult;
                }
                bb_weight = 0;
            }
            OP_VSPATIAL_PROBE_DIST | OP_VEMIT_SIM_CMD | OP_VEMIT_STAGE_CMD => {
                bb_weight += op_fuel_weight(op);
                pc += 1; // skip paired AUX_PAYLOAD
            }
            _ => {
                bb_weight += op_fuel_weight(op);
            }
        }
        pc += 1;
    }
    total_worst
}

#[derive(Clone, Debug)]
pub struct VerifiedKernel {
    // Keep bytecode immutable outside the verifier. A mutated instruction would invalidate
    // both op_set and the per-lane emission bound used at dispatch.
    header: SkernelHeader64,
    ops: Vec<KernelOp8>,
    op_set: u128,
    emits_per_lane: u32,
    is_ugc: bool,
}

/// The profile that all peers of a session agreed on. The fuel limits and the command cap follow it.
/// Never use the tier of the local device here: two peers with two caps would drop different commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionProfile {
    MobileCompact,
    DesktopAaa,
}

impl VerifiedKernel {
    pub fn header(&self) -> &SkernelHeader64 {
        &self.header
    }

    pub fn ops(&self) -> &[KernelOp8] {
        &self.ops
    }

    #[cfg(test)]
    fn new(header: SkernelHeader64, ops: &[KernelOp8]) -> Self {
        let op_set = ops.iter().fold(0, |set, ins| set | op_bit(ins.op));
        Self { header, ops: ops.to_vec(), op_set, emits_per_lane: u32::MAX, is_ugc: true }
    }

    /// SAP040 again at dispatch, before any store: the command cap of an L4 job of `chunks` chunks, or
    /// `McCommandFootprint`. The verifier ran for one chunk count and one profile; a job may bring others.
    pub fn admit_l4_job(&self, session: SessionProfile, chunks: usize) -> Result<usize, VerifyError> {
        if self.header.flags & SKRN_FLAG_IS_STAGE_L5 != 0 {
            return Err(VerifyError::UnknownSchema);
        }
        if chunks > L4_NUM_CHUNKS {
            return Err(VerifyError::ChunkCount);
        }
        if session == SessionProfile::MobileCompact {
            check_mc_footprint(chunks as u64, self.header.max_cmds_per_chunk_mc)?;
        }
        let limit = l4_fuel_limit(self.is_ugc, session == SessionProfile::MobileCompact);
        if self.job_fuel(chunks)? > limit {
            return Err(VerifyError::UgcExceedsQuota);
        }
        Ok(self.cmd_cap(session))
    }

    fn job_fuel(&self, chunks: usize) -> Result<u32, VerifyError> {
        let n = u32::try_from(chunks).map_err(|_| VerifyError::FuelArithmeticOverflow)?;
        self.header.static_worst_fuel_per_chunk.checked_mul(n).ok_or(VerifyError::FuelArithmeticOverflow)
    }

    /// Commands that one chunk may emit under the negotiated profile.
    pub fn cmd_cap(&self, session: SessionProfile) -> usize {
        usize::from(match session {
            SessionProfile::MobileCompact => self.header.max_cmds_per_chunk_mc,
            SessionProfile::DesktopAaa => self.header.max_cmds_per_chunk_da,
        })
    }
}

fn l4_fuel_limit(is_ugc: bool, mobile: bool) -> u32 {
    match (is_ugc, mobile) {
        (true, true) => UGC_FUEL_MC,
        (true, false) => UGC_FUEL_DA,
        (false, true) => COMPUTE_FUEL_MC,
        (false, false) => COMPUTE_FUEL_DA,
    }
}

/// SAP040: the merged commands of one MobileCompact L4 job must fit the 8-page lease.
fn check_mc_footprint(chunks: u64, cmds_per_chunk: u16) -> Result<(), VerifyError> {
    if chunks * u64::from(cmds_per_chunk) > MC_JOB_CMDS as u64 {
        return Err(VerifyError::McCommandFootprint);
    }
    Ok(())
}

/// Single-pass `O(N)` off-step bytecode verifier (D35 section 5.8) for shipping content.
/// `smod_caps` is the capabilities word of the `.smod v2` package of a UGC kernel; first-party kernels ignore it.
pub fn verify_kernel(
    header: &SkernelHeader64,
    ops: &[KernelOp8],
    is_ugc: bool,
    smod_caps: u64,
    is_mobile_compact: bool,
) -> Result<VerifiedKernel, VerifyError> {
    let default_max_chunks = if (header.flags & SKRN_FLAG_IS_STAGE_L5) != 0 {
        if is_mobile_compact { L5_NUM_CHUNKS_MC as u32 } else { L5_NUM_CHUNKS as u32 }
    } else if is_ugc && is_mobile_compact {
        16u32
    } else if is_mobile_compact {
        (MC_JOB_CMDS as u32 / u32::from(header.max_cmds_per_chunk_mc).max(1)).min(L4_NUM_CHUNKS as u32)
    } else {
        L4_NUM_CHUNKS as u32
    };
    verify_kernel_with_chunks(
        header,
        ops,
        is_ugc,
        smod_caps,
        is_mobile_compact,
        default_max_chunks,
        false,
    )
}

/// Single-pass `O(N)` verifier enforcing aggregate `max_chunks * static_fuel <= step_fuel_cap`,
/// post-`HALT` / post-loop fuel soundness, `VSKIP` CFG dominance intersection, and `ins.a < table_slot_count`.
/// `is_dev` admits `STG_DEBUG_PRIM` in first-party L5 kernels; a shipping loader passes `false`.
/// The loader itself compares `code_blake3_prefix` with the code and `required_grants_mask` with the
/// grants of the pack. Neither is checked here.
pub fn verify_kernel_with_chunks(
    header: &SkernelHeader64,
    ops: &[KernelOp8],
    is_ugc: bool,
    smod_caps: u64,
    is_mobile_compact: bool,
    max_chunks: u32,
    is_dev: bool,
) -> Result<VerifiedKernel, VerifyError> {
    if is_mobile_compact && header.flags & SKRN_FLAG_IS_STAGE_L5 == 0 {
        check_mc_footprint(u64::from(max_chunks), header.max_cmds_per_chunk_mc)?;
    }
    if header.magic != *b"SKRN" || header.version != 1 {
        return Err(VerifyError::BadMagicOrVersion);
    }
    if header.reserved_zero != 0 {
        return Err(VerifyError::ReservedByteNotZero);
    }
    if ops.is_empty() || ops.len() > MAX_OPS_PER_KERNEL || header.op_count as usize != ops.len() {
        return Err(VerifyError::OpCountOutOfBounds);
    }

    let is_l5 = (header.flags & SKRN_FLAG_IS_STAGE_L5) != 0;
    let is_double_buf = (header.flags & SKRN_FLAG_DOUBLE_BUFFERED_RW) != 0;
    let is_fail_det = (header.flags & SKRN_FLAG_OVERFLOW_FAIL_DET) != 0;
    let lanes = schema_lanes(header.schema_bundle_hash, is_l5).ok_or(VerifyError::UnknownSchema)?;

    if is_ugc && smod_caps & SMOD_CAP_HAS_SIM_KERNEL == 0 {
        return Err(VerifyError::UgcMissingKernelCapability);
    }
    if is_ugc && smod_caps & !SMOD_CAPS_KNOWN != 0 {
        return Err(VerifyError::UnknownSmodCapability);
    }

    let mut reg_ty = [RegType::Uninit; NUM_FREGS];
    let mut mask_init = [false; NUM_MREGS];
    mask_init[0] = true; // m[0] active tail lane mask is always pre-initialized

    let mut joins: Vec<SkipJoin> = Vec::new();
    let mut loop_stack: Vec<(u16, u32, usize, [RegType; NUM_FREGS], [bool; NUM_MREGS])> =
        Vec::new(); // (frame_id, iter_mult, end_pc, entry_reg_ty, entry_mask_init)
    let mut max_seen_frame_id: u16 = 0;
    let mut current_mult: u32 = 1;
    let mut static_fuel: u32 = 0;
    let mut declared_bb_fuel: u32 = 0;
    let mut actual_bb_weight: u32 = 0;
    let mut static_probes: u32 = 0;
    // Highest use + 1 of each resource that the header declares. A read needs an earlier write, so the
    // written registers and masks cover every use; mask 0 always holds the active lanes.
    let (mut used_vregs, mut used_mregs, mut used_uniforms, mut used_reduce) = (0u8, 1u8, 0u8, 0u8);
    let mut used_depth = 0u8;
    let mut fuel_blocks = 0usize;
    let mut emits_per_lane = 0u32;
    let mut op_set = 0u128;
    let mut saw_halt = false;

    let check_f = |r: u8, rt: &[RegType; NUM_FREGS]| -> Result<(), VerifyError> {
        if (r as usize) >= NUM_FREGS {
            return Err(VerifyError::RegOutOfBounds);
        }
        match rt[r as usize] {
            RegType::Uninit => Err(VerifyError::UninitializedReg(r)),
            RegType::F32 => Ok(()),
            _ => Err(VerifyError::RegTypeMismatch(r)),
        }
    };
    let check_u = |r: u8, rt: &[RegType; NUM_FREGS]| -> Result<(), VerifyError> {
        if (r as usize) >= NUM_FREGS {
            return Err(VerifyError::RegOutOfBounds);
        }
        match rt[r as usize] {
            RegType::Uninit => Err(VerifyError::UninitializedReg(r)),
            RegType::U32 => Ok(()),
            _ => Err(VerifyError::RegTypeMismatch(r)),
        }
    };
    let check_dst = |r: u8| -> Result<(), VerifyError> {
        if (r as usize) >= NUM_FREGS {
            Err(VerifyError::RegOutOfBounds)
        } else {
            Ok(())
        }
    };
    let check_m = |m: u8, mi: &[bool; NUM_MREGS]| -> Result<(), VerifyError> {
        if (m as usize) >= NUM_MREGS {
            return Err(VerifyError::MaskOutOfBounds);
        }
        if !mi[m as usize] {
            return Err(VerifyError::UninitializedReg(m));
        }
        Ok(())
    };

    let mut pc = 0usize;
    while pc < ops.len() {
        if saw_halt {
            return Err(VerifyError::CodeAfterHalt);
        }
        let cur_frame = loop_stack.last().map(|x| x.0).unwrap_or(0);
        if !joins.is_empty() && joins[pc].pending {
            if actual_bb_weight > declared_bb_fuel {
                return Err(VerifyError::ForgedFuelBlock);
            }
            declared_bb_fuel = 0;
            actual_bb_weight = 0;
            joins[pc].meet(cur_frame, &reg_ty, &mask_init)?;
            joins[pc].restore(&mut reg_ty, &mut mask_init);
        }
        let ins = ops[pc];
        op_set |= op_bit(ins.op);
        // The two L4-only 2-word ops go on to their own errors below
        if is_l5 && L5_OPS & op_bit(ins.op) == 0 && !matches!(ins.op, OP_VEMIT_SIM_CMD | OP_VSPATIAL_PROBE_DIST) {
            return Err(VerifyError::InvalidOpcode(ins.op));
        }

        match ins.op {
            OP_AUX_PAYLOAD => return Err(VerifyError::OrphanAuxPayload),
            OP_HALT => {
                if !loop_stack.is_empty() {
                    return Err(VerifyError::LoopMismatch);
                }
                if actual_bb_weight > declared_bb_fuel {
                    return Err(VerifyError::ForgedFuelBlock);
                }
                declared_bb_fuel = 0;
                actual_bb_weight = 0;
                saw_halt = true;
            }
            OP_VFUEL_BLOCK => {
                if actual_bb_weight > declared_bb_fuel {
                    return Err(VerifyError::ForgedFuelBlock);
                }
                if ins.imm32 == 0 {
                    return Err(VerifyError::ForgedFuelBlock);
                }
                let add = ins
                    .imm32
                    .checked_mul(current_mult)
                    .ok_or(VerifyError::FuelArithmeticOverflow)?;
                static_fuel = static_fuel
                    .checked_add(add)
                    .ok_or(VerifyError::FuelArithmeticOverflow)?;
                declared_bb_fuel = ins.imm32;
                fuel_blocks += 1;
                actual_bb_weight = 0;
            }
            OP_VLOAD_F32 => {
                check_dst(ins.dst)?;
                if ins.a >= header.table_slot_count {
                    return Err(VerifyError::TableSlotOutOfBounds);
                }
                if !has_lane(lanes.load_f32, ins.b) {
                    return Err(VerifyError::ColOutOfBounds);
                }
                reg_ty[ins.dst as usize] = RegType::F32;
            }
            OP_VLOAD_U32 => {
                check_dst(ins.dst)?;
                if ins.a >= header.table_slot_count {
                    return Err(VerifyError::TableSlotOutOfBounds);
                }
                if !has_lane(lanes.load_u32, ins.b) {
                    return Err(VerifyError::ColOutOfBounds);
                }
                reg_ty[ins.dst as usize] = RegType::U32;
            }
            OP_VSTORE_F32 => {
                check_f(ins.dst, &reg_ty)?;
                if ins.a >= header.table_slot_count {
                    return Err(VerifyError::TableSlotOutOfBounds);
                }
                if lanes.read_only {
                    return Err(VerifyError::ReadOnlyTable);
                }
                if !has_lane(lanes.load_f32, ins.b) {
                    return Err(VerifyError::ColOutOfBounds);
                }
            }
            OP_VSPLAT_UNIFORM => {
                check_dst(ins.dst)?;
                if ins.imm32 >= 32 {
                    return Err(VerifyError::RegOutOfBounds);
                }
                used_uniforms = used_uniforms.max(ins.imm32 as u8 + 1);
                reg_ty[ins.dst as usize] = RegType::F32;
            }
            OP_VSPLAT_IMM => {
                check_dst(ins.dst)?;
                check_canon_f32_imm(ins.imm32)?;
                reg_ty[ins.dst as usize] = RegType::F32;
            }
            OP_VADD_F32 | OP_VSUB_F32 | OP_VMUL_F32 | OP_VDIV_F32 | OP_VMIN_F32
            | OP_VMAX_F32 | OP_VATAN2_F32 => {
                check_dst(ins.dst)?;
                check_f(ins.a, &reg_ty)?;
                check_f(ins.b, &reg_ty)?;
                reg_ty[ins.dst as usize] = RegType::F32;
            }
            OP_VSQRT_F32 | OP_VRCP_SQRT_F32 | OP_VMAX_ZERO | OP_VSIN_F32 | OP_VCOS_F32
            | OP_VFLOOR_F32 | OP_VCEIL_F32 | OP_VTRUNC_F32 | OP_VROUND_EVEN_F32
            | OP_VDEADBAND_2M52 => {
                check_dst(ins.dst)?;
                check_f(ins.a, &reg_ty)?;
                reg_ty[ins.dst as usize] = RegType::F32;
            }
            OP_VMIN_IMM => {
                check_dst(ins.dst)?;
                check_f(ins.a, &reg_ty)?;
                check_canon_f32_imm(ins.imm32)?;
                reg_ty[ins.dst as usize] = RegType::F32;
            }
            OP_VADD_U | OP_VSUB_U | OP_VRSUB_U | OP_VMUL_U | OP_VRDIV_U => {
                check_dst(ins.dst)?;
                check_f(ins.a, &reg_ty)?;
                if ins.b >= 32 {
                    return Err(VerifyError::RegOutOfBounds);
                }
                used_uniforms = used_uniforms.max(ins.b + 1);
                reg_ty[ins.dst as usize] = RegType::F32;
            }
            OP_VCVT_F32_I32_SAT => {
                check_dst(ins.dst)?;
                check_f(ins.a, &reg_ty)?;
                reg_ty[ins.dst as usize] = RegType::I32;
            }
            OP_VPHILOX_U32 => {
                check_dst(ins.dst)?;
                check_u(ins.a, &reg_ty)?;
                reg_ty[ins.dst as usize] = RegType::U32;
            }
            OP_VPHILOX_UNIT_F32 => {
                check_dst(ins.dst)?;
                check_u(ins.a, &reg_ty)?;
                reg_ty[ins.dst as usize] = RegType::F32;
            }
            OP_VCMP_LT => {
                if (ins.dst as usize) >= NUM_MREGS || ins.dst == 0 {
                    return Err(VerifyError::MaskOutOfBounds);
                }
                check_f(ins.a, &reg_ty)?;
                check_f(ins.b, &reg_ty)?;
                mask_init[ins.dst as usize] = true;
            }
            OP_VCMP_LT_U => {
                if (ins.dst as usize) >= NUM_MREGS || ins.dst == 0 {
                    return Err(VerifyError::MaskOutOfBounds);
                }
                check_f(ins.a, &reg_ty)?;
                if ins.b >= 32 {
                    return Err(VerifyError::RegOutOfBounds);
                }
                used_uniforms = used_uniforms.max(ins.b + 1);
                mask_init[ins.dst as usize] = true;
            }
            OP_VCMP_LT_IMM | OP_VCMP_GT_IMM => {
                if (ins.dst as usize) >= NUM_MREGS || ins.dst == 0 {
                    return Err(VerifyError::MaskOutOfBounds);
                }
                check_f(ins.a, &reg_ty)?;
                check_canon_f32_imm(ins.imm32)?;
                mask_init[ins.dst as usize] = true;
            }
            OP_VMASK_AND => {
                if (ins.dst as usize) >= NUM_MREGS || ins.dst == 0 {
                    return Err(VerifyError::MaskOutOfBounds);
                }
                check_m(ins.a, &mask_init)?;
                check_m(ins.b, &mask_init)?;
                mask_init[ins.dst as usize] = true;
            }
            OP_VSELECT => {
                check_dst(ins.dst)?;
                if ins.imm32 >= NUM_MREGS as u32 {
                    return Err(VerifyError::MaskOutOfBounds);
                }
                check_m(ins.imm32 as u8, &mask_init)?;
                check_f(ins.a, &reg_ty)?;
                check_f(ins.b, &reg_ty)?;
                reg_ty[ins.dst as usize] = RegType::F32;
            }
            OP_VSELECT_ZERO => {
                check_dst(ins.dst)?;
                check_m(ins.b, &mask_init)?;
                check_f(ins.a, &reg_ty)?;
                reg_ty[ins.dst as usize] = RegType::F32;
            }
            OP_VLOOP_BEGIN => {
                if loop_stack.len() >= MAX_LOOP_DEPTH || ins.b == 0 || ins.b > MAX_LOOP_ITERS {
                    return Err(VerifyError::LoopDepthOrItersExceeded);
                }
                let end_pc = ins.imm32 as usize;
                if end_pc <= pc || end_pc >= ops.len() || ops[end_pc].op != OP_VLOOP_END {
                    return Err(VerifyError::LoopMismatch);
                }
                let fid = ins.a as u16;
                if fid == 0 {
                    return Err(VerifyError::LoopMismatch);
                }
                if fid <= max_seen_frame_id {
                    return Err(VerifyError::DuplicateLoopFrameId);
                }
                max_seen_frame_id = fid;
                actual_bb_weight = actual_bb_weight
                    .checked_add(op_fuel_weight(OP_VLOOP_BEGIN))
                    .ok_or(VerifyError::FuelArithmeticOverflow)?;
                if actual_bb_weight > declared_bb_fuel {
                    return Err(VerifyError::ForgedFuelBlock);
                }
                declared_bb_fuel = 0;
                actual_bb_weight = 0;
                current_mult = current_mult
                    .checked_mul(ins.b as u32)
                    .ok_or(VerifyError::FuelArithmeticOverflow)?;
                loop_stack.push((fid, ins.b as u32, end_pc, reg_ty, mask_init));
                used_depth = used_depth.max(loop_stack.len() as u8);
            }
            OP_VLOOP_END => {
                if actual_bb_weight > declared_bb_fuel {
                    return Err(VerifyError::ForgedFuelBlock);
                }
                declared_bb_fuel = 0;
                actual_bb_weight = 0;
                let (fid, iter_mult, end_pc, entry_rt, entry_mi) =
                    loop_stack.pop().ok_or(VerifyError::LoopMismatch)?;
                if fid != ins.a as u16 || end_pc != pc {
                    return Err(VerifyError::LoopMismatch);
                }
                if ops[pc - 1].op == OP_VLOOP_BEGIN {
                    return Err(VerifyError::ForgedFuelBlock);
                }
                for i in 0..NUM_FREGS {
                    if entry_rt[i] != RegType::Uninit && reg_ty[i] != entry_rt[i] {
                        return Err(VerifyError::RegTypeMismatch(i as u8));
                    }
                }
                for m in 0..NUM_MREGS {
                    if entry_mi[m] && !mask_init[m] {
                        return Err(VerifyError::UninitializedReg(m as u8));
                    }
                }
                current_mult /= iter_mult;
            }
            OP_VSKIP_IF_MASK_ZERO => {
                check_m(ins.a, &mask_init)?;
                let target = ins.imm32 as usize;
                if target <= pc || target >= ops.len() {
                    return Err(VerifyError::SkipCrossFrameId);
                }
                if ins.b as u16 != cur_frame {
                    return Err(VerifyError::SkipCrossFrameId);
                }
                actual_bb_weight = actual_bb_weight
                    .checked_add(op_fuel_weight(OP_VSKIP_IF_MASK_ZERO))
                    .ok_or(VerifyError::FuelArithmeticOverflow)?;
                if actual_bb_weight > declared_bb_fuel {
                    return Err(VerifyError::ForgedFuelBlock);
                }
                declared_bb_fuel = 0;
                actual_bb_weight = 0;
                if ops[target].op == OP_AUX_PAYLOAD {
                    return Err(VerifyError::JumpIntoAuxPayload);
                }
                if joins.is_empty() {
                    joins.resize(ops.len(), SkipJoin::default());
                }
                joins[target].meet(cur_frame, &reg_ty, &mask_init)?;
            }
            OP_VSPATIAL_PROBE_DIST => {
                if is_l5 {
                    return Err(VerifyError::SpatialProbeBannedInL5);
                }
                // P1-3 multi-reg span bounds check: a..=a+2 (px,py,pz) and dst..=dst+1
                if ins.a > 29 || ins.dst > 30 {
                    return Err(VerifyError::MultiRegProbeSpanOob);
                }
                check_f(ins.a, &reg_ty)?;
                check_f(ins.a + 1, &reg_ty)?;
                check_f(ins.a + 2, &reg_ty)?;
                if pc + 1 >= ops.len() || ops[pc + 1].op != OP_AUX_PAYLOAD {
                    return Err(VerifyError::MissingAuxPayload);
                }
                let last_uniform = if ops[pc + 1].imm32 != 0 {
                    check_canon_f32_imm(ops[pc + 1].imm32)?;
                    U_EPS
                } else {
                    U_ALERT_RADIUS // the default radius
                };
                used_uniforms = used_uniforms.max(last_uniform + 1);
                reg_ty[ins.dst as usize] = RegType::F32;
                reg_ty[(ins.dst + 1) as usize] = RegType::F32;
                // One op probes all 64 lanes, so the limit counts ops and not rays
                static_probes = static_probes.checked_add(current_mult).ok_or(VerifyError::ProbeOpCap)?;
                if static_probes > u32::from(header.max_probe_ops_per_chunk) {
                    return Err(VerifyError::ProbeOpCap);
                }
                pc += 1;
            }
            OP_VREDUCE_SUM_I64 => {
                if ins.dst > 2 {
                    return Err(VerifyError::RegOutOfBounds);
                }
                used_reduce = used_reduce.max(ins.dst + 1);
                check_f(ins.a, &reg_ty)?;
                check_canon_f32_imm(ins.imm32)?;
            }
            OP_VREDUCE_TREE_SUM_F32 => {
                if ins.dst != 0 {
                    return Err(VerifyError::RegOutOfBounds);
                }
                used_reduce = 4;
                check_f(ins.a, &reg_ty)?;
            }
            OP_VREDUCE_COUNT_MASK => {
                if ins.dst > 2 {
                    return Err(VerifyError::RegOutOfBounds);
                }
                used_reduce = used_reduce.max(ins.dst + 1);
                check_m(ins.a, &mask_init)?;
            }
            OP_VEMIT_SIM_CMD => {
                if is_l5 {
                    return Err(VerifyError::L5EmitsL4Command);
                }
                if pc + 1 >= ops.len() || ops[pc + 1].op != OP_AUX_PAYLOAD {
                    return Err(VerifyError::MissingAuxPayload);
                }
                let aux = ops[pc + 1];
                let kind = (ins.imm32 & 0xFFFF) as u16;
                if (ins.imm32 >> 26) != 0 || !matches!(kind, SIM_CMD_AOE_DAMAGE | SIM_CMD_SEEKER_LOCK) {
                    return Err(VerifyError::ForbiddenSo6Command);
                }
                check_m(ins.dst, &mask_init)?;
                check_f(ins.a, &reg_ty)?;
                check_f(ins.b, &reg_ty)?;
                check_f(aux.dst, &reg_ty)?;
                check_f(aux.a, &reg_ty)?;
                check_f(aux.b, &reg_ty)?;
                if (aux.imm32 >> 5) != 0 {
                    return Err(VerifyError::RegOutOfBounds);
                }
                check_u((aux.imm32 & 31) as u8, &reg_ty)?; // target_id register
                emits_per_lane = emits_per_lane.checked_add(current_mult).ok_or(VerifyError::FuelArithmeticOverflow)?;
                pc += 1;
            }
            OP_VEMIT_STAGE_CMD => {
                if !is_l5 {
                    return Err(VerifyError::L4EmitsL5Command);
                }
                if pc + 1 >= ops.len() || ops[pc + 1].op != OP_AUX_PAYLOAD {
                    return Err(VerifyError::MissingAuxPayload);
                }
                let aux = ops[pc + 1];
                let stg_op = (ins.imm32 & 0xFFFF) as u16;
                if stg_op < STG_MESH_INSTANCE || stg_op > STG_DEBUG_PRIM
                    || (stg_op == STG_DEBUG_PRIM && (is_ugc || !is_dev))
                    || (ins.imm32 >> 16) > if stg_op == STG_MAT_PARAM { STG_MAT_PARAM_ID_MAX } else { 0 }
                {
                    return Err(VerifyError::InvalidStageCommandOp);
                }
                check_m(ins.dst, &mask_init)?;
                check_f(ins.a, &reg_ty)?;
                check_f(ins.b, &reg_ty)?;
                check_f(aux.dst, &reg_ty)?;
                check_f(aux.a, &reg_ty)?;
                check_f(aux.b, &reg_ty)?;
                if (aux.imm32 >> 5) != 0 {
                    return Err(VerifyError::RegOutOfBounds);
                }
                check_u((aux.imm32 & 31) as u8, &reg_ty)?; // target_id register
                pc += 1;
            }
            other => return Err(VerifyError::InvalidOpcode(other)),
        }
        if !matches!(
            ins.op,
            OP_HALT | OP_VFUEL_BLOCK | OP_VLOOP_BEGIN | OP_VLOOP_END | OP_VSKIP_IF_MASK_ZERO
        ) {
            actual_bb_weight = actual_bb_weight
                .checked_add(op_fuel_weight(ins.op))
                .ok_or(VerifyError::FuelArithmeticOverflow)?;
        }
        used_vregs = used_vregs.max(reg_ty.iter().rposition(|t| *t != RegType::Uninit).map_or(0, |r| r as u8 + 1));
        used_mregs = used_mregs.max(mask_init.iter().rposition(|m| *m).map_or(0, |m| m as u8 + 1));
        pc += 1;
    }

    if actual_bb_weight > declared_bb_fuel {
        return Err(VerifyError::ForgedFuelBlock);
    }
    if !saw_halt {
        return Err(VerifyError::MissingHalt);
    }
    if !loop_stack.is_empty() {
        return Err(VerifyError::LoopMismatch);
    }

    // No executor has a shadow buffer yet, so neither mode may be declared
    if is_double_buf || is_fail_det {
        return Err(VerifyError::FailDetWithoutDoubleBuffer);
    }
    // Every kernel, emit-only ones included: a lower cap would stop a chunk partway in silence
    if header.chunk_fuel_cap != static_fuel || header.static_worst_fuel_per_chunk != static_fuel {
        return Err(VerifyError::RwFuelCapMismatch);
    }

    if header.flags & !0x7F != 0 {
        return Err(VerifyError::UnknownHeaderFlag);
    }
    // A symbol ID without the flag, or the flag without an ID, is a broken cook. UGC never has native code
    let has_aot = header.flags & SKRN_FLAG_HAS_AOT_SYM != 0;
    if has_aot != (header.aot_fn_id != 0) || (is_ugc && has_aot) {
        return Err(VerifyError::AotSymbolMismatch);
    }
    // The executors bind one table, so a second slot would alias the first one
    if header.table_slot_count != 1 {
        return Err(VerifyError::TableCount);
    }
    if usize::from(header.bb_count) != fuel_blocks {
        return Err(VerifyError::BasicBlockCount);
    }
    for (declared, used, limit, err) in [
        (header.max_vregs_used, used_vregs, NUM_FREGS as u8, VerifyError::VregCount),
        (header.max_mregs_used, used_mregs, NUM_MREGS as u8, VerifyError::MregCount),
        (header.uniform_count, used_uniforms, MAX_UNIFORMS, VerifyError::UniformCount),
        (header.reduce_slot_count, used_reduce, MAX_REDUCE_SLOTS, VerifyError::ReduceSlotCount),
        (header.max_loop_depth, used_depth, MAX_LOOP_DEPTH as u8, VerifyError::LoopDepth),
        (header.max_probe_ops_per_chunk, 0, if is_l5 { 0 } else { MAX_PROBE_OPS_PER_CHUNK }, VerifyError::ProbeOpCap),
    ] {
        if declared < used || declared > limit {
            return Err(err);
        }
    }
    let (cap_mc, cap_da) = if is_l5 {
        (L5_MAX_CMDS_PER_CHUNK, L5_MAX_CMDS_PER_CHUNK)
    } else {
        (L4_MAX_CMDS_PER_CHUNK_MC, L4_MAX_CMDS_PER_CHUNK_DA)
    };
    if usize::from(header.max_cmds_per_chunk_mc) > cap_mc || usize::from(header.max_cmds_per_chunk_da) > cap_da {
        return Err(VerifyError::CommandCap);
    }
    // Check fuel quotas
    let max_fuel = if is_l5 {
        match (is_ugc, is_mobile_compact) {
            (true, true) => UGC_FUEL_MC.min(STAGE_FUEL_MC),
            (true, false) => UGC_FUEL_DA.min(STAGE_FUEL_DA),
            (false, true) => STAGE_FUEL_MC,
            (false, false) => STAGE_FUEL_DA,
        }
    } else {
        l4_fuel_limit(is_ugc, is_mobile_compact)
    };
    let step_fuel = static_fuel
        .checked_mul(max_chunks.max(1))
        .ok_or(VerifyError::FuelArithmeticOverflow)?;
    if step_fuel > max_fuel {
        return Err(VerifyError::UgcExceedsQuota);
    }

    Ok(VerifiedKernel { header: *header, ops: ops.to_vec(), op_set, emits_per_lane, is_ugc })
}

// ============================================================================
// 4. L4 SoA World, Zero-Scratch-Copy Radix Merge & Binary-Tree Reductions (K1)
// ============================================================================

#[repr(align(64))]
#[derive(Clone)]
pub struct ChunkSoA64 {
    pub pos_x: [f32; CHUNK_LANES],
    pub pos_y: [f32; CHUNK_LANES],
    pub pos_z: [f32; CHUNK_LANES],
    pub vel_x: [f32; CHUNK_LANES],
    pub vel_y: [f32; CHUNK_LANES],
    pub vel_z: [f32; CHUNK_LANES],
    pub hp: [f32; CHUNK_LANES],
    pub armor: [f32; CHUNK_LANES],
    pub penetration: [f32; CHUNK_LANES],
    pub speed_limit: [f32; CHUNK_LANES],
    pub threat_acc: [f32; CHUNK_LANES],
    pub entity_id: [u32; CHUNK_LANES],
}

impl Default for ChunkSoA64 {
    fn default() -> Self {
        Self {
            pos_x: [0.0; CHUNK_LANES],
            pos_y: [0.0; CHUNK_LANES],
            pos_z: [0.0; CHUNK_LANES],
            vel_x: [0.0; CHUNK_LANES],
            vel_y: [0.0; CHUNK_LANES],
            vel_z: [0.0; CHUNK_LANES],
            hp: [0.0; CHUNK_LANES],
            armor: [0.0; CHUNK_LANES],
            penetration: [0.0; CHUNK_LANES],
            speed_limit: [0.0; CHUNK_LANES],
            threat_acc: [0.0; CHUNK_LANES],
            entity_id: [0; CHUNK_LANES],
        }
    }
}

impl ChunkSoA64 {
    pub fn load_aos(&mut self, slice: &[SeekerState48]) {
        *self = Self::default();
        for (i, e) in slice.iter().enumerate().take(CHUNK_LANES) {
            self.pos_x[i] = e.pos_x;
            self.pos_y[i] = e.pos_y;
            self.pos_z[i] = e.pos_z;
            self.vel_x[i] = e.vel_x;
            self.vel_y[i] = e.vel_y;
            self.vel_z[i] = e.vel_z;
            self.hp[i] = e.hp;
            self.armor[i] = e.armor;
            self.penetration[i] = e.penetration;
            self.speed_limit[i] = e.speed_limit;
            self.threat_acc[i] = e.threat_acc;
            self.entity_id[i] = e.entity_id;
        }
    }

    pub fn store_aos(&self, out: &mut [SeekerState48], active_lanes: usize) {
        for i in 0..active_lanes.min(CHUNK_LANES) {
            out[i] = SeekerState48 {
                pos_x: self.pos_x[i],
                pos_y: self.pos_y[i],
                pos_z: self.pos_z[i],
                vel_x: self.vel_x[i],
                vel_y: self.vel_y[i],
                vel_z: self.vel_z[i],
                hp: self.hp[i],
                armor: self.armor[i],
                penetration: self.penetration[i],
                speed_limit: self.speed_limit[i],
                threat_acc: self.threat_acc[i],
                entity_id: self.entity_id[i],
            };
        }
    }
}

/// The columns of one 64-lane chunk under the numbers of its schema. `None`: the schema has no such lane.
pub trait KernelColumns {
    const SCHEMA: u64;
    /// Bit `n` is clear when row `n` of the chunk is empty.
    fn occupied(&self) -> u64 {
        u64::MAX
    }
    fn f32_lane(&self, col: u8) -> Option<&[f32; CHUNK_LANES]>;
    fn f32_lane_mut(&mut self, col: u8) -> Option<&mut [f32; CHUNK_LANES]>;
    /// Widened to 32 bits; an `i16` keeps its sign.
    fn load_u32(&self, col: u8) -> Option<[u32; CHUNK_LANES]>;
}

impl KernelColumns for ChunkSoA64 {
    const SCHEMA: u64 = SCHEMA_L4_SEEKER;

    #[inline(always)]
    fn f32_lane(&self, col: u8) -> Option<&[f32; CHUNK_LANES]> {
        Some(match col {
            0 => &self.pos_x,
            1 => &self.pos_y,
            2 => &self.pos_z,
            3 => &self.vel_x,
            4 => &self.vel_y,
            5 => &self.vel_z,
            6 => &self.hp,
            7 => &self.armor,
            8 => &self.penetration,
            9 => &self.speed_limit,
            10 => &self.threat_acc,
            _ => return None,
        })
    }

    #[inline(always)]
    fn f32_lane_mut(&mut self, col: u8) -> Option<&mut [f32; CHUNK_LANES]> {
        Some(match col {
            0 => &mut self.pos_x,
            1 => &mut self.pos_y,
            2 => &mut self.pos_z,
            3 => &mut self.vel_x,
            4 => &mut self.vel_y,
            5 => &mut self.vel_z,
            6 => &mut self.hp,
            7 => &mut self.armor,
            8 => &mut self.penetration,
            9 => &mut self.speed_limit,
            10 => &mut self.threat_acc,
            _ => return None,
        })
    }

    #[inline(always)]
    fn load_u32(&self, col: u8) -> Option<[u32; CHUNK_LANES]> {
        (col == 11).then_some(self.entity_id)
    }
}

/// One chunk of the read-only world table `ws/citizens_hot`. Row `n` of the table is Micro slot `n`.
#[repr(align(64))]
#[derive(Clone)]
pub struct CitizensHotChunk {
    pub hunger_q8: [u8; CHUNK_LANES],
    pub energy_q8: [u8; CHUNK_LANES],
    pub mood_q15: [i16; CHUNK_LANES],
    pub wealth_q16: [i32; CHUNK_LANES],
    pub district_id: [u16; CHUNK_LANES],
    pub entity_id: [u32; CHUNK_LANES],
    pub occupied: u64,
}

impl KernelColumns for CitizensHotChunk {
    const SCHEMA: u64 = SCHEMA_WORLD_CITIZENS_HOT;

    fn occupied(&self) -> u64 {
        self.occupied
    }

    fn f32_lane(&self, _col: u8) -> Option<&[f32; CHUNK_LANES]> {
        None
    }

    fn f32_lane_mut(&mut self, _col: u8) -> Option<&mut [f32; CHUNK_LANES]> {
        None
    }

    fn load_u32(&self, col: u8) -> Option<[u32; CHUNK_LANES]> {
        Some(match col {
            0 => self.hunger_q8.map(u32::from),
            1 => self.energy_q8.map(u32::from),
            2 => self.mood_q15.map(|v| i32::from(v) as u32),
            3 => self.wealth_q16.map(|v| v as u32),
            4 => self.district_id.map(u32::from),
            5 => self.entity_id,
            _ => return None,
        })
    }
}

#[repr(align(128))]
#[derive(Clone)]
pub struct ChunkCmdSlab {
    pub cmds: [SimCmd32; L4_MAX_CMDS_PER_CHUNK_DA],
    pub count: usize,
    pub cap: usize,
    pub min_id: u32,
    pub max_id: u32,
    pub max_seq: u16,
    pub overflowed: bool,
}

impl Default for ChunkCmdSlab {
    fn default() -> Self {
        Self {
            cmds: [SimCmd32::default(); L4_MAX_CMDS_PER_CHUNK_DA],
            count: 0,
            cap: L4_MAX_CMDS_PER_CHUNK_DA,
            min_id: u32::MAX,
            max_id: 0,
            max_seq: 0,
            overflowed: false,
        }
    }
}

impl ChunkCmdSlab {
    #[inline(always)]
    pub fn clear(&mut self, cap: usize) {
        self.count = 0;
        self.cap = cap.min(L4_MAX_CMDS_PER_CHUNK_DA);
        self.min_id = u32::MAX;
        self.max_id = 0;
        self.max_seq = 0;
        self.overflowed = false;
    }

    /// Commits the emission-order prefix `0..cap` (program order, then lane). The rest is dropped and
    /// `overflowed` quarantines the job.
    #[inline(always)]
    pub fn push_clamped(&mut self, cmd: SimCmd32) {
        let idx = self.count;
        if idx < self.cap {
            self.cmds[idx] = cmd;
            self.count = idx + 1;
            if cmd.target_id < self.min_id {
                self.min_id = cmd.target_id;
            }
            if cmd.target_id > self.max_id {
                self.max_id = cmd.target_id;
            }
            let seq = cmd.lane_seq & 0x3FF;
            if seq > self.max_seq {
                self.max_seq = seq;
            }
        } else {
            self.overflowed = true;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChunkReduction {
    pub sum_threat_q: i64,
    pub sum_dmg_q: i64,
    pub alive_count: i64,
    pub sum_hp_f32: f32,
    pub fuel_used: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldReductions {
    pub sum_threat_q: i64,
    pub sum_dmg_q: i64,
    pub alive_count: i64,
    pub sum_hp_f32: f32,
    pub total_fuel_used: u64,
    pub quarantined_until_tick: u64,
}

pub struct ChunkSlot<C = ChunkSoA64> {
    pub chunk_idx: u16,
    pub active_lanes: u8,
    pub soa: C,
    pub slab: ChunkCmdSlab,
    pub red: ChunkReduction,
    pub dispatches: u64, // instructions that the VM dispatched in the last run; a 2-word op is one
}

impl<C> ChunkSlot<C> {
    pub fn with_columns(soa: C) -> Self {
        Self {
            chunk_idx: 0,
            active_lanes: CHUNK_LANES as u8,
            soa,
            slab: ChunkCmdSlab::default(),
            red: ChunkReduction::default(),
            dispatches: 0,
        }
    }

    /// The kernel names an opcode or a table that the executor lacks. Nothing of the chunk is committed.
    #[cold]
    fn fault(&mut self, cap: usize) {
        self.slab.clear(cap);
        self.slab.overflowed = true;
        self.red = ChunkReduction::default();
        self.dispatches = 0;
    }
}

impl Default for ChunkSlot {
    fn default() -> Self {
        Self::with_columns(ChunkSoA64::default())
    }
}

#[inline(always)]
fn lane_mask(active_lanes: u8) -> u64 {
    if usize::from(active_lanes) >= CHUNK_LANES { u64::MAX } else { (1u64 << active_lanes) - 1 }
}

#[inline]
pub fn lane_tree_sum_f32(vals: &[f32; CHUNK_LANES], active_mask: u64) -> f32 {
    let mut s = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        if ((active_mask >> i) & 1) != 0 {
            s[i] = vals[i];
        }
    }
    let mut width = CHUNK_LANES / 2;
    while width >= 1 {
        for i in 0..width {
            s[i] = s[i] + s[i + width];
        }
        width >>= 1;
    }
    canon_f32(s[0])
}

#[inline]
pub fn binary_tree_reduce_i64(mut vals: [i64; L4_NUM_CHUNKS]) -> i64 {
    let mut width = L4_NUM_CHUNKS / 2;
    while width >= 1 {
        for i in 0..width {
            vals[i] = vals[i].wrapping_add(vals[i + width]);
        }
        width >>= 1;
    }
    vals[0]
}

#[inline]
pub fn binary_tree_reduce_f32(mut vals: [f32; L4_NUM_CHUNKS]) -> f32 {
    let mut width = L4_NUM_CHUNKS / 2;
    while width >= 1 {
        for i in 0..width {
            vals[i] = vals[i] + vals[i + width];
        }
        width >>= 1;
    }
    canon_f32(vals[0])
}

#[inline(always)]
fn fnv1a_bytes(mut h: u64, data: &[u8]) -> u64 {
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211u64);
    }
    h
}

pub fn hash_seeker_slice(entities: &[SeekerState48]) -> u64 {
    let mut h = 14695981039346656037u64;
    for e in entities {
        h = fnv1a_bytes(h, &canon_f32_bits(e.pos_x).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(e.pos_y).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(e.pos_z).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(e.vel_x).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(e.vel_y).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(e.vel_z).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(e.hp).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(e.armor).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(e.penetration).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(e.speed_limit).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(e.threat_acc).to_le_bytes());
        h = fnv1a_bytes(h, &e.entity_id.to_le_bytes());
    }
    h
}

pub fn hash_sim_cmds(cmds: &[SimCmd32]) -> u64 {
    let mut h = 14695981039346656037u64;
    h = fnv1a_bytes(h, &(cmds.len() as u64).to_le_bytes());
    for c in cmds {
        h = fnv1a_bytes(h, &c.target_id.to_le_bytes());
        h = fnv1a_bytes(h, &c.src_chunk.to_le_bytes());
        h = fnv1a_bytes(h, &c.lane_seq.to_le_bytes());
        h = fnv1a_bytes(h, &c.kind.to_le_bytes());
        h = fnv1a_bytes(h, &c.flags.to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(c.val0).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(c.val1).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(c.px).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(c.py).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(c.pz).to_le_bytes());
    }
    h
}

pub fn hash_stage_cmds(cmds: &[StageCmd32]) -> u64 {
    let mut h = 14695981039346656037u64;
    h = fnv1a_bytes(h, &(cmds.len() as u64).to_le_bytes());
    for c in cmds {
        h = fnv1a_bytes(h, &c.op.to_le_bytes());
        h = fnv1a_bytes(h, &c.flags.to_le_bytes());
        h = fnv1a_bytes(h, &c.target_id.to_le_bytes());
        h = fnv1a_bytes(h, &c.sort_key.to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(c.px).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(c.py).to_le_bytes());
        h = fnv1a_bytes(h, &canon_f32_bits(c.pz).to_le_bytes());
        h = fnv1a_bytes(h, &c.aux0.to_le_bytes());
        h = fnv1a_bytes(h, &c.aux1.to_le_bytes());
    }
    h
}

/// Deterministic initial L4 entity dataset (bijectively scrambled `entity_id` across chunks).
pub fn generate_l4_entities(count: usize) -> Vec<SeekerState48> {
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let h0 = (i as u32).wrapping_mul(1664525).wrapping_add(1013904223);
        let h1 = h0.wrapping_mul(1664525).wrapping_add(1013904223);
        let h2 = h1.wrapping_mul(1664525).wrapping_add(1013904223);
        let h3 = h2.wrapping_mul(1664525).wrapping_add(1013904223);
        let u01 = |h: u32| -> f32 { (((h >> 8) & 0xFFFF) as f32) * (1.0f32 / 65536.0f32) };
        let entity_id = 10000u32 + (((i as u32).wrapping_mul(2657)) & 4095);
        out.push(SeekerState48 {
            pos_x: canon_f32((u01(h0) - 0.5) * 200.0),
            pos_y: canon_f32((u01(h1) - 0.5) * 60.0),
            pos_z: canon_f32((u01(h2) - 0.5) * 200.0),
            vel_x: canon_f32((u01(h3) - 0.5) * 32.0),
            vel_y: canon_f32((u01(h0 ^ 0x5A5A_5A5A) - 0.5) * 16.0),
            vel_z: canon_f32((u01(h1 ^ 0xA5A5_A5A5) - 0.5) * 32.0),
            hp: canon_f32(40.0 + u01(h2 ^ 0x3C3C_3C3C) * 160.0),
            armor: canon_f32(10.0 + u01(h3 ^ 0xC3C3_C3C3) * 140.0),
            penetration: canon_f32(5.0 + u01(h0 ^ 0x9696_9696) * 75.0),
            speed_limit: canon_f32(16.0 + u01(h1 ^ 0x6969_6969) * 32.0),
            threat_acc: canon_f32(u01(h2 ^ 0x1234_5678) * 100.0),
            entity_id,
        });
    }
    out
}

/// Shared L4 uniforms (exact binary floats where possible).
#[derive(Clone, Copy)]
pub struct SimUniforms {
    pub vals: [f32; 32],
    pub world_seed: u64,
    pub job_stream_id: u64,
    pub sim_tick: u64, // the gameplay index of the job, never the control index
}

impl SimUniforms {
    /// The host sets the job stream from the job ID; the kernel cannot choose it.
    pub fn for_job(job_id: u32) -> Self {
        Self { job_stream_id: kernel_job_stream(job_id), ..Self::default() }
    }

    fn philox_key(&self) -> [u32; 2] {
        let key = self.world_seed ^ self.job_stream_id;
        [key as u32, (key >> 32) as u32]
    }
}

/// Job IDs of the gates: the L4 seeker, the L5 flock and the confirmed-only pass of K2.
const JOB_SEEKER: u32 = 1;
const JOB_FLOCK: u32 = 2;
const JOB_CONFIRMED: u32 = 3;

const U_ONE: u8 = 1;
const U_TX: u8 = 2;
const U_TY: u8 = 3;
const U_TZ: u8 = 4;
const U_FX: u8 = 5;
const U_FY: u8 = 6;
const U_FZ: u8 = 7;
const U_FVX: u8 = 8;
const U_FVY: u8 = 9;
const U_FVZ: u8 = 10;
const U_HX: u8 = 11;
const U_HY: u8 = 12;
const U_HZ: u8 = 13;
const U_DT: u8 = 14;
const U_EPS: u8 = 15;
const U_SEEK_GAIN: u8 = 16;
const U_COH_GAIN: u8 = 17;
const U_ALIGN_GAIN: u8 = 18;
const U_SEP_RADIUS: u8 = 19;
const U_SEP_GAIN: u8 = 20;
const U_DRAG: u8 = 21;
const U_HAZARD_RADIUS: u8 = 22;
const U_INV_HAZARD_RADIUS: u8 = 23;
const U_HAZARD_BASE_DMG: u8 = 24;
const U_ARMOR_K: u8 = 25;
const U_ABLATION_RATE: u8 = 26;
const U_ALERT_RADIUS: u8 = 27;
const U_INV_ALERT_RADIUS: u8 = 28;
const U_THREAT_PROX_SCALE: u8 = 29;
const U_THREAT_DMG_SCALE: u8 = 30;
const U_THREAT_DECAY: u8 = 31;

impl Default for SimUniforms {
    fn default() -> Self {
        let mut vals = [0.0f32; 32];
        vals[0] = 0.0;
        vals[U_ONE as usize] = 1.0;
        vals[U_TX as usize] = 24.0;
        vals[U_TY as usize] = 4.0;
        vals[U_TZ as usize] = -18.0;
        vals[U_FX as usize] = -8.0;
        vals[U_FY as usize] = 2.0;
        vals[U_FZ as usize] = 12.0;
        vals[U_FVX as usize] = 6.0;
        vals[U_FVY as usize] = 0.5;
        vals[U_FVZ as usize] = -4.0;
        vals[U_HX as usize] = 0.0;
        vals[U_HY as usize] = 0.0;
        vals[U_HZ as usize] = 0.0;
        vals[U_DT as usize] = 0.015625;
        vals[U_EPS as usize] = 0.0001220703125;
        vals[U_SEEK_GAIN as usize] = 18.0;
        vals[U_COH_GAIN as usize] = 0.75;
        vals[U_ALIGN_GAIN as usize] = 1.25;
        vals[U_SEP_RADIUS as usize] = 64.0;
        vals[U_SEP_GAIN as usize] = 2.5;
        vals[U_DRAG as usize] = 0.984375;
        vals[U_HAZARD_RADIUS as usize] = 80.0;
        vals[U_INV_HAZARD_RADIUS as usize] = 0.0125;
        vals[U_HAZARD_BASE_DMG as usize] = 48.0;
        vals[U_ARMOR_K as usize] = 100.0;
        vals[U_ABLATION_RATE as usize] = 0.125;
        vals[U_ALERT_RADIUS as usize] = 96.0;
        vals[U_INV_ALERT_RADIUS as usize] = 1.0f32 / 96.0f32;
        vals[U_THREAT_PROX_SCALE as usize] = 40.0;
        vals[U_THREAT_DMG_SCALE as usize] = 2.5;
        vals[U_THREAT_DECAY as usize] = 0.96875;
        Self {
            vals,
            world_seed: 0x5A99_410E_0000_5401,
            job_stream_id: kernel_job_stream(JOB_SEEKER),
            sim_tick: 1,
        }
    }
}

// ============================================================================
// 5. Outlined 64-Lane Auto-Vectorizable SIMD Micro-Kernels (0 unsafe, 0 FMA)
// ============================================================================

#[inline(always)]
fn read_f32_reg(rf: &VmRegisterFile, r: usize) -> [f32; CHUNK_LANES] {
    let raw = &rf.vregs[r];
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = f32::from_bits(raw[i]);
    }
    out
}

#[inline(always)]
fn write_f32_reg(rf: &mut VmRegisterFile, r: usize, vals: &[f32; CHUNK_LANES]) {
    let out = &mut rf.vregs[r];
    for i in 0..CHUNK_LANES {
        out[i] = vals[i].to_bits();
    }
}

#[inline(never)]
fn kern_vadd(rf: &mut VmRegisterFile, d: usize, a: usize, b: usize) {
    let va = read_f32_reg(rf, a);
    let vb = read_f32_reg(rf, b);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = va[i] + vb[i];
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vsub(rf: &mut VmRegisterFile, d: usize, a: usize, b: usize) {
    let va = read_f32_reg(rf, a);
    let vb = read_f32_reg(rf, b);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = va[i] - vb[i];
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vmul(rf: &mut VmRegisterFile, d: usize, a: usize, b: usize) {
    let va = read_f32_reg(rf, a);
    let vb = read_f32_reg(rf, b);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = va[i] * vb[i];
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vdiv(rf: &mut VmRegisterFile, d: usize, a: usize, b: usize) {
    let va = read_f32_reg(rf, a);
    let vb = read_f32_reg(rf, b);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = va[i] / vb[i];
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vadd_s(rf: &mut VmRegisterFile, d: usize, a: usize, s: f32) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = va[i] + s;
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vsub_s(rf: &mut VmRegisterFile, d: usize, a: usize, s: f32) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = va[i] - s;
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vrsub_s(rf: &mut VmRegisterFile, d: usize, s: f32, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = s - va[i];
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vmul_s(rf: &mut VmRegisterFile, d: usize, a: usize, s: f32) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = va[i] * s;
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vrdiv_s(rf: &mut VmRegisterFile, d: usize, s: f32, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = s / va[i];
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vmin_s(rf: &mut VmRegisterFile, d: usize, a: usize, s: f32) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_min_f32(va[i], s);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vmax_zero(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_max_f32(va[i], 0.0f32);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vsqrt(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = va[i].sqrt();
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vrcp_sqrt(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = 1.0f32 / va[i].sqrt();
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vsin(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_sin_f32(va[i]);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vcos(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_cos_f32(va[i]);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vatan2(rf: &mut VmRegisterFile, d: usize, y: usize, x: usize) {
    let vy = read_f32_reg(rf, y);
    let vx = read_f32_reg(rf, x);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_atan2_f32(vy[i], vx[i]);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vphilox_unit(
    rf: &mut VmRegisterFile,
    d: usize,
    id_reg: usize,
    draw_idx: u32,
    uniforms: &SimUniforms,
) {
    let key = uniforms.philox_key();
    let t_lo = uniforms.sim_tick as u32;
    let t_hi = (uniforms.sim_tick >> 32) as u32;
    let ids = rf.vregs[id_reg];
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = philox_unit_f32([t_lo, t_hi, ids[i], draw_idx], key);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vcmp_lt_s(rf: &mut VmRegisterFile, md: usize, a: usize, s: f32) {
    let va = read_f32_reg(rf, a);
    let active = rf.m_bits[0];
    let mut bits = 0u64;
    let mb = &mut rf.m_bytes[md];
    for i in 0..CHUNK_LANES {
        let on = (((active >> i) & 1) != 0) && (va[i] < s);
        mb[i] = if on { 1 } else { 0 };
        if on {
            bits |= 1u64 << i;
        }
    }
    rf.m_bits[md] = bits;
}

#[inline(never)]
fn kern_vcmp_gt_s(rf: &mut VmRegisterFile, md: usize, a: usize, s: f32) {
    let va = read_f32_reg(rf, a);
    let active = rf.m_bits[0];
    let mut bits = 0u64;
    let mb = &mut rf.m_bytes[md];
    for i in 0..CHUNK_LANES {
        let on = (((active >> i) & 1) != 0) && (va[i] > s);
        mb[i] = if on { 1 } else { 0 };
        if on {
            bits |= 1u64 << i;
        }
    }
    rf.m_bits[md] = bits;
}

#[inline(never)]
fn kern_vselect_zero(rf: &mut VmRegisterFile, d: usize, m: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mb = rf.m_bytes[m];
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = if mb[i] != 0 { va[i] } else { 0.0f32 };
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vmin(rf: &mut VmRegisterFile, d: usize, a: usize, b: usize) {
    let va = read_f32_reg(rf, a);
    let vb = read_f32_reg(rf, b);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_min_f32(va[i], vb[i]);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vmax(rf: &mut VmRegisterFile, d: usize, a: usize, b: usize) {
    let va = read_f32_reg(rf, a);
    let vb = read_f32_reg(rf, b);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_max_f32(va[i], vb[i]);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vfloor(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_floor_f32(va[i]);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vceil(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_ceil_f32(va[i]);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vtrunc(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_trunc_f32(va[i]);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vround_even(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_round_ties_even_f32(va[i]);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vdeadband(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = det_deadband_2m52_f32(va[i]);
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vcvt_f32_i32_sat(rf: &mut VmRegisterFile, d: usize, a: usize) {
    let va = read_f32_reg(rf, a);
    let out = &mut rf.vregs[d];
    for i in 0..CHUNK_LANES {
        out[i] = det_cvt_f32_i32_sat(va[i]) as u32;
    }
}

#[inline(never)]
fn kern_vphilox_u32(
    rf: &mut VmRegisterFile,
    d: usize,
    id_reg: usize,
    draw_idx: u32,
    uniforms: &SimUniforms,
) {
    let key = uniforms.philox_key();
    let t_lo = uniforms.sim_tick as u32;
    let t_hi = (uniforms.sim_tick >> 32) as u32;
    let ids = rf.vregs[id_reg];
    let out = &mut rf.vregs[d];
    for i in 0..CHUNK_LANES {
        out[i] = philox4x32_10([t_lo, t_hi, ids[i], draw_idx], key)[0];
    }
}

#[inline(never)]
fn kern_vcmp_lt(rf: &mut VmRegisterFile, md: usize, a: usize, b: usize) {
    let va = read_f32_reg(rf, a);
    let vb = read_f32_reg(rf, b);
    let active = rf.m_bits[0];
    let mut bits = 0u64;
    let mb = &mut rf.m_bytes[md];
    for i in 0..CHUNK_LANES {
        let on = (((active >> i) & 1) != 0) && (va[i] < vb[i]);
        mb[i] = if on { 1 } else { 0 };
        if on {
            bits |= 1u64 << i;
        }
    }
    rf.m_bits[md] = bits;
}

#[inline(never)]
fn kern_vselect(rf: &mut VmRegisterFile, d: usize, m: usize, a: usize, b: usize) {
    let va = read_f32_reg(rf, a);
    let vb = read_f32_reg(rf, b);
    let mb = rf.m_bytes[m];
    let mut out = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        out[i] = if mb[i] != 0 { va[i] } else { vb[i] };
    }
    write_f32_reg(rf, d, &out);
}

#[inline(never)]
fn kern_vspatial_probe_dist(
    rf: &mut VmRegisterFile,
    d: usize,
    a: usize,
    radius: f32,
    uniforms: &SimUniforms,
) {
    let px = read_f32_reg(rf, a);
    let py = read_f32_reg(rf, a + 1);
    let pz = read_f32_reg(rf, a + 2);
    let tx = uniforms.vals[U_TX as usize];
    let ty = uniforms.vals[U_TY as usize];
    let tz = uniforms.vals[U_TZ as usize];
    let eps = uniforms.vals[U_EPS as usize];
    let r2 = if radius >= 0.0 { radius * radius } else { -1.0 };
    let mut dist = [0.0f32; CHUNK_LANES];
    let mut hit = [0.0f32; CHUNK_LANES];
    for i in 0..CHUNK_LANES {
        let dx = tx - px[i];
        let dy = ty - py[i];
        let dz = tz - pz[i];
        let d2 = dx * dx + dy * dy + dz * dz;
        dist[i] = canon_f32((d2 + eps).sqrt());
        hit[i] = if d2 <= r2 { 1.0f32 } else { 0.0f32 };
    }
    write_f32_reg(rf, d, &dist);
    write_f32_reg(rf, d + 1, &hit);
}

#[inline(never)]
fn kern_vstore_canon(dst: &mut [f32; CHUNK_LANES], rf: &VmRegisterFile, s: usize) {
    let active = rf.m_bits[0];
    let raw = &rf.vregs[s];
    for i in 0..CHUNK_LANES {
        if ((active >> i) & 1) != 0 {
            dst[i] = canon_f32(f32::from_bits(raw[i]));
        }
    }
}

// ============================================================================
// 6. L4 `SimKernelVM` Executor & Native `KernelAot` Baseline (Gate K1)
// ============================================================================

/// Execute verified L4 `KernelOp8` bytecode on one 64-lane `ChunkSlot`.
#[inline]
pub fn execute_l4_chunk_vm<C: KernelColumns>(
    slot: &mut ChunkSlot<C>,
    kernel: &VerifiedKernel,
    uniforms: &SimUniforms,
    rf: &mut VmRegisterFile,
    cmd_cap: usize,
) {
    execute_chunk(slot, kernel, uniforms, rf, cmd_cap, None);
}

#[inline(never)]
fn execute_chunk<C: KernelColumns>(
    slot: &mut ChunkSlot<C>,
    kernel: &VerifiedKernel,
    uniforms: &SimUniforms,
    rf: &mut VmRegisterFile,
    cmd_cap: usize,
    mut tree_inputs: Option<&mut [f32; CHUNK_LANES]>,
) {
    slot.slab.clear(cmd_cap);
    slot.red = ChunkReduction::default();
    slot.dispatches = 0;
    // Checked before the first instruction, so a faulted chunk keeps its columns
    if kernel.op_set & !L4_OPS != 0 || kernel.header.schema_bundle_hash != C::SCHEMA {
        return slot.fault(cmd_cap);
    }

    let active_mask = lane_mask(slot.active_lanes) & slot.soa.occupied();
    rf.m_bits[0] = active_mask;
    for i in 0..CHUNK_LANES {
        rf.m_bytes[0][i] = if ((active_mask >> i) & 1) != 0 { 1 } else { 0 };
    }
    for i in 0..32 {
        rf.uniforms[i] = uniforms.vals[i].to_bits();
    }

    let ops = &kernel.ops;
    let mut loop_sp: usize = 0;
    let mut pc: usize = 0;
    let mut fuel_used: u32 = 0;
    let fuel_cap: u32 = kernel.header.chunk_fuel_cap;
    let mut dispatches = 0u64;

    while pc < ops.len() {
        let ins = ops[pc];
        dispatches += 1;
        match ins.op {
            OP_HALT => break,
            OP_VFUEL_BLOCK => {
                let next_fuel = fuel_used.saturating_add(ins.imm32);
                if next_fuel > fuel_cap {
                    fuel_used = fuel_cap;
                    slot.slab.overflowed = true;
                    break;
                }
                fuel_used = next_fuel;
            }
            OP_VLOAD_F32 => {
                let d = (ins.dst as usize) & 31;
                let Some(src) = slot.soa.f32_lane(ins.b) else {
                    return slot.fault(cmd_cap);
                };
                for i in 0..CHUNK_LANES {
                    rf.vregs[d][i] = if ((active_mask >> i) & 1) != 0 {
                        src[i].to_bits()
                    } else {
                        0u32
                    };
                }
            }
            OP_VLOAD_U32 => {
                let d = (ins.dst as usize) & 31;
                let Some(src) = slot.soa.load_u32(ins.b) else {
                    return slot.fault(cmd_cap);
                };
                for i in 0..CHUNK_LANES {
                    rf.vregs[d][i] = if ((active_mask >> i) & 1) != 0 { src[i] } else { 0u32 };
                }
            }
            OP_VSTORE_F32 => {
                let s = (ins.dst as usize) & 31;
                let Some(dst_arr) = slot.soa.f32_lane_mut(ins.b) else {
                    return slot.fault(cmd_cap);
                };
                kern_vstore_canon(dst_arr, rf, s);
            }
            OP_VSPLAT_UNIFORM => {
                let bits = rf.uniforms[(ins.imm32 as usize) & 31];
                rf.vregs[(ins.dst as usize) & 31] = [bits; CHUNK_LANES];
            }
            OP_VSPLAT_IMM => {
                rf.vregs[(ins.dst as usize) & 31] = [ins.imm32; CHUNK_LANES];
            }
            OP_VADD_F32 => kern_vadd(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, (ins.b as usize) & 31),
            OP_VSUB_F32 => kern_vsub(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, (ins.b as usize) & 31),
            OP_VMUL_F32 => kern_vmul(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, (ins.b as usize) & 31),
            OP_VDIV_F32 => kern_vdiv(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, (ins.b as usize) & 31),
            OP_VMIN_F32 => kern_vmin(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, (ins.b as usize) & 31),
            OP_VMAX_F32 => kern_vmax(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, (ins.b as usize) & 31),
            OP_VADD_U => kern_vadd_s(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, uniforms.vals[(ins.b as usize) & 31]),
            OP_VSUB_U => kern_vsub_s(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, uniforms.vals[(ins.b as usize) & 31]),
            OP_VRSUB_U => kern_vrsub_s(rf, (ins.dst as usize) & 31, uniforms.vals[(ins.b as usize) & 31], (ins.a as usize) & 31),
            OP_VMUL_U => kern_vmul_s(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, uniforms.vals[(ins.b as usize) & 31]),
            OP_VRDIV_U => kern_vrdiv_s(rf, (ins.dst as usize) & 31, uniforms.vals[(ins.b as usize) & 31], (ins.a as usize) & 31),
            OP_VMIN_IMM => kern_vmin_s(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, f32::from_bits(ins.imm32)),
            OP_VMAX_ZERO => kern_vmax_zero(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VSQRT_F32 => kern_vsqrt(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VRCP_SQRT_F32 => kern_vrcp_sqrt(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VSIN_F32 => kern_vsin(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VCOS_F32 => kern_vcos(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VATAN2_F32 => kern_vatan2(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, (ins.b as usize) & 31),
            OP_VFLOOR_F32 => kern_vfloor(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VCEIL_F32 => kern_vceil(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VTRUNC_F32 => kern_vtrunc(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VROUND_EVEN_F32 => kern_vround_even(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VDEADBAND_2M52 => kern_vdeadband(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VCVT_F32_I32_SAT => kern_vcvt_f32_i32_sat(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VPHILOX_U32 => kern_vphilox_u32(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, ins.imm32, uniforms),
            OP_VPHILOX_UNIT_F32 => kern_vphilox_unit(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, ins.imm32, uniforms),
            OP_VCMP_LT => kern_vcmp_lt(rf, (ins.dst as usize) & 7, (ins.a as usize) & 31, (ins.b as usize) & 31),
            OP_VCMP_LT_U => kern_vcmp_lt_s(rf, (ins.dst as usize) & 7, (ins.a as usize) & 31, uniforms.vals[(ins.b as usize) & 31]),
            OP_VCMP_LT_IMM => kern_vcmp_lt_s(rf, (ins.dst as usize) & 7, (ins.a as usize) & 31, f32::from_bits(ins.imm32)),
            OP_VCMP_GT_IMM => kern_vcmp_gt_s(rf, (ins.dst as usize) & 7, (ins.a as usize) & 31, f32::from_bits(ins.imm32)),
            OP_VMASK_AND => {
                let d = (ins.dst as usize) & 7;
                let ma = (ins.a as usize) & 7;
                let mb = (ins.b as usize) & 7;
                let bits = rf.m_bits[ma] & rf.m_bits[mb] & active_mask;
                rf.m_bits[d] = bits;
                for i in 0..CHUNK_LANES {
                    rf.m_bytes[d][i] = if ((bits >> i) & 1) != 0 { 1 } else { 0 };
                }
            }
            OP_VSELECT => kern_vselect(rf, (ins.dst as usize) & 31, (ins.imm32 as usize) & 7, (ins.a as usize) & 31, (ins.b as usize) & 31),
            OP_VSELECT_ZERO => kern_vselect_zero(rf, (ins.dst as usize) & 31, (ins.b as usize) & 7, (ins.a as usize) & 31),
            OP_VLOOP_BEGIN => {
                rf.loop_stack[loop_sp] = LoopFrame16 {
                    start_pc: (pc + 1) as u16,
                    end_pc: ins.imm32 as u16,
                    remaining: ins.b as u16,
                    frame_id: ins.a as u16,
                    saved_active: rf.m_bits[0],
                };
                loop_sp += 1;
            }
            OP_VLOOP_END => {
                let top = &mut rf.loop_stack[loop_sp - 1];
                top.remaining -= 1;
                if top.remaining > 0 {
                    pc = top.start_pc as usize;
                    continue;
                } else {
                    loop_sp -= 1;
                }
            }
            OP_VSKIP_IF_MASK_ZERO => {
                if rf.m_bits[(ins.a as usize) & 7] == 0 {
                    pc = ins.imm32 as usize;
                    continue;
                }
            }
            OP_VSPATIAL_PROBE_DIST => {
                let aux = ops[pc + 1];
                let radius = if aux.imm32 == 0 { uniforms.vals[U_ALERT_RADIUS as usize] } else { f32::from_bits(aux.imm32) };
                kern_vspatial_probe_dist(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, radius, uniforms);
                pc += 1;
            }
            OP_VREDUCE_SUM_I64 => {
                let vs = read_f32_reg(rf, (ins.a as usize) & 31);
                let scale = f32::from_bits(ins.imm32);
                let mut acc = 0i64;
                for i in 0..CHUNK_LANES {
                    if ((active_mask >> i) & 1) != 0 {
                        acc = acc.wrapping_add(det_cvt_f32_i32_sat(vs[i] * scale) as i64);
                    }
                }
                match ins.dst {
                    0 => slot.red.sum_threat_q = slot.red.sum_threat_q.wrapping_add(acc),
                    1 => slot.red.sum_dmg_q = slot.red.sum_dmg_q.wrapping_add(acc),
                    _ => slot.red.alive_count = slot.red.alive_count.wrapping_add(acc),
                }
            }
            OP_VREDUCE_COUNT_MASK => {
                let cnt = (rf.m_bits[(ins.a as usize) & 7] & active_mask).count_ones() as i64;
                match ins.dst {
                    0 => slot.red.sum_threat_q = slot.red.sum_threat_q.wrapping_add(cnt),
                    1 => slot.red.sum_dmg_q = slot.red.sum_dmg_q.wrapping_add(cnt),
                    _ => slot.red.alive_count = slot.red.alive_count.wrapping_add(cnt),
                }
            }
            OP_VREDUCE_TREE_SUM_F32 => {
                let vs = read_f32_reg(rf, (ins.a as usize) & 31);
                // This op overwrites its sole output. No op reads it, so a packed
                // job need retain only the last inputs, before the register changes.
                if let Some(inputs) = tree_inputs.as_deref_mut() {
                    *inputs = vs;
                } else {
                    slot.red.sum_hp_f32 = lane_tree_sum_f32(&vs, active_mask);
                }
            }
            OP_VEMIT_SIM_CMD => {
                let aux = ops[pc + 1];
                let mbits = rf.m_bits[(ins.dst as usize) & 7] & active_mask;
                if mbits != 0 {
                    let kind = (ins.imm32 & 0xFFFF) as u16;
                    let seq = ((ins.imm32 >> 16) & 0x3FF) as u16;
                    let v0 = &rf.vregs[(ins.a as usize) & 31];
                    let v1 = &rf.vregs[(ins.b as usize) & 31];
                    let rx = &rf.vregs[(aux.dst as usize) & 31];
                    let ry = &rf.vregs[(aux.a as usize) & 31];
                    let rz = &rf.vregs[(aux.b as usize) & 31];
                    let ids = &rf.vregs[(aux.imm32 as usize) & 31];
                    let mut m = mbits;
                    while m != 0 {
                        let i = m.trailing_zeros() as usize;
                        m &= m - 1;
                        slot.slab.push_clamped(SimCmd32 {
                            target_id: ids[i],
                            src_chunk: slot.chunk_idx,
                            lane_seq: ((i as u16) << 10) | seq,
                            kind,
                            flags: 0,
                            val0: canon_f32(f32::from_bits(v0[i])),
                            val1: canon_f32(f32::from_bits(v1[i])),
                            px: canon_f32(f32::from_bits(rx[i])),
                            py: canon_f32(f32::from_bits(ry[i])),
                            pz: canon_f32(f32::from_bits(rz[i])),
                        });
                    }
                }
                pc += 1;
            }
            _ => return slot.fault(cmd_cap),
        }
        pc += 1;
    }
    slot.red.fuel_used = fuel_used;
    slot.dispatches = dispatches;
}

/// Compile the full L4 AAA Homing-Seeker + Boid + Armor-Pen + Threat + Minimax Trig + Philox + Loop kernel.
pub fn compile_l4_seeker_kernel(max_cmds_da: u16, max_cmds_mc: u16, is_ugc: bool) -> VerifiedKernel {
    let mut ops = Vec::with_capacity(180);
    // Block 0: Load + Homing + Boid + Separation + Trig jitter + Philox
    ops.push(KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 96));

    // Load 11 f32 fields into R0..R10 + entity_id (u32) into R29
    for f in 0..11u8 {
        ops.push(KernelOp8::new(OP_VLOAD_F32, f, 0, f, 0));
    }
    ops.push(KernelOp8::new(OP_VLOAD_U32, 29, 0, 11, 0));

    // Homing-seeker guidance toward (tx, ty, tz)
    ops.push(KernelOp8::new(OP_VRSUB_U, 11, 0, U_TX, 0));
    ops.push(KernelOp8::new(OP_VRSUB_U, 12, 1, U_TY, 0));
    ops.push(KernelOp8::new(OP_VRSUB_U, 13, 2, U_TZ, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 14, 11, 11, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 16, 12, 12, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 17, 13, 13, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 14, 14, 16, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 14, 14, 17, 0));
    ops.push(KernelOp8::new(OP_VADD_U, 14, 14, U_EPS, 0));
    ops.push(KernelOp8::new(OP_VSQRT_F32, 15, 14, 0, 0)); // R15 = dist
    ops.push(KernelOp8::new(OP_VRDIV_U, 16, 15, U_ONE, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 17, 16, U_SEEK_GAIN, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 18, 11, 17, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 19, 12, 17, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 20, 13, 17, 0));

    // Deterministic azimuth + Philox weave impulse (exercises VSIN, VCOS, VATAN2, VPHILOX_UNIT_F32!)
    ops.push(KernelOp8::new(OP_VATAN2_F32, 24, 13, 11, 0)); // R24 = atan2(dz, dx)
    ops.push(KernelOp8::new(OP_VSIN_F32, 25, 24, 0, 0));
    ops.push(KernelOp8::new(OP_VCOS_F32, 26, 24, 0, 0));
    ops.push(KernelOp8::new(OP_VPHILOX_UNIT_F32, 27, 29, 0, 0)); // R27 = Philox4x32-10 [0,1)
    ops.push(KernelOp8::new(OP_VSPLAT_IMM, 28, 0, 0, 0.5f32.to_bits()));
    ops.push(KernelOp8::new(OP_VSUB_F32, 27, 27, 28, 0)); // [-0.5, 0.5)
    ops.push(KernelOp8::new(OP_VMUL_F32, 25, 25, 27, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 26, 26, 27, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 18, 18, 25, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 20, 20, 26, 0));

    // Boid cohesion + alignment
    ops.push(KernelOp8::new(OP_VRSUB_U, 11, 0, U_FX, 0));
    ops.push(KernelOp8::new(OP_VRSUB_U, 12, 1, U_FY, 0));
    ops.push(KernelOp8::new(OP_VRSUB_U, 13, 2, U_FZ, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 11, 11, U_COH_GAIN, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 12, 12, U_COH_GAIN, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 13, 13, U_COH_GAIN, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 18, 18, 11, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 19, 19, 12, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 20, 20, 13, 0));

    ops.push(KernelOp8::new(OP_VRSUB_U, 11, 3, U_FVX, 0));
    ops.push(KernelOp8::new(OP_VRSUB_U, 12, 4, U_FVY, 0));
    ops.push(KernelOp8::new(OP_VRSUB_U, 13, 5, U_FVZ, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 11, 11, U_ALIGN_GAIN, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 12, 12, U_ALIGN_GAIN, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 13, 13, U_ALIGN_GAIN, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 18, 18, 11, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 19, 19, 12, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 20, 20, 13, 0));

    // Hazard separation
    ops.push(KernelOp8::new(OP_VSUB_U, 11, 0, U_HX, 0));
    ops.push(KernelOp8::new(OP_VSUB_U, 12, 1, U_HY, 0));
    ops.push(KernelOp8::new(OP_VSUB_U, 13, 2, U_HZ, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 14, 11, 11, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 16, 12, 12, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 17, 13, 13, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 14, 14, 16, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 14, 14, 17, 0));
    ops.push(KernelOp8::new(OP_VADD_U, 14, 14, U_EPS, 0));
    ops.push(KernelOp8::new(OP_VSQRT_F32, 21, 14, 0, 0)); // R21 = hdist
    ops.push(KernelOp8::new(OP_VRDIV_U, 22, 21, U_ONE, 0));
    ops.push(KernelOp8::new(OP_VCMP_LT_U, 1, 21, U_SEP_RADIUS, 0));
    ops.push(KernelOp8::new(OP_VRSUB_U, 16, 21, U_SEP_RADIUS, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 16, 16, U_SEP_GAIN, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 16, 16, 22, 0));
    ops.push(KernelOp8::new(OP_VSELECT_ZERO, 17, 16, 1, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 11, 11, 17, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 12, 12, 17, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 13, 13, 17, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 18, 18, 11, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 19, 19, 12, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 20, 20, 13, 0));

    // Bounded 2-iteration velocity integration + drag sub-step loop (exercises VLOOP_BEGIN/END!)
    let loop_begin_pc = ops.len();
    ops.push(KernelOp8::new(OP_VLOOP_BEGIN, 0, 1, 2, 0)); // frame_id=1, max_iters=2
    ops.push(KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10));
    ops.push(KernelOp8::new(OP_VMUL_U, 11, 18, U_DT, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 12, 19, U_DT, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 13, 20, U_DT, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 3, 3, 11, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 4, 4, 12, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 5, 5, 13, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 3, 3, U_DRAG, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 4, 4, U_DRAG, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 5, 5, U_DRAG, 0));
    let loop_end_pc = ops.len();
    ops.push(KernelOp8::new(OP_VLOOP_END, 0, 1, 0, 0));
    ops[loop_begin_pc].imm32 = loop_end_pc as u32;

    // Post-loop fuel block: speed clamp + pos integrate + armor-pen damage + threat + emit
    ops.push(KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 64));
    ops.push(KernelOp8::new(OP_VMUL_F32, 14, 3, 3, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 16, 4, 4, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 17, 5, 5, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 14, 14, 16, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 14, 14, 17, 0));
    ops.push(KernelOp8::new(OP_VADD_U, 14, 14, U_EPS, 0));
    ops.push(KernelOp8::new(OP_VRCP_SQRT_F32, 16, 14, 0, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 17, 9, 16, 0));
    ops.push(KernelOp8::new(OP_VMIN_IMM, 17, 17, 0, 1.0f32.to_bits()));
    ops.push(KernelOp8::new(OP_VMUL_F32, 3, 3, 17, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 4, 4, 17, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 5, 5, 17, 0));

    ops.push(KernelOp8::new(OP_VMUL_U, 11, 3, U_DT, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 12, 4, U_DT, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 13, 5, U_DT, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 0, 0, 11, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 1, 1, 12, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 2, 2, 13, 0));

    // Armor-pen AoE damage + ablation + threat
    ops.push(KernelOp8::new(OP_VCMP_LT_U, 2, 21, U_HAZARD_RADIUS, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 14, 21, U_INV_HAZARD_RADIUS, 0));
    ops.push(KernelOp8::new(OP_VRSUB_U, 14, 14, U_ONE, 0));
    ops.push(KernelOp8::new(OP_VMAX_ZERO, 14, 14, 0, 0));
    ops.push(KernelOp8::new(OP_VSUB_F32, 16, 7, 8, 0));
    ops.push(KernelOp8::new(OP_VMAX_ZERO, 16, 16, 0, 0));
    ops.push(KernelOp8::new(OP_VADD_U, 17, 16, U_ARMOR_K, 0));
    ops.push(KernelOp8::new(OP_VRDIV_U, 17, 17, U_ARMOR_K, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 14, 14, U_HAZARD_BASE_DMG, 0));
    ops.push(KernelOp8::new(OP_VMUL_F32, 14, 14, 17, 0));
    ops.push(KernelOp8::new(OP_VSELECT_ZERO, 23, 14, 2, 0)); // R23 = dmg

    ops.push(KernelOp8::new(OP_VSUB_F32, 6, 6, 23, 0));
    ops.push(KernelOp8::new(OP_VMAX_ZERO, 6, 6, 0, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 14, 23, U_ABLATION_RATE, 0));
    ops.push(KernelOp8::new(OP_VSUB_F32, 7, 7, 14, 0));
    ops.push(KernelOp8::new(OP_VMAX_ZERO, 7, 7, 0, 0));

    ops.push(KernelOp8::new(OP_VRSUB_U, 14, 15, U_ALERT_RADIUS, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 14, 14, U_INV_ALERT_RADIUS, 0));
    ops.push(KernelOp8::new(OP_VMAX_ZERO, 14, 14, 0, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 14, 14, U_THREAT_PROX_SCALE, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 16, 23, U_THREAT_DMG_SCALE, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 14, 14, 16, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 10, 10, U_THREAT_DECAY, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 10, 10, 14, 0));
    ops.push(KernelOp8::new(OP_VMIN_IMM, 10, 10, 0, 10000.0f32.to_bits()));

    // Store modified columns (canonicalized + tail-masked)
    for f in [0u8, 1, 2, 3, 4, 5, 6, 7, 10] {
        ops.push(KernelOp8::new(OP_VSTORE_F32, f, 0, f, 0));
    }

    // Chunk reductions (tail-masked)
    ops.push(KernelOp8::new(OP_VREDUCE_SUM_I64, 0, 10, 0, 256.0f32.to_bits()));
    ops.push(KernelOp8::new(OP_VREDUCE_SUM_I64, 1, 23, 0, 256.0f32.to_bits()));
    ops.push(KernelOp8::new(OP_VCMP_GT_IMM, 3, 6, 0, 0.0f32.to_bits())); // m3 = nhp > 0
    ops.push(KernelOp8::new(OP_VREDUCE_COUNT_MASK, 2, 3, 0, 0));
    ops.push(KernelOp8::new(OP_VREDUCE_TREE_SUM_F32, 0, 6, 0, 0));

    // Command emissions (2-word ops with AUX_PAYLOAD)
    ops.push(KernelOp8::new(OP_VCMP_GT_IMM, 4, 23, 0, 1.0f32.to_bits())); // m4 = dmg > 1.0
    ops.push(KernelOp8::new(
        OP_VEMIT_SIM_CMD,
        4,
        23,
        6,
        (SIM_CMD_AOE_DAMAGE as u32) | (0u32 << 16),
    ));
    ops.push(KernelOp8::new(OP_AUX_PAYLOAD, 0, 1, 2, 29));

    ops.push(KernelOp8::new(OP_VCMP_LT_IMM, 5, 15, 0, 72.0f32.to_bits())); // m5 = dist < 72
    ops.push(KernelOp8::new(OP_VMASK_AND, 6, 5, 3, 0)); // m6 = dist < 72 && nhp > 0
    ops.push(KernelOp8::new(
        OP_VEMIT_SIM_CMD,
        6,
        15,
        10,
        (SIM_CMD_SEEKER_LOCK as u32) | (1u32 << 16),
    ));
    ops.push(KernelOp8::new(OP_AUX_PAYLOAD, 0, 1, 2, 29));

    ops.push(KernelOp8::new(OP_HALT, 0, 0, 0, 0));

    let worst_fuel = fill_bb_fuel_blocks(&mut ops);
    let header = SkernelHeader64 {
        magic: *b"SKRN",
        version: 1,
        flags: SKRN_FLAG_HAS_AOT_SYM | SKRN_FLAG_USES_RNG,
        kernel_id_hash: 0x5A99_0001_0000_0001,
        schema_bundle_hash: SCHEMA_L4_SEEKER,
        required_grants_mask: (1u32 << 27) | (1u32 << 6), // sapphire.flow | sapphire.combat
        static_worst_fuel_per_chunk: worst_fuel,
        chunk_fuel_cap: worst_fuel,
        aot_fn_id: 1,
        code_blake3_prefix: 0x1122_3344_5566_7788,
        op_count: ops.len() as u16,
        bb_count: 3,
        max_cmds_per_chunk_mc: max_cmds_mc,
        max_cmds_per_chunk_da: max_cmds_da,
        table_slot_count: 1,
        uniform_count: 32,
        reduce_slot_count: 4,
        max_loop_depth: 1,
        max_probe_ops_per_chunk: 0,
        max_vregs_used: 30,
        max_mregs_used: 7,
        reserved_zero: 0,
    };

    verify_kernel(&header, &ops, is_ugc, SMOD_CAP_HAS_SIM_KERNEL, false)
        .expect("compiled L4 seeker kernel must verify")
}

/// Deterministic Tier-3 Native Safe-Rust `KernelAot` lowering of the EXACT L4 kernel.
#[inline(never)]
pub fn execute_l4_chunk_aot(slot: &mut ChunkSlot, uniforms: &SimUniforms, cmd_cap: usize, fuel: u32) {
    slot.slab.clear(cmd_cap);
    slot.red = ChunkReduction::default();
    slot.dispatches = 0;
    let active_mask = lane_mask(slot.active_lanes);

    let u = &uniforms.vals;
    let tx = u[U_TX as usize];
    let ty = u[U_TY as usize];
    let tz = u[U_TZ as usize];
    let fx = u[U_FX as usize];
    let fy = u[U_FY as usize];
    let fz = u[U_FZ as usize];
    let fvx = u[U_FVX as usize];
    let fvy = u[U_FVY as usize];
    let fvz = u[U_FVZ as usize];
    let hx = u[U_HX as usize];
    let hy = u[U_HY as usize];
    let hz = u[U_HZ as usize];
    let dt = u[U_DT as usize];
    let eps = u[U_EPS as usize];
    let seek_gain = u[U_SEEK_GAIN as usize];
    let coh_gain = u[U_COH_GAIN as usize];
    let align_gain = u[U_ALIGN_GAIN as usize];
    let sep_radius = u[U_SEP_RADIUS as usize];
    let sep_gain = u[U_SEP_GAIN as usize];
    let drag = u[U_DRAG as usize];
    let hazard_radius = u[U_HAZARD_RADIUS as usize];
    let inv_hazard_radius = u[U_INV_HAZARD_RADIUS as usize];
    let hazard_base_dmg = u[U_HAZARD_BASE_DMG as usize];
    let armor_k = u[U_ARMOR_K as usize];
    let ablation_rate = u[U_ABLATION_RATE as usize];
    let alert_radius = u[U_ALERT_RADIUS as usize];
    let inv_alert_radius = u[U_INV_ALERT_RADIUS as usize];
    let threat_prox_scale = u[U_THREAT_PROX_SCALE as usize];
    let threat_dmg_scale = u[U_THREAT_DMG_SCALE as usize];
    let threat_decay = u[U_THREAT_DECAY as usize];

    let key = uniforms.philox_key();
    let t_lo = uniforms.sim_tick as u32;
    let t_hi = (uniforms.sim_tick >> 32) as u32;

    let mut out_px = [0.0f32; CHUNK_LANES];
    let mut out_py = [0.0f32; CHUNK_LANES];
    let mut out_pz = [0.0f32; CHUNK_LANES];
    let mut out_vx = [0.0f32; CHUNK_LANES];
    let mut out_vy = [0.0f32; CHUNK_LANES];
    let mut out_vz = [0.0f32; CHUNK_LANES];
    let mut out_hp = [0.0f32; CHUNK_LANES];
    let mut out_armor = [0.0f32; CHUNK_LANES];
    let mut out_threat = [0.0f32; CHUNK_LANES];
    let mut out_dmg = [0.0f32; CHUNK_LANES];
    let mut out_dist = [0.0f32; CHUNK_LANES];

    for i in 0..CHUNK_LANES {
        if ((active_mask >> i) & 1) == 0 {
            continue;
        }
        let px = slot.soa.pos_x[i];
        let py = slot.soa.pos_y[i];
        let pz = slot.soa.pos_z[i];
        let mut vx = slot.soa.vel_x[i];
        let mut vy = slot.soa.vel_y[i];
        let mut vz = slot.soa.vel_z[i];
        let hp = slot.soa.hp[i];
        let armor = slot.soa.armor[i];
        let pen = slot.soa.penetration[i];
        let speed_limit = slot.soa.speed_limit[i];
        let threat_acc = slot.soa.threat_acc[i];
        let id = slot.soa.entity_id[i];

        let dx = tx - px;
        let dy = ty - py;
        let dz = tz - pz;
        let dist_sq = ((dx * dx + dy * dy) + dz * dz) + eps;
        let dist = dist_sq.sqrt();
        let inv_dist = 1.0f32 / dist;
        let seek_scale = inv_dist * seek_gain;
        let mut acc_x = dx * seek_scale;
        let mut acc_y = dy * seek_scale;
        let mut acc_z = dz * seek_scale;

        let az = det_atan2_f32(dz, dx);
        let j = philox_unit_f32([t_lo, t_hi, id, 0], key) - 0.5f32;
        acc_x = acc_x + det_sin_f32(az) * j;
        acc_z = acc_z + det_cos_f32(az) * j;

        acc_x = acc_x + (fx - px) * coh_gain;
        acc_y = acc_y + (fy - py) * coh_gain;
        acc_z = acc_z + (fz - pz) * coh_gain;

        acc_x = acc_x + (fvx - vx) * align_gain;
        acc_y = acc_y + (fvy - vy) * align_gain;
        acc_z = acc_z + (fvz - vz) * align_gain;

        let hdx = px - hx;
        let hdy = py - hy;
        let hdz = pz - hz;
        let hdist_sq = ((hdx * hdx + hdy * hdy) + hdz * hdz) + eps;
        let hdist = hdist_sq.sqrt();
        let h_inv = 1.0f32 / hdist;
        let sep_scale = if hdist < sep_radius {
            ((sep_radius - hdist) * sep_gain) * h_inv
        } else {
            0.0f32
        };
        acc_x = acc_x + hdx * sep_scale;
        acc_y = acc_y + hdy * sep_scale;
        acc_z = acc_z + hdz * sep_scale;

        // Exact 2-iteration bounded loop matching VLOOP_BEGIN/END
        for _ in 0..2 {
            vx = (vx + acc_x * dt) * drag;
            vy = (vy + acc_y * dt) * drag;
            vz = (vz + acc_z * dt) * drag;
        }

        let spd_sq = ((vx * vx + vy * vy) + vz * vz) + eps;
        let inv_spd = 1.0f32 / spd_sq.sqrt();
        let clamp_scale = det_min_f32(speed_limit * inv_spd, 1.0f32);
        vx = vx * clamp_scale;
        vy = vy * clamp_scale;
        vz = vz * clamp_scale;

        let npx = px + vx * dt;
        let npy = py + vy * dt;
        let npz = pz + vz * dt;

        let falloff = det_max_f32(1.0f32 - hdist * inv_hazard_radius, 0.0f32);
        let eff_armor = det_max_f32(armor - pen, 0.0f32);
        let mitigation = armor_k / (eff_armor + armor_k);
        let raw_dmg = (falloff * hazard_base_dmg) * mitigation;
        let dmg = if hdist < hazard_radius { raw_dmg } else { 0.0f32 };
        let nhp = det_max_f32(hp - dmg, 0.0f32);
        let narmor = det_max_f32(armor - dmg * ablation_rate, 0.0f32);

        let prox_threat =
            det_max_f32((alert_radius - dist) * inv_alert_radius, 0.0f32) * threat_prox_scale;
        let delta_threat = prox_threat + dmg * threat_dmg_scale;
        let nthreat = det_min_f32(threat_acc * threat_decay + delta_threat, 10000.0f32);

        out_px[i] = npx;
        out_py[i] = npy;
        out_pz[i] = npz;
        out_vx[i] = vx;
        out_vy[i] = vy;
        out_vz[i] = vz;
        out_hp[i] = nhp;
        out_armor[i] = narmor;
        out_threat[i] = nthreat;
        out_dmg[i] = dmg;
        out_dist[i] = dist;
    }

    for i in 0..CHUNK_LANES {
        if ((active_mask >> i) & 1) != 0 {
            slot.soa.pos_x[i] = canon_f32(out_px[i]);
            slot.soa.pos_y[i] = canon_f32(out_py[i]);
            slot.soa.pos_z[i] = canon_f32(out_pz[i]);
            slot.soa.vel_x[i] = canon_f32(out_vx[i]);
            slot.soa.vel_y[i] = canon_f32(out_vy[i]);
            slot.soa.vel_z[i] = canon_f32(out_vz[i]);
            slot.soa.hp[i] = canon_f32(out_hp[i]);
            slot.soa.armor[i] = canon_f32(out_armor[i]);
            slot.soa.threat_acc[i] = canon_f32(out_threat[i]);
        }
    }

    let mut sum_threat_q = 0i64;
    let mut sum_dmg_q = 0i64;
    let mut alive_count = 0i64;
    for i in 0..CHUNK_LANES {
        if ((active_mask >> i) & 1) != 0 {
            sum_threat_q = sum_threat_q.wrapping_add(det_cvt_f32_i32_sat(out_threat[i] * 256.0) as i64);
            sum_dmg_q = sum_dmg_q.wrapping_add(det_cvt_f32_i32_sat(out_dmg[i] * 256.0) as i64);
            if out_hp[i] > 0.0f32 {
                alive_count += 1;
            }
        }
    }
    slot.red.sum_threat_q = sum_threat_q;
    slot.red.sum_dmg_q = sum_dmg_q;
    slot.red.alive_count = alive_count;
    slot.red.sum_hp_f32 = lane_tree_sum_f32(&out_hp, active_mask);
    slot.red.fuel_used = fuel;

    let ids = &slot.soa.entity_id;
    for i in 0..CHUNK_LANES {
        if ((active_mask >> i) & 1) != 0 && out_dmg[i] > 1.0f32 {
            slot.slab.push_clamped(SimCmd32 {
                target_id: ids[i],
                src_chunk: slot.chunk_idx,
                lane_seq: ((i as u16) << 10) | 0,
                kind: SIM_CMD_AOE_DAMAGE,
                flags: 0,
                val0: canon_f32(out_dmg[i]),
                val1: canon_f32(out_hp[i]),
                px: canon_f32(out_px[i]),
                py: canon_f32(out_py[i]),
                pz: canon_f32(out_pz[i]),
            });
        }
    }
    for i in 0..CHUNK_LANES {
        if ((active_mask >> i) & 1) != 0 && out_dist[i] < 72.0f32 && out_hp[i] > 0.0f32 {
            slot.slab.push_clamped(SimCmd32 {
                target_id: ids[i],
                src_chunk: slot.chunk_idx,
                lane_seq: ((i as u16) << 10) | 1,
                kind: SIM_CMD_SEEKER_LOCK,
                flags: 0,
                val0: canon_f32(out_dist[i]),
                val1: canon_f32(out_threat[i]),
                px: canon_f32(out_px[i]),
                py: canon_f32(out_py[i]),
                pz: canon_f32(out_pz[i]),
            });
        }
    }
}

/// Scalar bytecode interpreter: the same kernel and the same input, one entity per dispatch (K1 baseline).
/// Its state, commands and reductions must equal those of the VM. It applies no command cap and runs no
/// `VSKIP`, which jumps only when the mask of the whole chunk is zero.
#[inline(never)]
pub fn run_l4_scalar_vm_baseline(
    entities: &mut [SeekerState48],
    kernel: &VerifiedKernel,
    uniforms: &SimUniforms,
    cmds_out: &mut Vec<SimCmd32>,
) -> (WorldReductions, u64) {
    assert_eq!(kernel.header.schema_bundle_hash, SCHEMA_L4_SEEKER, "the baseline reads seeker rows");
    cmds_out.clear();
    let mut sregs = [0u32; NUM_FREGS];
    let mut smasks = [false; NUM_MREGS];
    let ops = &kernel.ops;
    let mut slots_q = [0i64; 3];
    let mut tree_lanes = [0.0f32; CHUNK_LANES];
    let mut tree_chunks = [0.0f32; L4_NUM_CHUNKS];
    let num_entities = entities.len();
    let mut scalar_ops_dispatched = 0u64;
    let key = uniforms.philox_key();
    let t_lo = uniforms.sim_tick as u32;
    let t_hi = (uniforms.sim_tick >> 32) as u32;

    for (idx, e) in entities.iter_mut().enumerate() {
        let mut loop_rem = [0u16; MAX_LOOP_DEPTH];
        let mut loop_start = [0usize; MAX_LOOP_DEPTH];
        let mut sp = 0usize;
        let mut pc = 0usize;
        smasks[0] = true;

        while pc < ops.len() {
            let ins = ops[pc];
            scalar_ops_dispatched += 1;
            match ins.op {
                OP_HALT => break,
                OP_VFUEL_BLOCK => {}
                OP_VLOAD_F32 => {
                    let v = match ins.b {
                        0 => e.pos_x, 1 => e.pos_y, 2 => e.pos_z,
                        3 => e.vel_x, 4 => e.vel_y, 5 => e.vel_z,
                        6 => e.hp, 7 => e.armor, 8 => e.penetration,
                        9 => e.speed_limit, _ => e.threat_acc,
                    };
                    sregs[(ins.dst as usize) & 31] = v.to_bits();
                }
                OP_VLOAD_U32 => sregs[(ins.dst as usize) & 31] = e.entity_id,
                OP_VSTORE_F32 => {
                    let v = canon_f32(f32::from_bits(sregs[(ins.dst as usize) & 31]));
                    match ins.b {
                        0 => e.pos_x = v, 1 => e.pos_y = v, 2 => e.pos_z = v,
                        3 => e.vel_x = v, 4 => e.vel_y = v, 5 => e.vel_z = v,
                        6 => e.hp = v, 7 => e.armor = v, 8 => e.penetration = v,
                        9 => e.speed_limit = v, _ => e.threat_acc = v,
                    }
                }
                OP_VSPLAT_UNIFORM => sregs[(ins.dst as usize) & 31] = uniforms.vals[(ins.imm32 as usize) & 31].to_bits(),
                OP_VSPLAT_IMM => sregs[(ins.dst as usize) & 31] = ins.imm32,
                OP_VADD_F32 => sregs[(ins.dst as usize) & 31] = (f32::from_bits(sregs[(ins.a as usize) & 31]) + f32::from_bits(sregs[(ins.b as usize) & 31])).to_bits(),
                OP_VSUB_F32 => sregs[(ins.dst as usize) & 31] = (f32::from_bits(sregs[(ins.a as usize) & 31]) - f32::from_bits(sregs[(ins.b as usize) & 31])).to_bits(),
                OP_VMUL_F32 => sregs[(ins.dst as usize) & 31] = (f32::from_bits(sregs[(ins.a as usize) & 31]) * f32::from_bits(sregs[(ins.b as usize) & 31])).to_bits(),
                OP_VDIV_F32 => sregs[(ins.dst as usize) & 31] = (f32::from_bits(sregs[(ins.a as usize) & 31]) / f32::from_bits(sregs[(ins.b as usize) & 31])).to_bits(),
                OP_VMIN_F32 => sregs[(ins.dst as usize) & 31] = det_min_f32(f32::from_bits(sregs[(ins.a as usize) & 31]), f32::from_bits(sregs[(ins.b as usize) & 31])).to_bits(),
                OP_VMAX_F32 => sregs[(ins.dst as usize) & 31] = det_max_f32(f32::from_bits(sregs[(ins.a as usize) & 31]), f32::from_bits(sregs[(ins.b as usize) & 31])).to_bits(),
                OP_VADD_U => sregs[(ins.dst as usize) & 31] = (f32::from_bits(sregs[(ins.a as usize) & 31]) + uniforms.vals[(ins.b as usize) & 31]).to_bits(),
                OP_VSUB_U => sregs[(ins.dst as usize) & 31] = (f32::from_bits(sregs[(ins.a as usize) & 31]) - uniforms.vals[(ins.b as usize) & 31]).to_bits(),
                OP_VRSUB_U => sregs[(ins.dst as usize) & 31] = (uniforms.vals[(ins.b as usize) & 31] - f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                OP_VMUL_U => sregs[(ins.dst as usize) & 31] = (f32::from_bits(sregs[(ins.a as usize) & 31]) * uniforms.vals[(ins.b as usize) & 31]).to_bits(),
                OP_VRDIV_U => sregs[(ins.dst as usize) & 31] = (uniforms.vals[(ins.b as usize) & 31] / f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                OP_VMIN_IMM => sregs[(ins.dst as usize) & 31] = det_min_f32(f32::from_bits(sregs[(ins.a as usize) & 31]), f32::from_bits(ins.imm32)).to_bits(),
                OP_VMAX_ZERO => sregs[(ins.dst as usize) & 31] = det_max_f32(f32::from_bits(sregs[(ins.a as usize) & 31]), 0.0f32).to_bits(),
                OP_VSQRT_F32 => sregs[(ins.dst as usize) & 31] = f32::from_bits(sregs[(ins.a as usize) & 31]).sqrt().to_bits(),
                OP_VRCP_SQRT_F32 => sregs[(ins.dst as usize) & 31] = (1.0f32 / f32::from_bits(sregs[(ins.a as usize) & 31]).sqrt()).to_bits(),
                OP_VSIN_F32 => sregs[(ins.dst as usize) & 31] = det_sin_f32(f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                OP_VCOS_F32 => sregs[(ins.dst as usize) & 31] = det_cos_f32(f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                OP_VATAN2_F32 => sregs[(ins.dst as usize) & 31] = det_atan2_f32(f32::from_bits(sregs[(ins.a as usize) & 31]), f32::from_bits(sregs[(ins.b as usize) & 31])).to_bits(),
                OP_VFLOOR_F32 => sregs[(ins.dst as usize) & 31] = det_floor_f32(f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                OP_VCEIL_F32 => sregs[(ins.dst as usize) & 31] = det_ceil_f32(f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                OP_VTRUNC_F32 => sregs[(ins.dst as usize) & 31] = det_trunc_f32(f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                OP_VROUND_EVEN_F32 => sregs[(ins.dst as usize) & 31] = det_round_ties_even_f32(f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                OP_VDEADBAND_2M52 => sregs[(ins.dst as usize) & 31] = det_deadband_2m52_f32(f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                OP_VCVT_F32_I32_SAT => sregs[(ins.dst as usize) & 31] = det_cvt_f32_i32_sat(f32::from_bits(sregs[(ins.a as usize) & 31])) as u32,
                OP_VPHILOX_U32 => sregs[(ins.dst as usize) & 31] = philox4x32_10([t_lo, t_hi, sregs[(ins.a as usize) & 31], ins.imm32], key)[0],
                OP_VPHILOX_UNIT_F32 => sregs[(ins.dst as usize) & 31] = philox_unit_f32([t_lo, t_hi, sregs[(ins.a as usize) & 31], ins.imm32], key).to_bits(),
                OP_VCMP_LT => smasks[(ins.dst as usize) & 7] = f32::from_bits(sregs[(ins.a as usize) & 31]) < f32::from_bits(sregs[(ins.b as usize) & 31]),
                OP_VCMP_LT_U => smasks[(ins.dst as usize) & 7] = f32::from_bits(sregs[(ins.a as usize) & 31]) < uniforms.vals[(ins.b as usize) & 31],
                OP_VCMP_LT_IMM => smasks[(ins.dst as usize) & 7] = f32::from_bits(sregs[(ins.a as usize) & 31]) < f32::from_bits(ins.imm32),
                OP_VCMP_GT_IMM => smasks[(ins.dst as usize) & 7] = f32::from_bits(sregs[(ins.a as usize) & 31]) > f32::from_bits(ins.imm32),
                OP_VMASK_AND => smasks[(ins.dst as usize) & 7] = smasks[(ins.a as usize) & 7] && smasks[(ins.b as usize) & 7],
                OP_VSELECT => sregs[(ins.dst as usize) & 31] = if smasks[(ins.imm32 as usize) & 7] { sregs[(ins.a as usize) & 31] } else { sregs[(ins.b as usize) & 31] },
                OP_VSELECT_ZERO => sregs[(ins.dst as usize) & 31] = if smasks[(ins.b as usize) & 7] { sregs[(ins.a as usize) & 31] } else { 0u32 },
                OP_VLOOP_BEGIN => {
                    loop_start[sp] = pc + 1;
                    loop_rem[sp] = ins.b as u16;
                    sp += 1;
                }
                OP_VLOOP_END => {
                    loop_rem[sp - 1] -= 1;
                    if loop_rem[sp - 1] > 0 {
                        pc = loop_start[sp - 1];
                        continue;
                    } else {
                        sp -= 1;
                    }
                }
                OP_VREDUCE_SUM_I64 => {
                    let v = det_cvt_f32_i32_sat(f32::from_bits(sregs[(ins.a as usize) & 31]) * f32::from_bits(ins.imm32)) as i64;
                    slots_q[ins.dst as usize] = slots_q[ins.dst as usize].wrapping_add(v);
                }
                OP_VREDUCE_COUNT_MASK => {
                    if smasks[(ins.a as usize) & 7] { slots_q[ins.dst as usize] += 1; }
                }
                OP_VREDUCE_TREE_SUM_F32 => tree_lanes[idx % CHUNK_LANES] = f32::from_bits(sregs[(ins.a as usize) & 31]),
                OP_VSPATIAL_PROBE_DIST => {
                    let aux = ops[pc + 1];
                    let u = &uniforms.vals;
                    let at = |r: usize| f32::from_bits(sregs[(ins.a as usize + r) & 31]);
                    let (dx, dy, dz) = (u[U_TX as usize] - at(0), u[U_TY as usize] - at(1), u[U_TZ as usize] - at(2));
                    let d2 = dx * dx + dy * dy + dz * dz;
                    let radius = if aux.imm32 == 0 { u[U_ALERT_RADIUS as usize] } else { f32::from_bits(aux.imm32) };
                    let hit = radius >= 0.0 && d2 <= radius * radius;
                    sregs[(ins.dst as usize) & 31] = canon_f32((d2 + u[U_EPS as usize]).sqrt()).to_bits();
                    sregs[(ins.dst as usize + 1) & 31] = (if hit { 1.0f32 } else { 0.0 }).to_bits();
                    pc += 1;
                }
                OP_VEMIT_SIM_CMD => {
                    let aux = ops[pc + 1];
                    if smasks[(ins.dst as usize) & 7] {
                        cmds_out.push(SimCmd32 {
                            target_id: sregs[(aux.imm32 as usize) & 31],
                            src_chunk: (idx / CHUNK_LANES) as u16,
                            lane_seq: (((idx % CHUNK_LANES) as u16) << 10) | (((ins.imm32 >> 16) & 0x3FF) as u16),
                            kind: (ins.imm32 & 0xFFFF) as u16,
                            flags: 0,
                            val0: canon_f32(f32::from_bits(sregs[(ins.a as usize) & 31])),
                            val1: canon_f32(f32::from_bits(sregs[(ins.b as usize) & 31])),
                            px: canon_f32(f32::from_bits(sregs[(aux.dst as usize) & 31])),
                            py: canon_f32(f32::from_bits(sregs[(aux.a as usize) & 31])),
                            pz: canon_f32(f32::from_bits(sregs[(aux.b as usize) & 31])),
                        });
                    }
                    pc += 1;
                }
                other => panic!("the scalar baseline does not run opcode 0x{other:02x}"),
            }
            pc += 1;
        }
        let lane = idx % CHUNK_LANES;
        if lane == CHUNK_LANES - 1 || idx + 1 == num_entities {
            tree_chunks[idx / CHUNK_LANES] = lane_tree_sum_f32(&tree_lanes, lane_mask(lane as u8 + 1));
            tree_lanes = [0.0; CHUNK_LANES];
        }
    }

    // The canonical order of the VM: (target, seq, chunk, emission). One seq emits in lane order
    cmds_out.sort_unstable_by_key(|c| canonical_cmd_key(c, usize::from(c.src_chunk), usize::from(c.lane_seq >> 10)));
    (
        WorldReductions {
            sum_threat_q: slots_q[0],
            sum_dmg_q: slots_q[1],
            alive_count: slots_q[2],
            sum_hp_f32: binary_tree_reduce_f32(tree_chunks),
            total_fuel_used: 0,
            quarantined_until_tick: 0,
        },
        scalar_ops_dispatched,
    )
}

/// Zero-scratch-copy indexed LSD radix sort over `SortKey64` (`[key32 | chunk:6 | local:10]`).
#[inline]
fn radix_sort_keys_64(keys_a: &mut [SortKey64], keys_b: &mut [SortKey64], count: usize) {
    if count <= 1 {
        return;
    }
    let mut c0 = [0u32; 256];
    let mut c1 = [0u32; 256];
    for i in 0..count {
        let k = keys_a[i].key32();
        c0[(k & 0xFF) as usize] += 1;
        c1[((k >> 8) & 0xFF) as usize] += 1;
    }
    let mut s0 = 0u32;
    let mut s1 = 0u32;
    for b in 0..256 {
        let t0 = c0[b];
        c0[b] = s0;
        s0 += t0;
        let t1 = c1[b];
        c1[b] = s1;
        s1 += t1;
    }
    for i in 0..count {
        let e = keys_a[i];
        let b = (e.key32() & 0xFF) as usize;
        let dst = c0[b] as usize;
        c0[b] = (dst + 1) as u32;
        keys_b[dst] = e;
    }
    for i in 0..count {
        let e = keys_b[i];
        let b = ((e.key32() >> 8) & 0xFF) as usize;
        let dst = c1[b] as usize;
        c1[b] = (dst + 1) as u32;
        keys_a[dst] = e;
    }
}

/// 3-pass 24-bit LSD radix sort (14-bit target span + full 10-bit local_seq); result lands in `keys_b`.
fn radix_sort_keys_64_24bit(keys_a: &mut [SortKey64], keys_b: &mut [SortKey64], count: usize) {
    if count <= 1 {
        if count == 1 {
            keys_b[0] = keys_a[0];
        }
        return;
    }
    let mut c0 = [0u32; 256];
    let mut c1 = [0u32; 256];
    let mut c2 = [0u32; 256];
    for i in 0..count {
        let k = keys_a[i].key32();
        c0[(k & 0xFF) as usize] += 1;
        c1[((k >> 8) & 0xFF) as usize] += 1;
        c2[((k >> 16) & 0xFF) as usize] += 1;
    }
    let mut s0 = 0u32;
    let mut s1 = 0u32;
    let mut s2 = 0u32;
    for b in 0..256 {
        let t0 = c0[b];
        c0[b] = s0;
        s0 += t0;
        let t1 = c1[b];
        c1[b] = s1;
        s1 += t1;
        let t2 = c2[b];
        c2[b] = s2;
        s2 += t2;
    }
    for i in 0..count {
        let e = keys_a[i];
        let b = (e.key32() & 0xFF) as usize;
        let dst = c0[b] as usize;
        c0[b] = (dst + 1) as u32;
        keys_b[dst] = e;
    }
    for i in 0..count {
        let e = keys_b[i];
        let b = ((e.key32() >> 8) & 0xFF) as usize;
        let dst = c1[b] as usize;
        c1[b] = (dst + 1) as u32;
        keys_a[dst] = e;
    }
    for i in 0..count {
        let e = keys_a[i];
        let b = ((e.key32() >> 16) & 0xFF) as usize;
        let dst = c2[b] as usize;
        c2[b] = (dst + 1) as u32;
        keys_b[dst] = e;
    }
}

pub struct L4SimWorld {
    pub num_entities: usize,
    pub num_chunks: usize,
    pub initial_chunks: Vec<ChunkSoA64>,
    pub slots: Vec<Mutex<ChunkSlot>>,
    pub merged_cmds: Vec<SimCmd32>,
    pub sort_keys_a: Vec<SortKey64>,
    pub sort_keys_b: Vec<SortKey64>,
    pub merged_cmd_count: usize,
    pub reductions: WorldReductions,
}

impl L4SimWorld {
    pub fn new(initial: &[SeekerState48]) -> Self {
        let num_entities = initial.len();
        let num_chunks = (num_entities + CHUNK_LANES - 1) / CHUNK_LANES;
        assert!(num_chunks <= L4_NUM_CHUNKS);
        let mut initial_chunks = Vec::with_capacity(num_chunks);
        let mut slots = Vec::with_capacity(num_chunks);
        for c in 0..num_chunks {
            let start = c * CHUNK_LANES;
            let end = (start + CHUNK_LANES).min(num_entities);
            let mut soa = ChunkSoA64::default();
            soa.load_aos(&initial[start..end]);
            let mut slot = ChunkSlot::default();
            slot.chunk_idx = c as u16;
            slot.active_lanes = (end - start) as u8;
            slot.soa = soa.clone();
            initial_chunks.push(soa);
            slots.push(Mutex::new(slot));
        }
        Self {
            num_entities,
            num_chunks,
            initial_chunks,
            slots,
            merged_cmds: vec![SimCmd32::default(); L4_MAX_TOTAL_CMDS_DA],
            sort_keys_a: vec![SortKey64::default(); L4_MAX_TOTAL_CMDS_DA],
            sort_keys_b: vec![SortKey64::default(); L4_MAX_TOTAL_CMDS_DA],
            merged_cmd_count: 0,
            reductions: WorldReductions::default(),
        }
    }

    pub fn buffer_fingerprints(&self) -> (usize, usize, usize, usize, usize, usize) {
        (
            self.merged_cmds.capacity(),
            self.merged_cmds.as_ptr() as usize,
            self.sort_keys_a.capacity(),
            self.sort_keys_a.as_ptr() as usize,
            self.sort_keys_b.capacity(),
            self.sort_keys_b.as_ptr() as usize,
        )
    }

    pub fn reset_to_initial(&mut self) {
        for c in 0..self.num_chunks {
            let mut g = self.slots[c].lock().unwrap();
            g.soa = self.initial_chunks[c].clone();
            g.slab.clear(L4_MAX_CMDS_PER_CHUNK_DA);
            g.red = ChunkReduction::default();
        }
        self.merged_cmd_count = 0;
        self.reductions = WorldReductions::default();
    }

    /// Zero-scratch-copy canonical `(target_id, seq)` merge directly from chunk slabs!
    pub fn finalize_tick(&mut self, current_tick: u64) {
        let (merged_count, reductions) = finalize_slots_into(
            &self.slots,
            self.num_chunks,
            &mut self.sort_keys_a,
            &mut self.sort_keys_b,
            &mut self.merged_cmds,
            current_tick,
        );
        self.merged_cmd_count = merged_count;
        self.reductions = reductions;
    }

    pub fn extract_entities(&self) -> Vec<SeekerState48> {
        slot_entities(&self.slots, self.num_entities)
    }

    pub fn digests(&self) -> (u64, u64, u64) {
        tick_digests(&self.slots, self.num_entities, &self.merged_cmds[..self.merged_cmd_count], &self.reductions)
    }
}

fn slot_entities(slots: &[Mutex<ChunkSlot>], num_entities: usize) -> Vec<SeekerState48> {
    let mut out = vec![SeekerState48::default(); num_entities];
    for (c, slot) in slots.iter().enumerate() {
        let g = slot.lock().unwrap();
        let start = c * CHUNK_LANES;
        let active = g.active_lanes as usize;
        g.soa.store_aos(&mut out[start..start + active], active);
    }
    out
}

/// Digests of the entity state, of the merged commands, and of both with the reductions.
fn tick_digests(slots: &[Mutex<ChunkSlot>], num_entities: usize, merged: &[SimCmd32], red: &WorldReductions) -> (u64, u64, u64) {
    let hs = hash_seeker_slice(&slot_entities(slots, num_entities));
    let hc = hash_sim_cmds(merged);
    let mut h = 14695981039346656037u64;
    h = fnv1a_bytes(h, &hs.to_le_bytes());
    h = fnv1a_bytes(h, &hc.to_le_bytes());
    h = fnv1a_bytes(h, &red.sum_threat_q.to_le_bytes());
    h = fnv1a_bytes(h, &red.sum_dmg_q.to_le_bytes());
    h = fnv1a_bytes(h, &red.alive_count.to_le_bytes());
    h = fnv1a_bytes(h, &red.sum_hp_f32.to_bits().to_le_bytes());
    h = fnv1a_bytes(h, &red.quarantined_until_tick.to_le_bytes());
    (hs, hc, h)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum L4Mode {
    SimKernelVm = 1,
    KernelAot = 2,
}

/// Canonical command order on every profile and batch size:
/// (target_id, local_seq, chunk, emission index). The key is unique, so any sort gives one order.
#[inline]
fn canonical_cmd_key(cmd: &SimCmd32, chunk: usize, local: usize) -> u64 {
    (u64::from(cmd.target_id) << 26)
        | (u64::from(cmd.lane_seq & 0x3FF) << 16)
        | ((chunk as u64 & 0x3F) << 10)
        | (local as u64 & 0x3FF)
}

/// MobileCompact path for jobs of more than `MC_BATCH_CHUNKS` chunks. Every chunk reads the
/// start-of-job state. Each batch is copied from its slabs into `acc` in chunk order, then all
/// commands are sorted once. Past `acc.len()` the rest is dropped and the job is quarantined.
pub struct McCmdAccumulator<'a> {
    pub acc: &'a mut [SimCmd32],
    pub keys: &'a mut [u64],
    pub count: usize,
    pub overflowed: bool,
}

impl McCmdAccumulator<'_> {
    pub fn drain_chunk(&mut self, chunk: usize, slab: &ChunkCmdSlab) {
        self.overflowed |= slab.overflowed;
        for (local, cmd) in slab.cmds[..slab.count].iter().enumerate() {
            if self.count == self.acc.len() {
                self.overflowed = true;
                return;
            }
            self.acc[self.count] = *cmd;
            // Commands arrive in (chunk, emission) order, so the slot number is the tie-break
            self.keys[self.count] =
                (canonical_cmd_key(cmd, chunk, local) >> 16 << 16) | self.count as u64;
            self.count += 1;
        }
    }

    /// Returns the slots of `acc` in canonical order.
    pub fn finish(&mut self) -> impl Iterator<Item = &SimCmd32> + '_ {
        let keys = &mut self.keys[..self.count];
        keys.sort_unstable();
        let acc = &*self.acc;
        keys.iter().map(move |k| &acc[(*k & 0xFFFF) as usize])
    }
}

/// A single immutable snapshot. Row n is Micro slot n, including holes. The loader
/// validates the schema, code and grants before binding and the caller fences capture
/// and quarantine. This is the SKRN SimCmd32 path, distinct from Luau LivingCmd32.
pub struct CitizenJob<'a> {
    pub chunks: &'a [CitizensHotChunk],
    pub rows: usize,
    pub kernel: &'a VerifiedKernel,
    pub uniforms: &'a SimUniforms,
    pub session: SessionProfile,
    pub grants: u32,
    pub confirmed: bool,
    pub control_tick: u64,
}

#[derive(Debug, PartialEq)]
pub struct CitizenReport {
    pub reductions: WorldReductions,
    pub packets: usize,
    pub dispatches: u64,
    pub billed_fuel: u32,
    /// Additions reconstructing logical trees for packed ranges only.
    pub projected_tree_adds: u32,
}

#[derive(Default, Clone, Copy)]
struct CitizenPartial {
    red: ChunkReduction,
    count: u8,
    overflow: bool,
    tree_adds: u16,
    dispatched: u64,
}

struct CitizenWorker {
    slot: ChunkSlot<CitizensHotChunk>,
    // Packed lane -> original (chunk << 6 | lane). The VM emits with the packed lane.
    source: [u16; CHUNK_LANES],
    tree_inputs: [f32; CHUNK_LANES],
    leaves: [f32; CHUNK_LANES],
}

impl Default for CitizenWorker {
    fn default() -> Self {
        Self {
            slot: ChunkSlot::with_columns(CitizensHotChunk {
                hunger_q8: [0; CHUNK_LANES], energy_q8: [0; CHUNK_LANES],
                mood_q15: [0; CHUNK_LANES], wealth_q16: [0; CHUNK_LANES],
                district_id: [0; CHUNK_LANES], entity_id: [0; CHUNK_LANES], occupied: 0,
            }),
            source: [0; CHUNK_LANES],
            tree_inputs: [0.0; CHUNK_LANES],
            leaves: [0.0; CHUNK_LANES],
        }
    }
}

// Reuse the multi-batch lease. Four private physical slabs and lane maps replace
// the 16 logical slabs. The 4 register files retain their separate 3-page lease.
const MC_CITIZEN_BYTES: usize = MC_JOB_CMDS * (size_of::<SimCmd32>() + size_of::<u64>())
    + L4_NUM_CHUNKS * (size_of::<CitizenPartial>() + size_of::<f32>())
    + 4 * size_of::<CitizenWorker>();
const _: () = assert!(MC_CITIZEN_BYTES <= MC_MULTI_BYTES && L4_NUM_CHUNKS * CHUNK_LANES <= 1 << 16);

/// The exact butterfly of lane_tree_sum_f32. A node exists if either child
/// contains an occupied leaf. Every absent subtree is identically +0. Keep
/// even unary additions in their original order, including signed zero.
fn project_tree(
    mut live: u64, packed: &[f32], leaves: &mut [f32; CHUNK_LANES],
) -> (f32, u16) {
    if live == 0 {
        return (0.0, 0);
    }
    leaves.fill(0.0);
    let mut lanes = live;
    for &value in packed {
        leaves[lanes.trailing_zeros() as usize] = value;
        lanes &= lanes - 1;
    }
    debug_assert_eq!(lanes, 0);
    let mut width = CHUNK_LANES / 2;
    let mut additions = 0;
    while width > 0 {
        live = (live | (live >> width)) & ((1u64 << width) - 1);
        let mut nodes = live;
        while nodes != 0 {
            let i = nodes.trailing_zeros() as usize;
            leaves[i] += leaves[i + width];
            nodes &= nodes - 1;
            additions += 1;
        }
        width >>= 1;
    }
    (canon_f32(leaves[0]), additions)
}

impl CitizenJob<'_> {
    fn occupied(&self, chunk: usize) -> u64 {
        let active = (self.rows - chunk * CHUNK_LANES).min(CHUNK_LANES);
        self.chunks[chunk].occupied & lane_mask(active as u8)
    }

    /// Lane-local instructions commute with disjoint union, integer sums with
    /// wrapping addition. Rebuild ordered floating trees in original coordinates.
    /// A whole-chunk branch observes the original partition, so retain it.
    fn packet_limit(&self) -> usize {
        if self.kernel.op_set & op_bit(OP_VSKIP_IF_MASK_ZERO) != 0 {
            return 0;
        }
        // All sites can fire on every iteration. No physical slab may truncate a
        // command before it reaches the cap of its own logical chunk.
        CHUNK_LANES.min(L4_MAX_CMDS_PER_CHUNK_DA / self.kernel.emits_per_lane.max(1) as usize)
    }

    // Sorting and projecting an almost full command slab can cost more than the
    // instructions saved. Use only the snapshot, never wall time, for this choice.
    fn sparse(&self) -> bool {
        let n = self.chunks.len();
        let limit = self.packet_limit();
        n > 1 && limit > 0 && (0..n).map(|c| self.occupied(c).count_ones() as usize).sum::<usize>() * 4 <= n * limit
    }

    /// Greedily take the longest contiguous run of whole chunks fitting both bounds.
    /// After k packets the greedy prefix reaches at least as far as any legal k-packet
    /// partition (remove the longer prefix from its next packet). Thus this minimizes
    /// packet count under those constraints. Oversize singletons use the ordinary VM.
    fn ranges(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        let limit = self.packet_limit();
        let mut end = 0usize;
        std::iter::from_fn(move || {
            let start = end;
            if start == self.chunks.len() {
                return None;
            }
            end += 1;
            if limit != 0 {
                let mut used = self.occupied(start).count_ones() as usize;
                while end < self.chunks.len() {
                    used += self.occupied(end).count_ones() as usize;
                    if used > limit {
                        break;
                    }
                    end += 1;
                }
            }
            Some(start..end)
        })
    }

    fn admit(&self, fuel: u32, out: &McCmdAccumulator<'_>) -> Result<(usize, u32), VerifyError> {
        if self.kernel.header.schema_bundle_hash != SCHEMA_WORLD_CITIZENS_HOT {
            return Err(VerifyError::UnknownSchema);
        }
        let n = self.chunks.len();
        if self.rows > L4_NUM_ENTITIES || (self.rows + CHUNK_LANES - 1) / CHUNK_LANES != n {
            return Err(VerifyError::ChunkCount);
        }
        let cap = self.kernel.admit_l4_job(self.session, n)?;
        let mut required = self.kernel.header.required_grants_mask | (1 << 27) | (1 << 9); // flow + social
        if self.kernel.emits_per_lane != 0 {
            required |= 1 << 6; // both allowed SimCmd32 kinds are combat commands
        }
        if self.grants & required != required {
            return Err(VerifyError::MissingGrant);
        }
        if !self.confirmed && self.kernel.header.flags & SKRN_FLAG_CONFIRMED_ONLY != 0 {
            return Err(VerifyError::Unconfirmed);
        }
        let billed = self.kernel.job_fuel(n)?;
        if fuel < billed {
            return Err(VerifyError::InsufficientFuel);
        }
        if out.acc.len().min(out.keys.len()) < n * cap {
            return Err(VerifyError::CommandScratch);
        }
        Ok((cap, billed))
    }

    /// Run one disjoint range. The same function can be given to existing job workers,
    /// with a private worker and RF, and disjoint slices of partials and commands.
    fn run_range(
        &self, start: usize, cap: usize, partials: &mut [CitizenPartial],
        cmds: &mut [SimCmd32], worker: &mut CitizenWorker, rf: &mut VmRegisterFile,
    ) {
        let slot = &mut worker.slot;
        let packed = partials.len() > 1;
        if packed {
            let dst = &mut slot.soa;
            let mut p = 0;
            for c in start..start + partials.len() {
                let src = &self.chunks[c];
                let mut live = self.occupied(c);
                while live != 0 {
                    let i = live.trailing_zeros() as usize;
                    live &= live - 1;
                    worker.source[p] = (c * CHUNK_LANES + i) as u16;
                    dst.hunger_q8[p] = src.hunger_q8[i];
                    dst.energy_q8[p] = src.energy_q8[i];
                    dst.mood_q15[p] = src.mood_q15[i];
                    dst.wealth_q16[p] = src.wealth_q16[i];
                    dst.district_id[p] = src.district_id[i];
                    dst.entity_id[p] = src.entity_id[i];
                    p += 1;
                }
            }
            dst.occupied = lane_mask(p as u8);
        } else {
            slot.soa.clone_from(&self.chunks[start]);
            slot.soa.occupied = self.occupied(start);
        }
        slot.chunk_idx = start as u16;
        if slot.soa.occupied == 0 && self.packet_limit() != 0 {
            // Empty chunks still owe their full charge and contribute zero to each sum.
            partials[0].red.fuel_used = self.kernel.header.chunk_fuel_cap * partials.len() as u32;
            return;
        }
        let project = packed && self.kernel.op_set & op_bit(OP_VREDUCE_TREE_SUM_F32) != 0;
        let physical_cap = if packed { L4_MAX_CMDS_PER_CHUNK_DA } else { cap };
        execute_chunk(slot, self.kernel, self.uniforms, rf, physical_cap, project.then_some(&mut worker.tree_inputs));
        let n = partials.len();
        let first = &mut partials[0];
        first.dispatched = slot.dispatches;
        first.red = slot.red;
        if !packed {
            first.count = slot.slab.count as u8;
            first.overflow = slot.slab.overflowed;
            cmds[..slot.slab.count].copy_from_slice(&slot.slab.cmds[..slot.slab.count]);
            return;
        }
        assert!(!slot.slab.overflowed, "verified packet emission bound");
        first.red.fuel_used *= n as u32;
        if project {
            let mut pos = 0;
            for (chunk, part) in partials.iter_mut().enumerate() {
                let live = self.occupied(start + chunk);
                let end = pos + live.count_ones() as usize;
                (part.red.sum_hp_f32, part.tree_adds) =
                    project_tree(live, &worker.tree_inputs[pos..end], &mut worker.leaves);
                pos = end;
            }
        }
        // Stable projection of (program order, packed lane) onto a source chunk
        // gives exactly (program order, original lane), even for repeated emits.
        for mut cmd in slot.slab.cmds[..slot.slab.count].iter().copied() {
            let origin = worker.source[(cmd.lane_seq >> 10) as usize];
            cmd.src_chunk = origin >> 6;
            cmd.lane_seq = ((origin & 63) << 10) | (cmd.lane_seq & 1023);
            let c = cmd.src_chunk as usize - start;
            let part = &mut partials[c];
            if part.count as usize == cap {
                part.overflow = true;
            } else {
                cmds[c * cap + part.count as usize] = cmd;
                part.count += 1;
            }
        }
    }

    fn collect(
        &self, cap: usize, billed: u32, partials: &[CitizenPartial], out: &mut McCmdAccumulator<'_>,
    ) -> CitizenReport {
        let mut red = WorldReductions::default();
        let mut hp = [0.0; L4_NUM_CHUNKS];
        let (mut packets, mut dispatches, mut projected_tree_adds) = (0, 0, 0);
        for (c, part) in partials.iter().enumerate() {
            red.sum_threat_q = red.sum_threat_q.wrapping_add(part.red.sum_threat_q);
            red.sum_dmg_q = red.sum_dmg_q.wrapping_add(part.red.sum_dmg_q);
            red.alive_count = red.alive_count.wrapping_add(part.red.alive_count);
            red.total_fuel_used += u64::from(part.red.fuel_used);
            hp[c] = part.red.sum_hp_f32;
            packets += usize::from(part.dispatched != 0);
            dispatches += part.dispatched;
            projected_tree_adds += u32::from(part.tree_adds);
            out.overflowed |= part.overflow;
            for i in 0..part.count as usize {
                let slot = c * cap + i;
                out.keys[out.count] = (canonical_cmd_key(&out.acc[slot], c, i) & !0xFFFF) | slot as u64;
                out.count += 1;
            }
        }
        red.sum_hp_f32 = binary_tree_reduce_f32(hp);
        if out.overflowed {
            red.quarantined_until_tick = self.control_tick.saturating_add(QUARANTINE_TICKS);
        }
        CitizenReport { reductions: red, packets, dispatches, billed_fuel: billed, projected_tree_adds }
    }

    /// Overwrites the scratch accumulator only on successful admission. Call out.finish()
    /// after the join to gather commands in canonical order. The scratch commands
    /// stay in their original per-source spans. Reset before reusing the accumulator.
    pub fn dispatch(
        &self, remaining: &mut u32, rf: &mut VmRegisterFile, out: &mut McCmdAccumulator<'_>,
    ) -> Result<CitizenReport, VerifyError> {
        let (cap, billed) = self.admit(*remaining, out)?;
        *remaining -= billed;
        let mut partials = [CitizenPartial::default(); L4_NUM_CHUNKS];
        let mut worker = CitizenWorker::default();
        out.count = 0;
        out.overflowed = false;
        if self.sparse() {
            for range in self.ranges() {
                let cmds = &mut out.acc[range.start * cap..range.end * cap];
                self.run_range(range.start, cap, &mut partials[range], cmds, &mut worker, rf);
            }
        } else {
            // Dense and partition-sensitive jobs retain the ordinary per-chunk drain.
            for (c, src) in self.chunks.iter().enumerate() {
                let slot = &mut worker.slot;
                slot.soa.clone_from(src);
                slot.chunk_idx = c as u16;
                slot.soa.occupied = self.occupied(c);
                execute_l4_chunk_vm(slot, self.kernel, self.uniforms, rf, cap);
                out.drain_chunk(c, &slot.slab);
                partials[c].red = slot.red;
                partials[c].dispatched = slot.dispatches;
            }
        }
        Ok(self.collect(cap, billed, &partials[..self.chunks.len()], out))
    }
}

/// Shared zero-scratch-copy canonical `(target_id, seq)` merge + binary-tree reduction
/// used by both `W = 1` (`L4SimWorld::finalize_tick`) and `W > 1` (`run_l4_scoped_benchmark`),
/// including the `span >= 16384` comparison-sort fallback.
fn finalize_slots_into(
    slots: &[Mutex<ChunkSlot>],
    num_chunks: usize,
    sort_keys_a: &mut [SortKey64],
    sort_keys_b: &mut [SortKey64],
    merged_cmds: &mut [SimCmd32],
    current_tick: u64,
) -> (usize, WorldReductions) {
    let mut threat_arr = [0i64; L4_NUM_CHUNKS];
    let mut dmg_arr = [0i64; L4_NUM_CHUNKS];
    let mut alive_arr = [0i64; L4_NUM_CHUNKS];
    let mut hp_arr = [0.0f32; L4_NUM_CHUNKS];
    let mut total_fuel = 0u64;
    let mut any_overflow = false;

    let mut min_id = u32::MAX;
    let mut max_id = 0u32;
    let mut max_seq = 0u16;
    let mut total_cmds = 0usize;

    for c in 0..num_chunks {
        let g = slots[c].lock().unwrap();
        if g.slab.count > 0 {
            if g.slab.min_id < min_id {
                min_id = g.slab.min_id;
            }
            if g.slab.max_id > max_id {
                max_id = g.slab.max_id;
            }
            if g.slab.max_seq > max_seq {
                max_seq = g.slab.max_seq;
            }
            total_cmds += g.slab.count;
        }
        if g.slab.overflowed {
            any_overflow = true;
        }
        threat_arr[c] = g.red.sum_threat_q;
        dmg_arr[c] = g.red.sum_dmg_q;
        alive_arr[c] = g.red.alive_count;
        hp_arr[c] = g.red.sum_hp_f32;
        total_fuel += g.red.fuel_used as u64;
    }

    // Pack SortKey64 directly from chunk slabs (ZERO scratch_cmds buffer, ZERO local_seq truncation!)
    let mut cursor = 0usize;
    if total_cmds > 0 {
        let span = max_id.wrapping_sub(min_id);
        if span < 16384 && max_seq <= 3 {
            for c in 0..num_chunks {
                let g = slots[c].lock().unwrap();
                for local in 0..g.slab.count {
                    let cmd = &g.slab.cmds[local];
                    let k = ((cmd.target_id - min_id) << 2) | ((cmd.lane_seq & 0x3) as u32);
                    sort_keys_a[cursor] = SortKey64::pack(k, c as u16, local as u16);
                    cursor += 1;
                }
            }
            radix_sort_keys_64(sort_keys_a, sort_keys_b, cursor);
            // Single direct gather from chunk slabs into merged_cmds (0 heap allocs!)
            for i in 0..cursor {
                let sk = sort_keys_a[i];
                let g = slots[sk.chunk()].lock().unwrap();
                merged_cmds[i] = g.slab.cmds[sk.local()];
            }
        } else if span < 16384 {
            for c in 0..num_chunks {
                let g = slots[c].lock().unwrap();
                for local in 0..g.slab.count {
                    let cmd = &g.slab.cmds[local];
                    let k = ((cmd.target_id - min_id) << 10) | ((cmd.lane_seq & 0x3FF) as u32);
                    sort_keys_a[cursor] = SortKey64::pack(k, c as u16, local as u16);
                    cursor += 1;
                }
            }
            radix_sort_keys_64_24bit(sort_keys_a, sort_keys_b, cursor);
            for i in 0..cursor {
                let sk = sort_keys_b[i];
                let g = slots[sk.chunk()].lock().unwrap();
                merged_cmds[i] = g.slab.cmds[sk.local()];
            }
        } else {
            // Wide target span: one unique 58-bit key, sorted in place without allocating
            for c in 0..num_chunks {
                let g = slots[c].lock().unwrap();
                for (local, cmd) in g.slab.cmds[..g.slab.count].iter().enumerate() {
                    sort_keys_a[cursor] = SortKey64(canonical_cmd_key(cmd, c, local));
                    cursor += 1;
                }
            }
            sort_keys_a[..cursor].sort_unstable_by_key(|k| k.0);
            for i in 0..cursor {
                let sk = sort_keys_a[i];
                merged_cmds[i] = slots[sk.chunk()].lock().unwrap().slab.cmds[sk.local()];
            }
        }
    }

    let reductions = WorldReductions {
        sum_threat_q: binary_tree_reduce_i64(threat_arr),
        sum_dmg_q: binary_tree_reduce_i64(dmg_arr),
        alive_count: binary_tree_reduce_i64(alive_arr),
        sum_hp_f32: binary_tree_reduce_f32(hp_arr),
        total_fuel_used: total_fuel,
        quarantined_until_tick: if any_overflow {
            current_tick.saturating_add(QUARANTINE_TICKS)
        } else {
            0
        },
    };
    (total_cmds, reductions)
}

/// Persistent `std::thread::scope` dynamic work-stealing runner for L4 `W ∈ {1,2,4,8}`.
pub fn run_l4_scoped_benchmark(
    workers: usize,
    mode: L4Mode,
    world: &mut L4SimWorld,
    kernel: &VerifiedKernel,
    uniforms: &SimUniforms,
    cmd_cap: usize,
    warmup: usize,
    iters: usize,
) -> (f64, bool, (u64, u64, u64)) {
    let num_chunks = world.num_chunks;
    let fp_before = world.buffer_fingerprints();
    let mut times_us = Vec::with_capacity(iters);
    let mut round_digests = Vec::with_capacity(iters);

    if workers == 1 {
        let mut rf = VmRegisterFile::default();
        for _ in 0..warmup {
            world.reset_to_initial();
            for c in 0..num_chunks {
                let mut g = world.slots[c].lock().unwrap();
                match mode {
                    L4Mode::SimKernelVm => execute_l4_chunk_vm(&mut g, kernel, uniforms, &mut rf, cmd_cap),
                    L4Mode::KernelAot => execute_l4_chunk_aot(&mut g, uniforms, cmd_cap, kernel.header.static_worst_fuel_per_chunk),
                }
            }
            world.finalize_tick(uniforms.sim_tick);
        }
        for _ in 0..iters {
            world.reset_to_initial();
            let t0 = Instant::now();
            for c in 0..num_chunks {
                let mut g = world.slots[c].lock().unwrap();
                match mode {
                    L4Mode::SimKernelVm => execute_l4_chunk_vm(&mut g, kernel, uniforms, &mut rf, cmd_cap),
                    L4Mode::KernelAot => execute_l4_chunk_aot(&mut g, uniforms, cmd_cap, kernel.header.static_worst_fuel_per_chunk),
                }
            }
            world.finalize_tick(uniforms.sim_tick);
            times_us.push(t0.elapsed().as_secs_f64() * 1e6);
            round_digests.push(world.digests());
        }
    } else {
        struct SyncState {
            epoch: AtomicU64,
            cmd: AtomicU32,
            next_chunk: AtomicUsize,
            done_workers: AtomicUsize,
        }
        let sync = SyncState {
            epoch: AtomicU64::new(0),
            cmd: AtomicU32::new(mode as u32),
            next_chunk: AtomicUsize::new(num_chunks),
            done_workers: AtomicUsize::new(0),
        };
        let slots_ref = &world.slots;
        let helpers = workers - 1;

        std::thread::scope(|s| {
            for _ in 0..helpers {
                s.spawn(|| {
                    let mut rf = VmRegisterFile::default();
                    let mut seen = 0u64;
                    loop {
                        let mut spins = 0u32;
                        let ep = loop {
                            let cur = sync.epoch.load(Ordering::Acquire);
                            if cur != seen {
                                break cur;
                            }
                            spins = spins.wrapping_add(1);
                            if spins < 4096 {
                                std::hint::spin_loop();
                            } else {
                                std::thread::yield_now();
                            }
                        };
                        seen = ep;
                        let cmd = sync.cmd.load(Ordering::Acquire);
                        if cmd == 0 {
                            break;
                        }
                        loop {
                            let c = sync.next_chunk.fetch_add(1, Ordering::Relaxed);
                            if c >= num_chunks {
                                break;
                            }
                            let mut g = slots_ref[c].lock().unwrap();
                            if cmd == L4Mode::SimKernelVm as u32 {
                                execute_l4_chunk_vm(&mut g, kernel, uniforms, &mut rf, cmd_cap);
                            } else {
                                execute_l4_chunk_aot(&mut g, uniforms, cmd_cap, kernel.header.static_worst_fuel_per_chunk);
                            }
                        }
                        sync.done_workers.fetch_add(1, Ordering::Release);
                    }
                });
            }

            let mut main_rf = VmRegisterFile::default();
            let total_runs = warmup + iters;
            for r in 0..total_runs {
                for c in 0..num_chunks {
                    let mut g = slots_ref[c].lock().unwrap();
                    g.soa = world.initial_chunks[c].clone();
                    g.slab.clear(cmd_cap);
                    g.red = ChunkReduction::default();
                }
                let t0 = Instant::now();
                sync.next_chunk.store(0, Ordering::Relaxed);
                sync.done_workers.store(0, Ordering::Relaxed);
                sync.cmd.store(mode as u32, Ordering::Release);
                sync.epoch.fetch_add(1, Ordering::AcqRel);

                loop {
                    let c = sync.next_chunk.fetch_add(1, Ordering::Relaxed);
                    if c >= num_chunks {
                        break;
                    }
                    let mut g = slots_ref[c].lock().unwrap();
                    match mode {
                        L4Mode::SimKernelVm => execute_l4_chunk_vm(&mut g, kernel, uniforms, &mut main_rf, cmd_cap),
                        L4Mode::KernelAot => execute_l4_chunk_aot(&mut g, uniforms, cmd_cap, kernel.header.static_worst_fuel_per_chunk),
                    }
                }
                let mut wait_spins = 0u32;
                while sync.done_workers.load(Ordering::Acquire) < helpers {
                    wait_spins = wait_spins.wrapping_add(1);
                    if wait_spins < 1024 {
                        std::hint::spin_loop();
                    } else {
                        std::thread::yield_now();
                    }
                }

                // Unified zero-scratch-copy canonical finalize (includes span >= 16384 fallback)
                let (merged_count, reductions) = finalize_slots_into(
                    slots_ref,
                    num_chunks,
                    &mut world.sort_keys_a,
                    &mut world.sort_keys_b,
                    &mut world.merged_cmds,
                    uniforms.sim_tick,
                );
                world.merged_cmd_count = merged_count;
                world.reductions = reductions;

                if r >= warmup {
                    times_us.push(t0.elapsed().as_secs_f64() * 1e6);
                    round_digests.push(tick_digests(slots_ref, world.num_entities, &world.merged_cmds[..merged_count], &world.reductions));
                }
            }

            sync.cmd.store(0, Ordering::Release);
            sync.epoch.fetch_add(1, Ordering::AcqRel);
        });
    }

    let zero_realloc = world.buffer_fingerprints() == fp_before;
    times_us.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median_us = times_us[times_us.len() / 2];
    // Checked after the scope: a panic inside it would leave the helpers spinning.
    let mut seen = [None; 3];
    for (a, b, c) in round_digests {
        for (slot, got) in seen.iter_mut().zip([a, b, c]) {
            same_round_digest(slot, got);
        }
    }
    (median_us, zero_realloc, world.digests())
}

// ============================================================================
// 7. Gate K2: L4 Hot-Near Co-op Rollback (`delta_stripe` + `confirmed_only`)
// ============================================================================

const STRIPE_BYTES: usize = 512;
const HOT_ENTITIES: usize = 64; // 64 x 48 B = 3,072 B <= 4,096 B (6 stripes)
const HOT_BYTES: usize = HOT_ENTITIES * size_of::<SeekerState48>(); // 3,072 B
const DELTA_HEADER_BYTES: usize = 16;
const MAX_PREDICTED_TICKS: usize = 8;
const PEER_TICKS: u64 = 1_000;

fn pack_chunk_bytes(soa: &ChunkSoA64, out: &mut [u8; HOT_BYTES]) {
    let mut off = 0usize;
    let arrays: [&[f32; CHUNK_LANES]; 11] = [
        &soa.pos_x, &soa.pos_y, &soa.pos_z, &soa.vel_x, &soa.vel_y, &soa.vel_z,
        &soa.hp, &soa.armor, &soa.penetration, &soa.speed_limit, &soa.threat_acc,
    ];
    for arr in arrays {
        for &v in arr {
            out[off..off + 4].copy_from_slice(&canon_f32_bits(v).to_le_bytes());
            off += 4;
        }
    }
    for &id in &soa.entity_id {
        out[off..off + 4].copy_from_slice(&id.to_le_bytes());
        off += 4;
    }
}

fn unpack_chunk_bytes(raw: &[u8; HOT_BYTES], soa: &mut ChunkSoA64) {
    let mut off = 0usize;
    let mut read_f32_arr = |dst: &mut [f32; CHUNK_LANES]| {
        for slot in dst.iter_mut() {
            let bits = u32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);
            *slot = f32::from_bits(bits);
            off += 4;
        }
    };
    read_f32_arr(&mut soa.pos_x);
    read_f32_arr(&mut soa.pos_y);
    read_f32_arr(&mut soa.pos_z);
    read_f32_arr(&mut soa.vel_x);
    read_f32_arr(&mut soa.vel_y);
    read_f32_arr(&mut soa.vel_z);
    read_f32_arr(&mut soa.hp);
    read_f32_arr(&mut soa.armor);
    read_f32_arr(&mut soa.penetration);
    read_f32_arr(&mut soa.speed_limit);
    read_f32_arr(&mut soa.threat_acc);
    for id in &mut soa.entity_id {
        *id = u32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);
        off += 4;
    }
}

/// Rollback ring of the hot table: per predicted tick one record of a 16 B header (tick, stripe mask)
/// and the XOR of the changed 512 B stripes only (SZV-512 v2.1). The records never reallocate.
struct DeltaRing {
    records: [Vec<u8>; MAX_PREDICTED_TICKS],
}

impl DeltaRing {
    fn new() -> Self {
        Self { records: std::array::from_fn(|_| Vec::with_capacity(DELTA_HEADER_BYTES + HOT_BYTES)) }
    }

    /// Stores the change of `tick` and returns the bytes that the record holds.
    fn push(&mut self, tick: u64, before: &[u8; HOT_BYTES], after: &[u8; HOT_BYTES]) -> usize {
        let record = &mut self.records[tick as usize % MAX_PREDICTED_TICKS];
        record.clear();
        record.extend_from_slice(&tick.to_le_bytes());
        record.extend_from_slice(&[0u8; 8]);
        let mut mask = 0u8;
        for (s, (old, new)) in before.chunks(STRIPE_BYTES).zip(after.chunks(STRIPE_BYTES)).enumerate() {
            if old != new {
                mask |= 1 << s;
                record.extend(old.iter().zip(new).map(|(a, b)| a ^ b));
            }
        }
        record[8] = mask;
        record.len()
    }

    /// Takes `state` from after `tick` back to before it.
    fn undo(&self, tick: u64, state: &mut [u8; HOT_BYTES]) {
        let record = &self.records[tick as usize % MAX_PREDICTED_TICKS];
        assert!(record[..8] == tick.to_le_bytes(), "the ring no longer holds tick {tick}");
        let mut stored = record[DELTA_HEADER_BYTES..].chunks(STRIPE_BYTES);
        for (s, stripe) in state.chunks_mut(STRIPE_BYTES).enumerate() {
            if (record[8] >> s) & 1 != 0 {
                for (byte, x) in stripe.iter_mut().zip(stored.next().expect("one stripe per mask bit")) {
                    *byte ^= x;
                }
            }
        }
    }
}

/// The control of a tick. It changes every five ticks, so repeating the last confirmed one mispredicts.
fn peer_control(tick: u64) -> u32 {
    philox4x32_10([(tick / 5) as u32, 0, 0, 0], [0x4B32, 0])[0] & 15
}

/// Not a multiple of five: the control of most read ticks is predicted right, so only the fence protects them.
const PEER_READ_PERIOD: u64 = 53;

/// Runs one L4 job on `slots`. A job that the profile of the session refuses stores nothing.
fn dispatch_l4_job(
    slots: &mut [ChunkSlot],
    kernel: &VerifiedKernel,
    uniforms: &SimUniforms,
    rf: &mut VmRegisterFile,
    session: SessionProfile,
) -> Result<(), VerifyError> {
    let cap = kernel.admit_l4_job(session, slots.len())?;
    for slot in slots {
        execute_l4_chunk_vm(slot, kernel, uniforms, rf, cap);
    }
    Ok(())
}

/// What one peer ended with after every control was confirmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerRun {
    pub digest: u64,
    pub rollbacks: u64,
    pub reads: u64,
    pub confirmed_job_runs: u64,
    pub max_record_bytes: usize,
}

/// One co-op peer over `ticks` controls. Chunk 0 of the table is hot: it is predicted up to `depth` ticks
/// ahead of the last confirmed control, and rolled back when a control was predicted wrong. The other
/// 63 chunks are `confirmed_only`: their job runs once per control, in order, when that control is
/// confirmed. Every `PEER_READ_PERIOD` ticks the hot job reads a confirmed_only row. With `fence`, such a
/// tick is never predicted, so it runs on the complete confirmed prefix.
fn run_coop_peer(
    kernel: &VerifiedKernel,
    init: &[SeekerState48],
    ticks: u64,
    depth: u64,
    session: SessionProfile,
    fence: bool,
) -> PeerRun {
    let world = L4SimWorld::new(init);
    let mut slots: Vec<ChunkSlot> = world.slots.into_iter().map(|s| s.into_inner().unwrap()).collect();
    let (hot, confirmed) = slots.split_first_mut().expect("the table has chunks");
    let mut rf = VmRegisterFile::default();
    let mut ring = DeltaRing::new();
    let mut out = PeerRun { digest: 14695981039346656037, rollbacks: 0, reads: 0, confirmed_job_runs: 0, max_record_bytes: 0 };
    let is_read = |tick: u64| tick > 0 && tick % PEER_READ_PERIOD == 0;
    let mut ran = [(0u32, 0u64); MAX_PREDICTED_TICKS]; // the control each tick ran with, the digest of its commands
    let mut state = [0u8; HOT_BYTES];
    pack_chunk_bytes(&hot.soa, &mut state);
    let mut last_control = 0u32;
    let (mut head, mut next) = (0u64, 0u64); // first tick not yet run, first control not yet confirmed

    let run_hot = |hot: &mut ChunkSlot, confirmed: &[ChunkSlot], state: &mut [u8; HOT_BYTES], ring: &mut DeltaRing, rf: &mut VmRegisterFile, tick: u64, control: u32| {
        let mut u = SimUniforms::for_job(JOB_SEEKER);
        u.sim_tick = tick + 1;
        u.vals[U_FX as usize] = -8.0 + 0.5 * control as f32;
        if is_read(tick) {
            let n = (tick / PEER_READ_PERIOD) as usize;
            u.vals[U_TX as usize] += confirmed[n % confirmed.len()].soa.pos_x[n % CHUNK_LANES];
        }
        unpack_chunk_bytes(state, &mut hot.soa);
        dispatch_l4_job(std::slice::from_mut(hot), kernel, &u, rf, session).expect("the session admits the hot job");
        let before = *state;
        pack_chunk_bytes(&hot.soa, state);
        let commands = hash_sim_cmds(&hot.slab.cmds[..hot.slab.count]) ^ u64::from(hot.slab.overflowed);
        ((control, commands), ring.push(tick, &before, state))
    };

    while next < ticks {
        while head < ticks && head - next < depth && !(fence && is_read(head)) {
            let (r, bytes) = run_hot(hot, confirmed, &mut state, &mut ring, &mut rf, head, last_control);
            ran[head as usize % MAX_PREDICTED_TICKS] = r;
            out.max_record_bytes = out.max_record_bytes.max(bytes);
            head += 1;
        }
        let (tick, control) = (next, peer_control(next));
        let slot = tick as usize % MAX_PREDICTED_TICKS;
        if head > tick && ran[slot].0 != control {
            while head > tick {
                head -= 1;
                ring.undo(head, &mut state);
            }
            out.rollbacks += 1;
        }
        if head == tick {
            let (r, bytes) = run_hot(hot, confirmed, &mut state, &mut ring, &mut rf, tick, control);
            ran[slot] = r;
            out.max_record_bytes = out.max_record_bytes.max(bytes);
            head += 1;
        }
        // The hot state right after `tick`, with the ticks predicted past it taken off
        let mut settled = state;
        for later in (tick + 1..head).rev() {
            ring.undo(later, &mut settled);
        }
        out.reads += u64::from(is_read(tick));
        let mut h = fnv1a_bytes(out.digest, &settled);
        h = fnv1a_bytes(h, &ran[slot].1.to_le_bytes());

        let mut u = SimUniforms::for_job(JOB_CONFIRMED);
        u.sim_tick = tick + 1;
        u.vals[U_FX as usize] = 0.5 * control as f32;
        dispatch_l4_job(confirmed, kernel, &u, &mut rf, session).expect("the session admits the confirmed job");
        for chunk in confirmed.iter() {
            h = fnv1a_bytes(h, &chunk.red.sum_threat_q.to_le_bytes());
            h = fnv1a_bytes(h, &chunk.red.sum_dmg_q.to_le_bytes());
            h = fnv1a_bytes(h, &[chunk.slab.count as u8, u8::from(chunk.slab.overflowed)]);
        }
        out.confirmed_job_runs += 1;
        if tick % 100 == 99 || tick + 1 == ticks {
            for chunk in confirmed.iter() {
                let mut bytes = [0u8; HOT_BYTES];
                pack_chunk_bytes(&chunk.soa, &mut bytes);
                h = fnv1a_bytes(h, &bytes);
            }
        }
        out.digest = h;
        last_control = control;
        next += 1;
    }
    out
}

pub struct K2Result {
    pub invariant_ok: bool,
    pub counts: [u64; 4], // baseline work, v2 work, baseline bytes, v2 bytes; 0 = does not exist
    pub hot_entities: usize,
    pub confirmed_only_entities: usize,
    pub max_delta_bytes_per_tick: usize,
    pub full_table_bytes: usize,
    pub mem_saved_pct: f64,
    pub rewind_memcmp_eq: bool,
    pub replay_memcmp_eq: bool,
    pub confirmed_untouched: bool,
    pub peer_ticks: u64,
    pub peer_rollbacks: u64,
    pub peer_confirmed_reads: u64,
    pub depth0_eq_depth8: bool,
    pub session_cap_decides: bool,
    pub digest: u64,
}

pub fn run_gate_k2() -> K2Result {
    // The confirmed job has 63 chunks, so its MobileCompact cap is 32: 64 chunks x 32 = 2,048 commands
    let kernel = &compile_l4_seeker_kernel(L4_MAX_CMDS_PER_CHUNK_DA as u16, (MC_JOB_CMDS / L4_NUM_CHUNKS) as u16, false);
    let init = generate_l4_entities(L4_NUM_ENTITIES);
    // One table of 4,096 rows: chunk 0 is hot, the 4,032 rows of the other chunks are confirmed_only
    let world = L4SimWorld::new(&init);
    let confirmed_digest = |w: &L4SimWorld| hash_seeker_slice(&w.extract_entities()[HOT_ENTITIES..]);
    let confirmed_before = confirmed_digest(&world);
    let mut start = [0u8; HOT_BYTES];
    pack_chunk_bytes(&world.slots[0].lock().unwrap().soa, &mut start);

    let mut ring = DeltaRing::new();
    let mut max_delta_bytes = 0usize;
    let mut rf = VmRegisterFile::default();
    let mut uniforms = SimUniforms::for_job(JOB_SEEKER);
    let mut run_tick = |tick: u64, out: &mut [u8; HOT_BYTES]| {
        uniforms.sim_tick = tick + 1;
        let mut hot = world.slots[0].lock().unwrap();
        execute_l4_chunk_vm(&mut hot, kernel, &uniforms, &mut rf, L4_MAX_CMDS_PER_CHUNK_DA);
        pack_chunk_bytes(&hot.soa, out);
    };

    // Predict 8 ticks of the hot chunk, take them back, then replay them
    let mut state = start;
    for tick in 0..MAX_PREDICTED_TICKS as u64 {
        let before = state;
        run_tick(tick, &mut state);
        max_delta_bytes = max_delta_bytes.max(ring.push(tick, &before, &state));
    }
    let predicted = state;
    for tick in (0..MAX_PREDICTED_TICKS as u64).rev() {
        ring.undo(tick, &mut state);
    }
    let rewind_memcmp_eq = state == start;
    unpack_chunk_bytes(&state, &mut world.slots[0].lock().unwrap().soa);
    for tick in 0..MAX_PREDICTED_TICKS as u64 {
        run_tick(tick, &mut state);
    }
    let replay_memcmp_eq = state == predicted;
    let confirmed_untouched = confirmed_digest(&world) == confirmed_before;

    // A peer that never predicts and one that predicts 8 ticks agree, under either session cap.
    // The two caps drop different commands, so peers must share the cap of the session profile.
    let peers = [SessionProfile::MobileCompact, SessionProfile::DesktopAaa].map(|session| {
        [0, MAX_PREDICTED_TICKS as u64].map(|depth| run_coop_peer(kernel, &init, PEER_TICKS, depth, session, true))
    });
    let depth0_eq_depth8 = peers.iter().all(|[a, b]| {
        a.digest == b.digest
            && [a, b].iter().all(|p| p.confirmed_job_runs == PEER_TICKS && p.reads == (PEER_TICKS - 1) / PEER_READ_PERIOD)
            && a.rollbacks == 0
            && b.rollbacks > 0
    });
    let session_cap_decides = peers[0][0].digest != peers[1][0].digest;
    max_delta_bytes = peers.iter().flatten().fold(max_delta_bytes, |max, p| max.max(p.max_record_bytes));

    let full_table_bytes = HOT_BYTES; // a full copy of the same 64 hot rows: 3,072 B
    let mut digest = fnv1a_bytes(14695981039346656037u64, &state);
    for [peer, _] in &peers {
        digest = fnv1a_bytes(digest, &peer.digest.to_le_bytes());
    }
    let invariant_ok = rewind_memcmp_eq
        && replay_memcmp_eq
        && confirmed_untouched
        && depth0_eq_depth8
        && session_cap_decides
        && max_delta_bytes < HOT_BYTES;

    K2Result {
        invariant_ok,
        counts: [0, 0, full_table_bytes as u64, max_delta_bytes as u64],
        hot_entities: HOT_ENTITIES,
        confirmed_only_entities: L4_NUM_ENTITIES - HOT_ENTITIES,
        max_delta_bytes_per_tick: max_delta_bytes,
        full_table_bytes,
        mem_saved_pct: cut_pct(max_delta_bytes as f64, full_table_bytes as f64),
        rewind_memcmp_eq,
        replay_memcmp_eq,
        confirmed_untouched,
        peer_ticks: PEER_TICKS,
        peer_rollbacks: peers[1][1].rollbacks,
        peer_confirmed_reads: peers[1][1].reads,
        depth0_eq_depth8,
        session_cap_decides,
        digest,
    }
}

// ============================================================================
// 8. Gate K3: L5 Visual-Only Parallel Flock/VFX (`--@stage --@job`, SC11)
// ============================================================================

#[repr(align(64))]
#[derive(Clone)]
pub struct StageChunkSoA64 {
    pub pos_x: [f32; CHUNK_LANES],
    pub pos_y: [f32; CHUNK_LANES],
    pub pos_z: [f32; CHUNK_LANES],
    pub vel_x: [f32; CHUNK_LANES],
    pub vel_y: [f32; CHUNK_LANES],
    pub vel_z: [f32; CHUNK_LANES],
    pub phase: [f32; CHUNK_LANES],
    pub particle_id: [u32; CHUNK_LANES],
}

impl Default for StageChunkSoA64 {
    fn default() -> Self {
        Self {
            pos_x: [0.0; CHUNK_LANES],
            pos_y: [0.0; CHUNK_LANES],
            pos_z: [0.0; CHUNK_LANES],
            vel_x: [0.0; CHUNK_LANES],
            vel_y: [0.0; CHUNK_LANES],
            vel_z: [0.0; CHUNK_LANES],
            phase: [0.0; CHUNK_LANES],
            particle_id: [0; CHUNK_LANES],
        }
    }
}

#[repr(align(128))]
#[derive(Clone)]
pub struct StageCmdSlab {
    pub cmds: [StageCmd32; L5_MAX_CMDS_PER_CHUNK],
    pub count: usize,
    pub cap: usize,
    pub st8_clamped: usize,
    pub dropped: u32, // commands past `cap`
    pub overflowed: bool, // commands were dropped, or the kernel stopped at its fuel cap or on a fault
}

impl StageCmdSlab {
    fn clear(&mut self, cap: usize) {
        self.count = 0;
        self.cap = cap.min(L5_MAX_CMDS_PER_CHUNK);
        self.st8_clamped = 0;
        self.dropped = 0;
        self.overflowed = false;
    }

    /// Commits the emission-order prefix `0..cap` (program order, then lane) and counts the rest.
    #[inline(always)]
    fn push_clamped(&mut self, cmd: StageCmd32) {
        if self.count < self.cap {
            self.cmds[self.count] = cmd;
            self.count += 1;
        } else {
            self.dropped += 1;
            self.overflowed = true;
        }
    }
}

impl Default for StageCmdSlab {
    fn default() -> Self {
        Self {
            cmds: [StageCmd32::default(); L5_MAX_CMDS_PER_CHUNK],
            count: 0,
            cap: L5_MAX_CMDS_PER_CHUNK,
            st8_clamped: 0,
            dropped: 0,
            overflowed: false,
        }
    }
}

pub struct StageChunkSlot {
    pub chunk_idx: u16,
    pub active_lanes: u8,
    pub soa: StageChunkSoA64,
    pub slab: StageCmdSlab,
    pub dispatches: u64,
}

impl StageChunkSlot {
    /// The kernel holds an opcode that the executor lacks. Nothing of the chunk is committed.
    #[cold]
    fn fault(&mut self, cap: usize) {
        self.slab.clear(cap);
        self.slab.overflowed = true;
        self.dispatches = 0;
    }
}

impl Default for StageChunkSlot {
    fn default() -> Self {
        Self {
            chunk_idx: 0,
            active_lanes: CHUNK_LANES as u8,
            soa: StageChunkSoA64::default(),
            slab: StageCmdSlab::default(),
            dispatches: 0,
        }
    }
}

pub fn generate_l5_particles(count: usize) -> Vec<StageParticle32> {
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let h0 = (i as u32).wrapping_mul(1664525).wrapping_add(1013904223);
        let h1 = h0.wrapping_mul(1664525).wrapping_add(1013904223);
        let h2 = h1.wrapping_mul(1664525).wrapping_add(1013904223);
        let u01 = |h: u32| -> f32 { (((h >> 8) & 0xFFFF) as f32) * (1.0f32 / 65536.0f32) };
        out.push(StageParticle32 {
            pos_x: canon_f32((u01(h0) - 0.5) * 160.0),
            pos_y: canon_f32(2.0 + u01(h1) * 40.0),
            pos_z: canon_f32((u01(h2) - 0.5) * 160.0),
            vel_x: canon_f32((u01(h0 ^ 0x5555_AAAA) - 0.5) * 12.0),
            vel_y: canon_f32((u01(h1 ^ 0xAAAA_5555) - 0.5) * 4.0),
            vel_z: canon_f32((u01(h2 ^ 0x3333_CCCC) - 0.5) * 12.0),
            phase: canon_f32(u01(h0 ^ 0x1357_9BDF) * 6.2831855f32),
            particle_id: 50_000 + i as u32,
        });
    }
    out
}

pub fn compile_l5_stage_flock_kernel() -> VerifiedKernel {
    let mut ops = Vec::with_capacity(64);
    ops.push(KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 32));
    for f in 0..7u8 {
        ops.push(KernelOp8::new(OP_VLOAD_F32, f, 0, f, 0));
    }
    ops.push(KernelOp8::new(OP_VLOAD_U32, 15, 0, 7, 0));

    // Phase advance + wind swirl (minimax sin/cos) + Philox shimmer
    ops.push(KernelOp8::new(OP_VADD_U, 6, 6, U_DT, 0)); // phase += dt
    ops.push(KernelOp8::new(OP_VSIN_F32, 8, 6, 0, 0));
    ops.push(KernelOp8::new(OP_VCOS_F32, 9, 6, 0, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 3, 3, 8, 0)); // vx += sin(phase)
    ops.push(KernelOp8::new(OP_VADD_F32, 5, 5, 9, 0)); // vz += cos(phase)
    ops.push(KernelOp8::new(OP_VMUL_U, 3, 3, U_DRAG, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 4, 4, U_DRAG, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 5, 5, U_DRAG, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 10, 3, U_DT, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 11, 4, U_DT, 0));
    ops.push(KernelOp8::new(OP_VMUL_U, 12, 5, U_DT, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 0, 0, 10, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 1, 1, 11, 0));
    ops.push(KernelOp8::new(OP_VADD_F32, 2, 2, 12, 0));
    ops.push(KernelOp8::new(OP_VPHILOX_UNIT_F32, 13, 15, 0, 0));

    // Store updated visual particle SoA
    for f in [0u8, 1, 2, 3, 4, 5, 6] {
        ops.push(KernelOp8::new(OP_VSTORE_F32, f, 0, f, 0));
    }

    // Emit L5 StageCmd32 (mesh instances, VFX particles, and ST8-clamped light flashes)
    ops.push(KernelOp8::new(OP_VCMP_GT_IMM, 1, 8, 0, 0.5f32.to_bits())); // m1 = sin(phase) > 0.5
    ops.push(KernelOp8::new(OP_VEMIT_STAGE_CMD, 1, 6, 13, STG_MESH_INSTANCE as u32));
    ops.push(KernelOp8::new(OP_AUX_PAYLOAD, 0, 1, 2, 15));

    ops.push(KernelOp8::new(OP_VCMP_GT_IMM, 2, 13, 0, 0.85f32.to_bits())); // m2 = shimmer > 0.85
    ops.push(KernelOp8::new(OP_VEMIT_STAGE_CMD, 2, 13, 8, STG_VFX_SPAWN_PARTICLE as u32));
    ops.push(KernelOp8::new(OP_AUX_PAYLOAD, 0, 1, 2, 15));

    ops.push(KernelOp8::new(OP_VCMP_GT_IMM, 3, 13, 0, 0.94f32.to_bits())); // m3 = flash > 0.94
    ops.push(KernelOp8::new(OP_VEMIT_STAGE_CMD, 3, 13, 9, STG_LIGHT_UPDATE as u32));
    ops.push(KernelOp8::new(OP_AUX_PAYLOAD, 0, 1, 2, 15));

    ops.push(KernelOp8::new(OP_HALT, 0, 0, 0, 0));

    let worst_fuel = fill_bb_fuel_blocks(&mut ops);
    let header = SkernelHeader64 {
        magic: *b"SKRN",
        version: 1,
        flags: SKRN_FLAG_IS_STAGE_L5 | SKRN_FLAG_USES_RNG,
        kernel_id_hash: 0x5A99_0005_0000_0001,
        schema_bundle_hash: SCHEMA_L5_PARTICLE,
        required_grants_mask: (1u32 << 7) | (1u32 << 22) | (1u32 << 6) | (1u32 << 20),
        static_worst_fuel_per_chunk: worst_fuel,
        chunk_fuel_cap: worst_fuel,
        aot_fn_id: 0,
        code_blake3_prefix: 0xAABB_CCDD_EEFF_0011,
        op_count: ops.len() as u16,
        bb_count: 1,
        max_cmds_per_chunk_mc: 64,
        max_cmds_per_chunk_da: 64,
        table_slot_count: 1,
        uniform_count: 32,
        reduce_slot_count: 0,
        max_loop_depth: 0,
        max_probe_ops_per_chunk: 0,
        max_vregs_used: 16,
        max_mregs_used: 4,
        reserved_zero: 0,
    };
    verify_kernel(&header, &ops, false, 0, false).expect("compiled L5 stage kernel must verify")
}

#[inline(never)]
pub fn execute_l5_chunk_vm(
    slot: &mut StageChunkSlot,
    kernel: &VerifiedKernel,
    uniforms: &SimUniforms,
    rf: &mut VmRegisterFile,
    cmd_cap: usize,
) {
    slot.slab.clear(cmd_cap);
    slot.dispatches = 0;
    // Checked before the first instruction, so a faulted chunk keeps its columns
    if kernel.op_set & !L5_OPS != 0 || kernel.header.schema_bundle_hash != SCHEMA_L5_PARTICLE {
        return slot.fault(cmd_cap);
    }
    // The tail lanes of the last chunk are off in mask 0, and every other mask is a subset of it
    let active_mask = lane_mask(slot.active_lanes);
    rf.m_bits[0] = active_mask;
    for i in 0..CHUNK_LANES {
        rf.m_bytes[0][i] = ((active_mask >> i) & 1) as u8;
    }
    for i in 0..32 {
        rf.uniforms[i] = uniforms.vals[i].to_bits();
    }

    let ops = &kernel.ops;
    let mut pc = 0usize;
    let mut fuel_used: u32 = 0;
    let fuel_cap: u32 = kernel.header.chunk_fuel_cap;
    let mut chunk_light_flashes = 0u32;
    let mut dispatches = 0u64;

    while pc < ops.len() {
        let ins = ops[pc];
        dispatches += 1;
        match ins.op {
            OP_HALT => break,
            OP_VFUEL_BLOCK => {
                let next_fuel = fuel_used.saturating_add(ins.imm32);
                if next_fuel > fuel_cap {
                    slot.slab.overflowed = true;
                    break;
                }
                fuel_used = next_fuel;
            }
            OP_VLOAD_F32 => {
                let d = (ins.dst as usize) & 31;
                let src: &[f32; CHUNK_LANES] = match ins.b {
                    0 => &slot.soa.pos_x,
                    1 => &slot.soa.pos_y,
                    2 => &slot.soa.pos_z,
                    3 => &slot.soa.vel_x,
                    4 => &slot.soa.vel_y,
                    5 => &slot.soa.vel_z,
                    _ => &slot.soa.phase,
                };
                for i in 0..CHUNK_LANES {
                    rf.vregs[d][i] = if ((active_mask >> i) & 1) != 0 { src[i].to_bits() } else { 0 };
                }
            }
            OP_VLOAD_U32 => {
                let d = (ins.dst as usize) & 31;
                for i in 0..CHUNK_LANES {
                    rf.vregs[d][i] = if ((active_mask >> i) & 1) != 0 { slot.soa.particle_id[i] } else { 0 };
                }
            }
            OP_VSTORE_F32 => {
                let s = (ins.dst as usize) & 31;
                let dst_arr: &mut [f32; CHUNK_LANES] = match ins.b {
                    0 => &mut slot.soa.pos_x,
                    1 => &mut slot.soa.pos_y,
                    2 => &mut slot.soa.pos_z,
                    3 => &mut slot.soa.vel_x,
                    4 => &mut slot.soa.vel_y,
                    5 => &mut slot.soa.vel_z,
                    _ => &mut slot.soa.phase,
                };
                kern_vstore_canon(dst_arr, rf, s);
            }
            OP_VADD_F32 => kern_vadd(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, (ins.b as usize) & 31),
            OP_VADD_U => kern_vadd_s(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, uniforms.vals[(ins.b as usize) & 31]),
            OP_VMUL_U => kern_vmul_s(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, uniforms.vals[(ins.b as usize) & 31]),
            OP_VSIN_F32 => kern_vsin(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VCOS_F32 => kern_vcos(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31),
            OP_VPHILOX_UNIT_F32 => kern_vphilox_unit(rf, (ins.dst as usize) & 31, (ins.a as usize) & 31, ins.imm32, uniforms),
            OP_VCMP_GT_IMM => kern_vcmp_gt_s(rf, (ins.dst as usize) & 7, (ins.a as usize) & 31, f32::from_bits(ins.imm32)),
            OP_VEMIT_STAGE_CMD => {
                let aux = ops[pc + 1];
                let mbits = rf.m_bits[(ins.dst as usize) & 7] & active_mask;
                if mbits != 0 {
                    let stg_op = (ins.imm32 & 0xFFFF) as u16;
                    let a0 = &rf.vregs[(ins.a as usize) & 31];
                    let a1 = &rf.vregs[(ins.b as usize) & 31];
                    let rx = &rf.vregs[(aux.dst as usize) & 31];
                    let ry = &rf.vregs[(aux.a as usize) & 31];
                    let rz = &rf.vregs[(aux.b as usize) & 31];
                    let ids = &rf.vregs[(aux.imm32 as usize) & 31];
                    let mut m = mbits;
                    while m != 0 {
                        let i = m.trailing_zeros() as usize;
                        m &= m - 1;
                        let mut flags = (((ins.imm32 >> 16) as u16) & 31) << STG_MAT_PARAM_ID_SHIFT;
                        if stg_op == STG_LIGHT_UPDATE {
                            // Per-chunk W-invariant ST8 3-flash clamp (pairs with global
                            // 3-flash/1s ITU-R BT.1702-3 ratchet at serial Stage drain, SC11)
                            flags |= STG_FLAG_ST8_CHECKED;
                            if chunk_light_flashes >= 3 {
                                slot.slab.st8_clamped += 1;
                                continue;
                            }
                            chunk_light_flashes += 1;
                        }
                        slot.slab.push_clamped(StageCmd32 {
                            op: stg_op,
                            flags,
                            target_id: ids[i],
                            sort_key: ((slot.chunk_idx as u32) << 6) | (i as u32),
                            px: canon_f32(f32::from_bits(rx[i])),
                            py: canon_f32(f32::from_bits(ry[i])),
                            pz: canon_f32(f32::from_bits(rz[i])),
                            aux0: canon_f32_bits(f32::from_bits(a0[i])),
                            aux1: canon_f32_bits(f32::from_bits(a1[i])),
                        });
                    }
                }
                pc += 1;
            }
            _ => return slot.fault(cmd_cap),
        }
        pc += 1;
    }
    slot.dispatches = dispatches;
}

/// Scalar L5 interpreter: the same kernel and the same input, one particle per dispatch (K3 baseline).
/// It applies no command cap and leaves its commands in particle order; see `stage_emission_order`.
#[inline(never)]
pub fn run_l5_scalar_stage_baseline(
    particles: &mut [StageParticle32],
    kernel: &VerifiedKernel,
    uniforms: &SimUniforms,
    cmds_out: &mut Vec<StageCmd32>,
) -> u64 {
    cmds_out.clear();
    let ops = &kernel.ops;
    let mut sregs = [0u32; NUM_FREGS];
    let mut smasks = [false; NUM_MREGS];
    smasks[0] = true;
    let mut scalar_ops = 0u64;
    let key = uniforms.philox_key();
    let t_lo = uniforms.sim_tick as u32;
    let t_hi = (uniforms.sim_tick >> 32) as u32;

    for (chunk_idx, chunk) in particles.chunks_mut(CHUNK_LANES).enumerate() {
        let mut chunk_flashes = 0u32;
        for (lane, p) in chunk.iter_mut().enumerate() {
            let mut pc = 0usize;
            while pc < ops.len() {
                let ins = ops[pc];
                scalar_ops += 1;
                match ins.op {
                    OP_HALT => break,
                    OP_VFUEL_BLOCK => {}
                    OP_VLOAD_F32 => {
                        let v = match ins.b {
                            0 => p.pos_x, 1 => p.pos_y, 2 => p.pos_z,
                            3 => p.vel_x, 4 => p.vel_y, 5 => p.vel_z, _ => p.phase,
                        };
                        sregs[(ins.dst as usize) & 31] = v.to_bits();
                    }
                    OP_VLOAD_U32 => sregs[(ins.dst as usize) & 31] = p.particle_id,
                    OP_VSTORE_F32 => {
                        let v = canon_f32(f32::from_bits(sregs[(ins.dst as usize) & 31]));
                        match ins.b {
                            0 => p.pos_x = v, 1 => p.pos_y = v, 2 => p.pos_z = v,
                            3 => p.vel_x = v, 4 => p.vel_y = v, 5 => p.vel_z = v, _ => p.phase = v,
                        }
                    }
                    OP_VADD_F32 => sregs[(ins.dst as usize) & 31] = (f32::from_bits(sregs[(ins.a as usize) & 31]) + f32::from_bits(sregs[(ins.b as usize) & 31])).to_bits(),
                    OP_VADD_U => sregs[(ins.dst as usize) & 31] = (f32::from_bits(sregs[(ins.a as usize) & 31]) + uniforms.vals[(ins.b as usize) & 31]).to_bits(),
                    OP_VMUL_U => sregs[(ins.dst as usize) & 31] = (f32::from_bits(sregs[(ins.a as usize) & 31]) * uniforms.vals[(ins.b as usize) & 31]).to_bits(),
                    OP_VSIN_F32 => sregs[(ins.dst as usize) & 31] = det_sin_f32(f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                    OP_VCOS_F32 => sregs[(ins.dst as usize) & 31] = det_cos_f32(f32::from_bits(sregs[(ins.a as usize) & 31])).to_bits(),
                    OP_VPHILOX_UNIT_F32 => sregs[(ins.dst as usize) & 31] = philox_unit_f32([t_lo, t_hi, sregs[(ins.a as usize) & 31], ins.imm32], key).to_bits(),
                    OP_VCMP_GT_IMM => smasks[(ins.dst as usize) & 7] = f32::from_bits(sregs[(ins.a as usize) & 31]) > f32::from_bits(ins.imm32),
                    OP_VEMIT_STAGE_CMD => {
                        let aux = ops[pc + 1];
                        if smasks[(ins.dst as usize) & 7] {
                            let stg_op = (ins.imm32 & 0xFFFF) as u16;
                            let mut flags = (((ins.imm32 >> 16) as u16) & 31) << STG_MAT_PARAM_ID_SHIFT;
                            let mut emit = true;
                            if stg_op == STG_LIGHT_UPDATE {
                                flags |= STG_FLAG_ST8_CHECKED;
                                if chunk_flashes >= 3 {
                                    emit = false;
                                } else {
                                    chunk_flashes += 1;
                                }
                            }
                            if emit {
                                cmds_out.push(StageCmd32 {
                                    op: stg_op,
                                    flags,
                                    target_id: sregs[(aux.imm32 as usize) & 31],
                                    sort_key: ((chunk_idx as u32) << 6) | (lane as u32),
                                    px: canon_f32(f32::from_bits(sregs[(aux.dst as usize) & 31])),
                                    py: canon_f32(f32::from_bits(sregs[(aux.a as usize) & 31])),
                                    pz: canon_f32(f32::from_bits(sregs[(aux.b as usize) & 31])),
                                    aux0: canon_f32_bits(f32::from_bits(sregs[(ins.a as usize) & 31])),
                                    aux1: canon_f32_bits(f32::from_bits(sregs[(ins.b as usize) & 31])),
                                });
                            }
                        }
                        pc += 1;
                    }
                    other => panic!("the scalar baseline does not run opcode 0x{other:02x}"),
                }
                pc += 1;
            }
        }
    }
    scalar_ops
}

/// The frame command stream of the serial Stage drain. Slabs are appended to it in chunk order, so no
/// merged copy exists beside it. An overflowed chunk keeps its prefix, and the drops are counted.
pub struct StageFrame {
    pub cmds: Vec<StageCmd32>,
    pub count: usize,
    pub st8_clamped: usize,
    pub dropped: u64,
    pub overflowed_chunks: usize,
}

impl StageFrame {
    fn new(num_chunks: usize) -> Self {
        Self {
            cmds: vec![StageCmd32::default(); num_chunks * L5_MAX_CMDS_PER_CHUNK],
            count: 0,
            st8_clamped: 0,
            dropped: 0,
            overflowed_chunks: 0,
        }
    }

    pub fn clear(&mut self) {
        self.count = 0;
        self.st8_clamped = 0;
        self.dropped = 0;
        self.overflowed_chunks = 0;
    }

    pub fn drain(&mut self, slab: &StageCmdSlab) {
        self.cmds[self.count..self.count + slab.count].copy_from_slice(&slab.cmds[..slab.count]);
        self.count += slab.count;
        self.st8_clamped += slab.st8_clamped;
        self.dropped += u64::from(slab.dropped);
        self.overflowed_chunks += usize::from(slab.overflowed);
    }
}

pub fn hash_stage_particles(particles: &[StageParticle32]) -> u64 {
    let mut h = 14695981039346656037u64;
    for p in particles {
        for v in [p.pos_x, p.pos_y, p.pos_z, p.vel_x, p.vel_y, p.vel_z, p.phase] {
            h = fnv1a_bytes(h, &canon_f32_bits(v).to_le_bytes());
        }
        h = fnv1a_bytes(h, &p.particle_id.to_le_bytes());
    }
    h
}

/// The particle arena in chunks, its chunk slots and the frame stream.
pub struct L5StageWorld {
    pub num_particles: usize,
    pub initial_chunks: Vec<StageChunkSoA64>,
    pub slots: Vec<Mutex<StageChunkSlot>>,
    pub frame: StageFrame,
}

impl L5StageWorld {
    pub fn new(particles: &[StageParticle32]) -> Self {
        let mut initial_chunks = Vec::new();
        let mut slots = Vec::new();
        for (c, chunk) in particles.chunks(CHUNK_LANES).enumerate() {
            let mut soa = StageChunkSoA64::default();
            for (i, p) in chunk.iter().enumerate() {
                soa.pos_x[i] = p.pos_x;
                soa.pos_y[i] = p.pos_y;
                soa.pos_z[i] = p.pos_z;
                soa.vel_x[i] = p.vel_x;
                soa.vel_y[i] = p.vel_y;
                soa.vel_z[i] = p.vel_z;
                soa.phase[i] = p.phase;
                soa.particle_id[i] = p.particle_id;
            }
            initial_chunks.push(soa.clone());
            slots.push(Mutex::new(StageChunkSlot {
                chunk_idx: c as u16,
                active_lanes: chunk.len() as u8,
                soa,
                ..StageChunkSlot::default()
            }));
        }
        let frame = StageFrame::new(slots.len());
        Self { num_particles: particles.len(), initial_chunks, slots, frame }
    }

    fn particles(&self) -> Vec<StageParticle32> {
        let mut out = Vec::with_capacity(self.num_particles);
        for slot in &self.slots {
            let g = slot.lock().unwrap();
            for i in 0..usize::from(g.active_lanes) {
                out.push(StageParticle32 {
                    pos_x: g.soa.pos_x[i],
                    pos_y: g.soa.pos_y[i],
                    pos_z: g.soa.pos_z[i],
                    vel_x: g.soa.vel_x[i],
                    vel_y: g.soa.vel_y[i],
                    vel_z: g.soa.vel_z[i],
                    phase: g.soa.phase[i],
                    particle_id: g.soa.particle_id[i],
                });
            }
        }
        out
    }

    /// Particle state, commands in stream order, clamped flashes and dropped commands.
    pub fn digest(&self) -> u64 {
        stage_digest(&self.particles(), &self.frame.cmds[..self.frame.count], self.frame.st8_clamped, self.frame.dropped)
    }
}

fn stage_digest(particles: &[StageParticle32], cmds: &[StageCmd32], st8_clamped: usize, dropped: u64) -> u64 {
    let mut h = 14695981039346656037u64;
    for v in [hash_stage_particles(particles), hash_stage_cmds(cmds), st8_clamped as u64, dropped] {
        h = fnv1a_bytes(h, &v.to_le_bytes());
    }
    h
}

/// Puts the scalar commands into the emission order of the VM: chunk, then program order, then lane.
/// The flock kernel emits its three ops in ascending `op` order, so `op` gives the program order.
fn stage_emission_order(cmds: &mut [StageCmd32]) {
    cmds.sort_by_key(|c| (c.sort_key >> 6, c.op, c.sort_key & 63));
}

/// Runs the frame `warmup + iters` times from the initial state and returns the median time and the digest.
/// `W = 1` is this thread alone. The drain is part of the time, the reset is not.
fn run_l5_frames(
    workers: usize,
    world: &mut L5StageWorld,
    kernel: &VerifiedKernel,
    uniforms: &SimUniforms,
    session: SessionProfile,
    warmup: usize,
    iters: usize,
) -> (f64, u64) {
    let cap = kernel.cmd_cap(session);
    let num_chunks = world.slots.len();
    let (epoch, alive) = (AtomicU64::new(0), AtomicU32::new(1));
    let (next, done) = (AtomicUsize::new(num_chunks), AtomicUsize::new(0));
    let helpers = workers - 1;
    let mut times = Vec::with_capacity(iters);
    let mut round_digests = Vec::with_capacity(warmup + iters);
    let run_chunks = |rf: &mut VmRegisterFile, slots: &[Mutex<StageChunkSlot>]| loop {
        let c = next.fetch_add(1, Ordering::Relaxed);
        if c >= num_chunks {
            break;
        }
        execute_l5_chunk_vm(&mut slots[c].lock().unwrap(), kernel, uniforms, rf, cap);
    };
    std::thread::scope(|s| {
        let L5StageWorld { slots, initial_chunks, frame, .. } = &mut *world;
        let slots = &*slots;
        for _ in 0..helpers {
            s.spawn(|| {
                let mut rf = VmRegisterFile::default();
                let mut seen = 0u64;
                loop {
                    let mut spins = 0u32;
                    while epoch.load(Ordering::Acquire) == seen {
                        spins = spins.wrapping_add(1);
                        if spins < 4096 { std::hint::spin_loop(); } else { std::thread::yield_now(); }
                    }
                    seen = epoch.load(Ordering::Acquire);
                    if alive.load(Ordering::Acquire) == 0 {
                        break;
                    }
                    run_chunks(&mut rf, slots);
                    done.fetch_add(1, Ordering::Release);
                }
            });
        }
        let mut rf = VmRegisterFile::default();
        for it in 0..warmup + iters {
            for (slot, soa) in slots.iter().zip(initial_chunks.iter()) {
                slot.lock().unwrap().soa.clone_from(soa);
            }
            let t0 = Instant::now();
            next.store(0, Ordering::Relaxed);
            done.store(0, Ordering::Relaxed);
            epoch.fetch_add(1, Ordering::AcqRel);
            run_chunks(&mut rf, slots);
            let mut spins = 0u32;
            while done.load(Ordering::Acquire) < helpers {
                spins = spins.wrapping_add(1);
                if spins < 1024 { std::hint::spin_loop(); } else { std::thread::yield_now(); }
            }
            frame.clear();
            for slot in slots {
                frame.drain(&slot.lock().unwrap().slab);
            }
            if it >= warmup {
                times.push(t0.elapsed().as_secs_f64() * 1e6);
            }
            round_digests.push(hash_stage_cmds(&frame.cmds[..frame.count]));
        }
        alive.store(0, Ordering::Release);
        epoch.fetch_add(1, Ordering::AcqRel);
    });
    // Checked after the scope: a panic inside it would leave the helpers spinning.
    let mut seen = None;
    for got in round_digests {
        same_round_digest(&mut seen, got);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (times[times.len() / 2], world.digest())
}

/// The MobileCompact frame: `batch` slabs are reused, drained in chunk order between batches. The
/// particle state stays in `arena`. Returns the time and the digest of one frame.
fn run_l5_batched(
    particles: &[StageParticle32],
    kernel: &VerifiedKernel,
    uniforms: &SimUniforms,
    batch: usize,
) -> (f64, u64) {
    let cap = kernel.cmd_cap(SessionProfile::MobileCompact);
    let mut world = L5StageWorld::new(particles);
    let mut arena = world.initial_chunks.clone();
    let mut slabs: Vec<StageChunkSlot> = (0..batch).map(|_| StageChunkSlot::default()).collect();
    let mut rf = VmRegisterFile::default();
    world.frame.clear();
    let t0 = Instant::now();
    for (b, chunks) in arena.chunks_mut(batch).enumerate() {
        for (i, (soa, slot)) in chunks.iter_mut().zip(slabs.iter_mut()).enumerate() {
            let c = b * batch + i;
            slot.chunk_idx = c as u16; // the index in the job, not the slab index
            slot.active_lanes = (particles.len() - c * CHUNK_LANES).min(CHUNK_LANES) as u8;
            std::mem::swap(&mut slot.soa, soa);
            execute_l5_chunk_vm(slot, kernel, uniforms, &mut rf, cap);
            std::mem::swap(&mut slot.soa, soa);
        }
        for slot in &slabs[..chunks.len()] {
            world.frame.drain(&slot.slab);
        }
    }
    let us = t0.elapsed().as_secs_f64() * 1e6;
    for (slot, soa) in world.slots.iter().zip(&arena) {
        slot.lock().unwrap().soa.clone_from(soa);
    }
    (us, world.digest())
}

/// Digests of three L4 ticks on one worker. With `stage`, an L5 frame runs before and after every tick
/// on the same worker and the same register file, as in the engine.
fn l4_ticks_beside_stage(l4_kernel: &VerifiedKernel, l5_kernel: &VerifiedKernel, stage: bool) -> Vec<(u64, u64, u64)> {
    let mut l4 = L4SimWorld::new(&generate_l4_entities(L4_NUM_ENTITIES));
    let l5 = L5StageWorld::new(&generate_l5_particles(L5_NUM_CHUNKS_MC * CHUNK_LANES));
    let mut rf = VmRegisterFile::default();
    let mut u4 = SimUniforms::for_job(JOB_SEEKER);
    let u5 = SimUniforms::for_job(JOB_FLOCK);
    let run_stage = |rf: &mut VmRegisterFile| {
        for slot in l5.slots.iter().filter(|_| stage) {
            execute_l5_chunk_vm(&mut slot.lock().unwrap(), l5_kernel, &u5, rf, L5_MAX_CMDS_PER_CHUNK);
        }
    };
    let mut out = Vec::new();
    for tick in 1..=3 {
        run_stage(&mut rf);
        u4.sim_tick = tick;
        for slot in &l4.slots {
            execute_l4_chunk_vm(&mut slot.lock().unwrap(), l4_kernel, &u4, &mut rf, L4_MAX_CMDS_PER_CHUNK_DA);
        }
        l4.finalize_tick(tick);
        run_stage(&mut rf);
        out.push(l4.digests());
    }
    out
}

pub struct K3Result {
    pub invariant_ok: bool,
    pub counts: [u64; 4], // baseline work, v2 work, baseline bytes, v2 bytes; 0 = does not exist
    pub scalar_us: f64,
    pub vm_w1_us: f64,
    pub vm_w4_us: f64,
    pub vm_w8_us: f64,
    pub mc_batched_w1_us: f64,
    pub within_dl_budget: bool,
    pub wall_saved_pct: f64,
    pub cpu_saved_pct: f64,
    pub dispatch_saved_pct: f64,
    pub mem_saved_pct: f64,
    pub l4_sim_digest_unchanged: bool,
    pub w1_to_w8_bit_exact: bool,
    pub scalar_outputs_eq: bool,
    pub tail_8147_eq: bool,
    pub batches_eq: bool,
    pub cmds_emitted: usize,
    pub cmds_dropped: u64,
    pub st8_flashes_clamped: usize,
    pub digest: u64,
}

pub fn run_gate_k3() -> K3Result {
    let kernel = compile_l5_stage_flock_kernel();
    let init = generate_l5_particles(L5_NUM_PARTICLES);
    let uniforms = SimUniforms::for_job(JOB_FLOCK);
    let session = SessionProfile::DesktopAaa;

    // Scalar baseline
    let stream_cmds = L5_NUM_CHUNKS * L5_MAX_CMDS_PER_CHUNK;
    let mut scalar_buf = init.clone();
    let mut scalar_cmds = Vec::with_capacity(stream_cmds);
    let mut scalar_samples = Vec::with_capacity(12);
    let mut scalar_ops = 0u64;
    let mut scalar_seen = None;
    for it in 0..15 {
        scalar_buf.copy_from_slice(&init);
        let t0 = Instant::now();
        scalar_ops = run_l5_scalar_stage_baseline(&mut scalar_buf, &kernel, &uniforms, &mut scalar_cmds);
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        same_round_digest(&mut scalar_seen, hash_stage_cmds(&scalar_cmds));
        if it >= 3 {
            scalar_samples.push(dt);
        }
    }
    scalar_samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let scalar_us = scalar_samples[scalar_samples.len() / 2];
    // Both arms run on one worker and hold the particles, the frame stream and one set of registers;
    // the VM slots are billed with their locks, and each further worker adds one VmRegisterFile
    let scalar_bytes = init.len() * size_of::<StageParticle32>()
        + scalar_cmds.capacity() * size_of::<StageCmd32>()
        + SCALAR_REGISTER_BYTES;
    stage_emission_order(&mut scalar_cmds); // outside the time, in favour of the baseline

    let mut world = L5StageWorld::new(&init);
    let vm_bytes = std::mem::size_of_val(world.slots.as_slice())
        + std::mem::size_of_val(world.frame.cmds.as_slice())
        + size_of::<VmRegisterFile>();
    let (vm_w1_us, dig_w1) = run_l5_frames(1, &mut world, &kernel, &uniforms, session, 20, 100);
    let vec_ops: u64 = world.slots.iter().map(|s| s.lock().unwrap().dispatches).sum();
    let (cmds_emitted, cmds_dropped, st8_clamped) = (world.frame.count, world.frame.dropped, world.frame.st8_clamped);
    let scalar_outputs_eq = stage_digest(&scalar_buf, &scalar_cmds, st8_clamped, 0) == dig_w1;
    let (_, dig_w2) = run_l5_frames(2, &mut world, &kernel, &uniforms, session, 20, 60);
    let (vm_w4_us, dig_w4) = run_l5_frames(4, &mut world, &kernel, &uniforms, session, 20, 100);
    let (vm_w8_us, dig_w8) = run_l5_frames(8, &mut world, &kernel, &uniforms, session, 20, 100);
    let w1_to_w8_bit_exact = dig_w1 == dig_w2 && dig_w1 == dig_w4 && dig_w1 == dig_w8;

    // 8,147 particles: 127 full chunks and one of 19 lanes
    let tail_8147_eq = {
        let part = &init[..L5_TAIL_PARTICLES];
        let mut tail = L5StageWorld::new(part);
        let (_, one) = run_l5_frames(1, &mut tail, &kernel, &uniforms, session, 0, 2);
        let (_, eight) = run_l5_frames(8, &mut tail, &kernel, &uniforms, session, 0, 2);
        let mut buf = part.to_vec();
        run_l5_scalar_stage_baseline(&mut buf, &kernel, &uniforms, &mut scalar_cmds);
        stage_emission_order(&mut scalar_cmds);
        one == eight && one == stage_digest(&buf, &scalar_cmds, tail.frame.st8_clamped, 0) && one != dig_w1
    };

    // MobileCompact: 4,096 particles in batches of 24 reused slabs give the frame of one batch of 64
    let mc_part = &init[..L5_NUM_CHUNKS_MC * CHUNK_LANES];
    let mut mc_times = Vec::with_capacity(20);
    let whole = run_l5_batched(mc_part, &kernel, &uniforms, L5_NUM_CHUNKS_MC).1;
    let mut batches_eq = true;
    for _ in 0..20 {
        let (us, digest) = run_l5_batched(mc_part, &kernel, &uniforms, L5_BATCH_CHUNKS_MC);
        batches_eq &= digest == whole;
        mc_times.push(us);
    }
    mc_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    batches_eq &= run_l5_batched(&init, &kernel, &uniforms, L5_BATCH_CHUNKS_MC).1 == dig_w1;

    let l4_kernel = compile_l4_seeker_kernel(L4_MAX_CMDS_PER_CHUNK_DA as u16, L4_MAX_CMDS_PER_CHUNK_MC as u16, false);
    let l4_sim_digest_unchanged =
        l4_ticks_beside_stage(&l4_kernel, &kernel, true) == l4_ticks_beside_stage(&l4_kernel, &kernel, false);

    let best_l5_us = vm_w1_us.min(vm_w4_us).min(vm_w8_us);
    let invariant_ok = w1_to_w8_bit_exact
        && scalar_outputs_eq
        && tail_8147_eq
        && batches_eq
        && l4_sim_digest_unchanged
        && st8_clamped > 0
        && cmds_emitted > 0;

    K3Result {
        invariant_ok,
        counts: [scalar_ops, vec_ops, scalar_bytes as u64, vm_bytes as u64],
        scalar_us,
        vm_w1_us,
        vm_w4_us,
        vm_w8_us,
        mc_batched_w1_us: mc_times[mc_times.len() / 2],
        within_dl_budget: vm_w1_us <= K3_DL_BUDGET_US,
        wall_saved_pct: cut_pct(best_l5_us, scalar_us),
        cpu_saved_pct: cut_pct(vm_w1_us, scalar_us), // one thread against one thread
        dispatch_saved_pct: cut_pct(vec_ops as f64, scalar_ops as f64),
        mem_saved_pct: cut_pct(vm_bytes as f64, scalar_bytes as f64),
        l4_sim_digest_unchanged,
        w1_to_w8_bit_exact,
        scalar_outputs_eq,
        tail_8147_eq,
        batches_eq,
        cmds_emitted,
        cmds_dropped,
        st8_flashes_clamped: st8_clamped,
        digest: dig_w1,
    }
}

// ============================================================================
// 9. Gate K4: O(N) Verifier Negative Controls + UGC Overflow Quarantine
// ============================================================================

pub struct K4Result {
    citizen: CitizenProbe,
    tree: CitizenProbe,
    pub invariant_ok: bool,
    pub negative_controls_passed: usize,
    pub negative_controls_total: usize,
    pub quarantine_w_invariant: bool,
    pub quarantine_until_tick: u64,
    pub digest: u64,
}

/// Compact UGC overflow-test kernel verified cleanly under aggregate `64 * static_fuel <= UGC_FUEL_DA`.
pub fn compile_l4_ugc_overflow_kernel(max_cmds_da: u16, max_cmds_mc: u16) -> VerifiedKernel {
    let mut ops = vec![
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 16),
        KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
        KernelOp8::new(OP_VLOAD_F32, 1, 0, 1, 0),
        KernelOp8::new(OP_VLOAD_F32, 2, 0, 2, 0),
        KernelOp8::new(OP_VLOAD_F32, 6, 0, 6, 0),
        KernelOp8::new(OP_VCMP_GT_IMM, 1, 6, 0, 0.0f32.to_bits()),
        KernelOp8::new(OP_VLOAD_U32, 3, 0, 11, 0),
        KernelOp8::new(OP_VEMIT_SIM_CMD, 1, 6, 0, SIM_CMD_AOE_DAMAGE as u32),
        KernelOp8::new(OP_AUX_PAYLOAD, 0, 1, 2, 3),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    let worst_fuel = fill_bb_fuel_blocks(&mut ops);
    let mut h = minimal_valid_header(ops.len() as u16, 0, worst_fuel);
    h.max_cmds_per_chunk_mc = max_cmds_mc;
    h.max_cmds_per_chunk_da = max_cmds_da;
    verify_kernel(&h, &ops, true, SMOD_CAP_HAS_SIM_KERNEL, false)
        .expect("compact UGC overflow kernel must verify within aggregate UGC_FUEL_DA")
}

fn minimal_valid_header(op_count: u16, flags: u16, fuel: u32) -> SkernelHeader64 {
    let is_l5 = flags & SKRN_FLAG_IS_STAGE_L5 != 0;
    SkernelHeader64 {
        magic: *b"SKRN",
        version: 1,
        flags,
        kernel_id_hash: 1,
        schema_bundle_hash: if is_l5 { SCHEMA_L5_PARTICLE } else { SCHEMA_L4_SEEKER },
        required_grants_mask: 1 << 27,
        static_worst_fuel_per_chunk: fuel,
        chunk_fuel_cap: fuel,
        aot_fn_id: 0,
        code_blake3_prefix: 0,
        op_count,
        bb_count: 1,
        max_cmds_per_chunk_mc: 64,
        max_cmds_per_chunk_da: if is_l5 { 64 } else { 128 },
        table_slot_count: 1,
        uniform_count: 32,
        reduce_slot_count: 1,
        max_loop_depth: 1,
        max_probe_ops_per_chunk: if is_l5 { 0 } else { 4 },
        max_vregs_used: 32,
        max_mregs_used: 8,
        reserved_zero: 0,
    }
}

/// Wraps `body` in a fuel block and `HALT`, with the exact fuel in a minimal header.
fn control_kernel(body: &[KernelOp8], flags: u16) -> (SkernelHeader64, Vec<KernelOp8>) {
    let mut ops = vec![KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 0)];
    ops.extend_from_slice(body);
    ops.push(KernelOp8::new(OP_HALT, 0, 0, 0, 0));
    let fuel = fill_bb_fuel_blocks(&mut ops);
    (minimal_valid_header(ops.len() as u16, flags, fuel), ops)
}

/// One control per limit. Each case is one change to a kernel that verifies, so only that change can
/// cause the error, and the error must be the one that names the limit.
fn limit_controls() -> Vec<bool> {
    let op = KernelOp8::new;
    let verify = |h: &SkernelHeader64, ops: &[KernelOp8], is_ugc: bool| verify_kernel(h, ops, is_ugc, SMOD_CAP_HAS_SIM_KERNEL, false).err();
    let mut checks = Vec::new();

    // A read-write L4 kernel that uses every declared resource: r0..r3, m0..m2, uniforms 0..=14,
    // reduction slots 0..=3, loop depth 2 and one probe op
    let loads = [op(OP_VLOAD_F32, 0, 0, 0, 0), op(OP_VLOAD_F32, 1, 0, 1, 0), op(OP_VLOAD_F32, 2, 0, 2, 0), op(OP_VLOAD_U32, 3, 0, 11, 0)];
    let mut body = loads.to_vec();
    body.extend([
        op(OP_VCMP_GT_IMM, 1, 0, 0, 0),
        op(OP_VCMP_LT, 2, 0, 1, 0),
        op(OP_VLOOP_BEGIN, 0, 1, 2, 13), // PCs count from the leading fuel block
        op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
        op(OP_VLOOP_BEGIN, 0, 2, 2, 12),
        op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
        op(OP_VMUL_U, 0, 0, U_DT, 0),
        op(OP_VLOOP_END, 0, 2, 0, 0),
        op(OP_VLOOP_END, 0, 1, 0, 0),
        op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
        op(OP_VSTORE_F32, 0, 0, 0, 0),
        op(OP_VREDUCE_TREE_SUM_F32, 0, 0, 0, 0),
        op(OP_VEMIT_SIM_CMD, 2, 0, 1, SIM_CMD_AOE_DAMAGE as u32),
        op(OP_AUX_PAYLOAD, 0, 1, 2, 3),
    ]);
    body[6].imm32 = 13;
    let (mut good, ops) = control_kernel(&body, 0);
    good.bb_count = 4;
    good.max_vregs_used = 4;
    good.max_mregs_used = 3;
    good.uniform_count = U_DT + 1;
    good.reduce_slot_count = 4;
    good.max_loop_depth = 2;
    good.max_probe_ops_per_chunk = 0;
    checks.push(verify(&good, &ops, false).is_none() && verify(&good, &ops, true).is_none());
    type Edit = fn(&mut SkernelHeader64);
    let edits: [(Edit, VerifyError); 27] = [
        (|h| h.magic[0] = b'X', VerifyError::BadMagicOrVersion),
        (|h| h.version = 2, VerifyError::BadMagicOrVersion),
        (|h| h.reserved_zero = 1, VerifyError::ReservedByteNotZero),
        (|h| h.flags |= 1 << 7, VerifyError::UnknownHeaderFlag),
        (|h| h.flags |= SKRN_FLAG_DOUBLE_BUFFERED_RW, VerifyError::FailDetWithoutDoubleBuffer),
        (|h| h.flags |= SKRN_FLAG_OVERFLOW_FAIL_DET, VerifyError::FailDetWithoutDoubleBuffer),
        (|h| h.flags |= SKRN_FLAG_DOUBLE_BUFFERED_RW | SKRN_FLAG_OVERFLOW_FAIL_DET, VerifyError::FailDetWithoutDoubleBuffer),
        (|h| h.flags |= SKRN_FLAG_HAS_AOT_SYM, VerifyError::AotSymbolMismatch), // no symbol ID
        (|h| h.aot_fn_id = 1, VerifyError::AotSymbolMismatch), // no flag
        (|h| h.schema_bundle_hash ^= 1, VerifyError::UnknownSchema),
        (|h| h.schema_bundle_hash = SCHEMA_L5_PARTICLE, VerifyError::UnknownSchema),
        (|h| h.static_worst_fuel_per_chunk += 1, VerifyError::RwFuelCapMismatch),
        (|h| h.chunk_fuel_cap -= 1, VerifyError::RwFuelCapMismatch),
        (|h| h.table_slot_count = 2, VerifyError::TableCount),
        (|h| h.bb_count -= 1, VerifyError::BasicBlockCount),
        (|h| h.max_vregs_used -= 1, VerifyError::VregCount),
        (|h| h.max_vregs_used = 33, VerifyError::VregCount),
        (|h| h.max_mregs_used -= 1, VerifyError::MregCount),
        (|h| h.max_mregs_used = 9, VerifyError::MregCount),
        (|h| h.uniform_count -= 1, VerifyError::UniformCount),
        (|h| h.uniform_count = 33, VerifyError::UniformCount),
        (|h| h.reduce_slot_count -= 1, VerifyError::ReduceSlotCount),
        (|h| h.reduce_slot_count = 9, VerifyError::ReduceSlotCount),
        (|h| h.max_loop_depth -= 1, VerifyError::LoopDepth),
        (|h| h.max_loop_depth = 5, VerifyError::LoopDepth),
        (|h| h.max_cmds_per_chunk_mc = 65, VerifyError::CommandCap),
        (|h| h.max_cmds_per_chunk_da = 129, VerifyError::CommandCap),
    ];
    for (edit, want) in edits {
        let mut h = good;
        edit(&mut h);
        checks.push(verify(&h, &ops, false) == Some(want));
    }
    // The flag and the ID together are valid for first-party content and never for UGC
    let mut aot = good;
    aot.flags |= SKRN_FLAG_HAS_AOT_SYM;
    aot.aot_fn_id = 1;
    checks.push(verify(&aot, &ops, false).is_none() && verify(&aot, &ops, true) == Some(VerifyError::AotSymbolMismatch));
    // A probe reads one uniform that no field of the instruction names: the default radius, or the
    // epsilon when it brings its own radius
    checks.push([(0u32, U_ALERT_RADIUS), (1.0f32.to_bits(), U_EPS)].iter().all(|&(radius, implicit)| {
        let probe = [op(OP_VSPATIAL_PROBE_DIST, 4, 0, 0, 0), op(OP_AUX_PAYLOAD, 0, 0, 0, radius)];
        let (h, ops) = control_kernel(&[&loads[..], &probe].concat(), 0);
        let uniforms = |count: u8| verify(&SkernelHeader64 { uniform_count: count, ..h }, &ops, false);
        uniforms(implicit) == Some(VerifyError::UniformCount) && uniforms(implicit + 1).is_none()
    }));
    let mut probes = good;
    probes.max_probe_ops_per_chunk = MAX_PROBE_OPS_PER_CHUNK + 1;
    checks.push(verify(&probes, &ops, false) == Some(VerifyError::ProbeOpCap));

    // Instruction fields: the same kernel with one other word
    let with = |tail: &[KernelOp8]| {
        let (h, ops) = control_kernel(&[&loads[..], &[op(OP_VCMP_GT_IMM, 1, 0, 0, 0)], tail].concat(), 0);
        verify(&SkernelHeader64 { reduce_slot_count: 4, ..h }, &ops, false)
    };
    let emit = |imm32: u32| with(&[op(OP_VEMIT_SIM_CMD, 1, 0, 1, imm32), op(OP_AUX_PAYLOAD, 0, 1, 2, 3)]);
    let aoe = SIM_CMD_AOE_DAMAGE as u32;
    checks.push(emit(aoe).is_none() && emit(aoe | 0x3FF << 16).is_none());
    // Kinds that no table defines, and a sequence number wider than the 10 bits of `lane_seq`
    for bad in [0, 3, 255, aoe | 1024 << 16] {
        checks.push(emit(bad) == Some(VerifyError::ForbiddenSo6Command));
    }
    // Reduction slots: i64 0..=2 and one f32 tree sum
    let scale = 1.0f32.to_bits();
    for (opcode, a, imm, last) in [(OP_VREDUCE_SUM_I64, 0, scale, 2), (OP_VREDUCE_COUNT_MASK, 1, 0, 2), (OP_VREDUCE_TREE_SUM_F32, 0, 0, 0)] {
        checks.push(with(&[op(opcode, last, a, 0, imm)]).is_none() && with(&[op(opcode, last + 1, a, 0, imm)]) == Some(VerifyError::RegOutOfBounds));
    }

    // L5: the command cap, no probe ops, the UGC fuel limit and the dev-only debug op
    let stage_body = |stg_op: u16, fuel_ops: usize| {
        let mut body = vec![op(OP_VLOAD_F32, 0, 0, 0, 0), op(OP_VLOAD_U32, 1, 0, 7, 0), op(OP_VCMP_GT_IMM, 1, 0, 0, 0)];
        body.extend(vec![op(OP_VSIN_F32, 0, 0, 0, 0); fuel_ops]);
        body.extend([op(OP_VEMIT_STAGE_CMD, 1, 0, 0, stg_op as u32), op(OP_AUX_PAYLOAD, 0, 0, 0, 1)]);
        control_kernel(&body, SKRN_FLAG_IS_STAGE_L5)
    };
    let (l5, l5_ops) = stage_body(STG_MESH_INSTANCE, 0);
    checks.push(verify(&l5, &l5_ops, false).is_none() && verify(&l5, &l5_ops, true).is_none());
    let l5_edits: [(Edit, VerifyError); 4] = [
        (|h| h.max_cmds_per_chunk_mc = 65, VerifyError::CommandCap),
        (|h| h.max_cmds_per_chunk_da = 65, VerifyError::CommandCap),
        (|h| h.max_probe_ops_per_chunk = 1, VerifyError::ProbeOpCap),
        (|h| h.schema_bundle_hash = SCHEMA_L4_SEEKER, VerifyError::UnknownSchema),
    ];
    for (edit, want) in l5_edits {
        let mut h = l5;
        edit(&mut h);
        checks.push(verify(&h, &l5_ops, false) == Some(want));
    }
    // 128 chunks of 99 fuel fit the Stage limit (98,304) and not the UGC limit (12,288)
    let (heavy, heavy_ops) = stage_body(STG_MESH_INSTANCE, 3);
    checks.push(heavy.chunk_fuel_cap == 99 && verify(&heavy, &heavy_ops, false).is_none()
        && verify(&heavy, &heavy_ops, true) == Some(VerifyError::UgcExceedsQuota));
    let (dbg, dbg_ops) = stage_body(STG_DEBUG_PRIM, 0);
    let debug = |is_ugc: bool, is_dev: bool| {
        verify_kernel_with_chunks(&dbg, &dbg_ops, is_ugc, SMOD_CAP_HAS_SIM_KERNEL, false, 128, is_dev).err()
    };
    checks.push(debug(false, true).is_none()
        && [debug(false, false), debug(true, true), debug(true, false)].iter().all(|e| *e == Some(VerifyError::InvalidStageCommandOp)));
    checks
}

/// Twelve of 64 rows are occupied, with gaps. The first four rows hold the ends of each column type.
fn citizens_hot_chunk() -> CitizensHotChunk {
    let at = |i: usize, ends: [i64; 4]| if i < 4 { ends[i] } else { i as i64 * 37 % 101 };
    CitizensHotChunk {
        hunger_q8: std::array::from_fn(|i| at(i, [0, 255, 128, 1]) as u8),
        energy_q8: std::array::from_fn(|i| at(i, [255, 0, 1, 128]) as u8),
        mood_q15: std::array::from_fn(|i| at(i, [-32_768, -1, 256, 32_512]) as i16),
        wealth_q16: std::array::from_fn(|i| at(i, [i64::from(i32::MIN), -1, 256, i64::from(i32::MAX)]) as i32),
        district_id: std::array::from_fn(|i| at(i, [65_535, 32_768, 256, 0]) as u16),
        entity_id: std::array::from_fn(|i| at(i, [i64::from(u32::MAX), 1 << 31, 256, 0]) as u32),
        occupied: 0x0000_0000_0000_6DBF,
    }
}

/// Loads each column of `ws/citizens_hot` and emits it as the target of one command, so the commands show
/// what the kernel read. `extra` goes in front of `HALT`.
fn citizens_kernel(extra: &[KernelOp8], flags: u16) -> (SkernelHeader64, Vec<KernelOp8>) {
    let op = KernelOp8::new;
    let mut body = vec![op(OP_VSPLAT_IMM, 0, 0, 0, 1.0f32.to_bits())];
    for col in 0..6u8 {
        body.extend([
            op(OP_VLOAD_U32, 1 + col, 0, col, 0),
            op(OP_VEMIT_SIM_CMD, 0, 0, 0, SIM_CMD_SEEKER_LOCK as u32 | u32::from(col) << 16),
            op(OP_AUX_PAYLOAD, 0, 0, 0, 1 + u32::from(col)),
        ]);
    }
    body.extend_from_slice(extra);
    let (h, ops) = control_kernel(&body, flags);
    (SkernelHeader64 { schema_bundle_hash: SCHEMA_WORLD_CITIZENS_HOT, ..h }, ops)
}

/// What the kernel of `citizens_kernel` must emit, from the values of the chunk.
fn citizens_targets(c: &CitizensHotChunk) -> Vec<u32> {
    let rows = |col: &dyn Fn(usize) -> i64| -> Vec<u32> {
        (0..CHUNK_LANES).filter(|i| c.occupied >> i & 1 != 0).map(|i| col(i) as u32).collect()
    };
    [
        rows(&|i| i64::from(c.hunger_q8[i])),
        rows(&|i| i64::from(c.energy_q8[i])),
        rows(&|i| i64::from(c.mood_q15[i])),
        rows(&|i| i64::from(c.wealth_q16[i])),
        rows(&|i| i64::from(c.district_id[i])),
        rows(&|i| i64::from(c.entity_id[i])),
    ]
    .concat()
}

fn run_citizens(kernel: &VerifiedKernel) -> ChunkSlot<CitizensHotChunk> {
    let mut slot = ChunkSlot::with_columns(citizens_hot_chunk());
    execute_l4_chunk_vm(&mut slot, kernel, &SimUniforms::default(), &mut VmRegisterFile::default(), L4_MAX_CMDS_PER_CHUNK_DA);
    slot
}

/// World table `ws/citizens_hot` and the capabilities word of `.smod v2`: the accepted case first, then one
/// change at a time. Also returns the hash of the commands that the accepted kernel emits.
fn world_table_controls() -> (Vec<bool>, u64) {
    let op = KernelOp8::new;
    let verify = |(h, ops): &(SkernelHeader64, Vec<KernelOp8>)| verify_kernel(h, ops, false, 0, false).err();
    let mut checks = Vec::new();

    let good = citizens_kernel(&[], 0);
    let ugc = |caps: u64| verify_kernel(&good.0, &good.1, true, caps, false).err();
    checks.push(verify(&good).is_none() && ugc(SMOD_CAP_HAS_SIM_KERNEL).is_none() && ugc(SMOD_CAPS_KNOWN).is_none());
    let slot = run_citizens(&verify_kernel(&good.0, &good.1, false, 0, false).expect("the world-table kernel verifies"));
    let cmds = &slot.slab.cmds[..slot.slab.count];
    checks.push(!slot.slab.overflowed && cmds.iter().map(|c| c.target_id).collect::<Vec<_>>() == citizens_targets(&slot.soa));

    // A store to each column, a seventh column, an f32 load and the Stage layer
    checks.push((0..6).all(|col| verify(&citizens_kernel(&[op(OP_VSTORE_F32, 0, 0, col, 0)], 0)) == Some(VerifyError::ReadOnlyTable)));
    checks.push(verify(&citizens_kernel(&[op(OP_VLOAD_U32, 1, 0, 6, 0)], 0)) == Some(VerifyError::ColOutOfBounds));
    checks.push((0..6).all(|col| verify(&citizens_kernel(&[op(OP_VLOAD_F32, 1, 0, col, 0)], 0)) == Some(VerifyError::ColOutOfBounds)));
    let (stage, stage_ops) = control_kernel(&[op(OP_VLOAD_U32, 0, 0, 5, 0)], SKRN_FLAG_IS_STAGE_L5);
    checks.push(verify(&(SkernelHeader64 { schema_bundle_hash: SCHEMA_WORLD_CITIZENS_HOT, ..stage }, stage_ops)) == Some(VerifyError::UnknownSchema));
    // Bit 61 of `UgcHeader256` admits no kernel, and an unknown package bit is refused beside bit 2
    checks.push([0, 0b011, UGC_HEADER_HAS_SIM_KERNEL].into_iter().all(|caps| ugc(caps) == Some(VerifyError::UgcMissingKernelCapability)));
    checks.push((3..64).all(|bit| ugc(SMOD_CAP_HAS_SIM_KERNEL | 1 << bit) == Some(VerifyError::UnknownSmodCapability)));
    // A kernel names exactly one table, also when it loads nothing
    let (bare, bare_ops) = control_kernel(&[op(OP_VSPLAT_IMM, 0, 0, 0, 0)], 0);
    checks.push(verify(&(bare, bare_ops.clone())).is_none()
        && verify(&(SkernelHeader64 { table_slot_count: 0, ..bare }, bare_ops)) == Some(VerifyError::TableCount));
    (checks, hash_sim_cmds(cmds))
}

/// Independent full scan. Visit empty chunks, use the negotiated logical cap,
/// append in source order and sort ties stably. Only this off-step oracle allocates.
fn citizen_reference(job: &CitizenJob<'_>) -> (Vec<SimCmd32>, WorldReductions, u64) {
    let mut out = Vec::new();
    let mut red = WorldReductions::default();
    let mut hp = [0f32; L4_NUM_CHUNKS];
    let mut rf = VmRegisterFile::default();
    let mut dispatches = 0;
    for (c, src) in job.chunks.iter().enumerate() {
        let mut slot = ChunkSlot::with_columns(src.clone());
        slot.chunk_idx = c as u16;
        slot.active_lanes = (job.rows - CHUNK_LANES * c).min(CHUNK_LANES) as u8;
        execute_l4_chunk_vm(&mut slot, job.kernel, job.uniforms, &mut rf, job.kernel.cmd_cap(job.session));
        dispatches += slot.dispatches;
        red.sum_threat_q = red.sum_threat_q.wrapping_add(slot.red.sum_threat_q);
        red.sum_dmg_q = red.sum_dmg_q.wrapping_add(slot.red.sum_dmg_q);
        red.alive_count = red.alive_count.wrapping_add(slot.red.alive_count);
        red.total_fuel_used += u64::from(slot.red.fuel_used);
        hp[c] = slot.red.sum_hp_f32;
        if slot.slab.overflowed {
            red.quarantined_until_tick = job.control_tick.saturating_add(QUARANTINE_TICKS);
        }
        out.extend_from_slice(&slot.slab.cmds[..slot.slab.count]);
    }
    red.sum_hp_f32 = binary_tree_reduce_f32(hp);
    out.sort_by_key(|c| (c.target_id, c.lane_seq & 1023));
    (out, red, dispatches)
}

fn citizen_chunks(occupied: u64) -> Vec<CitizensHotChunk> {
    (0..L4_NUM_CHUNKS).map(|c| {
        let mut chunk = citizens_hot_chunk();
        chunk.occupied = occupied.rotate_left(c as u32);
        chunk.entity_id = std::array::from_fn(|i| (c * CHUNK_LANES + i) as u32);
        chunk
    }).collect()
}

pub(crate) fn citizen_fixture() -> (Vec<CitizensHotChunk>, VerifiedKernel) {
    let chunks = citizen_chunks(1 | (1 << 13) | (1 << 63));
    let (mut h, ops) = citizens_kernel(&[], 0);
    h.max_cmds_per_chunk_mc = 32;
    h.required_grants_mask |= (1 << 6) | (1 << 9);
    let kernel = verify_kernel(&h, &ops, false, 0, true).unwrap();
    (chunks, kernel)
}

pub(crate) fn citizen_tree_fixture() -> (Vec<CitizensHotChunk>, VerifiedKernel) {
    let chunks = citizen_chunks(1 | (1 << 13) | (1 << 33) | (1 << 63));
    let op = KernelOp8::new;
    let (mut h, ops) = control_kernel(&[
        op(OP_VLOAD_U32, 0, 0, 5, 0),
        op(OP_VPHILOX_UNIT_F32, 1, 0, 0, 0xFEDC_1234),
        op(OP_VREDUCE_TREE_SUM_F32, 0, 1, 0, 0),
        op(OP_VSPLAT_IMM, 1, 0, 0, 0), // the tree must survive this overwrite
    ], SKRN_FLAG_USES_RNG);
    h.schema_bundle_hash = SCHEMA_WORLD_CITIZENS_HOT;
    h.max_cmds_per_chunk_mc = 0;
    h.max_cmds_per_chunk_da = 0;
    h.required_grants_mask |= (1 << 9) | (1 << 27);
    h.reduce_slot_count = 4;
    (chunks, verify_kernel(&h, &ops, false, 0, true).unwrap())
}

struct CitizenProbe {
    equal: bool,
    full_dispatches: u64,
    packed: CitizenReport,
    commands: usize,
    digest: u64,
}

fn probe_citizens((chunks, kernel): (Vec<CitizensHotChunk>, VerifiedKernel)) -> CitizenProbe {
    let job = CitizenJob {
        chunks: &chunks, rows: L4_NUM_ENTITIES, kernel: &kernel, uniforms: &SimUniforms::for_job(4),
        session: SessionProfile::MobileCompact, grants: kernel.header.required_grants_mask, confirmed: true, control_tick: 100,
    };
    let (expected, red, full_dispatches) = citizen_reference(&job);
    let mut acc = vec![SimCmd32::default(); MC_JOB_CMDS];
    let mut keys = vec![0; MC_JOB_CMDS];
    let mut out = McCmdAccumulator { acc: &mut acc, keys: &mut keys, count: 0, overflowed: false };
    let mut fuel = COMPUTE_FUEL_MC;
    let packed = job.dispatch(&mut fuel, &mut VmRegisterFile::default(), &mut out).unwrap();
    let result: Vec<_> = out.finish().copied().collect();
    let digest = hash_sim_cmds(&result);
    let equal = expected == result && packed.reductions == red && hash_sim_cmds(&expected) == digest
        && packed.billed_fuel == COMPUTE_FUEL_MC - fuel && u64::from(packed.billed_fuel) == red.total_fuel_used;
    CitizenProbe { equal, full_dispatches, packed, commands: result.len(), digest }
}

pub fn run_gate_k4() -> K4Result {
    let mut checks: Vec<bool> = Vec::new();

    // 1. Invalid opcode 0x7F
    let ops1 = [KernelOp8::new(0x7F, 0, 0, 0, 0), KernelOp8::new(OP_HALT, 0, 0, 0, 0)];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(2, 0, 1), &ops1, false, 0, false),
        Err(VerifyError::InvalidOpcode(0x7F))
    ));

    // 2. Jump landing on 0x3F AUX_PAYLOAD
    let ops2 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
        KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
        KernelOp8::new(OP_VLOAD_U32, 1, 0, 11, 0),
        KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
        KernelOp8::new(OP_VSKIP_IF_MASK_ZERO, 0, 1, 0, 7), // jumps into AUX at PC 7!
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
        KernelOp8::new(OP_VEMIT_SIM_CMD, 1, 0, 0, SIM_CMD_AOE_DAMAGE as u32),
        KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, 1),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(9, 0, 20), &ops2, false, 0, false),
        Err(VerifyError::JumpIntoAuxPayload)
    ));

    // 3. Uninitialized register read
    let ops3 = [
        KernelOp8::new(OP_VADD_F32, 0, 5, 6, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(2, 0, 1), &ops3, false, 0, false),
        Err(VerifyError::UninitializedReg(5))
    ));

    // 4. Register type mismatch (f32 op reading u32 reg)
    let ops4 = [
        KernelOp8::new(OP_VLOAD_U32, 0, 0, 11, 0),
        KernelOp8::new(OP_VSQRT_F32, 1, 0, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(3, 0, 1), &ops4, false, 0, false),
        Err(VerifyError::RegTypeMismatch(0))
    ));

    // 5. Multi-reg spatial probe 0x36 span OOB (a > 29 or dst > 30)
    let ops5 = [
        KernelOp8::new(OP_VLOAD_F32, 30, 0, 0, 0),
        KernelOp8::new(OP_VSPATIAL_PROBE_DIST, 0, 30, 0, 0),
        KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(4, 0, 1), &ops5, false, 0, false),
        Err(VerifyError::MultiRegProbeSpanOob)
    ));

    // 6. VSKIP_IF_MASK_ZERO jumping across loop_frame_id
    let ops6 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
        KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
        KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
        KernelOp8::new(OP_VLOOP_BEGIN, 0, 1, 2, 6),
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VSKIP_IF_MASK_ZERO, 0, 1, 1, 7), // frame 1 -> frame 0 at PC 7!
        KernelOp8::new(OP_VLOOP_END, 0, 1, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(8, 0, 6), &ops6, false, 0, false),
        Err(VerifyError::SkipCrossFrameId)
    ));

    // 7. u32 static fuel overflow (checked_mul)
    let ops7 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VLOOP_BEGIN, 0, 1, 64, 4),
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, u32::MAX / 2),
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VLOOP_END, 0, 1, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(6, 0, u32::MAX), &ops7, false, 0, false),
        Err(VerifyError::FuelArithmeticOverflow)
    ));

    // 8. Forbidden SO6 command kind in L4 VEMIT_SIM_CMD
    let ops8 = [
        KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
        KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
        KernelOp8::new(OP_VEMIT_SIM_CMD, 1, 0, 0, SIM_CMD_SO6_FORBIDDEN as u32),
        KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(5, 0, 1), &ops8, false, 0, false),
        Err(VerifyError::ForbiddenSo6Command)
    ));

    // 9. L5 kernel attempting L4 VEMIT_SIM_CMD (SAP041)
    let ops9 = [
        KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
        KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
        KernelOp8::new(OP_VEMIT_SIM_CMD, 1, 0, 0, SIM_CMD_AOE_DAMAGE as u32),
        KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(5, SKRN_FLAG_IS_STAGE_L5, 1), &ops9, false, 0, false),
        Err(VerifyError::L5EmitsL4Command)
    ));

    // 10. In-place RW kernel with mismatched chunk_fuel_cap (P0-1)
    let ops10 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
        KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
        KernelOp8::new(OP_VSTORE_F32, 0, 0, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    let mut h10 = minimal_valid_header(4, 0, 10);
    h10.chunk_fuel_cap = 5; // mismatch!
    checks.push(matches!(
        verify_kernel(&h10, &ops10, false, 0, false),
        Err(VerifyError::RwFuelCapMismatch)
    ));

    // 11. UGC kernel in a package without capability bit 2 (SAP034)
    let ops11 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(2, 0, 10), &ops11, true, 0u64, true),
        Err(VerifyError::UgcMissingKernelCapability)
    ));

    // 12. Forged OP_VFUEL_BLOCK(1) under-reporting heavy VSIN ops (anti-forgery)
    let ops12 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
        KernelOp8::new(OP_VSIN_F32, 1, 0, 0, 0),
        KernelOp8::new(OP_VSIN_F32, 2, 1, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(5, 0, 10), &ops12, false, 0, false),
        Err(VerifyError::ForgedFuelBlock)
    ));

    // 13. Duplicate sibling-loop frame_id reuse (prevents cross-loop VSKIP jump)
    let ops13 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VLOOP_BEGIN, 0, 1, 2, 3),
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VLOOP_END, 0, 1, 0, 0),
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VLOOP_BEGIN, 0, 1, 2, 6), // reuses frame_id=1!
        KernelOp8::new(OP_VLOOP_END, 0, 1, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(8, 0, 10), &ops13, false, 0, false),
        Err(VerifyError::DuplicateLoopFrameId)
    ));

    // 14. Out-of-bounds table column ID in VLOAD_F32 (L4 f32 cols are 0..=10)
    let ops14 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 2),
        KernelOp8::new(OP_VLOAD_F32, 0, 0, 11, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(3, 0, 10), &ops14, false, 0, false),
        Err(VerifyError::ColOutOfBounds)
    ));

    // 15. Non-finite / -0.0 float immediate in VSPLAT_IMM
    let ops15_nan = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VSPLAT_IMM, 0, 0, 0, QNAN_F32_BITS),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    let ops15_neg0 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VSPLAT_IMM, 0, 0, 0, 0x8000_0000),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(
        matches!(
            verify_kernel(&minimal_valid_header(3, 0, 10), &ops15_nan, false, 0, false),
            Err(VerifyError::InvalidFloatImmediate)
        ) && matches!(
            verify_kernel(&minimal_valid_header(3, 0, 10), &ops15_neg0, false, 0, false),
            Err(VerifyError::InvalidFloatImmediate)
        ),
    );

    // 16. Post-HALT behind VSKIP 0-fuel bypass rejected (BUG-MD-01 #1)
    let ops16 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
        KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
        KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
        KernelOp8::new(OP_VSKIP_IF_MASK_ZERO, 0, 1, 0, 5),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        KernelOp8::new(OP_VSIN_F32, 2, 0, 0, 0), // unmetered code after HALT!
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(6, 0, 4), &ops16, false, 0, false),
        Err(VerifyError::CodeAfterHalt)
    ));

    // 17. Uninitialized register read across VSKIP CFG merge rejected (BUG-MD-01 #2)
    let ops17 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
        KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
        KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
        KernelOp8::new(OP_VSKIP_IF_MASK_ZERO, 0, 1, 0, 6),
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 2),
        KernelOp8::new(OP_VLOAD_F32, 5, 0, 1, 0), // defines r5 only on non-skipped path!
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 2),
        KernelOp8::new(OP_VADD_F32, 6, 0, 5, 0), // reads r5 across VSKIP merge!
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(9, 0, 8), &ops17, false, 0, false),
        Err(VerifyError::UninitializedReg(5))
    ));

    // 18. Aggregate step fuel overrun (64 * static_fuel > UGC_FUEL_DA) rejected (BUG-MD-01 #3)
    let ops18 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 200), // 200 <= 12288 single-chunk, but 64 * 200 = 12800 > 12288!
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(2, 0, 200), &ops18, true, SMOD_CAP_HAS_SIM_KERNEL, false),
        Err(VerifyError::UgcExceedsQuota)
    ));

    // 19. Table slot ins.a >= header.table_slot_count rejected
    let ops19 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 2),
        KernelOp8::new(OP_VLOAD_F32, 0, 1, 0, 0), // table_slot_count == 1 -> slot 1 OOB!
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(3, 0, 2), &ops19, false, 0, false),
        Err(VerifyError::TableSlotOutOfBounds)
    ));

    // 20. Loop back-edge register-type escape (F32 -> U32 before OP_VLOOP_END) rejected
    let ops20 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 80),
        KernelOp8::new(OP_VLOAD_F32, 1, 0, 0, 0),   // r1 = F32 before loop
        KernelOp8::new(OP_VLOAD_U32, 2, 0, 11, 0),  // r2 = U32
        KernelOp8::new(OP_VLOOP_BEGIN, 0, 1, 2, 7), // iters=2, end_pc=7
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 80),
        KernelOp8::new(OP_VADD_F32, 3, 1, 1, 0),    // reads r1 as F32 at loop top
        KernelOp8::new(OP_VPHILOX_U32, 1, 2, 0, 0), // clobbers r1 -> U32 before back-edge!
        KernelOp8::new(OP_VLOOP_END, 0, 1, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(matches!(
        verify_kernel(&minimal_valid_header(9, SKRN_FLAG_USES_RNG, 24), &ops20, false, 0, false),
        Err(VerifyError::RegTypeMismatch(1))
    ));

    // 21. A zero fuel block makes its loop free, so 64^4 iterations would cost nothing
    let ops21 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VLOOP_BEGIN, 0, 1, 64, 3),
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 0),
        KernelOp8::new(OP_VLOOP_END, 0, 1, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(verify_kernel(&minimal_valid_header(5, 0, 1), &ops21, false, 0, false).err() == Some(VerifyError::ForgedFuelBlock));

    // 22. An empty loop body has no fuel block at all
    let ops22 = [
        KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1),
        KernelOp8::new(OP_VLOOP_BEGIN, 0, 1, 64, 2),
        KernelOp8::new(OP_VLOOP_END, 0, 1, 0, 0),
        KernelOp8::new(OP_HALT, 0, 0, 0, 0),
    ];
    checks.push(verify_kernel(&minimal_valid_header(4, 0, 1), &ops22, false, 0, false).err() == Some(VerifyError::ForgedFuelBlock));

    // 23. Instruction fields and header fields at one step past each limit
    checks.extend(limit_controls());

    // 24. World table and package capabilities
    let (world_checks, world_cmds) = world_table_controls();
    checks.extend(world_checks);

    // 25. UGC overflow `clamp_canonical` + 60-tick quarantine W-invariance proof (W=1,2,4,8)
    let ugc_kernel = compile_l4_ugc_overflow_kernel(16, 16);
    let init = generate_l4_entities(L4_NUM_ENTITIES);
    let mut world = L4SimWorld::new(&init);
    let mut uniforms = SimUniforms::default();
    uniforms.sim_tick = 100;
    let tiny_cap = 16usize; // forces deterministic overflow clamping across chunks!

    let (_, _, d1) = run_l4_scoped_benchmark(1, L4Mode::SimKernelVm, &mut world, &ugc_kernel, &uniforms, tiny_cap, 1, 2);
    let q1 = world.reductions.quarantined_until_tick;
    let (_, _, d2) = run_l4_scoped_benchmark(2, L4Mode::SimKernelVm, &mut world, &ugc_kernel, &uniforms, tiny_cap, 1, 2);
    let (_, _, d4) = run_l4_scoped_benchmark(4, L4Mode::SimKernelVm, &mut world, &ugc_kernel, &uniforms, tiny_cap, 1, 2);
    let (_, _, d8) = run_l4_scoped_benchmark(8, L4Mode::SimKernelVm, &mut world, &ugc_kernel, &uniforms, tiny_cap, 1, 2);
    let q8 = world.reductions.quarantined_until_tick;

    let quarantine_w_invariant = d1 == d2 && d1 == d4 && d1 == d8 && q1 == 160 && q8 == 160;
    let neg_passed = checks.iter().filter(|&&b| b).count();
    let citizen = probe_citizens(citizen_fixture());
    let tree = probe_citizens(citizen_tree_fixture());
    let invariant_ok = neg_passed == checks.len() && quarantine_w_invariant && citizen.equal && tree.equal;

    K4Result {
        citizen,
        tree,
        invariant_ok,
        negative_controls_passed: neg_passed,
        negative_controls_total: checks.len(),
        quarantine_w_invariant,
        quarantine_until_tick: q1,
        digest: fnv1a_bytes(d1.2, &world_cmds.to_le_bytes()),
    }
}

// ============================================================================
// 10. Gate K5: Cross-ISA FP Edge-Case Matrix + Philox4x32-10 KATs
// ============================================================================

pub struct K5Result {
    pub invariant_ok: bool,
    pub checks_passed: usize,
    pub checks_total: usize,
    pub max_trig_err: f32,
    pub digest: u64,
}

/// Edge patterns, both signs, then 4,096 pseudo-random bit patterns.
fn edge_and_random_patterns() -> Vec<f32> {
    let mut out = Vec::new();
    for bits in [
        0u32, 1, 2, 0x0040_0000, 0x007F_FFFF, 0x0080_0000, 0x0080_0001, // zero, subnormals, smallest normals
        DEADBAND_2M52_F32_BITS - 1, DEADBAND_2M52_F32_BITS, 0x3EFF_FFFF, 0x3F00_0000, 0x3F7F_FFFF, 0x3F80_0000,
        0x4AFF_FFFF, 0x4B00_0000, 0x4EFF_FFFF, 0x4F00_0000, 0x7F7F_FFFF, 0x7F80_0000, // 2^23, 2^31, max, inf
        0x7F80_0001, 0x7FA0_0001, 0x7FBF_FFFF, QNAN_F32_BITS, 0x7FC1_2345, 0x7FFF_FFFF, // NaN payloads
    ] {
        out.extend([f32::from_bits(bits), f32::from_bits(bits | 0x8000_0000)]);
    }
    for n in 0..1024 {
        out.extend(philox4x32_10([n, 0, 0, 0], [0x4B35, 0]).map(f32::from_bits));
    }
    out
}

/// The Philox forms of the other two key domains. Native simulation has its own domain constant and a
/// 64-bit ID; scripts use the raw world seed.
fn native_philox(seed: u64, index: u64, id: u64, domain: u16, draw: u16) -> [u32; 4] {
    let s = seed ^ 0x5349_4D5F_454E_5431;
    let counter = [index as u32, (index >> 32) as u32, id as u32, u32::from(domain) | u32::from(draw) << 16];
    philox4x32_10(counter, [s as u32, (s >> 32) as u32 ^ (id >> 32) as u32])
}

fn script_philox(seed: u64, index: u64, stream: u32, block: u32) -> [u32; 4] {
    philox4x32_10([index as u32, (index >> 32) as u32, stream, block], [seed as u32, (seed >> 32) as u32])
}

pub fn run_gate_k5() -> K5Result {
    let mut ok = 0usize;
    let mut total = 0usize;
    let mut h = 14695981039346656037u64;

    let mut check = |cond: bool, bits: u32| {
        total += 1;
        if cond {
            ok += 1;
        }
        h = fnv1a_bytes(h, &bits.to_le_bytes());
    };

    // Every check hashes the bits that were computed, not the expected ones, so another platform that
    // fails a check also shows another digest.
    // 1. Canonical VMIN / VMAX (+0.0, -0.0, qNaN, sNaN, ±inf)
    let neg_zero = -0.0f32;
    let pos_zero = 0.0f32;
    let qnan = f32::from_bits(QNAN_F32_BITS);
    let snan = f32::from_bits(0x7FA0_0001);
    for (got, want) in [
        (det_min_f32(neg_zero, pos_zero), 0),
        (det_min_f32(pos_zero, neg_zero), 0),
        (det_max_f32(neg_zero, pos_zero), 0),
        (det_min_f32(qnan, 1.0), QNAN_F32_BITS),
        (det_max_f32(1.0, snan), QNAN_F32_BITS),
        (det_min_f32(f32::NEG_INFINITY, f32::INFINITY), 0xFF80_0000),
    ] {
        check(got.to_bits() == want, got.to_bits());
    }

    // 2. VCVT_F32_I32_SAT
    for (x, want) in [
        (qnan, 0),
        (-1e20, i32::MIN),
        (1e20, i32::MAX),
        (2_147_483_648.0, i32::MAX),
        (-2_147_483_648.0, i32::MIN),
        (-3.9, -3),
        (3.9, 3),
    ] {
        let got = det_cvt_f32_i32_sat(x);
        check(got == want, got as u32);
    }

    // 3. VSQRT / VRCP_SQRT + VDEADBAND_2M52
    let sub_dead = f32::from_bits(DEADBAND_2M52_F32_BITS - 1); // < 2^-52
    let at_dead = f32::from_bits(DEADBAND_2M52_F32_BITS); // == 2^-52
    for (got, want) in [
        (canon_f32(black_box(-0.0f32).sqrt()), 0),
        (1.0f32 / black_box(4.0f32).sqrt(), 0x3F00_0000),
        (det_deadband_2m52_f32(sub_dead), 0),
        (det_deadband_2m52_f32(-sub_dead), 0),
        (det_deadband_2m52_f32(at_dead), DEADBAND_2M52_F32_BITS),
    ] {
        check(got.to_bits() == want, got.to_bits());
    }

    // 4. Zero-libm integer-bit floor/ceil/trunc/round_ties_even
    type Case = (fn(f32) -> f32, &'static [(f32, f32)]);
    let rounding: [Case; 4] = [
        (det_floor_f32, &[(-1.25, -2.0), (1.75, 1.0), (-0.0, 0.0)]),
        (det_ceil_f32, &[(-1.75, -1.0), (1.25, 2.0), (-0.0, 0.0)]),
        (det_trunc_f32, &[(-1.75, -1.0), (1.75, 1.0), (-0.5, 0.0)]),
        (det_round_ties_even_f32, &[(1.5, 2.0), (2.5, 2.0), (-1.5, -2.0), (-2.5, -2.0)]),
    ];
    for (f, cases) in rounding {
        let fold = cases.iter().fold(0u32, |acc, (x, _)| acc.rotate_left(7) ^ f(*x).to_bits());
        check(cases.iter().all(|(x, want)| f(*x).to_bits() == want.to_bits()), fold);
    }

    // 4b. The same functions over edge patterns and 4,096 random bit patterns, NaN payloads and
    // subnormals among them. One check per function: the property holds and the results are hashed.
    let sweep = edge_and_random_patterns();
    let is_canon = |v: f32| v.to_bits() == canon_f32_bits(v);
    let whole = |v: f32| v.is_nan() || v.is_infinite() || v.abs() >= 8_388_608.0 || (v as i32) as f32 == v;
    type Unary = (fn(f32) -> f32, fn(f32, f32) -> bool); // property of (input, result) for a finite input
    let unary: [Unary; 8] = [
        (det_floor_f32, |x, y| y == x || (y < x && x < y + 1.0)),
        (det_ceil_f32, |x, y| y == x || (y > x && x > y - 1.0)),
        (det_trunc_f32, |x, y| y.abs() <= x.abs() && (x - y).abs() < 1.0),
        (det_round_ties_even_f32, |x, y| (x - y).abs() <= 0.5),
        (det_deadband_2m52_f32, |x, y| if x.abs() < f32::from_bits(DEADBAND_2M52_F32_BITS) { y == 0.0 } else { y == x }),
        (|x| canon_f32(x.sqrt()), |x, y| if x < 0.0 { y.is_nan() } else { y >= 0.0 }),
        (det_sin_f32, |x, y| if x.abs() > TRIG_DOMAIN_MAX { y.is_nan() } else { y.abs() <= 1.000_001 }),
        (det_cos_f32, |x, y| if x.abs() > TRIG_DOMAIN_MAX { y.is_nan() } else { y.abs() <= 1.000_001 }),
    ];
    for (n, (f, holds)) in unary.into_iter().enumerate() {
        let (mut ok, mut bits) = (true, 14695981039346656037u64);
        for &x in &sweep {
            let y = f(x);
            ok &= is_canon(y) && (!x.is_nan() || y.is_nan()) && (!x.is_finite() || holds(x, y)) && (n > 3 || whole(y));
            bits = fnv1a_bytes(bits, &y.to_bits().to_le_bytes());
        }
        check(ok, (bits ^ (bits >> 32)) as u32);
    }
    let pairs = || sweep.iter().zip(sweep.iter().rev().chain([&1.0])).chain(sweep.windows(2).map(|w| (&w[0], &w[1])));
    type Binary = (fn(f32, f32) -> f32, fn(f32, f32, f32) -> bool); // property for two inputs that are not NaN
    let binary: [Binary; 7] = [
        (det_min_f32, |a, b, y| y <= a && y <= b && (y == a || y == b)),
        (det_max_f32, |a, b, y| y >= a && y >= b && (y == a || y == b)),
        (|a, b| canon_f32(a + b), |a, b, y| canon_f32_bits(b + a) == y.to_bits()),
        (|a, b| canon_f32(a - b), |a, b, y| canon_f32_bits(-(b - a)) == y.to_bits()),
        (|a, b| canon_f32(a * b), |a, b, y| canon_f32_bits(b * a) == y.to_bits()),
        (|a, b| canon_f32(a / b), |a, b, y| canon_f32_bits(-a / -b) == y.to_bits()),
        (det_atan2_f32, |a, b, y| y.is_nan() == (a.is_infinite() && b.is_infinite()) && !(y.abs() > 3.141_593)),
    ];
    for (f, holds) in binary {
        let (mut ok, mut bits) = (true, 14695981039346656037u64);
        for (&a, &b) in pairs() {
            let y = f(a, b);
            ok &= is_canon(y) && if a.is_nan() || b.is_nan() { y.is_nan() } else { holds(a, b, y) };
            bits = fnv1a_bytes(bits, &y.to_bits().to_le_bytes());
        }
        check(ok, (bits ^ (bits >> 32)) as u32);
    }
    let (mut cvt_ok, mut cvt_bits) = (true, 14695981039346656037u64);
    for &x in &sweep {
        let y = det_cvt_f32_i32_sat(x);
        cvt_ok &= if x.is_nan() { y == 0 } else { f64::from(y) == f64::from(det_trunc_f32(x)).clamp(-2_147_483_648.0, 2_147_483_647.0) };
        cvt_bits = fnv1a_bytes(cvt_bits, &y.to_le_bytes());
    }
    check(cvt_ok, (cvt_bits ^ (cvt_bits >> 32)) as u32);

    // 5. Minimax zero-FMA sin/cos/atan2 accuracy & quadrant parity (zero libm!)
    let mut max_trig_err = 0.0f32;
    let mut trig_h = 14695981039346656037u64;
    for k in -64..=64 {
        let x = (k as f32) * 0.196_349_55f32; // steps of pi/16 across [-4pi, 4pi]
        let (s, c) = det_sin_cos_f32(x);
        let pyth_err = ((s * s + c * c) - 1.0f32).abs();
        if pyth_err > max_trig_err {
            max_trig_err = pyth_err;
        }
        let a = det_atan2_f32(s, c);
        let (sa, ca) = det_sin_cos_f32(a);
        let rec_err = (sa - s).abs().max((ca - c).abs());
        if rec_err > max_trig_err {
            max_trig_err = rec_err;
        }
        trig_h = fnv1a_bytes(trig_h, &canon_f32_bits(s).to_le_bytes());
        trig_h = fnv1a_bytes(trig_h, &canon_f32_bits(c).to_le_bytes());
        trig_h = fnv1a_bytes(trig_h, &canon_f32_bits(a).to_le_bytes());
    }
    check(max_trig_err < 1e-5, (trig_h ^ (trig_h >> 32)) as u32);
    // Correctly rounded reference bits (x, sin x, cos x): the whole domain stays within 4e-7
    for (x, s_ref, c_ref) in [
        (100.0f32, 0xBF01_A12Eu32, 0x3F5C_C0EEu32),
        (128.0, 0x3F38_95ED, 0xBF31_619F),
        (1000.0, 0x3F53_AE61, 0x3F0F_F813),
        (8192.0, 0xBF74_C7C4, 0x3E95_EA1F),
        (10_000.0, 0xBE9C_797D, 0xBF73_C074),
        (1_000_000.0, 0xBEB3_3259, 0x3F6F_CEFD),
        (100_000_000.0, 0x3F6E_7FE5, 0xBEBA_0D9C),
        (TRIG_DOMAIN_MAX, 0xBF7C_777C, 0xBE29_8AEA),
        (-54_321.75, 0x3EE8_8762, 0xBF64_136A),
    ] {
        let (s, c) = det_sin_cos_f32(x);
        let err = (s - f32::from_bits(s_ref)).abs().max((c - f32::from_bits(c_ref)).abs());
        check(err <= 4.0e-7, canon_f32_bits(s) ^ canon_f32_bits(c).rotate_left(16));
    }
    let past = det_sin_cos_f32(f32::from_bits(TRIG_DOMAIN_MAX.to_bits() + 1));
    for (got, want) in [
        (past.0, QNAN_F32_BITS),
        (past.1, QNAN_F32_BITS),
        (det_sin_f32(f32::NEG_INFINITY), QNAN_F32_BITS),
        (det_atan2_f32(0.0, 0.0), 0),
        (det_atan2_f32(f32::INFINITY, f32::INFINITY), QNAN_F32_BITS),
        (det_atan2_f32(1.0, f32::INFINITY), 0),
        (det_atan2_f32(-0.0, -1.0), 0x4049_0FDB), // y = -0.0 counts as +0.0
    ] {
        check(got.to_bits() == want, got.to_bits());
    }

    // 6. Philox4x32-10: two official Random123 vectors (Salmon et al., 2011), then one frozen vector per
    // key domain of the engine for world seed 0x5A99410E00005401
    let seed = SimUniforms::default().world_seed;
    for (got, want) in [
        (philox4x32_10([0; 4], [0; 2]), [0x6627_E8D5, 0xE169_C58D, 0xBC57_AC4C, 0x9B00_DBD8]),
        (philox4x32_10([u32::MAX; 4], [u32::MAX; 2]), [0x408F_276D, 0x41C8_3B0E, 0xA20B_C7C6, 0x6D54_51FD]),
        (native_philox(seed, 1, 7, 1, 0), [0xBEA9_216C, 0xC5F6_34A5, 0x5618_C2E2, 0xD91E_2645]),
        (native_philox(seed, 0x1_0000_0001, 0x1_0000_0007, 3, 2), [0x4858_A9B9, 0x666B_E5F6, 0x0294_35A9, 0x0691_5893]),
        // A kernel job: index 1, job 1, entity 7, stream 1, draw 0 (imm32 = stream | draw << 16)
        (philox4x32_10([1, 0, 7, 1], SimUniforms::for_job(1).philox_key()), [0x8210_F659, 0x9C65_B21B, 0xE3AA_CBA1, 0x0631_B8AF]),
        (script_philox(seed, 1, 7, 0), [0xFA3C_A782, 0x6FE2_24AF, 0xCF7F_4CD0, 0xEE60_4E9F]),
    ] {
        check(got == want, got[0] ^ got[1].rotate_left(8) ^ got[2].rotate_left(16) ^ got[3].rotate_left(24));
    }

    K5Result {
        invariant_ok: ok == total,
        checks_passed: ok,
        checks_total: total,
        max_trig_err,
        digest: h,
    }
}

// ============================================================================
// 11. Gate K6: ABI & Scratch Memory Proofs + StructRef64 Domain Isolation
// ============================================================================

pub struct K6Result {
    pub invariant_ok: bool,
    pub ml_4lane_rf_bytes: usize,
    pub ml_radix_total_bytes: usize,
    pub struct_ref_dom_isolated: bool,
    pub ugc_desktop_mask_ok: bool,
    pub digest: u64,
}

pub fn run_gate_k6() -> K6Result {
    let r_l4 = StructRef64::pack(false, 12, 3, 7, 4095);
    let r_l5 = StructRef64::pack(true, 12, 3, 7, 4095);
    let dom_iso = !r_l4.is_stage_l5()
        && r_l5.is_stage_l5()
        && r_l4.table_id() == 12
        && r_l5.table_id() == 12
        && r_l4.row_idx() == 4095
        && r_l5.row_idx() == 4095
        && (r_l4.0 ^ r_l5.0) == (1u64 << 63);

    let ugc_desktop_mask_ok = (UGC_HEADER_HAS_SIM_KERNEL & SAP_MOD06_FORBIDDEN_MASK) == 0
        && ((3u64 << 62) & SAP_MOD06_FORBIDDEN_MASK) == (3u64 << 62);

    let mut h = 14695981039346656037u64;
    h = fnv1a_bytes(h, &(ML_4_LANE_RF_BYTES as u64).to_le_bytes());
    h = fnv1a_bytes(h, &(ML_RADIX_TOTAL_BYTES as u64).to_le_bytes());
    h = fnv1a_bytes(h, &r_l4.0.to_le_bytes());
    h = fnv1a_bytes(h, &r_l5.0.to_le_bytes());
    h = fnv1a_bytes(h, &SAP_MOD06_FORBIDDEN_MASK.to_le_bytes());

    K6Result {
        invariant_ok: dom_iso && ugc_desktop_mask_ok && ML_4_LANE_RF_BYTES <= ML_DISPATCH_LEASE_BYTES && ML_RADIX_TOTAL_BYTES <= ML_RECEIPT_LEASE_BYTES,
        ml_4lane_rf_bytes: ML_4_LANE_RF_BYTES,
        ml_radix_total_bytes: ML_RADIX_TOTAL_BYTES,
        struct_ref_dom_isolated: dom_iso,
        ugc_desktop_mask_ok,
        digest: h,
    }
}

// ============================================================================
// 12. Gate K1 Driver + Full Suite CLI (`--text`, `--json`, `--gate`, `--check-abi`)
// ============================================================================

/// Desktop Stage budget (D35 section 5.8). Reported, not gated: 120 us MobileCompact needs a device run.
const K3_DL_BUDGET_US: f64 = 250.0;

/// Owner target for the CPU, work and memory cuts. It sets the label and nothing else.
pub const SAVINGS_TARGET_PCT: f64 = 70.0;

/// What each kernel is compared with. "m6: <what>" is an M6 code path and "standard: <name>" is a fair
/// standard algorithm that bills the same things. "uncached" repeats work that an engine keeps, and
/// "synthetic" is any other comparison: the two arms do different work or count by different rules.
/// No saving against the last two may be published. "none": the gate is a check and compares nothing.
pub const BASELINES: [(&str, &str); 6] = [
    ("K1", "standard: scalar interpreter, one entity per dispatch"),
    ("K2", "standard: full copy of the 64 hot rows"),
    ("K3", "standard: scalar interpreter, one particle per dispatch"),
    ("K4", "none"),
    ("K5", "none"),
    ("K6", "none"),
];

/// Expected digest of each gate; K1 has two more, "K1.tail4051" and "K1.multi10". Both tables are filled once, in the pin step after every lane has
/// merged. An empty table is not checked; a filled one must hold every gate.
pub const PINNED_DIGEST: &[(&str, u64)] = &[
    ("K1", 0x1ca75c2897b98c45),
    ("K1.tail4051", 0x0a40d68c6787da9f),
    ("K1.multi10", 0xc34fd0393a54ca3e),
    ("K2", 0x559ec13e70e14258),
    ("K3", 0xa47ba3d164dc4577),
    ("K4", 0x3332d4534b0fa423),
    ("K5", 0xf0bd404f9105e968),
    ("K6", 0x412ade810f2adc9b),
];
/// Expected `[baseline_work, v2_work, baseline_bytes, v2_bytes]` of each gate; 0 for a count it does not have.
pub const PINNED_COUNTS: &[(&str, [u64; 4])] = &[
    ("K1", [675840, 10560, 458888, 885504]),
    ("K2", [0, 0, 3072, 2576]),
    ("K3", [311296, 4864, 524424, 844544]),
    ("K4", [0, 0, 0, 0]),
    ("K5", [0, 0, 0, 0]),
    ("K6", [0, 0, 0, 0]),
];

const SCALAR_REGISTER_BYTES: usize = NUM_FREGS * size_of::<u32>() + NUM_MREGS;

/// Negative when the new arm uses more.
fn cut_pct(new: f64, old: f64) -> f64 {
    (1.0 - new / old) * 100.0
}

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

/// What the scorecard reads from one gate.
struct GateScore {
    id: &'static str,
    invariant_ok: bool,
    digests: Vec<(&'static str, u64)>,
    counts: [u64; 4],
    cuts: Vec<f64>,
}

fn correct_against(s: &GateScore, digests: &[(&str, u64)], counts: &[(&str, [u64; 4])]) -> bool {
    s.invariant_ok
        && s.digests.iter().all(|(id, got)| pin_ok(digests, id, *got))
        && pin_ok(counts, s.id, s.counts)
}

/// Correctness only: the invariants hold and the digests and the counts equal their pins. The other
/// term, one digest in every timing round, is asserted by `same_round_digest` while the rounds run.
fn correct_ok(s: &GateScore) -> bool {
    correct_against(s, PINNED_DIGEST, PINNED_COUNTS)
}

impl GateScore {
    fn label(&self) -> &'static str {
        savings_label(baseline(self.id), &self.cuts)
    }

    /// The JSON fields that every gate has. A count that does not exist is left out.
    fn json(&self) -> String {
        let [base_work, v2_work, base_bytes, v2_bytes] = self.counts;
        let mut out = format!("\"invariant_ok\": {}, \"passed\": {}, \"baseline\": \"{}\", \"savings\": \"{}\"", self.invariant_ok, correct_ok(self), baseline(self.id), self.label());
        if base_work > 0 {
            out += &format!(", \"baseline_work\": {base_work}, \"v2_work\": {v2_work}");
        }
        if base_bytes > 0 {
            out += &format!(", \"baseline_bytes\": {base_bytes}, \"v2_bytes\": {v2_bytes}");
        }
        out
    }

    fn text(&self) -> String {
        format!("correct={} savings={} ({})", correct_ok(self), self.label(), baseline(self.id))
    }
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

pub struct K1Result {
    pub invariant_ok: bool,
    pub counts: [u64; 4], // baseline work, v2 work, baseline bytes, v2 bytes; 0 = does not exist
    pub scalar_us: f64,
    pub vm_w1_us: f64,
    pub vm_w2_us: f64,
    pub vm_w4_us: f64,
    pub vm_w8_us: f64,
    pub aot_w1_us: f64,
    pub aot_w4_us: f64,
    pub aot_w8_us: f64,
    pub vm_vs_aot_w1_ratio: f64,
    pub wall_saved_pct: f64,
    pub cpu_saved_pct: f64,
    pub dispatch_saved_pct: f64,
    pub mem_saved_pct: f64,
    pub ml_radix_design_estimate_pct: f64,
    pub scalar_outputs_eq: bool,
    pub w1_to_w8_and_aot_memcmp_eq: bool,
    pub tail_4051_memcmp_eq: bool,
    pub multi10_memcmp_eq: bool,
    pub command_buffers_unmoved: bool, // the merge buffers kept their address; sim_kernel_vm_alloc.rs counts heap requests
    pub cmds_emitted_4096: usize,
    pub cmds_emitted_4051: usize,
    pub digest_4096: u64,
    pub digest_4051: u64,
    pub digest_multi10: u64,
}

pub fn run_gate_k1(kernel: &VerifiedKernel) -> K1Result {
    let init = generate_l4_entities(L4_NUM_ENTITIES);
    let uniforms = SimUniforms::for_job(JOB_SEEKER);
    let cap = kernel.cmd_cap(SessionProfile::DesktopAaa);

    // 1. Scalar 1-lane-per-dispatch VM baseline
    let mut scalar_ents = init.clone();
    let mut scalar_cmds = Vec::with_capacity(L4_MAX_TOTAL_CMDS_DA);
    let mut scalar_times = Vec::with_capacity(12);
    let mut scalar_ops = 0u64;
    let mut scalar_red = WorldReductions::default();
    let mut scalar_seen = None;
    for it in 0..15 {
        scalar_ents.copy_from_slice(&init);
        let t0 = Instant::now();
        let (red, ops) = run_l4_scalar_vm_baseline(&mut scalar_ents, kernel, &uniforms, &mut scalar_cmds);
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        same_round_digest(&mut scalar_seen, hash_seeker_slice(&scalar_ents) ^ hash_sim_cmds(&scalar_cmds));
        scalar_ops = ops;
        scalar_red = red;
        if it >= 3 {
            scalar_times.push(dt);
        }
    }
    scalar_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let scalar_us = scalar_times[scalar_times.len() / 2];
    // Both arms run on one worker and hold the entities, the command stream and one set of registers;
    // the VM slots are billed with their locks, and each further worker adds one VmRegisterFile. The order of the commands comes
    // from an in-place sort in the scalar arm and from chunk slabs and two key arrays in the VM.
    let scalar_bytes = std::mem::size_of_val(scalar_ents.as_slice())
        + scalar_cmds.capacity() * size_of::<SimCmd32>()
        + SCALAR_REGISTER_BYTES;

    // 2. Full 4,096-entity L4 SimKernelVM & KernelAot (W = 1, 2, 4, 8)
    let mut world = L4SimWorld::new(&init);
    let vm_bytes = std::mem::size_of_val(world.slots.as_slice())
        + std::mem::size_of_val(world.merged_cmds.as_slice())
        + std::mem::size_of_val(world.sort_keys_a.as_slice())
        + std::mem::size_of_val(world.sort_keys_b.as_slice())
        + size_of::<VmRegisterFile>();
    // Governor pre-warm
    let _ = run_l4_scoped_benchmark(1, L4Mode::SimKernelVm, &mut world, kernel, &uniforms, cap, 20, 40);

    let (vm_w1_us, z1, d_vm1) = run_l4_scoped_benchmark(1, L4Mode::SimKernelVm, &mut world, kernel, &uniforms, cap, 30, 150);
    let (vm_w2_us, z2, d_vm2) = run_l4_scoped_benchmark(2, L4Mode::SimKernelVm, &mut world, kernel, &uniforms, cap, 30, 150);
    let (vm_w4_us, z4, d_vm4) = run_l4_scoped_benchmark(4, L4Mode::SimKernelVm, &mut world, kernel, &uniforms, cap, 30, 150);
    let (vm_w8_us, z8, d_vm8) = run_l4_scoped_benchmark(8, L4Mode::SimKernelVm, &mut world, kernel, &uniforms, cap, 30, 150);
    let vm_fuel = world.reductions.total_fuel_used;
    let vec_ops: u64 = world.slots.iter().map(|s| s.lock().unwrap().dispatches).sum();
    // State, commands in canonical order and all four reductions
    let scalar_outputs_eq = d_vm8.0 == hash_seeker_slice(&scalar_ents)
        && d_vm8.1 == hash_sim_cmds(&scalar_cmds)
        && scalar_red == WorldReductions { total_fuel_used: 0, ..world.reductions };

    let (aot_w1_us, za1, d_aot1) = run_l4_scoped_benchmark(1, L4Mode::KernelAot, &mut world, kernel, &uniforms, cap, 30, 150);
    let (_aot_w2_us, za2, d_aot2) = run_l4_scoped_benchmark(2, L4Mode::KernelAot, &mut world, kernel, &uniforms, cap, 20, 80);
    let (aot_w4_us, za4, d_aot4) = run_l4_scoped_benchmark(4, L4Mode::KernelAot, &mut world, kernel, &uniforms, cap, 30, 150);
    let (aot_w8_us, za8, d_aot8) = run_l4_scoped_benchmark(8, L4Mode::KernelAot, &mut world, kernel, &uniforms, cap, 30, 150);
    let cmds_4096 = world.merged_cmd_count;
    let billed_fuel = u64::from(kernel.header.static_worst_fuel_per_chunk) * L4_NUM_CHUNKS as u64;
    let fuel_eq = vm_fuel == billed_fuel && world.reductions.total_fuel_used == billed_fuel;

    let w1_to_w8_and_aot_memcmp_eq = d_vm1 == d_vm2
        && d_vm1 == d_vm4
        && d_vm1 == d_vm8
        && d_vm1 == d_aot1
        && d_vm1 == d_aot2
        && d_vm1 == d_aot4
        && d_vm1 == d_aot8
        && fuel_eq;

    // 3. Non-multiple tail N = 4,051 (`m[0]` tail mask proof: 63 full + 19 lanes!)
    let init_tail = generate_l4_entities(L4_TAIL_ENTITIES);
    let mut world_tail = L4SimWorld::new(&init_tail);
    let (_, zt1, dt_vm1) = run_l4_scoped_benchmark(1, L4Mode::SimKernelVm, &mut world_tail, kernel, &uniforms, cap, 4, 8);
    let (_, zt8, dt_vm8) = run_l4_scoped_benchmark(8, L4Mode::SimKernelVm, &mut world_tail, kernel, &uniforms, cap, 4, 8);
    let (_, zta, dt_aot8) = run_l4_scoped_benchmark(8, L4Mode::KernelAot, &mut world_tail, kernel, &uniforms, cap, 4, 8);
    let cmds_4051 = world_tail.merged_cmd_count;
    let tail_4051_memcmp_eq = dt_vm1 == dt_vm8 && dt_vm1 == dt_aot8;

    // 4. 10-tick multi-tick trajectory proof (no reset between ticks: VM W=1 == VM W=8 == AOT W=8)
    let run_10_ticks = |mode: L4Mode, workers: usize| -> (u64, u64, u64) {
        let mut w = L4SimWorld::new(&init);
        let mut u = uniforms;
        let mut rf = VmRegisterFile::default();
        for t in 1..=10u64 {
            u.sim_tick = t;
            if workers == 1 {
                for c in 0..w.num_chunks {
                    let mut g = w.slots[c].lock().unwrap();
                    match mode {
                        L4Mode::SimKernelVm => execute_l4_chunk_vm(&mut g, kernel, &u, &mut rf, cap),
                        L4Mode::KernelAot => execute_l4_chunk_aot(&mut g, &u, cap, kernel.header.static_worst_fuel_per_chunk),
                    }
                }
            } else {
                let next = AtomicUsize::new(0);
                let slots_ref = &w.slots;
                let nchunks = w.num_chunks;
                std::thread::scope(|s| {
                    for _ in 0..workers {
                        s.spawn(|| {
                            let mut lrf = VmRegisterFile::default();
                            loop {
                                let c = next.fetch_add(1, Ordering::Relaxed);
                                if c >= nchunks { break; }
                                let mut g = slots_ref[c].lock().unwrap();
                                match mode {
                                    L4Mode::SimKernelVm => execute_l4_chunk_vm(&mut g, kernel, &u, &mut lrf, cap),
                                    L4Mode::KernelAot => execute_l4_chunk_aot(&mut g, &u, cap, kernel.header.static_worst_fuel_per_chunk),
                                }
                            }
                        });
                    }
                });
            }
            w.finalize_tick(t);
        }
        w.digests()
    };
    let m_vm1 = run_10_ticks(L4Mode::SimKernelVm, 1);
    let m_vm8 = run_10_ticks(L4Mode::SimKernelVm, 8);
    let m_aot8 = run_10_ticks(L4Mode::KernelAot, 8);
    let multi10_memcmp_eq = m_vm1 == m_vm8 && m_vm1 == m_aot8;

    let best_vm_us = vm_w1_us.min(vm_w2_us).min(vm_w4_us).min(vm_w8_us);
    // Design estimate from the layout constants, not a measured cut: a merge that first gathered the
    // commands into a second list would add ML_RADIX_MERGED_BYTES. Nothing here allocates that list.
    let ml_radix_design_estimate_pct =
        cut_pct(ML_RADIX_TOTAL_BYTES as f64, (ML_RADIX_TOTAL_BYTES + ML_RADIX_MERGED_BYTES) as f64);
    let vm_vs_aot_w1_ratio = vm_w1_us / aot_w1_us;
    let command_buffers_unmoved = z1 && z2 && z4 && z8 && za1 && za2 && za4 && za8 && zt1 && zt8 && zta;

    // MobileCompact: two batches of 16 reused slabs must give the list of one 32-chunk merge.
    let mc_order_eq = {
        const MC_CHUNKS: usize = MC_JOB_CMDS / L4_MAX_CMDS_PER_CHUNK_MC; // 32 chunks, 2,048 entities
        let cap_mc = kernel.admit_l4_job(SessionProfile::MobileCompact, MC_CHUNKS).expect("32 chunks of 64 commands fit the lease");
        let mut w = L4SimWorld::new(&generate_l4_entities(MC_CHUNKS * CHUNK_LANES));
        let mut rf = VmRegisterFile::default();
        w.reset_to_initial();
        for c in 0..MC_CHUNKS {
            execute_l4_chunk_vm(&mut w.slots[c].lock().unwrap(), kernel, &uniforms, &mut rf, cap_mc);
        }
        w.finalize_tick(1);
        let mut acc = vec![SimCmd32::default(); MC_JOB_CMDS];
        let mut keys = vec![0u64; MC_JOB_CMDS];
        let mut job = McCmdAccumulator { acc: &mut acc, keys: &mut keys, count: 0, overflowed: false };
        let mut slabs: Vec<ChunkSlot> = (0..MC_BATCH_CHUNKS).map(|_| ChunkSlot::default()).collect();
        for first in (0..MC_CHUNKS).step_by(MC_BATCH_CHUNKS) {
            for (i, slot) in slabs.iter_mut().enumerate() {
                slot.chunk_idx = (first + i) as u16; // job-wide index, not the slab index
                slot.soa = w.initial_chunks[first + i].clone();
                slot.slab.clear(cap_mc);
                slot.red = ChunkReduction::default();
                execute_l4_chunk_vm(slot, kernel, &uniforms, &mut rf, cap_mc);
            }
            for (i, slot) in slabs.iter().enumerate() {
                job.drain_chunk(first + i, &slot.slab);
            }
        }
        let merged: Vec<SimCmd32> = job.finish().copied().collect();
        let within_cap = !job.overflowed && !merged.is_empty();
        within_cap && hash_sim_cmds(&merged) == hash_sim_cmds(&w.merged_cmds[..w.merged_cmd_count])
    };

    let invariant_ok = w1_to_w8_and_aot_memcmp_eq
        && scalar_outputs_eq
        && mc_order_eq
        && tail_4051_memcmp_eq
        && multi10_memcmp_eq
        && command_buffers_unmoved;

    K1Result {
        invariant_ok,
        counts: [scalar_ops, vec_ops, scalar_bytes as u64, vm_bytes as u64],
        scalar_us,
        vm_w1_us,
        vm_w2_us,
        vm_w4_us,
        vm_w8_us,
        aot_w1_us,
        aot_w4_us,
        aot_w8_us,
        vm_vs_aot_w1_ratio,
        wall_saved_pct: cut_pct(best_vm_us, scalar_us),
        cpu_saved_pct: cut_pct(vm_w1_us, scalar_us), // one thread against one thread
        dispatch_saved_pct: cut_pct(vec_ops as f64, scalar_ops as f64),
        mem_saved_pct: cut_pct(vm_bytes as f64, scalar_bytes as f64),
        ml_radix_design_estimate_pct,
        scalar_outputs_eq,
        w1_to_w8_and_aot_memcmp_eq,
        tail_4051_memcmp_eq,
        multi10_memcmp_eq,
        command_buffers_unmoved,
        cmds_emitted_4096: cmds_4096,
        cmds_emitted_4051: cmds_4051,
        digest_4096: d_vm1.2,
        digest_4051: dt_vm1.2,
        digest_multi10: m_vm1.2,
    }
}

fn print_check_abi() {
    println!("Sapphire M7 SimKernelVM ABI & Scratch Proofs: PASS");
    println!("  SkernelHeader64   size={} align={}", size_of::<SkernelHeader64>(), align_of::<SkernelHeader64>());
    println!("  LoopFrame16       size={} align={}", size_of::<LoopFrame16>(), align_of::<LoopFrame16>());
    println!("  VmRegisterFile    size={} align={}", size_of::<VmRegisterFile>(), align_of::<VmRegisterFile>());
    println!("  KernelOp8         size={} align={}", size_of::<KernelOp8>(), align_of::<KernelOp8>());
    println!("  SimCmd32          size={} align={}", size_of::<SimCmd32>(), align_of::<SimCmd32>());
    println!("  StageCmd32        size={} align={}", size_of::<StageCmd32>(), align_of::<StageCmd32>());
    println!("  StructRef64       size={} align={}", size_of::<StructRef64>(), align_of::<StructRef64>());
    println!("  SortKey64         size={} align={}", size_of::<SortKey64>(), align_of::<SortKey64>());
    println!("  SeekerState48     size={} align={}", size_of::<SeekerState48>(), align_of::<SeekerState48>());
    println!("  StageParticle32   size={} align={}", size_of::<StageParticle32>(), align_of::<StageParticle32>());
    println!("  ML_4_LANE_RF      {} B <= {} B (3p Dispatch)", ML_4_LANE_RF_BYTES, ML_DISPATCH_LEASE_BYTES);
    println!("  ML_RADIX_TOTAL    {} B <= {} B (8p ReceiptRing)", ML_RADIX_TOTAL_BYTES, ML_RECEIPT_LEASE_BYTES);
}

fn main() {
    exit_1_on_panic();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut json_mode = false;
    let mut check_abi = false;
    let mut gate_filter: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json_mode = true,
            "--text" => json_mode = false,
            "--check-abi" => check_abi = true,
            "--gate" => {
                if i + 1 >= args.len() {
                    eprintln!("error: --gate requires a gate ID (K1..K6)");
                    std::process::exit(2);
                }
                gate_filter = Some(args[i + 1].clone());
                i += 1;
            }
            other => {
                eprintln!("error: unknown argument {other:?}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    if check_abi {
        print_check_abi();
        return;
    }

    let keep = |id: &str| -> bool {
        match &gate_filter {
            None => true,
            Some(f) => f == id,
        }
    };
    if let Some(ref f) = gate_filter {
        if !matches!(f.as_str(), "K1" | "K2" | "K3" | "K4" | "K5" | "K6") {
            eprintln!("unknown --gate '{}' (expected one of K1..K6)", f);
            std::process::exit(2);
        }
    }

    let k1_opt = if keep("K1") {
        Some(run_gate_k1(&compile_l4_seeker_kernel(
            L4_MAX_CMDS_PER_CHUNK_DA as u16,
            L4_MAX_CMDS_PER_CHUNK_MC as u16,
            false,
        )))
    } else {
        None
    };
    let k2_opt = if keep("K2") { Some(run_gate_k2()) } else { None };
    let k3_opt = if keep("K3") { Some(run_gate_k3()) } else { None };
    let k4_opt = if keep("K4") { Some(run_gate_k4()) } else { None };
    let k5_opt = if keep("K5") { Some(run_gate_k5()) } else { None };
    let k6_opt = if keep("K6") { Some(run_gate_k6()) } else { None };

    let mut scores = Vec::new();
    if let Some(ref k1) = k1_opt {
        scores.push(GateScore {
            id: "K1",
            invariant_ok: k1.invariant_ok,
            digests: vec![("K1", k1.digest_4096), ("K1.tail4051", k1.digest_4051), ("K1.multi10", k1.digest_multi10)],
            counts: k1.counts,
            cuts: vec![k1.cpu_saved_pct, k1.dispatch_saved_pct, k1.mem_saved_pct],
        });
    }
    if let Some(ref k2) = k2_opt {
        scores.push(GateScore { id: "K2", invariant_ok: k2.invariant_ok, digests: vec![("K2", k2.digest)], counts: k2.counts, cuts: vec![k2.mem_saved_pct] });
    }
    if let Some(ref k3) = k3_opt {
        scores.push(GateScore { id: "K3", invariant_ok: k3.invariant_ok, digests: vec![("K3", k3.digest)], counts: k3.counts, cuts: vec![k3.cpu_saved_pct, k3.dispatch_saved_pct, k3.mem_saved_pct] });
    }
    for (id, check) in [
        ("K4", k4_opt.as_ref().map(|k| (k.invariant_ok, k.digest))),
        ("K5", k5_opt.as_ref().map(|k| (k.invariant_ok, k.digest))),
        ("K6", k6_opt.as_ref().map(|k| (k.invariant_ok, k.digest))),
    ] {
        if let Some((invariant_ok, digest)) = check {
            scores.push(GateScore { id, invariant_ok, digests: vec![(id, digest)], counts: [0; 4], cuts: Vec::new() });
        }
    }
    let mut overall_h = 14695981039346656037u64;
    for (_, d) in scores.iter().flat_map(|s| &s.digests) {
        overall_h = fnv1a_bytes(overall_h, &d.to_le_bytes());
    }
    let all_passed = (gate_filter.is_some() || scores.len() == 6) && scores.iter().all(correct_ok);
    let score = |id: &str| scores.iter().find(|s| s.id == id).expect("the gate ran");
    let _ = black_box(overall_h);

    if json_mode {
        let mut entries = Vec::new();
        if let Some(ref k1) = k1_opt {
            entries.push(format!(
                "    {{\"id\": \"K1\", \"name\": \"l4_seeker_boid_compute_v1\", {}, \"scalar_us\": {:.3}, \"vm_w1_us\": {:.3}, \"vm_w2_us\": {:.3}, \"vm_w4_us\": {:.3}, \"vm_w8_us\": {:.3}, \"aot_w1_us\": {:.3}, \"aot_w4_us\": {:.3}, \"aot_w8_us\": {:.3}, \"vm_vs_aot_w1_ratio\": {:.3}, \"wall_saved_pct\": {:.2}, \"cpu_saved_pct\": {:.2}, \"dispatch_saved_pct\": {:.2}, \"mem_saved_pct\": {:.2}, \"ml_radix_design_estimate_pct\": {:.2}, \"scalar_outputs_eq\": {}, \"w1_to_w8_and_aot_memcmp_eq\": {}, \"tail_4051_memcmp_eq\": {}, \"multi10_memcmp_eq\": {}, \"command_buffers_unmoved\": {}, \"cmds_emitted_4096\": {}, \"cmds_emitted_4051\": {}, \"digest\": \"0x{:016x}\", \"digest_4051\": \"0x{:016x}\", \"digest_multi10\": \"0x{:016x}\"}}",
                score("K1").json(), k1.scalar_us, k1.vm_w1_us, k1.vm_w2_us, k1.vm_w4_us, k1.vm_w8_us,
                k1.aot_w1_us, k1.aot_w4_us, k1.aot_w8_us, k1.vm_vs_aot_w1_ratio,
                k1.wall_saved_pct, k1.cpu_saved_pct, k1.dispatch_saved_pct, k1.mem_saved_pct, k1.ml_radix_design_estimate_pct, k1.scalar_outputs_eq,
                k1.w1_to_w8_and_aot_memcmp_eq, k1.tail_4051_memcmp_eq, k1.multi10_memcmp_eq,
                k1.command_buffers_unmoved, k1.cmds_emitted_4096, k1.cmds_emitted_4051,
                k1.digest_4096, k1.digest_4051, k1.digest_multi10
            ));
        }
        if let Some(ref k2) = k2_opt {
            entries.push(format!(
                "    {{\"id\": \"K2\", \"name\": \"l4_hot_near_coop_rollback_v1\", {}, \"hot_entities\": {}, \"confirmed_only_entities\": {}, \"max_delta_bytes_per_tick\": {}, \"full_table_bytes\": {}, \"mem_saved_pct\": {:.2}, \"rewind_memcmp_eq\": {}, \"replay_memcmp_eq\": {}, \"confirmed_untouched\": {}, \"peer_ticks\": {}, \"peer_rollbacks\": {}, \"peer_confirmed_reads\": {}, \"depth0_eq_depth8\": {}, \"session_cap_decides\": {}, \"digest\": \"0x{:016x}\"}}",
                score("K2").json(), k2.hot_entities, k2.confirmed_only_entities, k2.max_delta_bytes_per_tick,
                k2.full_table_bytes, k2.mem_saved_pct, k2.rewind_memcmp_eq, k2.replay_memcmp_eq,
                k2.confirmed_untouched, k2.peer_ticks, k2.peer_rollbacks, k2.peer_confirmed_reads, k2.depth0_eq_depth8,
                k2.session_cap_decides, k2.digest
            ));
        }
        if let Some(ref k3) = k3_opt {
            entries.push(format!(
                "    {{\"id\": \"K3\", \"name\": \"l5_stage_visual_parallel_v1\", {}, \"scalar_us\": {:.3}, \"vm_w1_us\": {:.3}, \"vm_w4_us\": {:.3}, \"vm_w8_us\": {:.3}, \"mc_batched_w1_us\": {:.3}, \"within_dl_budget\": {}, \"mc_budget\": \"not measured: needs a MobileCompact device\", \"wall_saved_pct\": {:.2}, \"cpu_saved_pct\": {:.2}, \"dispatch_saved_pct\": {:.2}, \"mem_saved_pct\": {:.2}, \"l4_sim_digest_unchanged\": {}, \"w1_to_w8_bit_exact\": {}, \"scalar_outputs_eq\": {}, \"tail_8147_eq\": {}, \"batches_eq\": {}, \"cmds_emitted\": {}, \"cmds_dropped\": {}, \"st8_flashes_clamped\": {}, \"digest\": \"0x{:016x}\"}}",
                score("K3").json(), k3.scalar_us, k3.vm_w1_us, k3.vm_w4_us, k3.vm_w8_us, k3.mc_batched_w1_us,
                k3.within_dl_budget, k3.wall_saved_pct, k3.cpu_saved_pct, k3.dispatch_saved_pct, k3.mem_saved_pct,
                k3.l4_sim_digest_unchanged, k3.w1_to_w8_bit_exact, k3.scalar_outputs_eq, k3.tail_8147_eq,
                k3.batches_eq, k3.cmds_emitted, k3.cmds_dropped, k3.st8_flashes_clamped, k3.digest
            ));
        }
        if let Some(ref k4) = k4_opt {
            entries.push(format!(
                "    {{\"id\": \"K4\", \"name\": \"verifier_and_ugc_dos_redteam_v1\", {}, \"negative_controls_passed\": {}, \"negative_controls_total\": {}, \"quarantine_w_invariant\": {}, \"quarantine_until_tick\": {}, \"citizens\": {{\"equal\": {}, \"full_dispatches\": {}, \"packed_dispatches\": {}, \"packets\": {}, \"commands\": {}, \"fuel\": {}, \"mc_bytes\": {}, \"digest\": \"0x{:016x}\"}}, \"citizen_tree\": {{\"equal\": {}, \"full_dispatches\": {}, \"packed_dispatches\": {}, \"packets\": {}, \"fuel\": {}, \"full_lane_adds\": {}, \"packed_lane_adds\": {}, \"bits\": \"0x{:08x}\"}}, \"digest\": \"0x{:016x}\"}}",
                score("K4").json(), k4.negative_controls_passed, k4.negative_controls_total,
                k4.quarantine_w_invariant, k4.quarantine_until_tick, k4.citizen.equal, k4.citizen.full_dispatches,
                k4.citizen.packed.dispatches, k4.citizen.packed.packets, k4.citizen.commands,
                k4.citizen.packed.billed_fuel, MC_CITIZEN_BYTES, k4.citizen.digest,
                k4.tree.equal, k4.tree.full_dispatches, k4.tree.packed.dispatches, k4.tree.packed.packets,
                k4.tree.packed.billed_fuel, (CHUNK_LANES - 1) * L4_NUM_CHUNKS, k4.tree.packed.projected_tree_adds,
                k4.tree.packed.reductions.sum_hp_f32.to_bits(), k4.digest
            ));
        }
        if let Some(ref k5) = k5_opt {
            entries.push(format!(
                "    {{\"id\": \"K5\", \"name\": \"cross_isa_fp_edge_matrix_v1\", {}, \"checks_passed\": {}, \"checks_total\": {}, \"max_trig_err\": {:.8}, \"digest\": \"0x{:016x}\"}}",
                score("K5").json(), k5.checks_passed, k5.checks_total, k5.max_trig_err, k5.digest
            ));
        }
        if let Some(ref k6) = k6_opt {
            entries.push(format!(
                "    {{\"id\": \"K6\", \"name\": \"abi_and_scratch_memory_proofs_v1\", {}, \"ml_4lane_rf_bytes\": {}, \"ml_radix_total_bytes\": {}, \"struct_ref_dom_isolated\": {}, \"ugc_desktop_mask_ok\": {}, \"digest\": \"0x{:016x}\"}}",
                score("K6").json(), k6.ml_4lane_rf_bytes, k6.ml_radix_total_bytes,
                k6.struct_ref_dom_isolated, k6.ugc_desktop_mask_ok, k6.digest
            ));
        }
        println!("{{");
        println!("  \"suite\": \"sim_kernel_vm_v1\",");
        println!("  \"schema_version\": 1,");
        println!("  \"all_passed\": {},", all_passed);
        println!("  \"savings_target_pct\": {:.1},", SAVINGS_TARGET_PCT);
        println!("  \"overall_state_digest\": \"0x{:016x}\",", overall_h);
        println!("  \"state_digest\": \"0x{:016x}\",", overall_h);
        println!("  \"gates\": [");
        println!("{}", entries.join(",\n"));
        println!("  ]");
        println!("}}");
    } else {
        println!("Sapphire M7 SimKernelVM v1 Qualification Suite (all_passed={}, digest=0x{:016x})", all_passed, overall_h);
        if let Some(ref k1) = k1_opt {
            println!("  K1 L4 Compute     : {} scalar={:.1}us VM(W1/W4/W8)={:.1}/{:.1}/{:.1}us AOT(W1/W4/W8)={:.1}/{:.1}/{:.1}us cpu_saved={:.2}% mem_saved={:.2}% ml_radix_estimate={:.2}% VM/AOT={:.2}x",
                     score("K1").text(), k1.scalar_us, k1.vm_w1_us, k1.vm_w4_us, k1.vm_w8_us, k1.aot_w1_us, k1.aot_w4_us, k1.aot_w8_us, k1.cpu_saved_pct, k1.mem_saved_pct, k1.ml_radix_design_estimate_pct, k1.vm_vs_aot_w1_ratio);
        }
        if let Some(ref k2) = k2_opt {
            println!("  K2 L4 Rollback    : {} hot={} conf={} delta={}B/{}B mem_saved={:.2}% rewind={} replay={} depth0==depth8={}",
                     score("K2").text(), k2.hot_entities, k2.confirmed_only_entities, k2.max_delta_bytes_per_tick, k2.full_table_bytes, k2.mem_saved_pct, k2.rewind_memcmp_eq, k2.replay_memcmp_eq, k2.depth0_eq_depth8);
        }
        if let Some(ref k3) = k3_opt {
            println!("  K3 L5 Stage Flock : {} scalar={:.1}us VM(W1/W4/W8)={:.1}/{:.1}/{:.1}us cpu_saved={:.2}% mem_saved={:.2}% dropped={} ST8_clamped={} G8_ok={}",
                     score("K3").text(), k3.scalar_us, k3.vm_w1_us, k3.vm_w4_us, k3.vm_w8_us, k3.cpu_saved_pct, k3.mem_saved_pct, k3.cmds_dropped, k3.st8_flashes_clamped, k3.l4_sim_digest_unchanged);
        }
        if let Some(ref k4) = k4_opt {
            println!("  K4 Verifier+UGC   : {} neg_controls={}/{} quarantine_W_inv={} until_tick={}",
                     score("K4").text(), k4.negative_controls_passed, k4.negative_controls_total, k4.quarantine_w_invariant, k4.quarantine_until_tick);
            println!("     citizens_hot   : {} -> {} dispatches, {} packets, {} commands, {} logical fuel, 0x{:016x}",
                     k4.citizen.full_dispatches, k4.citizen.packed.dispatches, k4.citizen.packed.packets,
                     k4.citizen.commands, k4.citizen.packed.billed_fuel, k4.citizen.digest);
            println!("   district tree {} -> {} VM instructions, {} -> {} lane adds, sum bits 0x{:08x}",
                     k4.tree.full_dispatches, k4.tree.packed.dispatches, (CHUNK_LANES - 1) * L4_NUM_CHUNKS,
                     k4.tree.packed.projected_tree_adds, k4.tree.packed.reductions.sum_hp_f32.to_bits());
        }
        if let Some(ref k5) = k5_opt {
            println!("  K5 Cross-ISA FP   : {} checks={}/{} max_trig_err={:.2e}",
                     score("K5").text(), k5.checks_passed, k5.checks_total, k5.max_trig_err);
        }
        if let Some(ref k6) = k6_opt {
            println!("  K6 ABI+Scratch    : {} RF4={}B RadixML={}B dom_iso={} desktop_mask={}",
                     score("K6").text(), k6.ml_4lane_rf_bytes, k6.ml_radix_total_bytes, k6.struct_ref_dom_isolated, k6.ugc_desktop_mask_ok);
        }
    }

    if !all_passed {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_skip_join_matches_scalar_intersection() {
        let all = [RegType::Uninit, RegType::F32, RegType::U32, RegType::I32];
        for a in all {
            for b in all {
                for c in all {
                    for r in 0..NUM_FREGS {
                        let mut join = SkipJoin::default();
                        let mut regs = [RegType::F32; NUM_FREGS];
                        let mut masks = [true; NUM_MREGS];
                        for (i, ty) in [a, b, c].into_iter().enumerate() {
                            regs[r] = ty;
                            masks[i + 1] = false;
                            join.meet(255, &regs, &masks).unwrap();
                            masks[i + 1] = true;
                        }
                        assert_eq!(join.meet(0, &regs, &masks), Err(VerifyError::SkipCrossFrameId));
                        join.restore(&mut regs, &mut masks);
                        assert_eq!(regs[r], if a == b && b == c { a } else { RegType::Uninit });
                        assert_eq!(regs[(r + 1) % NUM_FREGS], RegType::F32);
                        assert_eq!(masks, [true, false, false, false, true, true, true, true]);
                    }
                }
            }
        }
        // Exercise the full verifier with two jumps and a fall-through at the same PC.
        let op = KernelOp8::new;
        let (mut h, mut ops) = control_kernel(&[
            op(OP_VSPLAT_IMM, 31, 0, 0, 0),
            op(OP_VSKIP_IF_MASK_ZERO, 0, 0, 0, 8),
            op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
            op(OP_VLOAD_U32, 31, 0, 11, 0),
            op(OP_VSKIP_IF_MASK_ZERO, 0, 0, 0, 8),
            op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
            op(OP_VSPLAT_IMM, 31, 0, 0, 0),
            op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
            op(OP_VSTORE_F32, 31, 0, 0, 0),
        ], 0);
        h.bb_count = 4;
        assert_eq!(verify_kernel(&h, &ops, false, 0, false).unwrap_err(), VerifyError::UninitializedReg(31));
        ops[4] = op(OP_VLOAD_F32, 31, 0, 0, 0);
        assert!(verify_kernel(&h, &ops, false, 0, false).is_ok());
    }

    fn citizen_job<'a>(chunks: &'a [CitizensHotChunk], k: &'a VerifiedKernel, u: &'a SimUniforms) -> CitizenJob<'a> {
        CitizenJob {
            chunks, rows: chunks.len() * CHUNK_LANES, kernel: k, uniforms: u,
            session: SessionProfile::MobileCompact, grants: u32::MAX, confirmed: true, control_tick: u64::MAX - 21,
        }
    }

    #[test]
    fn test_packet_minimum_against_dynamic_program() {
        let (mut chunks, k) = citizen_fixture();
        let u = SimUniforms::default();
        let mut seed = 42u32;
        for _ in 0..512 {
            for src in &mut chunks {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                src.occupied = lane_mask(((seed >> 24) % 26) as u8);
            }
            let job = citizen_job(&chunks, &k, &u);
            assert_eq!(job.packet_limit(), 21);
            let mut min = [usize::MAX; 65];
            min[0] = 0;
            for end in 1..=64 {
                let mut live = 0;
                for start in (0..end).rev() {
                    live += chunks[start].occupied.count_ones();
                    if live > 21 && start + 1 < end {
                        break;
                    }
                    min[end] = min[end].min(1 + min[start]);
                }
            }
            assert_eq!(job.ranges().count(), min[64]);
        }
    }

    fn check_citizen_job(job: &CitizenJob<'_>) -> CitizenReport {
        let (expected, red, full) = citizen_reference(job);
        let mut acc = vec![SimCmd32::default(); L4_MAX_TOTAL_CMDS_DA];
        let mut keys = vec![0u64; acc.len()];
        let mut out = McCmdAccumulator { acc: &mut acc, keys: &mut keys, count: 9, overflowed: true };
        let mut fuel = COMPUTE_FUEL_DA;
        let mut rf = VmRegisterFile::default();
        rf.vregs = [[0x7FC0_9999; CHUNK_LANES]; NUM_FREGS];
        let report = job.dispatch(&mut fuel, &mut rf, &mut out).unwrap();
        let actual: Vec<_> = out.finish().copied().collect();
        assert_eq!(actual, expected);
        assert_eq!(report.reductions, red);
        assert_eq!(report.billed_fuel, job.kernel.header.chunk_fuel_cap * job.chunks.len() as u32);
        assert_eq!(COMPUTE_FUEL_DA - fuel, report.billed_fuel);
        assert_eq!(out.overflowed, red.quarantined_until_tick != 0);
        assert!(report.dispatches <= full);
        report
    }

    #[test]
    fn test_all_columns_ties_holes_tail_and_per_source_clamp() {
        let (mut chunks, _) = citizen_fixture();
        let u = SimUniforms::default();
        let (mut h, ops) = citizens_kernel(&[], 0);
        for (mc, da) in [(0, 0), (1, 3), (17, 18), (32, 128)] {
            h.max_cmds_per_chunk_mc = mc;
            h.max_cmds_per_chunk_da = da;
            let k = verify_kernel(&h, &ops, false, 0, true).unwrap();
            let mut job = citizen_job(&chunks, &k, &u);
            for session in [SessionProfile::MobileCompact, SessionProfile::DesktopAaa] {
                job.session = session;
                for tail in 1..=64 {
                    job.rows = 4032 + tail;
                    check_citizen_job(&job);
                }
            }
        }
        for c in &mut chunks {
            c.occupied = 0;
        }
        let k = verify_kernel(&h, &ops, false, 0, true).unwrap();
        let report = check_citizen_job(&citizen_job(&chunks, &k, &u));
        assert_eq!((report.packets, report.dispatches, report.billed_fuel), (0, 0, 4672));
        for c in &mut chunks {
            c.occupied = u64::MAX;
        }
        assert_eq!(check_citizen_job(&citizen_job(&chunks, &k, &u)).packets, 64);
        assert_eq!(check_citizen_job(&citizen_job(&[], &k, &u)).billed_fuel, 0);
    }

    #[test]
    fn test_citizen_loop_bound_rng_reductions_and_partition_barriers() {
        check_sparse_tree_projection();
        let (mut chunks, _) = citizen_fixture();
        let op = KernelOp8::new;
        // Two emits each iteration, repeated twice with the same sequence and target.
        let (mut h, ops) = control_kernel(&[
            op(OP_VLOAD_U32, 0, 0, 5, 0),
            op(OP_VPHILOX_UNIT_F32, 1, 0, 0, 0xFEDC_1234),
            op(OP_VCMP_LT_IMM, 1, 1, 0, 0.75f32.to_bits()),
            op(OP_VREDUCE_COUNT_MASK, 2, 1, 0, 0),
            op(OP_VREDUCE_SUM_I64, 0, 1, 0, 4096.0f32.to_bits()),
            op(OP_VLOOP_BEGIN, 0, 1, 2, 12),
            op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
            op(OP_VEMIT_SIM_CMD, 1, 1, 1, 0x03FF_0001),
            op(OP_AUX_PAYLOAD, 1, 1, 1, 0),
            op(OP_VEMIT_SIM_CMD, 0, 1, 1, 0x03FF_0002),
            op(OP_AUX_PAYLOAD, 1, 1, 1, 0),
            op(OP_VLOOP_END, 0, 1, 0, 0),
        ], SKRN_FLAG_USES_RNG);
        h.schema_bundle_hash = SCHEMA_WORLD_CITIZENS_HOT;
        h.max_cmds_per_chunk_mc = 7;
        h.reduce_slot_count = 3;
        h.bb_count = 2;
        let k = verify_kernel(&h, &ops, false, 0, true).unwrap();
        assert_eq!(k.emits_per_lane, 4);
        let mut u = SimUniforms::for_job(0xABCD_5678);
        for (i, c) in chunks.iter_mut().enumerate() {
            c.entity_id.fill((i % 5) as u32);
            c.occupied = match i % 8 {
                0 => 0, 1 => 1 << 63, 2 => (1 << 33) - 1, _ => 0x8080_0000_0000_0001,
            };
        }
        for tick in [0, 1, u64::from(u32::MAX), u64::MAX] {
            u.sim_tick = tick;
            let job = citizen_job(&chunks, &k, &u);
            let r = check_citizen_job(&job);
            assert_eq!(r.reductions.quarantined_until_tick, u64::MAX);
            assert!(r.packets < 64 && r.reductions.sum_threat_q > 0);
        }
        // F32 sums must observe the original tree. A skip based on mask zero must
        // observe empty original chunks and their lower actual fuel consumption.
        for tail in [vec![
            op(OP_VREDUCE_TREE_SUM_F32, 0, 1, 0, 0),
            op(OP_VADD_F32, 1, 1, 1, 0),
            op(OP_VREDUCE_TREE_SUM_F32, 0, 1, 0, 0),
            op(OP_VSPLAT_IMM, 1, 0, 0, 0),
        ], vec![
            op(OP_VSKIP_IF_MASK_ZERO, 0, 0, 0, 6),
            op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
            op(OP_VREDUCE_COUNT_MASK, 2, 0, 0, 0),
        ]] {
            let mut body = ops[1..=2].to_vec();
            body.extend(tail);
            let (mut h, ops) = control_kernel(&body, SKRN_FLAG_USES_RNG);
            h.schema_bundle_hash = SCHEMA_WORLD_CITIZENS_HOT;
            h.max_cmds_per_chunk_mc = 32;
            h.reduce_slot_count = 4;
            h.bb_count = ops.iter().filter(|o| o.op == OP_VFUEL_BLOCK).count() as u16;
            let k = verify_kernel(&h, &ops, false, 0, true).unwrap();
            let job = citizen_job(&chunks, &k, &u);
            let r = check_citizen_job(&job);
            if h.bb_count == 2 {
                assert!(!job.sparse());
                assert_eq!((r.packets, r.projected_tree_adds), (64, 0));
                assert!(r.reductions.total_fuel_used < u64::from(r.billed_fuel));
            } else {
                assert!(job.sparse() && r.packets < 64 && r.projected_tree_adds > 0);
            }
        }
    }

    fn check_sparse_tree_projection() {
        // Moving an occupied leaf is observably different even with just three
        // inputs. The fixed tree pairs a and -a first, the compacted tree does not.
        let mut leaves = [f32::NAN; CHUNK_LANES];
        let a = 33_554_432.0f32;
        assert_eq!(project_tree(1 | 3 << 32, &[a, -a, 1.0], &mut leaves).0, 1.0);
        assert_eq!(project_tree(7, &[a, -a, 1.0], &mut leaves).0, 0.0);
        let mut packed = [0f32; CHUNK_LANES];
        let mut state = 0x1234_5678u32;
        for pattern in 0..=u16::MAX {
            let mask = (u64::from(pattern) * 0x0001_0001_0001_0001).rotate_left(u32::from(pattern) % 64);
            let mut n = 0;
            let values = std::array::from_fn(|lane| {
                if mask & (1 << lane) == 0 {
                    return f32::from_bits(0x7FC0_7654); // poison an inactive leaf
                }
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                let v = match state >> 26 {
                    0 => f32::NEG_INFINITY, 1 => f32::INFINITY, 2 => -0.0, 3 => f32::from_bits(1),
                    _ => f32::from_bits(state),
                };
                packed[n] = v;
                n += 1;
                v
            });
            let (value, adds) = project_tree(mask, &packed[..n], &mut leaves);
            assert_eq!(value.to_bits(), lane_tree_sum_f32(&values, mask).to_bits());
            assert!(adds <= 63);
        }
        let (chunks, kernel) = citizen_tree_fixture();
        let u = SimUniforms::for_job(4);
        for tail in 1..=64 {
            let job = CitizenJob { rows: 4032 + tail, ..citizen_job(&chunks, &kernel, &u) };
            let report = check_citizen_job(&job);
            assert_eq!((report.packets, report.dispatches), (4, 24));
            if tail == 64 {
                assert_eq!((report.projected_tree_adds, report.reductions.sum_hp_f32.to_bits()), (1152, 0x4303_0ec2));
            }
        }
    }

    #[test]
    fn test_citizen_dispatch_admission_is_atomic_and_rechecks_profile() {
        let (chunks, k) = citizen_fixture();
        let u = SimUniforms::default();
        let job = citizen_job(&chunks, &k, &u);
        let check = |job: &CitizenJob<'_>, mut fuel: u32, n: usize, m: usize, err| {
            let before = fuel;
            let marker = SimCmd32 { target_id: 0x12345678, ..SimCmd32::default() };
            let mut cmds = vec![marker; n];
            let mut keys = vec![777u64; m];
            let mut out = McCmdAccumulator { acc: &mut cmds, keys: &mut keys, count: 1, overflowed: true };
            let mut rf = VmRegisterFile::default();
            assert_eq!(job.dispatch(&mut fuel, &mut rf, &mut out), Err(err));
            assert_eq!((out.count, out.overflowed, fuel), (1, true, before));
            assert!(cmds.iter().all(|c| *c == marker) && keys.iter().all(|&k| k == 777));
        };
        check(&job, 4671, 2048, 2048, VerifyError::InsufficientFuel);
        check(&job, 4672, 2047, 2048, VerifyError::CommandScratch);
        check(&job, 4672, 2048, 2047, VerifyError::CommandScratch);
        for bit in [6, 9, 27] {
            check(&CitizenJob { grants: !(1 << bit), ..job }, 4672, 2048, 2048, VerifyError::MissingGrant);
        }
        for rows in [0, 4097, usize::MAX] {
            check(&CitizenJob { rows, ..job }, 4672, 2048, 2048, VerifyError::ChunkCount);
        }
        let mut h = *k.header();
        h.flags |= SKRN_FLAG_CONFIRMED_ONLY;
        let confirmed = verify_kernel(&h, k.ops(), false, 0, false).unwrap();
        check(&CitizenJob { kernel: &confirmed, confirmed: false, ..job }, 4672, 2048, 2048, VerifyError::Unconfirmed);
        let ugc = verify_kernel(&h, k.ops(), true, SMOD_CAP_HAS_SIM_KERNEL, false).unwrap();
        check(&CitizenJob { kernel: &ugc, ..job }, 4672, 2048, 2048, VerifyError::UgcExceedsQuota);
        let stage = compile_l5_stage_flock_kernel();
        check(&CitizenJob { kernel: &stage, ..job }, 4672, 2048, 2048, VerifyError::UnknownSchema);
        assert_eq!(stage.admit_l4_job(job.session, 1), Err(VerifyError::UnknownSchema));
        assert_eq!(k.admit_l4_job(job.session, usize::MAX), Err(VerifyError::ChunkCount));
    }

    #[test]
    fn test_citizens_reverse_schedule_w1_through_w8() {
        check_reverse_schedule(citizen_fixture());
        check_reverse_schedule(citizen_tree_fixture());
    }

    fn check_reverse_schedule((chunks, k): (Vec<CitizensHotChunk>, VerifiedKernel)) {
        let u = SimUniforms::default();
        let job = citizen_job(&chunks, &k, &u);
        let (expected, _, _) = citizen_reference(&job);
        let reference = check_citizen_job(&job);
        for w in 1..=8 {
            let mut partials = [CitizenPartial::default(); L4_NUM_CHUNKS];
            let mut acc = vec![SimCmd32::default(); MC_JOB_CMDS];
            let mut keys = vec![0; MC_JOB_CMDS];
            let mut out = McCmdAccumulator { acc: &mut acc, keys: &mut keys, count: 0, overflowed: false };
            let (cap, billed) = job.admit(COMPUTE_FUEL_MC, &out).unwrap();
            std::thread::scope(|scope| {
                let mut commands = &mut out.acc[..];
                let mut parts = &mut partials[..];
                let mut tasks: Vec<_> = (0..w).map(|_| Vec::new()).collect();
                for (i, range) in job.ranges().enumerate() {
                    let (src, tail) = parts.split_at_mut(range.len());
                    parts = tail;
                    let (dst, tail) = commands.split_at_mut(range.len() * cap);
                    commands = tail;
                    tasks[i % w].push((range.start, src, dst));
                }
                for work in tasks {
                    let job = &job;
                    scope.spawn(move || {
                        let mut worker = CitizenWorker::default();
                        let mut rf = VmRegisterFile::default();
                        for (start, partial, cmds) in work.into_iter().rev() {
                            job.run_range(start, cap, partial, cmds, &mut worker, &mut rf);
                        }
                    });
                }
            });
            assert_eq!(job.collect(cap, billed, &partials, &mut out), reference);
            assert!(out.finish().eq(&expected));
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
        for unfair in ["synthetic", "uncached", "none"] {
            assert_eq!(savings_label(unfair, &[99.0, 99.0, 99.0]), "no fair baseline");
        }
    }

    #[test]
    fn test_correct_ok_reads_the_invariant_and_the_pins_only() {
        let mut s = GateScore { id: "K1", invariant_ok: true, digests: vec![("K1", 0xD1), ("K1.multi10", 0xD3)], counts: [10, 9, 8, 7], cuts: vec![5.0, 10.0, 12.5] };
        let (digests, counts) = ([("K1", 0xD1), ("K1.multi10", 0xD3)], [("K1", [10, 9, 8, 7])]);
        assert!(correct_against(&s, &[], &[]) && correct_against(&s, &digests, &counts));
        s.cuts = vec![99.0; 3];
        assert!(correct_against(&s, &digests, &counts));
        assert!(!correct_against(&s, &[("K1", 0xD2), ("K1.multi10", 0xD3)], &counts), "wrong digest");
        assert!(!correct_against(&s, &digests[..1], &counts), "a digest without a pin");
        for i in 0..4 {
            let mut wrong = counts;
            wrong[0].1[i] += 1;
            assert!(!correct_against(&s, &digests, &wrong), "wrong count {i}");
        }
        s.invariant_ok = false;
        assert!(!correct_against(&s, &digests, &counts));
    }

    #[test]
    fn test_every_kernel_names_its_baseline() {
        for (i, (id, name)) in BASELINES.iter().enumerate() {
            assert_eq!(*id, format!("K{}", i + 1));
            let what = name.strip_prefix("m6: ").or_else(|| name.strip_prefix("standard: "));
            assert!(what.is_some_and(|w| !w.is_empty()) || matches!(*name, "uncached" | "synthetic" | "none"), "{id} {name}");
        }
    }

    #[test]
    #[should_panic(expected = "a timing round returned digest")]
    fn test_a_round_with_another_digest_fails() {
        let mut calls = 0u64;
        let mut seen = None;
        for _ in 0..2 {
            calls += 1;
            same_round_digest(&mut seen, calls);
        }
    }

    #[test]
    fn test_k6_abi_and_scratch_proofs() {
        let r = run_gate_k6();
        assert!(r.invariant_ok);
        assert_eq!(r.ml_4lane_rf_bytes, 35_840);
        assert_eq!(r.ml_radix_total_bytes, 87_296);
        assert!(r.struct_ref_dom_isolated);
        assert!(r.ugc_desktop_mask_ok);
    }

    #[test]
    fn test_k5_cross_isa_fp_and_philox_kats() {
        let r = run_gate_k5();
        assert!(r.invariant_ok, "K5 failed: {}/{}", r.checks_passed, r.checks_total);
        assert_eq!(r.checks_total, 61);
        assert!(r.max_trig_err < 1e-5);
    }

    #[test]
    fn test_k4_verifier_negative_controls_and_quarantine() {
        let r = run_gate_k4();
        assert!(r.invariant_ok);
        assert_eq!(r.negative_controls_passed, r.negative_controls_total);
        assert_eq!(r.negative_controls_total, 77);
        assert!(r.quarantine_w_invariant);
        assert_eq!(r.quarantine_until_tick, 160);
    }

    #[test]
    fn test_k2_hot_near_coop_rollback() {
        let r = run_gate_k2();
        assert!(r.invariant_ok);
        assert_eq!(r.max_delta_bytes_per_tick, 16 + 5 * STRIPE_BYTES); // penetration and speed_limit never change
        assert!(r.depth0_eq_depth8 && r.session_cap_decides);
        assert!(r.rewind_memcmp_eq);
        assert!(r.replay_memcmp_eq);
        assert!(r.confirmed_untouched);
    }

    #[test]
    fn test_k1_l4_compute_parity_and_tail_4051() {
        let k = compile_l4_seeker_kernel(128, 64, false);
        let r = run_gate_k1(&k);
        assert!(r.invariant_ok && r.scalar_outputs_eq);
        // Counted in both interpreters by one rule: 165 per run of the kernel, over 64 lanes or over one
        assert_eq!(r.counts[..2], [165 * 4096, 165 * 64]);
        assert!(r.w1_to_w8_and_aot_memcmp_eq);
        assert!(r.tail_4051_memcmp_eq);
        assert!(r.multi10_memcmp_eq);
        assert!(r.command_buffers_unmoved);
        assert!(r.cmds_emitted_4096 > 0);
        assert!(r.cmds_emitted_4051 > 0 && r.cmds_emitted_4051 < r.cmds_emitted_4096);
    }

    #[test]
    fn test_k3_l5_stage_visual_parallel_and_g8() {
        let r = run_gate_k3();
        assert!(r.invariant_ok && r.scalar_outputs_eq && r.tail_8147_eq && r.batches_eq);
        assert_eq!(r.counts[..2], [38 * 8192, 38 * 128]);
        assert_eq!(r.cmds_dropped, 0);
        assert!(r.w1_to_w8_bit_exact);
        assert!(r.l4_sim_digest_unchanged);
        assert!(r.st8_flashes_clamped > 0);
    }

    #[test]
    fn test_verifier_rejects_orphan_aux_and_missing_halt() {
        let ops_aux = [KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, 0), KernelOp8::new(OP_HALT, 0, 0, 0, 0)];
        assert_eq!(verify_kernel(&minimal_valid_header(2, 0, 1), &ops_aux, false, 0, false).unwrap_err(), VerifyError::OrphanAuxPayload);

        let ops_no_halt = [KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 1)];
        assert_eq!(verify_kernel(&minimal_valid_header(1, 0, 1), &ops_no_halt, false, 0, false).unwrap_err(), VerifyError::MissingHalt);
    }

    #[test]
    fn test_verifier_rejects_l4_stage_cmd_and_l5_spatial_probe() {
        let ops_l4_stg = [
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
            KernelOp8::new(OP_VEMIT_STAGE_CMD, 1, 0, 0, STG_MESH_INSTANCE as u32),
            KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, 0),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(verify_kernel(&minimal_valid_header(5, 0, 1), &ops_l4_stg, false, 0, false).unwrap_err(), VerifyError::L4EmitsL5Command);

        let ops_l5_probe = [
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_VLOAD_F32, 1, 0, 1, 0),
            KernelOp8::new(OP_VLOAD_F32, 2, 0, 2, 0),
            KernelOp8::new(OP_VSPATIAL_PROBE_DIST, 4, 0, 0, 0),
            KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, 0),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(6, SKRN_FLAG_IS_STAGE_L5, 1), &ops_l5_probe, false, 0, false).unwrap_err(),
            VerifyError::SpatialProbeBannedInL5
        );
    }

    #[test]
    fn test_verifier_rejects_fail_det_without_double_buffer() {
        let ops = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_VSTORE_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        let h = minimal_valid_header(4, SKRN_FLAG_OVERFLOW_FAIL_DET, 10);
        assert_eq!(verify_kernel(&h, &ops, false, 0, false).unwrap_err(), VerifyError::FailDetWithoutDoubleBuffer);
    }

    #[test]
    fn test_verifier_rejects_loop_amplified_probe_ops() {
        let ops = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 8),
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_VLOAD_F32, 1, 0, 1, 0),
            KernelOp8::new(OP_VLOAD_F32, 2, 0, 2, 0),
            KernelOp8::new(OP_VLOOP_BEGIN, 0, 1, 16, 7),
            KernelOp8::new(OP_VSPATIAL_PROBE_DIST, 4, 0, 0, 0),
            KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, 0),
            KernelOp8::new(OP_VLOOP_END, 0, 1, 0, 0),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        // The header allows 4 probe ops, but the loop executes 16
        assert_eq!(verify_kernel(&minimal_valid_header(9, 0, 100), &ops, false, 0, false).unwrap_err(), VerifyError::ProbeOpCap);
    }

    #[test]
    fn test_verifier_rejects_oob_cols_and_invalid_float_immediates() {
        // L5 f32 col 7 is OOB (valid 0..=6); L4 u32 col 10 is OOB (valid 11)
        let ops_l5_col = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 2),
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 7, 0),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(3, SKRN_FLAG_IS_STAGE_L5, 10), &ops_l5_col, false, 0, false).unwrap_err(),
            VerifyError::ColOutOfBounds
        );
        let ops_u32_col = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 2),
            KernelOp8::new(OP_VLOAD_U32, 0, 0, 10, 0),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(3, 0, 10), &ops_u32_col, false, 0, false).unwrap_err(),
            VerifyError::ColOutOfBounds
        );
        let ops_inf_imm = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 3),
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_VMIN_IMM, 1, 0, 0, f32::INFINITY.to_bits()),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(4, 0, 10), &ops_inf_imm, false, 0, false).unwrap_err(),
            VerifyError::InvalidFloatImmediate
        );
    }

    #[test]
    fn test_runtime_fuel_cap_halts_execution_early() {
        let ops = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 4),
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
            KernelOp8::new(OP_VREDUCE_SUM_I64, 0, 0, 0, 1.0f32.to_bits()),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        let mut h = minimal_valid_header(5, 0, 14);
        h.chunk_fuel_cap = 4; // read-only kernel capped at 4 -> halts before second BB!
        assert_eq!(verify_kernel(&h, &ops, false, 0, false).unwrap_err(), VerifyError::RwFuelCapMismatch);
        let vk = VerifiedKernel::new(h, &ops); // the runtime stop is a second guard
        let mut slot = ChunkSlot::default();
        slot.soa.pos_x = [10.0; CHUNK_LANES];
        let uniforms = SimUniforms::default();
        let mut rf = VmRegisterFile::default();
        execute_l4_chunk_vm(&mut slot, &vk, &uniforms, &mut rf, 16);
        assert!(slot.slab.overflowed, "a fuel stop must be reported");
        assert_eq!(slot.red.fuel_used, 4);
        assert_eq!(slot.red.sum_threat_q, 0, "second BB reduction must not execute past chunk_fuel_cap");
    }

    #[test]
    fn test_struct_ref64_domain_bit_isolation() {
        let l4 = StructRef64::pack(false, 7, 1, 2, 0);
        let l5 = StructRef64::pack(true, 7, 1, 2, 0);
        assert!(!l4.is_stage_l5());
        assert!(l5.is_stage_l5());
        assert_eq!(l4.row_idx(), 0);
        assert_eq!(l5.row_idx(), 0);
    }

    #[test]
    fn test_trig_reference_error_over_domain() {
        for (lo, hi, n) in [(0.0f64, 128.0f64, 200_000), (128.0, 8_192.0, 200_000), (8_192.0, 268_435_456.0, 400_000)] {
            let mut worst = 0.0f64;
            for i in 0..n {
                let x = (lo + (hi - lo) * (i as f64 + 0.5) / n as f64) as f32;
                for x in [x, -x] {
                    let (s, c) = det_sin_cos_f32(x);
                    worst = worst.max((f64::from(s) - f64::from(x).sin()).abs()).max((f64::from(c) - f64::from(x).cos()).abs());
                }
            }
            println!("trig max error on [{lo}, {hi}]: {worst:.3e}");
            assert!(worst <= 5.0e-7, "{worst}");
        }
    }

    #[test]
    fn test_mc_batches_keep_the_canonical_order() {
        let mut slots = Vec::new();
        for c in 0..L4_NUM_CHUNKS {
            let mut slot = ChunkSlot::default();
            slot.slab.clear(64);
            for i in 0..24u32 {
                let r = (c as u32 * 24 + i).wrapping_mul(2_654_435_761);
                slot.slab.push_clamped(SimCmd32 {
                    target_id: if r % 5 == 0 { 90_000 + r % 7 } else { r % 40 }, // shared across chunks
                    src_chunk: c as u16,
                    lane_seq: (((r >> 8) as u16 % 64) << 10) | ((r >> 16) as u16 % 3),
                    kind: SIM_CMD_AOE_DAMAGE,
                    val0: (c * 100 + i as usize) as f32,
                    ..SimCmd32::default()
                });
            }
            slots.push(Mutex::new(slot));
        }
        let total = L4_NUM_CHUNKS * 24;
        let mut ka = vec![SortKey64::default(); total];
        let mut kb = vec![SortKey64::default(); total];
        let mut da = vec![SimCmd32::default(); total];
        let (n, _) = finalize_slots_into(&slots, L4_NUM_CHUNKS, &mut ka, &mut kb, &mut da, 7);
        assert_eq!(n, total);
        let run = |cap: usize| {
            let (mut acc, mut keys) = (vec![SimCmd32::default(); cap], vec![0u64; cap]);
            let mut a = McCmdAccumulator { acc: &mut acc, keys: &mut keys, count: 0, overflowed: false };
            for (c, s) in slots.iter().enumerate() {
                a.drain_chunk(c, &s.lock().unwrap().slab);
            }
            let out: Vec<SimCmd32> = a.finish().copied().collect();
            (out, a.overflowed)
        };
        let (mc, overflowed) = run(MC_JOB_CMDS);
        assert!(!overflowed && hash_sim_cmds(&mc) == hash_sim_cmds(&da));
        // Negative control: sorting each 16-chunk batch alone gives another order for shared targets
        let mut per_batch = Vec::new();
        for b in slots.chunks(MC_BATCH_CHUNKS) {
            let mut out = vec![SimCmd32::default(); total];
            let (n, _) = finalize_slots_into(b, b.len(), &mut ka, &mut kb, &mut out, 7);
            per_batch.extend_from_slice(&out[..n]);
        }
        let of = |v: &[SimCmd32], t: u32| v.iter().filter(|c| c.target_id == t).map(|c| c.val0).collect::<Vec<_>>();
        assert!(per_batch.len() == total && (0..40).any(|t| of(&per_batch, t) != of(&da, t)));
        // Overflow keeps the first commands in chunk order and reports it
        let (cut, overflowed) = run(1_000);
        assert!(overflowed && cut.len() == 1_000);
        assert!(cut.iter().all(|c| (c.val0 as usize / 100) * 24 + (c.val0 as usize % 100) < 1_000));
    }

    #[test]
    fn test_mc_command_footprint_is_admitted_statically() {
        let k = compile_l4_seeker_kernel(128, 64, false);
        assert!(verify_kernel_with_chunks(&k.header, &k.ops, false, 0, true, 32, false).is_ok());
        let over = verify_kernel_with_chunks(&k.header, &k.ops, false, 0, true, 33, false);
        assert_eq!(over.unwrap_err(), VerifyError::McCommandFootprint);
        let k = compile_l4_seeker_kernel(128, 32, false);
        assert!(verify_kernel(&k.header, &k.ops, false, 0, true).is_ok()); // 64 chunks of 32
        assert!(verify_kernel_with_chunks(&k.header, &k.ops, false, 0, false, 64, false).is_ok());
    }

    #[test]
    fn test_mc_footprint_is_checked_again_before_dispatch() {
        let k = compile_l4_seeker_kernel(128, 64, false);
        let init = generate_l4_entities(L4_NUM_ENTITIES);
        let u = SimUniforms::for_job(JOB_SEEKER);
        let run = |k: &VerifiedKernel, chunks: usize, session| {
            let world = L4SimWorld::new(&init[..chunks * CHUNK_LANES]);
            let mut slots: Vec<ChunkSlot> = world.slots.into_iter().map(|s| s.into_inner().unwrap()).collect();
            let result = dispatch_l4_job(&mut slots, k, &u, &mut VmRegisterFile::default(), session);
            let commands: usize = slots.iter().map(|s| s.slab.count).sum();
            let instructions: u64 = slots.iter().map(|s| s.dispatches).sum();
            let slots: Vec<Mutex<ChunkSlot>> = slots.into_iter().map(Mutex::new).collect();
            let same_rows = hash_seeker_slice(&slot_entities(&slots, chunks * CHUNK_LANES)) == hash_seeker_slice(&init[..chunks * CHUNK_LANES]);
            (result, same_rows, commands > 0, instructions)
        };
        let mc = SessionProfile::MobileCompact;
        for chunks in [33, 63] {
            assert_eq!(run(&k, chunks, mc), (Err(VerifyError::McCommandFootprint), true, false, 0));
        }
        assert_eq!(run(&k, 32, mc), (Ok(()), false, true, 165 * 32));
        assert_eq!(run(&k, 64, SessionProfile::DesktopAaa), (Ok(()), false, true, 165 * 64));
        assert_eq!(run(&compile_l4_seeker_kernel(128, 32, false), 64, mc), (Ok(()), false, true, 165 * 64));
    }

    #[test]
    fn test_emit_target_register() {
        let build = |target: u32| {
            let mut ops = vec![
                KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 0),
                KernelOp8::new(OP_VLOAD_F32, 0, 0, 6, 0),
                KernelOp8::new(OP_VLOAD_U32, 1, 0, 11, 0),
                KernelOp8::new(OP_VPHILOX_U32, 2, 1, 0, 7), // a u32 register that is not the lane's own id
                KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
                KernelOp8::new(OP_VEMIT_SIM_CMD, 1, 0, 0, SIM_CMD_AOE_DAMAGE as u32),
                KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, target),
                KernelOp8::new(OP_HALT, 0, 0, 0, 0),
            ];
            let fuel = fill_bb_fuel_blocks(&mut ops);
            verify_kernel(&minimal_valid_header(8, 0, fuel), &ops, false, 0, false)
        };
        assert_eq!(build(0).unwrap_err(), VerifyError::RegTypeMismatch(0));
        assert_eq!(build(9).unwrap_err(), VerifyError::UninitializedReg(9));
        assert_eq!(build(32).unwrap_err(), VerifyError::RegOutOfBounds);
        let run = |k: &VerifiedKernel| {
            let mut slot = ChunkSlot::default();
            slot.soa.hp = [5.0; CHUNK_LANES];
            for i in 0..CHUNK_LANES {
                slot.soa.entity_id[i] = 1000 + i as u32;
            }
            let mut rf = VmRegisterFile::default();
            execute_l4_chunk_vm(&mut slot, k, &SimUniforms::default(), &mut rf, 128);
            (0..slot.slab.count).map(|i| (slot.slab.cmds[i].target_id, rf.vregs[2][i])).collect::<Vec<_>>()
        };
        let own = run(&build(1).unwrap());
        assert!(own.len() == 64 && own.iter().enumerate().all(|(i, t)| t.0 == 1000 + i as u32));
        let other = run(&build(2).unwrap());
        assert!(other.len() == 64 && other.iter().all(|t| t.0 == t.1) && other[0].0 != 1000);
    }

    #[test]
    fn test_mat_param_id_bounds() {
        let build = |hi: u32, op: u16| {
            let mut ops = vec![
                KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 0),
                KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
                KernelOp8::new(OP_VLOAD_U32, 1, 0, 7, 0),
                KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
                KernelOp8::new(OP_VEMIT_STAGE_CMD, 1, 0, 0, (hi << 16) | op as u32),
                KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, 1),
                KernelOp8::new(OP_HALT, 0, 0, 0, 0),
            ];
            let fuel = fill_bb_fuel_blocks(&mut ops);
            let h = minimal_valid_header(7, SKRN_FLAG_IS_STAGE_L5, fuel);
            verify_kernel(&h, &ops, false, 0, false)
        };
        let ok = build(27, STG_MAT_PARAM).unwrap();
        assert_eq!(build(28, STG_MAT_PARAM).unwrap_err(), VerifyError::InvalidStageCommandOp);
        assert_eq!(build(1, STG_DECAL_SPAWN).unwrap_err(), VerifyError::InvalidStageCommandOp);
        let mut slot = StageChunkSlot::default();
        slot.soa.pos_x = [1.0; CHUNK_LANES];
        execute_l5_chunk_vm(&mut slot, &ok, &SimUniforms::default(), &mut VmRegisterFile::default(), 64);
        assert!(slot.slab.count == 64 && slot.slab.cmds[0].flags == 27 << STG_MAT_PARAM_ID_SHIFT);
    }

    #[test]
    fn test_zero_libm_rounding_edge_cases() {
        assert_eq!(det_floor_f32(f32::INFINITY), f32::INFINITY);
        assert_eq!(det_ceil_f32(f32::NEG_INFINITY), f32::NEG_INFINITY);
        assert!(det_floor_f32(f32::NAN).is_nan());
        assert_eq!(det_floor_f32(f32::NAN).to_bits(), QNAN_F32_BITS);
        assert_eq!(det_round_ties_even_f32(0.5).to_bits(), 0);
        assert_eq!(det_round_ties_even_f32(-0.5).to_bits(), 0);
        assert_eq!(det_round_ties_even_f32(8_388_608.0f32), 8_388_608.0f32);
    }

    #[test]
    fn test_verifier_rejects_post_halt_fuel_bypass_and_unmetered_tail() {
        let ops_post_halt = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
            KernelOp8::new(OP_VSKIP_IF_MASK_ZERO, 0, 1, 0, 5),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
            KernelOp8::new(OP_VSIN_F32, 2, 0, 0, 0),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(7, 0, 4), &ops_post_halt, false, 0, false).unwrap_err(),
            VerifyError::CodeAfterHalt
        );

        let ops_unmetered_tail = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 2),
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_VSIN_F32, 1, 0, 0, 0), // weight 4 exceeds remaining 0, no trailing HALT!
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(3, 0, 2), &ops_unmetered_tail, false, 0, false).unwrap_err(),
            VerifyError::ForgedFuelBlock
        );
    }

    #[test]
    fn test_verifier_enforces_vskip_cfg_dominance_and_table_slot_bounds() {
        let ops_vskip_uninit = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 10),
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_VCMP_GT_IMM, 1, 0, 0, 0),
            KernelOp8::new(OP_VSKIP_IF_MASK_ZERO, 0, 1, 0, 6),
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 2),
            KernelOp8::new(OP_VLOAD_F32, 7, 0, 1, 0),
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 2),
            KernelOp8::new(OP_VMUL_F32, 8, 0, 7, 0),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(9, 0, 8), &ops_vskip_uninit, false, 0, false).unwrap_err(),
            VerifyError::UninitializedReg(7)
        );

        let ops_table_oob = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 2),
            KernelOp8::new(OP_VLOAD_U32, 0, 2, 11, 0),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(3, 0, 2), &ops_table_oob, false, 0, false).unwrap_err(),
            VerifyError::TableSlotOutOfBounds
        );
    }

    #[test]
    fn test_verifier_enforces_aggregate_step_fuel_across_chunks() {
        let ops = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 260), // 16 * 260 = 4160 > UGC_FUEL_MC (4096)
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(2, 0, 260), &ops, true, SMOD_CAP_HAS_SIM_KERNEL, true).unwrap_err(),
            VerifyError::UgcExceedsQuota
        );
        // Same kernel under 8 chunks: 8 * 260 = 2080 <= 4096 passes cleanly
        assert!(verify_kernel_with_chunks(&minimal_valid_header(2, 0, 260), &ops, true, SMOD_CAP_HAS_SIM_KERNEL, true, 8, false).is_ok());
    }

    #[test]
    fn test_execute_all_12_previously_unimplemented_opcodes_parity() {
        let mut ops = vec![
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 64),
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0), // pos_x
            KernelOp8::new(OP_VLOAD_F32, 1, 0, 1, 0), // pos_y
            KernelOp8::new(OP_VLOAD_F32, 2, 0, 2, 0), // pos_z
            KernelOp8::new(OP_VLOAD_U32, 3, 0, 11, 0), // entity_id
            KernelOp8::new(OP_VMIN_F32, 4, 0, 1, 0),
            KernelOp8::new(OP_VMAX_F32, 5, 0, 1, 0),
            KernelOp8::new(OP_VFLOOR_F32, 6, 4, 0, 0),
            KernelOp8::new(OP_VCEIL_F32, 7, 5, 0, 0),
            KernelOp8::new(OP_VTRUNC_F32, 8, 0, 0, 0),
            KernelOp8::new(OP_VROUND_EVEN_F32, 9, 1, 0, 0),
            KernelOp8::new(OP_VDEADBAND_2M52, 10, 2, 0, 0),
            KernelOp8::new(OP_VCVT_F32_I32_SAT, 11, 6, 0, 0),
            KernelOp8::new(OP_VPHILOX_U32, 12, 3, 0, 7),
            KernelOp8::new(OP_VCMP_LT, 1, 0, 1, 0),
            KernelOp8::new(OP_VSELECT, 13, 6, 7, 1),
            KernelOp8::new(OP_VSPATIAL_PROBE_DIST, 14, 0, 0, 0),
            KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, 100.0f32.to_bits()),
            KernelOp8::new(OP_VADD_F32, 16, 13, 14, 0),
            KernelOp8::new(OP_VADD_F32, 16, 16, 15, 0),
            KernelOp8::new(OP_VADD_F32, 16, 16, 8, 0),
            KernelOp8::new(OP_VADD_F32, 16, 16, 9, 0),
            KernelOp8::new(OP_VADD_F32, 16, 16, 10, 0),
            KernelOp8::new(OP_VSTORE_F32, 16, 0, 10, 0), // store into threat_acc
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        let wf = fill_bb_fuel_blocks(&mut ops);
        let h = minimal_valid_header(ops.len() as u16, SKRN_FLAG_USES_SPATIAL | SKRN_FLAG_USES_RNG, wf);
        let vk = verify_kernel(&h, &ops, false, 0, false).expect("all 12 ops verify");
        let init = generate_l4_entities(CHUNK_LANES);
        let uniforms = SimUniforms::default();
        let mut slot = ChunkSlot::default();
        slot.soa.load_aos(&init);
        let mut rf = VmRegisterFile::default();
        execute_l4_chunk_vm(&mut slot, &vk, &uniforms, &mut rf, 16);
        // Verify non-trivial outputs and exact match against scalar helpers on lane 0
        let p0 = init[0];
        let mn = det_min_f32(p0.pos_x, p0.pos_y);
        let mx = det_max_f32(p0.pos_x, p0.pos_y);
        let fl = det_floor_f32(mn);
        let ce = det_ceil_f32(mx);
        let tr = det_trunc_f32(p0.pos_x);
        let rn = det_round_ties_even_f32(p0.pos_y);
        let db = det_deadband_2m52_f32(p0.pos_z);
        assert_eq!(rf.vregs[11][0], det_cvt_f32_i32_sat(fl) as u32);
        let key = uniforms.philox_key();
        let exp_ph = philox4x32_10([uniforms.sim_tick as u32, (uniforms.sim_tick >> 32) as u32, p0.entity_id, 7], key)[0];
        assert_eq!(rf.vregs[12][0], exp_ph);
        let sel = if p0.pos_x < p0.pos_y { fl } else { ce };
        let dx = uniforms.vals[U_TX as usize] - p0.pos_x;
        let dy = uniforms.vals[U_TY as usize] - p0.pos_y;
        let dz = uniforms.vals[U_TZ as usize] - p0.pos_z;
        let d2 = dx * dx + dy * dy + dz * dz;
        let dist = canon_f32((d2 + uniforms.vals[U_EPS as usize]).sqrt());
        let hit = if d2 <= 100.0 * 100.0 { 1.0f32 } else { 0.0f32 };
        let exp_acc = canon_f32((((sel + dist) + hit) + tr + rn) + db);
        assert_eq!(slot.soa.threat_acc[0].to_bits(), exp_acc.to_bits());
    }

    #[test]
    fn test_finalize_slots_10bit_local_seq_and_u64_quarantine_saturation() {
        let mut slot = ChunkSlot::default();
        slot.slab.clear(16);
        // Emit 8 commands with same target_id and seq 7, 2, 5, 0, 6, 4, 1, 3 (must not truncate to & 0x3!)
        for &seq in &[7u16, 2, 5, 0, 6, 4, 1, 3] {
            slot.slab.push_clamped(SimCmd32 {
                target_id: 1000,
                src_chunk: 0,
                lane_seq: seq,
                kind: SIM_CMD_AOE_DAMAGE,
                flags: 0,
                val0: seq as f32,
                ..SimCmd32::default()
            });
        }
        // Trigger overflow to test u64 quarantine saturation near u64::MAX
        slot.slab.overflowed = true;
        let slots = vec![Mutex::new(slot)];
        let mut ka = vec![SortKey64::default(); 16];
        let mut kb = vec![SortKey64::default(); 16];
        let mut out = vec![SimCmd32::default(); 16];
        let (cnt, red) = finalize_slots_into(&slots, 1, &mut ka, &mut kb, &mut out, u64::MAX - 10);
        assert_eq!(cnt, 8);
        let seqs: Vec<u16> = out[0..8].iter().map(|c| c.lane_seq & 0x3FF).collect();
        assert_eq!(seqs, vec![0, 1, 2, 3, 4, 5, 6, 7], "24-bit radix must preserve full 10-bit local_seq");
        assert_eq!(red.quarantined_until_tick, u64::MAX, "u64 quarantine must saturate without wrap");
    }

    #[test]
    fn test_verifier_rejects_loop_backedge_type_escape_vselect_oob_and_probe_radius() {
        // 1. Loop back-edge type escape: F32 -> I32 via OP_VCVT_F32_I32_SAT before OP_VLOOP_END
        let ops_loop_i32 = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 80),
            KernelOp8::new(OP_VLOAD_F32, 1, 0, 0, 0),
            KernelOp8::new(OP_VLOOP_BEGIN, 0, 1, 2, 6),
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 80),
            KernelOp8::new(OP_VADD_F32, 3, 1, 1, 0),
            KernelOp8::new(OP_VCVT_F32_I32_SAT, 1, 3, 0, 0), // r1 becomes I32!
            KernelOp8::new(OP_VLOOP_END, 0, 1, 0, 0),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(8, 0, 24), &ops_loop_i32, false, 0, false).unwrap_err(),
            VerifyError::RegTypeMismatch(1)
        );

        // 2. OP_VSELECT upper-bit mask bypass (imm32 = 256 -> 256 as u8 == 0 must be rejected!)
        let ops_vselect_oob = [
            KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 80),
            KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
            KernelOp8::new(OP_VLOAD_F32, 1, 0, 1, 0),
            KernelOp8::new(OP_VSELECT, 2, 0, 1, 256),
            KernelOp8::new(OP_HALT, 0, 0, 0, 0),
        ];
        assert_eq!(
            verify_kernel(&minimal_valid_header(5, 0, 8), &ops_vselect_oob, false, 0, false).unwrap_err(),
            VerifyError::MaskOutOfBounds
        );

        // 3. OP_VSPATIAL_PROBE_DIST non-canonical sNaN, +Inf, and -0.0 radius rejected
        for bad_radius in [0x7FA0_0001u32, 0x7F80_0000u32, 0x8000_0000u32] {
            let ops_bad_probe = [
                KernelOp8::new(OP_VFUEL_BLOCK, 0, 0, 0, 20),
                KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0),
                KernelOp8::new(OP_VLOAD_F32, 1, 0, 1, 0),
                KernelOp8::new(OP_VLOAD_F32, 2, 0, 2, 0),
                KernelOp8::new(OP_VSPATIAL_PROBE_DIST, 4, 0, 0, 0),
                KernelOp8::new(OP_AUX_PAYLOAD, 0, 0, 0, bad_radius),
                KernelOp8::new(OP_HALT, 0, 0, 0, 0),
            ];
            assert_eq!(
                verify_kernel(
                    &minimal_valid_header(7, SKRN_FLAG_USES_SPATIAL, 20),
                    &ops_bad_probe,
                    false,
                    0,
                    false,
                )
                .unwrap_err(),
                VerifyError::InvalidFloatImmediate
            );
        }
    }

    /// A kernel that ends in `tail` after loading three positions, hp and the entity ID (r0..r4) and
    /// setting m1 = r0 > 0.
    fn l4_kernel(tail: &[KernelOp8], fuel_blocks: u16) -> Result<VerifiedKernel, VerifyError> {
        let op = KernelOp8::new;
        let mut body = vec![
            op(OP_VLOAD_F32, 0, 0, 0, 0),
            op(OP_VLOAD_F32, 1, 0, 1, 0),
            op(OP_VLOAD_F32, 2, 0, 2, 0),
            op(OP_VLOAD_F32, 3, 0, 6, 0),
            op(OP_VLOAD_U32, 4, 0, 11, 0),
            op(OP_VCMP_GT_IMM, 1, 0, 0, 0),
        ];
        body.extend_from_slice(tail);
        let (h, ops) = control_kernel(&body, 0);
        let h = SkernelHeader64 { bb_count: fuel_blocks, reduce_slot_count: 4, max_loop_depth: 1, ..h };
        verify_kernel(&h, &ops, false, 0, false)
    }

    #[test]
    fn test_every_l4_opcode_runs_and_equals_the_scalar_baseline() {
        let op = KernelOp8::new;
        let imm = 0.75f32.to_bits();
        for code in 0..=255u8 {
            // Each opcode writes r8 (or m2, a reduction slot or a command); r8 goes to threat_acc
            let mut tail = vec![op(OP_VSPLAT_IMM, 8, 0, 0, imm), op(OP_VSPLAT_IMM, 9, 0, 0, imm)];
            tail.extend(match code {
                OP_VADD_F32 | OP_VSUB_F32 | OP_VMUL_F32 | OP_VDIV_F32 | OP_VMIN_F32 | OP_VMAX_F32 | OP_VATAN2_F32 => vec![op(code, 8, 0, 1, 0)],
                OP_VSQRT_F32 | OP_VRCP_SQRT_F32 | OP_VMAX_ZERO | OP_VSIN_F32 | OP_VCOS_F32 | OP_VFLOOR_F32 | OP_VCEIL_F32
                | OP_VTRUNC_F32 | OP_VROUND_EVEN_F32 | OP_VDEADBAND_2M52 => vec![op(code, 8, 3, 0, 0)],
                OP_VADD_U | OP_VSUB_U | OP_VRSUB_U | OP_VMUL_U | OP_VRDIV_U => vec![op(code, 8, 0, U_TX, 0)],
                OP_VSPLAT_UNIFORM => vec![op(code, 8, 0, 0, U_TZ as u32)],
                OP_VSPLAT_IMM | OP_VMIN_IMM => vec![op(code, 8, 0, 0, imm)],
                OP_VCVT_F32_I32_SAT => vec![op(code, 7, 0, 0, 0)],
                OP_VPHILOX_U32 => vec![op(code, 6, 4, 0, 5), op(OP_VPHILOX_UNIT_F32, 8, 6, 0, 0)],
                OP_VPHILOX_UNIT_F32 => vec![op(code, 8, 4, 0, 1)],
                OP_VCMP_LT => vec![op(code, 2, 0, 1, 0), op(OP_VSELECT_ZERO, 8, 0, 2, 0)],
                OP_VCMP_LT_U => vec![op(code, 2, 0, U_TX, 0), op(OP_VSELECT_ZERO, 8, 0, 2, 0)],
                OP_VCMP_LT_IMM | OP_VCMP_GT_IMM => vec![op(code, 2, 0, 0, imm), op(OP_VSELECT_ZERO, 8, 0, 2, 0)],
                OP_VMASK_AND => vec![op(OP_VCMP_GT_IMM, 2, 1, 0, 0), op(code, 2, 1, 2, 0), op(OP_VSELECT_ZERO, 8, 0, 2, 0)],
                OP_VSELECT => vec![op(code, 8, 0, 1, 1)],
                OP_VSELECT_ZERO => vec![op(code, 8, 0, 1, 0)],
                OP_VLOOP_BEGIN | OP_VLOOP_END => vec![
                    op(OP_VLOOP_BEGIN, 0, 1, 5, 12),
                    op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
                    op(OP_VADD_F32, 8, 8, 0, 0),
                    op(OP_VLOOP_END, 0, 1, 0, 0),
                    op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
                ],
                OP_VSPATIAL_PROBE_DIST => vec![op(code, 8, 0, 0, 0), op(OP_AUX_PAYLOAD, 0, 0, 0, 60.0f32.to_bits()), op(OP_VADD_F32, 8, 8, 9, 0)],
                OP_VREDUCE_SUM_I64 | OP_VREDUCE_COUNT_MASK => {
                    let (a, imm) = if code == OP_VREDUCE_SUM_I64 { (3, 256.0f32.to_bits()) } else { (1, 0) };
                    (0..3).map(|slot| op(code, slot, a, 0, imm)).collect()
                }
                OP_VREDUCE_TREE_SUM_F32 => vec![op(code, 0, 3, 0, 0)],
                OP_VEMIT_SIM_CMD => vec![op(code, 1, 3, 8, SIM_CMD_SEEKER_LOCK as u32 | 9 << 16), op(OP_AUX_PAYLOAD, 0, 0, 1, 4)],
                OP_VSKIP_IF_MASK_ZERO => continue, // test_vskip_jumps_only_when_the_whole_chunk_is_off
                OP_HALT | OP_VFUEL_BLOCK | OP_VLOAD_F32 | OP_VLOAD_U32 | OP_VSTORE_F32 => vec![],
                other => {
                    let got = l4_kernel(&[op(other, 1, 0, 1, 1), op(OP_AUX_PAYLOAD, 0, 0, 0, 4)], 1).unwrap_err();
                    let want = match other {
                        OP_AUX_PAYLOAD => VerifyError::OrphanAuxPayload,
                        OP_VEMIT_STAGE_CMD => VerifyError::L4EmitsL5Command,
                        _ => VerifyError::InvalidOpcode(other),
                    };
                    assert_eq!(got, want, "opcode 0x{other:02x}");
                    assert!(other == OP_AUX_PAYLOAD || L4_OPS & op_bit(other) == 0);
                    continue;
                }
            });
            assert!(L4_OPS & op_bit(code) != 0, "opcode 0x{code:02x}");
            tail.push(op(OP_VSTORE_F32, 8, 0, 10, 0));
            let is_loop = matches!(code, OP_VLOOP_BEGIN | OP_VLOOP_END);
            let k = l4_kernel(&tail, if is_loop { 3 } else { 1 }).unwrap_or_else(|e| panic!("opcode 0x{code:02x}: {e:?}"));

            let init = generate_l4_entities(CHUNK_LANES + 19); // one full chunk and one tail
            let uniforms = SimUniforms::for_job(9);
            let mut world = L4SimWorld::new(&init);
            let mut rf = VmRegisterFile::default();
            rf.vregs = [[0x7FA0_0001; CHUNK_LANES]; NUM_FREGS]; // leftovers must not show
            for slot in &world.slots {
                execute_l4_chunk_vm(&mut slot.lock().unwrap(), &k, &uniforms, &mut rf, 128);
            }
            world.finalize_tick(1);
            let (mut scalar, mut cmds) = (init.clone(), Vec::new());
            let (red, _) = run_l4_scalar_vm_baseline(&mut scalar, &k, &uniforms, &mut cmds);
            assert_eq!(world.digests().0, hash_seeker_slice(&scalar), "state after opcode 0x{code:02x}");
            assert_eq!(world.digests().1, hash_sim_cmds(&cmds), "commands of opcode 0x{code:02x}");
            assert_eq!(WorldReductions { total_fuel_used: 0, ..world.reductions }, red, "opcode 0x{code:02x}");
            assert!(world.digests().0 != hash_seeker_slice(&init));
        }
    }

    #[test]
    fn test_probe_counts_equality_at_the_radius_as_a_hit() {
        let op = KernelOp8::new;
        let mut uniforms = SimUniforms::default();
        for (u, v) in [(U_TX, 0.0f32), (U_TY, 0.0), (U_TZ, 0.0), (U_EPS, 0.25)] {
            uniforms.vals[u as usize] = v;
        }
        // Each lane as (x, y, z), its distance and its hit at radius 5
        let above = f32::from_bits(5.0f32.to_bits() + 1);
        let below = f32::from_bits(5.0f32.to_bits() - 1);
        let lanes = [
            ([3.0f32, 4.0, 0.0], 25.25f32.sqrt(), 1.0f32), // at the radius; sqrt(d2 + eps) is above 5
            ([0.0, 0.0, -5.0], 25.25f32.sqrt(), 1.0),
            ([0.0, below, 0.0], (below * below + 0.25).sqrt(), 1.0),
            ([0.0, above, 0.0], (above * above + 0.25).sqrt(), 0.0),
            ([0.0, 0.0, 0.0], 0.5, 1.0),
        ];
        let run_at = |points: &[[f32; 3]], radius: f32, from_uniform: bool, dst: u8| -> Vec<f32> {
            let mut uniforms = uniforms;
            uniforms.vals[U_ALERT_RADIUS as usize] = if from_uniform { radius } else { 1_000.0 };
            let imm = if from_uniform { 0 } else { radius.to_bits() };
            let tail = [op(OP_VSPATIAL_PROBE_DIST, 8, 0, 0, 0), op(OP_AUX_PAYLOAD, 0, 0, 0, imm), op(OP_VSTORE_F32, dst, 0, 10, 0)];
            let k = l4_kernel(&tail, 1).unwrap();
            let mut init = generate_l4_entities(CHUNK_LANES);
            for (e, p) in init.iter_mut().zip(points) {
                (e.pos_x, e.pos_y, e.pos_z) = (p[0], p[1], p[2]);
            }
            let mut slot = ChunkSlot::default();
            slot.soa.load_aos(&init);
            execute_l4_chunk_vm(&mut slot, &k, &uniforms, &mut VmRegisterFile::default(), 128);
            run_l4_scalar_vm_baseline(&mut init, &k, &uniforms, &mut Vec::new());
            let scalar: Vec<f32> = init.iter().map(|e| e.threat_acc).collect();
            assert_eq!(slot.soa.threat_acc[..], scalar[..], "radius {radius}");
            scalar[..points.len()].to_vec()
        };
        let run = |radius: f32, from_uniform: bool, dst: u8| run_at(&lanes.map(|l| l.0), radius, from_uniform, dst);
        for from_uniform in [false, true] {
            assert_eq!(run(5.0, from_uniform, 8), lanes.map(|l| l.1));
            assert_eq!(run(5.0, from_uniform, 9), lanes.map(|l| l.2));
            assert_eq!(run(-5.0, from_uniform, 9), [0.0; 5], "a negative radius never hits");
        }
        assert_eq!(run(0.0, true, 9), [0.0, 0.0, 0.0, 0.0, 1.0], "radius 0 hits only the point itself");

        // The order of the sum decides this hit: (x2 + y2) + z2 is one rounding step above radius * radius
        let (p, radius) = ([63.38807f32, 77.411835, 48.92275], 111.37358f32);
        let [x2, y2, z2] = p.map(|v| v * v);
        assert!((x2 + y2) + z2 > radius * radius && x2 + (y2 + z2) <= radius * radius);
        // Exactly at the radius with exact inputs, but the sum rounds up: a miss
        let (q, at) = ([920.3125f32, 468.75, 0.0], 1032.8125f32);
        let wide = q.map(f64::from);
        assert_eq!(wide[0] * wide[0] + wide[1] * wide[1], f64::from(at) * f64::from(at));
        for from_uniform in [false, true] {
            // The second point is the first with x and z exchanged, which exchanges the two orders
            assert_eq!(run_at(&[p, [p[2], p[1], p[0]]], radius, from_uniform, 9), [0.0, 1.0]);
            assert_eq!(run_at(&[q], at, from_uniform, 9), [0.0]);
        }
    }

    #[test]
    fn test_vskip_jumps_only_when_the_whole_chunk_is_off() {
        let op = KernelOp8::new;
        let k = l4_kernel(
            &[
                op(OP_VSKIP_IF_MASK_ZERO, 0, 1, 0, 10),
                op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
                op(OP_VSTORE_F32, 0, 0, 10, 0),
                op(OP_VFUEL_BLOCK, 0, 0, 0, 0),
                op(OP_VREDUCE_COUNT_MASK, 0, 1, 0, 0),
            ],
            3,
        )
        .unwrap();
        let run = |pos_x: [f32; CHUNK_LANES]| {
            let mut slot = ChunkSlot::default();
            slot.soa.pos_x = pos_x;
            execute_l4_chunk_vm(&mut slot, &k, &SimUniforms::default(), &mut VmRegisterFile::default(), 128);
            (slot.soa.threat_acc, slot.red.fuel_used, slot.dispatches)
        };
        let off = [-1.0f32; CHUNK_LANES];
        let mut one = off;
        one[63] = 2.0;
        let (skipped, ran) = (run(off), run(one));
        assert_eq!((skipped.0, ran.0), ([0.0; CHUNK_LANES], one));
        assert!(ran.1 == k.header.chunk_fuel_cap && skipped.1 == ran.1 - op_fuel_weight(OP_VSTORE_F32));
        assert_eq!(ran.2, skipped.2 + 2);
    }

    fn l5_kernel(tail: &[KernelOp8]) -> Result<VerifiedKernel, VerifyError> {
        let op = KernelOp8::new;
        let mut body = vec![op(OP_VLOAD_F32, 0, 0, 0, 0), op(OP_VLOAD_F32, 6, 0, 6, 0), op(OP_VLOAD_U32, 4, 0, 7, 0), op(OP_VCMP_GT_IMM, 1, 0, 0, 0)];
        body.extend_from_slice(tail);
        let (h, ops) = control_kernel(&body, SKRN_FLAG_IS_STAGE_L5);
        verify_kernel(&h, &ops, false, 0, false)
    }

    fn l5_vm_and_scalar(k: &VerifiedKernel, init: &[StageParticle32]) -> (u64, u64, usize) {
        let uniforms = SimUniforms::for_job(9);
        let mut world = L5StageWorld::new(init);
        let mut rf = VmRegisterFile::default();
        rf.vregs = [[0x7FA0_0001; CHUNK_LANES]; NUM_FREGS]; // leftovers must not show
        rf.m_bits = [u64::MAX; NUM_MREGS];
        for slot in &world.slots {
            let mut g = slot.lock().unwrap();
            execute_l5_chunk_vm(&mut g, k, &uniforms, &mut rf, 64);
            world.frame.drain(&g.slab);
        }
        let (mut scalar, mut cmds) = (init.to_vec(), Vec::new());
        run_l5_scalar_stage_baseline(&mut scalar, k, &uniforms, &mut cmds);
        stage_emission_order(&mut cmds);
        (world.digest(), stage_digest(&scalar, &cmds, world.frame.st8_clamped, 0), world.frame.count)
    }

    #[test]
    fn test_every_l5_opcode_runs_and_the_others_are_rejected() {
        let op = KernelOp8::new;
        for code in 0..=255u8 {
            let tail = match code {
                OP_VADD_F32 => vec![op(code, 8, 0, 6, 0)],
                OP_VADD_U | OP_VMUL_U => vec![op(code, 8, 0, U_TX, 0)],
                OP_VSIN_F32 | OP_VCOS_F32 => vec![op(code, 8, 6, 0, 0)],
                OP_VPHILOX_UNIT_F32 => vec![op(code, 8, 4, 0, 3)],
                OP_VCMP_GT_IMM => vec![op(code, 2, 6, 0, 3.0f32.to_bits()), op(OP_VADD_F32, 8, 0, 6, 0)],
                OP_VEMIT_STAGE_CMD => vec![op(OP_VADD_F32, 8, 0, 6, 0), op(code, 1, 6, 8, STG_DECAL_SPAWN as u32), op(OP_AUX_PAYLOAD, 0, 6, 8, 4)],
                OP_HALT | OP_VFUEL_BLOCK | OP_VLOAD_F32 | OP_VLOAD_U32 | OP_VSTORE_F32 => vec![op(OP_VADD_F32, 8, 0, 6, 0)],
                other => {
                    let want = match other {
                        OP_AUX_PAYLOAD => VerifyError::OrphanAuxPayload,
                        OP_VEMIT_SIM_CMD => VerifyError::L5EmitsL4Command,
                        OP_VSPATIAL_PROBE_DIST => VerifyError::SpatialProbeBannedInL5,
                        _ => VerifyError::InvalidOpcode(other),
                    };
                    assert_eq!(l5_kernel(&[op(other, 1, 0, 6, 1), op(OP_AUX_PAYLOAD, 0, 0, 0, 4)]).unwrap_err(), want, "opcode 0x{other:02x}");
                    assert!(other == OP_AUX_PAYLOAD || L5_OPS & op_bit(other) == 0);
                    continue;
                }
            };
            assert!(L5_OPS & op_bit(code) != 0);
            let k = l5_kernel(&[&tail[..], &[op(OP_VSTORE_F32, 8, 0, 1, 0)]].concat()).unwrap_or_else(|e| panic!("opcode 0x{code:02x}: {e:?}"));
            let init = generate_l5_particles(CHUNK_LANES + 19);
            let (vm, scalar, count) = l5_vm_and_scalar(&k, &init);
            assert_eq!(vm, scalar, "opcode 0x{code:02x}");
            assert!(count > 0 || code != OP_VEMIT_STAGE_CMD);
        }
    }

    #[test]
    fn test_an_opcode_without_an_executor_arm_commits_nothing() {
        // Not reachable through the verifier: built by hand to test the second guard
        let op = KernelOp8::new;
        let mut good = l4_kernel(&[op(OP_VSTORE_F32, 3, 0, 0, 0), op(OP_VREDUCE_SUM_I64, 0, 3, 0, 1.0f32.to_bits()), op(OP_VEMIT_SIM_CMD, 1, 0, 1, 1), op(OP_AUX_PAYLOAD, 0, 1, 2, 4)], 1).unwrap();
        let init = generate_l4_entities(CHUNK_LANES);
        let mut world = L4SimWorld::new(&init);
        let mut rf = VmRegisterFile::default();
        let mut run = |k: &VerifiedKernel| {
            world.reset_to_initial();
            execute_l4_chunk_vm(&mut world.slots[0].lock().unwrap(), k, &SimUniforms::default(), &mut rf, 128);
            world.finalize_tick(100);
            (world.merged_cmd_count, world.reductions.quarantined_until_tick, world.reductions.sum_threat_q, world.digests().0 == hash_seeker_slice(&init))
        };
        let ran = run(&good);
        assert!(ran.0 > 0 && ran.1 == 0 && ran.2 > 0 && !ran.3);
        *good.ops.last_mut().unwrap() = op(0x37, 0, 0, 0, 0); // after the store, the sum and the emit
        assert_eq!(run(&VerifiedKernel::new(good.header, &good.ops)), (0, 160, 0, true));

        let stage = compile_l5_stage_flock_kernel();
        let mut ops = stage.ops.clone();
        *ops.last_mut().unwrap() = op(OP_VDIV_F32, 0, 0, 0, 0); // an opcode that only L4 runs
        let mut slot = StageChunkSlot::default();
        slot.soa.phase = [1.5; CHUNK_LANES];
        execute_l5_chunk_vm(&mut slot, &VerifiedKernel::new(stage.header, &ops), &SimUniforms::default(), &mut rf, 64);
        assert!(slot.slab.count == 0 && slot.slab.overflowed && slot.soa.phase == [1.5; CHUNK_LANES]);
        execute_l5_chunk_vm(&mut slot, &stage, &SimUniforms::default(), &mut rf, 64);
        assert!(slot.slab.count > 0 && !slot.slab.overflowed && slot.soa.phase != [1.5; CHUNK_LANES]);
    }

    #[test]
    fn test_world_table_kernel_reads_widened_columns_of_occupied_rows() {
        let (h, ops) = citizens_kernel(&[], 0);
        for (is_ugc, is_mc) in [(false, false), (false, true), (true, false), (true, true)] {
            assert!(verify_kernel(&h, &ops, is_ugc, SMOD_CAP_HAS_SIM_KERNEL, is_mc).is_ok());
        }
        let slot = run_citizens(&verify_kernel(&h, &ops, false, 0, false).unwrap());
        let rows = slot.soa.occupied.count_ones() as usize;
        assert_eq!((rows, slot.slab.count, slot.slab.overflowed), (12, 6 * rows, false));
        // Row 0 of each column, written out: u8 0 and 255, i16 -32,768, i32::MIN, u16 65,535, u32::MAX
        let first: Vec<u32> = (0..6).map(|col| slot.slab.cmds[col * rows].target_id).collect();
        assert_eq!(first, [0, 255, 0xFFFF_8000, 0x8000_0000, 0xFFFF, 0xFFFF_FFFF]);
        let targets: Vec<u32> = slot.slab.cmds[..slot.slab.count].iter().map(|c| c.target_id).collect();
        assert_eq!(targets, citizens_targets(&slot.soa));
        // An empty row emits nothing: lane 6 is off, lane 7 is on
        let lanes: Vec<u16> = slot.slab.cmds[..rows].iter().map(|c| c.lane_seq >> 10).collect();
        assert_eq!(lanes, [0, 1, 2, 3, 4, 5, 7, 8, 10, 11, 13, 14]);
    }

    #[test]
    fn test_verifier_refuses_writes_and_foreign_lanes_of_a_world_table() {
        let op = KernelOp8::new;
        let verify = |(h, ops): (SkernelHeader64, Vec<KernelOp8>)| verify_kernel(&h, &ops, false, 0, false).err();
        for col in 0..=255u8 {
            let want = Some(VerifyError::ColOutOfBounds);
            assert_eq!(verify(citizens_kernel(&[op(OP_VSTORE_F32, 0, 0, col, 0)], 0)), Some(VerifyError::ReadOnlyTable), "store {col}");
            assert_eq!(verify(citizens_kernel(&[op(OP_VLOAD_U32, 1, 0, col, 0)], 0)), want.filter(|_| col > 5), "u32 load {col}");
            assert_eq!(verify(citizens_kernel(&[op(OP_VLOAD_F32, 1, 0, col, 0)], 0)), want, "f32 load {col}");
            // The seeker and particle schemas keep their lanes
            let on = |code: u8, flags: u16| verify(control_kernel(&[op(code, 1, 0, col, 0)], flags));
            assert_eq!(on(OP_VLOAD_F32, 0), want.filter(|_| col > 10));
            assert_eq!(on(OP_VLOAD_U32, 0), want.filter(|_| col != 11));
            assert_eq!(on(OP_VLOAD_F32, SKRN_FLAG_IS_STAGE_L5), want.filter(|_| col > 6));
            assert_eq!(on(OP_VLOAD_U32, SKRN_FLAG_IS_STAGE_L5), want.filter(|_| col != 7));
        }
        let (h, ops) = control_kernel(&[op(OP_VLOAD_U32, 1, 0, 5, 0)], SKRN_FLAG_IS_STAGE_L5);
        assert_eq!(verify((SkernelHeader64 { schema_bundle_hash: SCHEMA_WORLD_CITIZENS_HOT, ..h }, ops)), Some(VerifyError::UnknownSchema));
        // No flipped bit of the hash passes; bit 1 gives the seeker schema, which has other lanes
        for bit in 0..64 {
            let (h, ops) = citizens_kernel(&[], 0);
            let h = SkernelHeader64 { schema_bundle_hash: h.schema_bundle_hash ^ 1 << bit, ..h };
            assert!(verify((h, ops)).is_some(), "bit {bit}");
        }
    }

    #[test]
    fn test_ugc_kernel_needs_the_smod_capability_bit() {
        let (h, ops) = control_kernel(&[KernelOp8::new(OP_VSPLAT_IMM, 0, 0, 0, 0)], 0);
        let ugc = |caps: u64| verify_kernel(&h, &ops, true, caps, false).err();
        for caps in 0..8u64 {
            assert_eq!(ugc(caps), (caps & 4 == 0).then_some(VerifyError::UgcMissingKernelCapability), "caps {caps}");
        }
        assert_eq!(ugc(1 << 61), Some(VerifyError::UgcMissingKernelCapability)); // the bit of `UgcHeader256`
        for bit in 3..64 {
            assert_eq!(ugc(4 | 1 << bit), Some(VerifyError::UnknownSmodCapability), "bit {bit}");
        }
        assert!(verify_kernel(&h, &ops, false, 0, false).is_ok()); // first-party content has no package word
    }

    #[test]
    fn test_a_kernel_of_another_schema_commits_nothing() {
        let (h, ops) = citizens_kernel(&[], 0);
        let world = verify_kernel(&h, &ops, false, 0, false).unwrap();
        let seeker = compile_l4_seeker_kernel(128, 64, false);
        let (mut rf, u) = (VmRegisterFile::default(), SimUniforms::default());

        let mut slot = ChunkSlot::default();
        slot.soa.load_aos(&generate_l4_entities(CHUNK_LANES));
        let before = slot.soa.pos_x;
        execute_l4_chunk_vm(&mut slot, &world, &u, &mut rf, 128);
        assert!(slot.slab.count == 0 && slot.slab.overflowed && slot.dispatches == 0);
        // Without a load, only the schema check of the executor can stop the kernel
        let (h, ops) = control_kernel(&[KernelOp8::new(OP_VSPLAT_IMM, 0, 0, 0, 0)], 0);
        let h = SkernelHeader64 { schema_bundle_hash: SCHEMA_WORLD_CITIZENS_HOT, ..h };
        let no_load = verify_kernel(&h, &ops, false, 0, false).unwrap();
        execute_l4_chunk_vm(&mut slot, &no_load, &u, &mut rf, 128);
        assert!(slot.slab.overflowed && slot.dispatches == 0);
        execute_l4_chunk_vm(&mut slot, &seeker, &u, &mut rf, 128);
        assert!(!slot.slab.overflowed && slot.dispatches > 0 && slot.soa.pos_x != before);

        let citizens = run_citizens(&seeker);
        assert!(citizens.slab.count == 0 && citizens.slab.overflowed && citizens.dispatches == 0);

        // An L4 kernel whose opcodes the Stage executor knows
        let (h, ops) = control_kernel(&[KernelOp8::new(OP_VLOAD_F32, 0, 0, 0, 0), KernelOp8::new(OP_VSTORE_F32, 0, 0, 6, 0)], 0);
        let l4 = verify_kernel(&h, &ops, false, 0, false).unwrap();
        let mut stage = StageChunkSlot::default();
        stage.soa.phase = [1.5; CHUNK_LANES];
        execute_l5_chunk_vm(&mut stage, &l4, &u, &mut rf, 64);
        assert!(stage.slab.overflowed && stage.soa.phase == [1.5; CHUNK_LANES]);
    }

    #[test]
    fn test_l5_tail_lanes_are_neither_stored_nor_emitted() {
        let k = compile_l5_stage_flock_kernel();
        for lanes in [1usize, 19, 63, 64] {
            let init = generate_l5_particles(CHUNK_LANES + lanes);
            let (vm, scalar, _) = l5_vm_and_scalar(&k, &init);
            assert_eq!(vm, scalar, "{lanes} lanes");

            let mut slot = StageChunkSlot { active_lanes: lanes as u8, ..StageChunkSlot::default() };
            slot.soa.phase = [1.5; CHUNK_LANES]; // sin > 0.5, so every active lane emits
            slot.soa.particle_id = std::array::from_fn(|i| 1 + i as u32);
            execute_l5_chunk_vm(&mut slot, &k, &SimUniforms::for_job(JOB_FLOCK), &mut VmRegisterFile::default(), 64);
            assert!(slot.slab.cmds[..slot.slab.count].iter().all(|c| (1..=lanes as u32).contains(&c.target_id)));
            assert_eq!(slot.slab.cmds[..slot.slab.count].iter().filter(|c| c.op == STG_MESH_INSTANCE).count(), lanes);
            assert!((0..CHUNK_LANES).all(|i| (slot.soa.phase[i] == 1.5) == (i >= lanes)));
        }
    }

    #[test]
    fn test_l5_overflow_is_counted_and_keeps_the_emission_prefix() {
        let op = KernelOp8::new;
        let emit = |stg_op: u16| [op(OP_VEMIT_STAGE_CMD, 0, 0, 0, stg_op as u32), op(OP_AUX_PAYLOAD, 0, 0, 0, 4)];
        let k = l5_kernel(&[emit(STG_DECAL_SPAWN), emit(STG_MESH_INSTANCE)].concat()).unwrap();
        let mut frame = StageFrame::new(2);
        for (chunk_idx, active_lanes) in [(0u16, 64u8), (1, 20)] {
            let mut slot = StageChunkSlot { chunk_idx, active_lanes, ..StageChunkSlot::default() };
            execute_l5_chunk_vm(&mut slot, &k, &SimUniforms::default(), &mut VmRegisterFile::default(), k.cmd_cap(SessionProfile::DesktopAaa));
            frame.drain(&slot.slab);
        }
        // Chunk 0 emits 128 of 64, chunk 1 emits 40
        assert_eq!((frame.count, frame.dropped, frame.overflowed_chunks), (104, 64, 1));
        assert!(frame.cmds[..64].iter().all(|c| c.op == STG_DECAL_SPAWN));
        assert_eq!(frame.cmds[63].sort_key, 63);
        // The cap comes from the header field of the session profile
        let mut h = k.header;
        h.max_cmds_per_chunk_mc = 16;
        let k = verify_kernel(&h, &k.ops, false, 0, false).unwrap();
        let mut slot = StageChunkSlot::default();
        execute_l5_chunk_vm(&mut slot, &k, &SimUniforms::default(), &mut VmRegisterFile::default(), k.cmd_cap(SessionProfile::MobileCompact));
        assert_eq!((slot.slab.count, slot.slab.dropped), (16, 112));
    }

    #[test]
    fn test_l5_fuel_stop_is_reported() {
        let mut k = compile_l5_stage_flock_kernel();
        k.header.chunk_fuel_cap -= 1; // the verifier rejects this header; the executor is the second guard
        assert_eq!(verify_kernel(&k.header, &k.ops, false, 0, false).unwrap_err(), VerifyError::RwFuelCapMismatch);
        let mut slot = StageChunkSlot::default();
        execute_l5_chunk_vm(&mut slot, &k, &SimUniforms::default(), &mut VmRegisterFile::default(), 64);
        assert!(slot.slab.overflowed && slot.slab.count == 0);
    }

    #[test]
    fn test_l5_payload_nan_and_negative_zero_are_canonical() {
        let op = KernelOp8::new;
        let k = l5_kernel(&[op(OP_VLOAD_F32, 1, 0, 1, 0), op(OP_VEMIT_STAGE_CMD, 0, 0, 1, STG_DECAL_SPAWN as u32), op(OP_AUX_PAYLOAD, 0, 1, 1, 4)]).unwrap();
        let p = StageParticle32 { pos_x: f32::from_bits(0xFFA0_1234), pos_y: -0.0, ..StageParticle32::default() };
        let mut world = L5StageWorld::new(&[p]);
        let slot = world.slots[0].get_mut().unwrap();
        execute_l5_chunk_vm(slot, &k, &SimUniforms::default(), &mut VmRegisterFile::default(), 64);
        let mut scalar = Vec::new();
        run_l5_scalar_stage_baseline(&mut [p], &k, &SimUniforms::default(), &mut scalar);
        for c in [slot.slab.cmds[0], scalar[0]] {
            assert_eq!((c.aux0, c.aux1, c.px.to_bits(), c.py.to_bits()), (QNAN_F32_BITS, 0, QNAN_F32_BITS, 0));
        }
    }

    #[test]
    fn test_equal_target_and_seq_keep_chunk_order_near_and_far() {
        for far in [900u32, 900_000] {
            // Target 5 gets 1.0 from chunk 0 and 2.0 from chunk 1; another target sets the span
            let slots: Vec<Mutex<ChunkSlot>> = [(0u16, 1.0f32, 40u16), (1, 2.0, 3)]
                .into_iter()
                .map(|(chunk, val0, lane)| {
                    let mut slot = ChunkSlot { chunk_idx: chunk, ..ChunkSlot::default() };
                    slot.slab.clear(8);
                    for target_id in [far, 5] {
                        slot.slab.push_clamped(SimCmd32 { target_id, src_chunk: chunk, lane_seq: lane << 10, val0, ..SimCmd32::default() });
                    }
                    Mutex::new(slot)
                })
                .collect();
            let mut out = [SimCmd32::default(); 4];
            finalize_slots_into(&slots, 2, &mut [SortKey64::default(); 4], &mut [SortKey64::default(); 4], &mut out, 1);
            assert_eq!(out.map(|c| (c.target_id, c.val0)), [(5, 1.0), (5, 2.0), (far, 1.0), (far, 2.0)]);
        }
    }

    #[test]
    fn test_predicting_across_a_confirmed_only_read_desyncs() {
        let k = compile_l4_seeker_kernel(128, 64, false);
        let init = generate_l4_entities(L4_NUM_ENTITIES);
        let run = |depth, fence| run_coop_peer(&k, &init, 2 * PEER_READ_PERIOD, depth, SessionProfile::DesktopAaa, fence);
        let confirmed = run(0, true);
        for depth in [1, 3, 8] {
            assert_eq!(run(depth, true).digest, confirmed.digest, "depth {depth}");
        }
        // The control of the read tick is predicted right, so nothing else would roll the tick back
        assert_eq!(peer_control(PEER_READ_PERIOD), peer_control(PEER_READ_PERIOD - 1));
        assert!(run(8, false).digest != confirmed.digest);
    }

    #[test]
    fn test_kernel_jobs_have_their_own_philox_keys() {
        let key = |job| SimUniforms::for_job(job).philox_key();
        let seed = SimUniforms::default().world_seed;
        let keys = [key(0), key(1), key(2), key(u32::MAX), [seed as u32, (seed >> 32) as u32]];
        for (i, a) in keys.iter().enumerate() {
            assert!(keys[..i].iter().all(|b| a != b));
        }
        assert!((0..4096).all(|job| kernel_job_stream(job) != 0));
        // The opcode uses this key: index 1, job 1, entity 7, imm32 = stream 1
        let mut rf = VmRegisterFile::default();
        rf.vregs[0] = [7; CHUNK_LANES];
        kern_vphilox_u32(&mut rf, 1, 0, 1, &SimUniforms::for_job(1));
        assert_eq!(rf.vregs[1], [0x8210_F659; CHUNK_LANES]);
    }

    #[test]
    fn test_rounding_equals_std_on_the_k5_sweep() {
        for x in edge_and_random_patterns() {
            for (ours, std) in [
                (det_floor_f32(x), x.floor()),
                (det_ceil_f32(x), x.ceil()),
                (det_trunc_f32(x), x.trunc()),
                (det_round_ties_even_f32(x), x.round_ties_even()),
            ] {
                assert_eq!(ours.to_bits(), canon_f32_bits(std), "{x:e}");
            }
            assert_eq!(det_cvt_f32_i32_sat(x), x as i32);
        }
    }
}
