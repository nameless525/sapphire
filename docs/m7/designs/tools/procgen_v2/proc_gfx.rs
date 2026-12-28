// ProcGenCore v2 — Procedural Graphics Kernels (P1–P6)
// Exclusive submodule for designs/tools/procgen_core_v2.rs (100% safe std-only Rust).
// ZERO unsafe, ZERO FMA, ZERO libm transcendentals, ZERO steady-state heap allocations inside timed v2 loops.

use crate::{
    blake3_256, blake3_domain_256, det_isqrt_u64, f16_bits_to_f32, f32_to_f16_bits, fade_deriv_q16,
    fade_q16, fnv1a64, measure_pair_us, oct16_decode_q16, oct16_encode_q16, philox4x32_10,
    reduction_pct, CoreVertexMl16, Fnv1a64, KernelResult, SplitMix64, MASTER_SEED, Q16_INV_SQRT2,
    Q16_ONE,
};
use std::cell::Cell;
use std::mem::{align_of, offset_of, size_of};
use wgsl_rules::{is_banned_wgsl_name, is_wgsl_line_break, is_wgsl_texture_type, is_wgsl_type_name, WgslLexer, WgslMemory, WgslNesting, WgslTokens};

#[path = "../wgsl_rules.rs"]
mod wgsl_rules;

// ============================================================================
// Frozen #[repr(C)] POD ABI Structs
// ============================================================================

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DynMeshletDesc32 {
    pub vtx_offset: u32,
    pub idx_offset: u32,
    pub vtx_count: u16,
    pub tri_count: u16,
    pub aabb_min_q16: [u16; 3],
    pub aabb_max_q16: [u16; 3],
    /// Normal cone in 1/127 steps: axis `xyz`, then the sine of the half angle, rounded up; 127 = never
    /// cull. With `d` from the camera to the centre of a bounding sphere of radius `r`, the meshlet
    /// faces away when `cutoff < 1 && |d| > r && dot(d, axis) > cutoff * |d| + r * (1 + cutoff)`, the
    /// test of `R2 cluster_cull_v2`. The sine belongs to this axis: a coarser axis needs its own.
    pub cone_i8x4: [i8; 4],
    pub flags_epoch: u32,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DynBvhNode32 {
    pub aabb_min_q16: [i32; 3],
    pub left_or_leaf: u32,
    pub aabb_max_q16: [i32; 3],
    pub right_or_count: u32,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
/// Host staging record of `P1`. The wire row of the same name in `luau_api_idl.toml` has other fields.
pub struct DynMeshUploadCmd32 {
    pub mesh_handle: u64,
    pub staging_off: u32,
    pub dst_pool_off: u32,
    pub byte_len: u32,
    pub meshlet_id: u32,
    pub vtx_count: u32,
    pub flags_epoch: u32,
}

/// One copy from the staging buffer to a texture, as the kernel hands it to the renderer. The wire row
/// of the same purpose is `DynTexUploadCmd32`.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StagedTexCopy32 {
    pub tex_handle: u64,
    pub staging_off: u32,
    pub bytes_per_row: u32,
    pub dst_x: u16,
    pub dst_y: u16,
    pub width: u16,
    pub height: u16,
    pub mip_level: u8,
    pub format_id: u8,
    pub reserved_zero: u16,
    pub epoch: u32,
}

/// `DynTexUploadCmd32` of `luau_api_idl.toml`, field for field. A guest names a source range and a
/// rectangle; the kernel turns it into `StagedTexCopy32`.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DynTexUploadCmd32 {
    pub tex_h64: u64,
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub src_byte_offset: u32,
    pub src_row_stride: u32,
    pub format_u16: u16,
    pub flags: u16,
    pub mip_level: u32,
}

/// A live dynamic texture, as an upload check needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DynTexDesc {
    pub handle: u64,
    pub width: u16,
    pub height: u16,
    pub mip_count: u8,
    pub format_id: u8,
}

/// Bytes of a texel in `format_u16` of `DynTexUploadCmd32`: r8, rgba8, rgba16f.
pub const fn dyn_tex_texel_bytes(format_id: u16) -> Option<u64> {
    match format_id {
        0 => Some(1),
        1 => Some(4),
        2 => Some(8),
        _ => None,
    }
}

impl StagedTexCopy32 {
    /// Takes a wire row over with the checks of D35: the texture is live, the format is its own, the mip exists,
    /// the rectangle has texels and lies inside the mip, and every row lies inside the `staging_len` source bytes.
    /// A stride of 0 means packed rows. `So6Denied`, `InvalidHandle` and `InvalidRequest` stand for `so6_denied`,
    /// `stale_handle` and `invalid_arg`.
    ///
    /// This model copies from the caller's bytes as they are. So it also wants the source offset and the row
    /// pitch in steps of 256 B, and it refuses the two hint flags `regen_mips` and `coalesce_16x16`: a copy
    /// record has no place for them. The host stages the rows again and takes both.
    pub fn from_wire(
        row: &DynTexUploadCmd32,
        tex: &DynTexDesc,
        staging_len: usize,
        epoch: u32,
    ) -> Result<Self, ProcGfxError> {
        if row.flags & 0x8000 != 0 {
            return Err(ProcGfxError::So6Denied);
        }
        if row.tex_h64 != tex.handle {
            return Err(ProcGfxError::InvalidHandle);
        }
        let (Some(texel), Ok(mip_level)) = (dyn_tex_texel_bytes(row.format_u16), u8::try_from(row.mip_level)) else {
            return Err(ProcGfxError::InvalidRequest);
        };
        let level = |size: u16| u32::from(size).checked_shr(row.mip_level).unwrap_or(0).max(1);
        let row_bytes = u64::from(row.w) * texel;
        let stride = if row.src_row_stride == 0 { row_bytes } else { u64::from(row.src_row_stride) };
        let source_end = u64::from(row.src_byte_offset) + u64::from(row.h.saturating_sub(1)) * stride + row_bytes;
        let ok = row.flags == 0
            && row.format_u16 == u16::from(tex.format_id)
            && mip_level < tex.mip_count
            && row.w > 0
            && row.h > 0
            && u32::from(row.x) + u32::from(row.w) <= level(tex.width)
            && u32::from(row.y) + u32::from(row.h) <= level(tex.height)
            && stride >= row_bytes
            && source_end <= staging_len as u64;
        if !ok {
            return Err(ProcGfxError::InvalidRequest);
        }
        if (u64::from(row.src_byte_offset) | stride) & 255 != 0 {
            return Err(ProcGfxError::UnalignedStaging);
        }
        Ok(Self {
            tex_handle: row.tex_h64,
            staging_off: row.src_byte_offset,
            bytes_per_row: stride as u32, // `row_bytes` is at most 65,535 x 8
            dst_x: row.x,
            dst_y: row.y,
            width: row.w,
            height: row.h,
            mip_level,
            format_id: tex.format_id,
            reserved_zero: 0,
            epoch,
        })
    }
}

/// `NoiseTileReq32` of `luau_api_idl.toml`, field for field.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoiseTileReq32 {
    pub seed: u32,
    pub origin_x_q16: i32,
    pub origin_y_q16: i32,
    pub step_q16: i32,
    pub tile_w: u16,
    pub tile_h: u16,
    pub noise_kind: u8,
    pub octaves: u8,
    pub gain_q15: u16,
    pub lacunarity_q16: u32,
    pub out_offset_bytes: u32,
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoiseSample8 {
    pub fbm_q15: i16,
    pub worley_f1_q12: u16,
    pub curl_xyz_snorm8: [i8; 3],
    pub worley_cell_id: u8,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TexOp16 {
    pub opcode: u8,
    pub dst_reg: u8,
    pub src_a: u8,
    pub src_b: u8,
    pub imm0_q16: i32,
    pub imm1_q16: i32,
    pub flags_aux: u32,
}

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

/// `CustomDispatchCmd32` of `luau_api_idl.toml`, field for field. The census turns it into
/// `StagedDispatch32`, or into `FallbackJobEntry16` for a compute kernel on MH and ML.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CustomDispatchCmd32 {
    pub target_h64: u64,
    pub groups_x_or_mesh_slot: u32,
    pub groups_y: u32,
    pub groups_z: u32,
    pub bind_crc32: u32, // 0 in a record of a script
    pub pass_kind: u16,  // 0 = compute kernel, 1 = surface pass, 2 = post pass
    pub flags: u16,      // 1 = tier checked, 2 = fallback allowed. 0x4000 (readback), 0x8000 (raw WGSL) and the rest are refused
    pub param_bytes: u32,
}

/// One dispatch or draw as the kernel hands it to the renderer.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StagedDispatch32 {
    pub handle_h64: u64,
    pub slot_id: u16,
    pub flags: u16,
    pub gx: u32,
    pub gy: u32,
    pub gz: u32,
    pub bind_buf_off: u32,
    pub param_buf_off: u32,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FallbackJobEntry16 {
    pub job_kernel_id: u32,
    pub group_count: u32,
    pub param_off: u32,
    pub fuel_cost: u32,
}

// Compile-time ABI layout proofs for the POD structs.
const _: () = {
    assert!(size_of::<CoreVertexMl16>() == 16);
    assert!(align_of::<CoreVertexMl16>() == 4);
    assert!(offset_of!(CoreVertexMl16, pos_u16) == 0);
    assert!(offset_of!(CoreVertexMl16, oct_nrm) == 6);
    assert!(offset_of!(CoreVertexMl16, uv_u16) == 8);
    assert!(offset_of!(CoreVertexMl16, rgba8) == 12);

    assert!(size_of::<DynMeshletDesc32>() == 32);
    assert!(align_of::<DynMeshletDesc32>() == 16);
    assert!(offset_of!(DynMeshletDesc32, vtx_offset) == 0);
    assert!(offset_of!(DynMeshletDesc32, idx_offset) == 4);
    assert!(offset_of!(DynMeshletDesc32, vtx_count) == 8);
    assert!(offset_of!(DynMeshletDesc32, tri_count) == 10);
    assert!(offset_of!(DynMeshletDesc32, aabb_min_q16) == 12);
    assert!(offset_of!(DynMeshletDesc32, aabb_max_q16) == 18);
    assert!(offset_of!(DynMeshletDesc32, cone_i8x4) == 24);
    assert!(offset_of!(DynMeshletDesc32, flags_epoch) == 28);

    assert!(size_of::<DynBvhNode32>() == 32);
    assert!(align_of::<DynBvhNode32>() == 16);
    assert!(offset_of!(DynBvhNode32, aabb_min_q16) == 0);
    assert!(offset_of!(DynBvhNode32, left_or_leaf) == 12);
    assert!(offset_of!(DynBvhNode32, aabb_max_q16) == 16);
    assert!(offset_of!(DynBvhNode32, right_or_count) == 28);

    assert!(size_of::<DynMeshUploadCmd32>() == 32);
    assert!(align_of::<DynMeshUploadCmd32>() == 16);
    assert!(offset_of!(DynMeshUploadCmd32, mesh_handle) == 0);
    assert!(offset_of!(DynMeshUploadCmd32, staging_off) == 8);
    assert!(offset_of!(DynMeshUploadCmd32, dst_pool_off) == 12);
    assert!(offset_of!(DynMeshUploadCmd32, byte_len) == 16);
    assert!(offset_of!(DynMeshUploadCmd32, meshlet_id) == 20);
    assert!(offset_of!(DynMeshUploadCmd32, vtx_count) == 24);
    assert!(offset_of!(DynMeshUploadCmd32, flags_epoch) == 28);

    assert!(size_of::<StagedTexCopy32>() == 32);
    assert!(align_of::<StagedTexCopy32>() == 16);
    assert!(offset_of!(StagedTexCopy32, tex_handle) == 0);
    assert!(offset_of!(StagedTexCopy32, staging_off) == 8);
    assert!(offset_of!(StagedTexCopy32, bytes_per_row) == 12);
    assert!(offset_of!(StagedTexCopy32, dst_x) == 16);
    assert!(offset_of!(StagedTexCopy32, dst_y) == 18);
    assert!(offset_of!(StagedTexCopy32, width) == 20);
    assert!(offset_of!(StagedTexCopy32, height) == 22);
    assert!(offset_of!(StagedTexCopy32, mip_level) == 24);
    assert!(offset_of!(StagedTexCopy32, format_id) == 25);
    assert!(offset_of!(StagedTexCopy32, reserved_zero) == 26);
    assert!(offset_of!(StagedTexCopy32, epoch) == 28);

    assert!(size_of::<DynTexUploadCmd32>() == 32);
    assert!(align_of::<DynTexUploadCmd32>() == 16);
    assert!(offset_of!(DynTexUploadCmd32, tex_h64) == 0);
    assert!(offset_of!(DynTexUploadCmd32, x) == 8);
    assert!(offset_of!(DynTexUploadCmd32, y) == 10);
    assert!(offset_of!(DynTexUploadCmd32, w) == 12);
    assert!(offset_of!(DynTexUploadCmd32, h) == 14);
    assert!(offset_of!(DynTexUploadCmd32, src_byte_offset) == 16);
    assert!(offset_of!(DynTexUploadCmd32, src_row_stride) == 20);
    assert!(offset_of!(DynTexUploadCmd32, format_u16) == 24);
    assert!(offset_of!(DynTexUploadCmd32, flags) == 26);
    assert!(offset_of!(DynTexUploadCmd32, mip_level) == 28);

    assert!(size_of::<NoiseTileReq32>() == 32);
    assert!(align_of::<NoiseTileReq32>() == 16);
    assert!(offset_of!(NoiseTileReq32, seed) == 0);
    assert!(offset_of!(NoiseTileReq32, origin_x_q16) == 4);
    assert!(offset_of!(NoiseTileReq32, origin_y_q16) == 8);
    assert!(offset_of!(NoiseTileReq32, step_q16) == 12);
    assert!(offset_of!(NoiseTileReq32, tile_w) == 16);
    assert!(offset_of!(NoiseTileReq32, tile_h) == 18);
    assert!(offset_of!(NoiseTileReq32, noise_kind) == 20);
    assert!(offset_of!(NoiseTileReq32, octaves) == 21);
    assert!(offset_of!(NoiseTileReq32, gain_q15) == 22);
    assert!(offset_of!(NoiseTileReq32, lacunarity_q16) == 24);
    assert!(offset_of!(NoiseTileReq32, out_offset_bytes) == 28);

    assert!(size_of::<NoiseSample8>() == 8);
    assert!(align_of::<NoiseSample8>() == 4);
    assert!(offset_of!(NoiseSample8, fbm_q15) == 0);
    assert!(offset_of!(NoiseSample8, worley_f1_q12) == 2);
    assert!(offset_of!(NoiseSample8, curl_xyz_snorm8) == 4);
    assert!(offset_of!(NoiseSample8, worley_cell_id) == 7);

    assert!(size_of::<TexOp16>() == 16);
    assert!(align_of::<TexOp16>() == 16);
    assert!(offset_of!(TexOp16, opcode) == 0);
    assert!(offset_of!(TexOp16, dst_reg) == 1);
    assert!(offset_of!(TexOp16, src_a) == 2);
    assert!(offset_of!(TexOp16, src_b) == 3);
    assert!(offset_of!(TexOp16, imm0_q16) == 4);
    assert!(offset_of!(TexOp16, imm1_q16) == 8);
    assert!(offset_of!(TexOp16, flags_aux) == 12);

    assert!(size_of::<MaterialParamBlock128>() == 128);
    assert!(align_of::<MaterialParamBlock128>() == 16);
    assert!(offset_of!(MaterialParamBlock128, base_color_factor) == 0);
    assert!(offset_of!(MaterialParamBlock128, emissive_and_alpha) == 16);
    assert!(offset_of!(MaterialParamBlock128, pbr_core) == 32);
    assert!(offset_of!(MaterialParamBlock128, specular_and_coat) == 48);
    assert!(offset_of!(MaterialParamBlock128, aniso_sss_and_cel) == 64);
    assert!(offset_of!(MaterialParamBlock128, stylized_rim_sss_color) == 80);
    assert!(offset_of!(MaterialParamBlock128, transmission_and_ext) == 96);
    assert!(offset_of!(MaterialParamBlock128, control_words) == 112);

    assert!(size_of::<CustomDispatchCmd32>() == 32);
    assert!(align_of::<CustomDispatchCmd32>() == 16);
    assert!(offset_of!(CustomDispatchCmd32, target_h64) == 0);
    assert!(offset_of!(CustomDispatchCmd32, groups_x_or_mesh_slot) == 8);
    assert!(offset_of!(CustomDispatchCmd32, groups_y) == 12);
    assert!(offset_of!(CustomDispatchCmd32, groups_z) == 16);
    assert!(offset_of!(CustomDispatchCmd32, bind_crc32) == 20);
    assert!(offset_of!(CustomDispatchCmd32, pass_kind) == 24);
    assert!(offset_of!(CustomDispatchCmd32, flags) == 26);
    assert!(offset_of!(CustomDispatchCmd32, param_bytes) == 28);

    assert!(size_of::<StagedDispatch32>() == 32);
    assert!(align_of::<StagedDispatch32>() == 16);
    assert!(offset_of!(StagedDispatch32, handle_h64) == 0);
    assert!(offset_of!(StagedDispatch32, slot_id) == 8);
    assert!(offset_of!(StagedDispatch32, flags) == 10);
    assert!(offset_of!(StagedDispatch32, gx) == 12);
    assert!(offset_of!(StagedDispatch32, gy) == 16);
    assert!(offset_of!(StagedDispatch32, gz) == 20);
    assert!(offset_of!(StagedDispatch32, bind_buf_off) == 24);
    assert!(offset_of!(StagedDispatch32, param_buf_off) == 28);

    assert!(size_of::<FallbackJobEntry16>() == 16);
    assert!(align_of::<FallbackJobEntry16>() == 16);
    assert!(offset_of!(FallbackJobEntry16, job_kernel_id) == 0);
    assert!(offset_of!(FallbackJobEntry16, group_count) == 4);
    assert!(offset_of!(FallbackJobEntry16, param_off) == 8);
    assert!(offset_of!(FallbackJobEntry16, fuel_cost) == 12);
};

pub fn check_abi_layouts() {
    assert_eq!(size_of::<CoreVertexMl16>(), 16);
    assert_eq!(align_of::<CoreVertexMl16>(), 4);
    assert_eq!(size_of::<DynMeshletDesc32>(), 32);
    assert_eq!(align_of::<DynMeshletDesc32>(), 16);
    assert_eq!(size_of::<DynBvhNode32>(), 32);
    assert_eq!(align_of::<DynBvhNode32>(), 16);
    assert_eq!(size_of::<DynMeshUploadCmd32>(), 32);
    assert_eq!(align_of::<DynMeshUploadCmd32>(), 16);
    assert_eq!(size_of::<StagedTexCopy32>(), 32);
    assert_eq!(align_of::<StagedTexCopy32>(), 16);
    assert_eq!(size_of::<NoiseTileReq32>(), 32);
    assert_eq!(align_of::<NoiseTileReq32>(), 16);
    assert_eq!(size_of::<NoiseSample8>(), 8);
    assert_eq!(align_of::<NoiseSample8>(), 4);
    assert_eq!(size_of::<TexOp16>(), 16);
    assert_eq!(align_of::<TexOp16>(), 16);
    assert_eq!(size_of::<MaterialParamBlock128>(), 128);
    assert_eq!(align_of::<MaterialParamBlock128>(), 16);
    assert_eq!(size_of::<StagedDispatch32>(), 32);
    assert_eq!(align_of::<StagedDispatch32>(), 16);
    assert_eq!(size_of::<FallbackJobEntry16>(), 16);
    assert_eq!(align_of::<FallbackJobEntry16>(), 16);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GfxTier {
    Ml,
    Mh,
    Dl,
    Dh,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcGfxError {
    PoolCapExceeded,
    UnalignedStaging,
    TexPoolCapExceeded,
    GraphCycle,
    RegisterOverflow,
    InvalidOpcode,
    NonFiniteParam,
    StandardPbrStylizedBitViolation,
    MlTextureSlotOverflow,
    WarmupSealed,
    RuntimeOverrideForbidden,
    UntrustedUgcCustomWgsl,
    WorkgroupSramExceeded,
    WorkgroupSizeExceeded,
    SsboLimitExceeded,
    TextureLimitExceeded,
    MultiExitDiscardViolation,
    UnboundedLoopForbidden,
    BannedWebGpuToken,
    MissingMobileFallback,
    SlotCensusOverflow,
    InvalidHandle,
    So6Denied,
    InvalidRequest,
    InvalidOperands,
    MissingEntryPoint,
    DuplicateShaderKey,
    WarmupNotSealed,
    CommandRingFull,
    VariableMemoryExceeded,
    StructLimitExceeded,
    NestingLimitExceeded,
}

#[inline]
fn align_up_usize(v: usize, align: usize) -> usize {
    (v + (align - 1)) & !(align - 1)
}

/// Canonical LUTAG 4 Handle64 bit packing (`slab_alloc.hpp` / `luau_api_idl.toml`):
/// `[kind:8 (63..56) | gen:24 (55..32) | slot:32 (31..0)]`.
#[inline]
pub const fn pack_lutag4_handle64(slot: u32, gen24: u32, kind: u8) -> u64 {
    ((kind as u64) << 56) | (((gen24 as u64) & 0x00FF_FFFF) << 32) | (slot as u64)
}

// ============================================================================
// P1: proc_dynamic_mesh_pull_bvh_v2 (D17 / VX1 / Stage.mesh)
// ============================================================================

const P1_PATCH_X: usize = 16;
const P1_PATCH_Y: usize = 8;
const P1_MESHLETS: usize = P1_PATCH_X * P1_PATCH_Y; // 128
const P1_QUAD_SIDE: usize = 7;
const P1_GRID_W: usize = P1_PATCH_X * P1_QUAD_SIDE + 1; // 113
const P1_GRID_H: usize = P1_PATCH_Y * P1_QUAD_SIDE + 1; // 57
const P1_VERTS: usize = P1_GRID_W * P1_GRID_H; // 6,441
const P1_TRIS_PER_MESHLET: usize = P1_QUAD_SIDE * P1_QUAD_SIDE * 2; // 98
const P1_TRIS: usize = P1_MESHLETS * P1_TRIS_PER_MESHLET; // 12,544
const P1_INDICES: usize = P1_TRIS * 3; // 37,632
const P1_SIDE_VERTS: usize = P1_QUAD_SIDE + 1;
const P1_MESHLET_VERTS: usize = P1_SIDE_VERTS * P1_SIDE_VERTS; // 64
const P1_MESHLET_BYTES: usize = P1_MESHLET_VERTS * 16; // 1,024 B (% 256 == 0)
const P1_BVH_LEAF0: usize = P1_MESHLETS - 1; // 127 internal nodes
const P1_BVH_NODES: usize = 2 * P1_MESHLETS - 1;
const P1_DIRTY_MESHLETS: [usize; 4] = [19, 20, 35, 36]; // 2x2 local sculpt (3.125%)
/// Meshlets that one edit may upload: the sculpt and its ring of neighbours.
const P1_MAX_UPLOADS: usize = 16;
const P1_BOUNDS_MIN_Q16: [i32; 3] = [0, 0, -4 * Q16_ONE];
const P1_BOUNDS_MAX_Q16: [i32; 3] = [112 * Q16_ONE, 56 * Q16_ONE, 12 * Q16_ONE];

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct WeldSlot8 {
    key_hash: u32,
    vtx_index: u16,
    generation: u16,
}

const _: () = {
    assert!(size_of::<WeldSlot8>() == 8);
};

#[derive(Clone, Debug)]
pub struct DynamicMeshPoolAllocator {
    tier: GfxTier,
    active: bool,
    used_bytes: usize,
    active_handles: usize,
}

impl DynamicMeshPoolAllocator {
    pub fn new(tier: GfxTier) -> Self {
        Self {
            tier,
            active: false,
            used_bytes: 0,
            active_handles: 0,
        }
    }

    pub fn cap_bytes(&self) -> usize {
        match self.tier {
            GfxTier::Ml => 256 * 1024,
            GfxTier::Mh => 512 * 1024,
            GfxTier::Dl => 2 * 1024 * 1024,
            GfxTier::Dh => 4 * 1024 * 1024,
        }
    }

    pub fn cap_handles(&self) -> usize {
        match self.tier {
            GfxTier::Ml => 32,
            GfxTier::Mh => 64,
            GfxTier::Dl => 128,
            GfxTier::Dh => 256,
        }
    }

    pub fn resident_bytes(&self) -> usize {
        if self.active {
            self.used_bytes
        } else {
            0
        }
    }

    pub fn alloc_slice(&mut self, bytes: usize) -> Result<usize, ProcGfxError> {
        // The free bytes are a multiple of 256, so a slice that fits still fits rounded up.
        if self.active_handles == self.cap_handles() || bytes > self.cap_bytes() - self.used_bytes {
            return Err(ProcGfxError::PoolCapExceeded);
        }
        let off = self.used_bytes;
        self.active = true;
        self.used_bytes += align_up_usize(bytes, 256);
        self.active_handles += 1;
        Ok(off)
    }

    /// Checks one staged vertex upload against the mesh that it names, before a byte is copied: live handle and
    /// current epoch, both offsets in steps of 256 B, 1 or more whole vertices, and a source range inside the
    /// `staging_len` staging bytes. The target range lies inside the slice of the mesh, and that slice inside the
    /// allocated part of this pool.
    pub fn validate_upload_cmd(
        &self,
        cmd: &DynMeshUploadCmd32,
        mesh: &DynMeshSlice,
        staging_len: usize,
    ) -> Result<(), ProcGfxError> {
        if cmd.mesh_handle != mesh.handle || cmd.flags_epoch != mesh.epoch {
            return Err(ProcGfxError::InvalidHandle);
        }
        if (cmd.staging_off & 255) != 0 || (cmd.dst_pool_off & 255) != 0 {
            return Err(ProcGfxError::UnalignedStaging);
        }
        let len = u64::from(cmd.byte_len);
        let (src, dst) = (u64::from(cmd.staging_off), u64::from(cmd.dst_pool_off));
        let slice = mesh.pool_off as u64;
        let slice_end = slice.checked_add(mesh.bytes as u64).ok_or(ProcGfxError::InvalidRequest)?;
        let ok = cmd.vtx_count > 0
            && u64::from(cmd.vtx_count) * size_of::<CoreVertexMl16>() as u64 == len
            && cmd.meshlet_id < mesh.meshlets
            && src + len <= staging_len as u64
            && dst >= slice
            && dst + len <= slice_end
            && slice_end <= self.resident_bytes() as u64;
        ok.then_some(()).ok_or(ProcGfxError::InvalidRequest)
    }
}

/// The part of `DynamicMeshPoolAllocator` that one live mesh owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DynMeshSlice {
    pub handle: u64,
    pub pool_off: usize,
    pub bytes: usize,
    pub meshlets: u32,
    pub epoch: u32,
}

#[inline]
fn p1_base_height_q16(gx: usize, gy: usize) -> i32 {
    let h = philox4x32_10([(gx >> 2) as u32, gy as u32, 1, 0], [0xA11C_E001, 0x5A99_0001]);
    let lane = h[gx & 3];
    let rough = ((lane & 0xFFFF) as i32) - 32_768; // [-0.5, 0.5)
    let wave_x = (((gx as i32 * 7) & 31) - 16) * 2_048;
    let wave_y = (((gy as i32 * 11) & 31) - 16) * 1_536;
    2 * Q16_ONE + (rough >> 1) + wave_x + wave_y
}

#[inline]
fn p1_sculpt_delta_q16(gx: usize, gy: usize) -> i32 {
    // Smooth localized mound centered inside meshlets {19, 20, 35, 36} (gx in 21..35, gy in 7..21)
    let dx = (gx as i32) - 28;
    let dy = (gy as i32) - 14;
    let d2 = dx * dx + dy * dy;
    if d2 >= 64 {
        0
    } else {
        (64 - d2) * 2_048
    }
}

#[inline]
fn p1_quantize_pos_u16(pos_q16: [i32; 3]) -> [u16; 3] {
    let mut out = [0u16; 3];
    for c in 0..3 {
        let span = (P1_BOUNDS_MAX_Q16[c] - P1_BOUNDS_MIN_Q16[c]) as i64;
        let rel = (pos_q16[c] - P1_BOUNDS_MIN_Q16[c]).clamp(0, span as i32) as i64;
        let q = ((rel * 65_535 + (span >> 1)) / span).clamp(0, 65_535) as u16;
        out[c] = q;
    }
    out
}

#[inline]
fn p1_dequantize_pos_q16(q: [u16; 3]) -> [i32; 3] {
    let mut out = [0i32; 3];
    for c in 0..3 {
        let span = (P1_BOUNDS_MAX_Q16[c] - P1_BOUNDS_MIN_Q16[c]) as i64;
        let val = P1_BOUNDS_MIN_Q16[c] as i64 + ((q[c] as i64) * span + 32_767) / 65_535;
        out[c] = val as i32;
    }
    out
}

#[inline]
pub fn p1_pack_half_float_vertex(pos_f32: [f32; 3], nrm_q16: [i32; 3], uv: [u16; 2], rgba8: u32) -> CoreVertexMl16 {
    CoreVertexMl16::pack(
        [
            f32_to_f16_bits(pos_f32[0]),
            f32_to_f16_bits(pos_f32[1]),
            f32_to_f16_bits(pos_f32[2]),
        ],
        oct16_encode_q16(nrm_q16[0], nrm_q16[1], nrm_q16[2]),
        uv,
        rgba8,
    )
}

#[inline]
fn p1_vertex_normal_q16(heights: &[i32], gx: usize, gy: usize) -> [i32; 3] {
    let xm = if gx > 0 { gx - 1 } else { 0 };
    let xp = if gx + 1 < P1_GRID_W { gx + 1 } else { P1_GRID_W - 1 };
    let ym = if gy > 0 { gy - 1 } else { 0 };
    let yp = if gy + 1 < P1_GRID_H { gy + 1 } else { P1_GRID_H - 1 };
    let dx_span = ((xp - xm) as i64).max(1) * (Q16_ONE as i64);
    let dy_span = ((yp - ym) as i64).max(1) * (Q16_ONE as i64);
    let dhx = (heights[gy * P1_GRID_W + xp] - heights[gy * P1_GRID_W + xm]) as i64;
    let dhy = (heights[yp * P1_GRID_W + gx] - heights[ym * P1_GRID_W + gx]) as i64;
    // Normal proportional to (-dh/dx, -dh/dy, 1.0) in Q16.16
    let nx = -(dhx << 16) / dx_span;
    let ny = -(dhy << 16) / dy_span;
    let nz = Q16_ONE as i64;
    let len2 = (nx * nx + ny * ny + nz * nz) as u64;
    let len = det_isqrt_u64(len2).max(1) as i64;
    [
        ((nx << 16) / len) as i32,
        ((ny << 16) / len) as i32,
        ((nz << 16) / len) as i32,
    ]
}

/// Vertex of the grid as it is stored. The height field is the input of both arms and is billed in
/// neither.
fn p1_vertex(heights: &[i32], gx: usize, gy: usize) -> CoreVertexMl16 {
    let pos_q16 = [gx as i32 * Q16_ONE, gy as i32 * Q16_ONE, heights[gy * P1_GRID_W + gx]];
    let nq = p1_vertex_normal_q16(heights, gx, gy);
    let uv = [
        ((gx * 65_535) / (P1_GRID_W - 1)) as u16,
        ((gy * 65_535) / (P1_GRID_H - 1)) as u16,
    ];
    CoreVertexMl16::pack(p1_quantize_pos_u16(pos_q16), oct16_encode_q16(nq[0], nq[1], nq[2]), uv, 0xFF_E0_D0_C0)
}

fn p1_base_heights() -> Vec<i32> {
    (0..P1_VERTS).map(|vi| p1_base_height_q16(vi % P1_GRID_W, vi / P1_GRID_W)).collect()
}

/// First grid vertex of a meshlet.
#[inline]
fn p1_meshlet_origin(m: usize) -> (usize, usize) {
    ((m % P1_PATCH_X) * P1_QUAD_SIDE, (m / P1_PATCH_X) * P1_QUAD_SIDE)
}

/// The two triangles of a grid quad as corner offsets `(x, y)`.
const P1_QUAD_CORNERS: [(usize, usize); 6] = [(0, 0), (1, 0), (1, 1), (0, 0), (1, 1), (0, 1)];

/// Sine of the half angle of the normal cone in 1/127 steps, rounded up: the largest angle between the
/// axis and a face normal. 127 means that no cone below 90 degrees holds all faces, so the meshlet is
/// never culled by its cone.
fn p1_cone_cutoff(heights: &[i32], m: usize, axis: [i8; 3]) -> i8 {
    let (bx, by) = p1_meshlet_origin(m);
    let axis = axis.map(i64::from);
    let axis2: i64 = axis.iter().map(|a| a * a).sum();
    let mut widest = 0i64; // sine squared in Q28
    for q in 0..P1_QUAD_SIDE * P1_QUAD_SIDE {
        let at = (by + q / P1_QUAD_SIDE) * P1_GRID_W + bx + q % P1_QUAD_SIDE;
        let h = |i: usize| i64::from(heights[i]);
        let (h00, h10, h01, h11) = (h(at), h(at + 1), h(at + P1_GRID_W), h(at + P1_GRID_W + 1));
        for n in [[h00 - h10, h10 - h11, 1 << 16], [h01 - h11, h00 - h01, 1 << 16]] {
            let dot = axis[0] * n[0] + axis[1] * n[1] + axis[2] * n[2];
            if dot <= 0 {
                return 127;
            }
            let len2 = axis2 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
            widest = widest.max((len2 - dot * dot) / (len2 >> 28) + 1);
        }
    }
    let sine = (det_isqrt_u64((127 * 127 * widest) as u64) >> 14) as i64 + 1;
    // One more step covers the 16-bit rounding of the stored positions.
    (sine + 1).min(127) as i8
}

/// Writes the bounds and cone of meshlet `m` and its BVH leaf from its 64 stored vertices.
fn p1_refit_meshlet(
    heights: &[i32],
    m: usize,
    vertex: impl Fn(usize, usize) -> CoreVertexMl16,
    meshlet: &mut DynMeshletDesc32,
    leaf: &mut DynBvhNode32,
) {
    let (bx, by) = p1_meshlet_origin(m);
    let mut qmin = [u16::MAX; 3];
    let mut qmax = [0u16; 3];
    let mut amin = [i32::MAX; 3];
    let mut amax = [i32::MIN; 3];
    let mut nsum = [0i64; 3];
    for ly in 0..P1_SIDE_VERTS {
        for lx in 0..P1_SIDE_VERTS {
            let v = vertex(lx, ly);
            let (gx, gy) = (bx + lx, by + ly);
            let p = [gx as i32 * Q16_ONE, gy as i32 * Q16_ONE, heights[gy * P1_GRID_W + gx]];
            let nd = oct16_decode_q16(v.oct_nrm);
            for c in 0..3 {
                qmin[c] = qmin[c].min(v.pos_u16[c]);
                qmax[c] = qmax[c].max(v.pos_u16[c]);
                amin[c] = amin[c].min(p[c]);
                amax[c] = amax[c].max(p[c]);
                nsum[c] += i64::from(nd[c]);
            }
        }
    }
    let nlen = det_isqrt_u64((nsum[0] * nsum[0] + nsum[1] * nsum[1] + nsum[2] * nsum[2]) as u64).max(1) as i64;
    let axis = nsum.map(|n| ((n * 127) / nlen).clamp(-127, 127) as i8);
    meshlet.aabb_min_q16 = qmin;
    meshlet.aabb_max_q16 = qmax;
    meshlet.cone_i8x4 = [axis[0], axis[1], axis[2], p1_cone_cutoff(heights, m, axis)];
    *leaf = DynBvhNode32 {
        aabb_min_q16: amin,
        left_or_leaf: m as u32,
        aabb_max_q16: amax,
        right_or_count: 1,
    };
}

#[inline]
fn p1_refit_internal_node(bvh: &mut [DynBvhNode32], node: usize) {
    let l = bvh[node * 2 + 1];
    let r = bvh[node * 2 + 2];
    bvh[node] = DynBvhNode32 {
        aabb_min_q16: std::array::from_fn(|c| l.aabb_min_q16[c].min(r.aabb_min_q16[c])),
        left_or_leaf: (node * 2 + 1) as u32,
        aabb_max_q16: std::array::from_fn(|c| l.aabb_max_q16[c].max(r.aabb_max_q16[c])),
        right_or_count: (node * 2 + 2) as u32,
    };
}

/// Shared grid vertices and `u16` indices that never change. Every edit writes and uploads all
/// vertices and refits all 128 meshlets and the whole BVH, in the formats of v2.
struct P1BaselineState {
    base_heights: Vec<i32>,
    heights: Vec<i32>,
    verts: Vec<CoreVertexMl16>,
    indices: Vec<u16>,
    meshlets: Vec<DynMeshletDesc32>,
    bvh: Vec<DynBvhNode32>,
    staging: Vec<u8>,
    cmd: DynMeshUploadCmd32,
}

impl P1BaselineState {
    fn new() -> Self {
        let base_heights = p1_base_heights();
        let mut indices = Vec::with_capacity(P1_INDICES);
        for m in 0..P1_MESHLETS {
            let (bx, by) = p1_meshlet_origin(m);
            for q in 0..P1_QUAD_SIDE * P1_QUAD_SIDE {
                let (x, y) = (bx + q % P1_QUAD_SIDE, by + q / P1_QUAD_SIDE);
                indices.extend(P1_QUAD_CORNERS.map(|(dx, dy)| ((y + dy) * P1_GRID_W + x + dx) as u16));
            }
        }
        Self {
            heights: base_heights.clone(),
            base_heights,
            verts: vec![CoreVertexMl16::default(); P1_VERTS],
            indices,
            meshlets: (0..P1_MESHLETS)
                .map(|m| DynMeshletDesc32 {
                    idx_offset: (m * P1_TRIS_PER_MESHLET * 3) as u32,
                    vtx_count: P1_MESHLET_VERTS as u16,
                    tri_count: P1_TRIS_PER_MESHLET as u16,
                    ..Default::default()
                })
                .collect(),
            bvh: vec![DynBvhNode32::default(); P1_BVH_NODES],
            staging: vec![0u8; P1_VERTS * size_of::<CoreVertexMl16>()],
            cmd: DynMeshUploadCmd32::default(),
        }
    }

    fn billed_bytes(&self) -> u64 {
        (self.verts.len() * size_of::<CoreVertexMl16>()
            + self.indices.len() * size_of::<u16>()
            + self.meshlets.len() * size_of::<DynMeshletDesc32>()
            + self.bvh.len() * size_of::<DynBvhNode32>()
            + self.staging.len()
            + size_of_val(&self.cmd)) as u64
    }

    /// Returns (hash of the root bounds, work).
    fn apply_deform_and_refresh(&mut self, sculpt_scale: i32) -> (u64, u64) {
        for gy in 0..P1_GRID_H {
            for gx in 0..P1_GRID_W {
                let vi = gy * P1_GRID_W + gx;
                self.heights[vi] = self.base_heights[vi] + p1_sculpt_delta_q16(gx, gy) * sculpt_scale;
            }
        }
        for (vi, dst) in self.staging.chunks_exact_mut(16).enumerate() {
            let v = p1_vertex(&self.heights, vi % P1_GRID_W, vi / P1_GRID_W);
            self.verts[vi] = v;
            dst.copy_from_slice(&v.to_le_bytes());
        }
        for m in 0..P1_MESHLETS {
            let (bx, by) = p1_meshlet_origin(m);
            let verts = &self.verts;
            p1_refit_meshlet(
                &self.heights,
                m,
                |lx, ly| verts[(by + ly) * P1_GRID_W + bx + lx],
                &mut self.meshlets[m],
                &mut self.bvh[P1_BVH_LEAF0 + m],
            );
        }
        for node in (0..P1_BVH_LEAF0).rev() {
            p1_refit_internal_node(&mut self.bvh, node);
        }
        self.cmd = DynMeshUploadCmd32 {
            mesh_handle: pack_lutag4_handle64(1, 0, 150),
            byte_len: self.staging.len() as u32,
            vtx_count: P1_VERTS as u32,
            ..Default::default()
        };
        // Vertices, triangles, 16 B staging words and internal nodes, as in v2. No weld lookups here.
        let work = 2 * P1_VERTS + P1_TRIS + P1_BVH_LEAF0;
        (p1_root_hash(&self.bvh), work as u64)
    }
}

fn p1_root_hash(bvh: &[DynBvhNode32]) -> u64 {
    let mut h = Fnv1a64::new();
    for v in bvh[0].aabb_min_q16.iter().chain(&bvh[0].aabb_max_q16) {
        h.write_i32(*v);
    }
    h.finish()
}

/// Meshlets that touch a vertex of `edited` or a vertex one grid step away. The first share moved
/// vertices, the second share vertices whose normal changes. Both lie in the ring of eight neighbours.
fn p1_affected_meshlets(edited: u128) -> u128 {
    const WEST: u128 = {
        let (mut col, mut y) = (0u128, 0);
        while y < P1_PATCH_Y {
            col |= 1 << (y * P1_PATCH_X);
            y += 1;
        }
        col
    };
    let row = edited | ((edited << 1) & !WEST) | ((edited & !WEST) >> 1);
    row | (row << P1_PATCH_X) | (row >> P1_PATCH_X)
}

struct P1V2State {
    base_heights: Vec<i32>,
    heights: Vec<i32>,
    verts: Vec<CoreVertexMl16>, // 64 per meshlet: meshlet m owns m * 64 ..
    indices: Vec<u8>,           // local vertex numbers, pulled as words
    meshlets: Vec<DynMeshletDesc32>,
    bvh: Vec<DynBvhNode32>, // 255 nodes: 0..127 internal, 127..255 leaves (binary heap layout)
    weld_table: Vec<WeldSlot8>, // 2,048 slots, power-of-2 open addressing
    staging: Vec<u8>,       // 16 * 64 * 16 = 16,384 B (256 B aligned)
    cmds: Vec<DynMeshUploadCmd32>,
    cmd_count: usize,
    weld_gen: u16,
    epoch: u32,
}

impl P1V2State {
    fn new() -> Self {
        Self::with_heights(p1_base_heights())
    }

    fn with_heights(base_heights: Vec<i32>) -> Self {
        let mut indices = Vec::with_capacity(P1_INDICES);
        for _ in 0..P1_MESHLETS {
            for q in 0..P1_QUAD_SIDE * P1_QUAD_SIDE {
                let (x, y) = (q % P1_QUAD_SIDE, q / P1_QUAD_SIDE);
                indices.extend(P1_QUAD_CORNERS.map(|(dx, dy)| ((y + dy) * P1_SIDE_VERTS + x + dx) as u8));
            }
        }
        let mut s = Self {
            heights: base_heights.clone(),
            base_heights,
            verts: vec![CoreVertexMl16::default(); P1_MESHLETS * P1_MESHLET_VERTS],
            indices,
            meshlets: (0..P1_MESHLETS)
                .map(|m| DynMeshletDesc32 {
                    vtx_offset: (m * P1_MESHLET_VERTS) as u32,
                    idx_offset: (m * P1_TRIS_PER_MESHLET * 3) as u32,
                    vtx_count: P1_MESHLET_VERTS as u16,
                    tri_count: P1_TRIS_PER_MESHLET as u16,
                    ..Default::default()
                })
                .collect(),
            bvh: vec![DynBvhNode32::default(); P1_BVH_NODES],
            weld_table: vec![WeldSlot8::default(); 2_048],
            staging: vec![0u8; P1_MAX_UPLOADS * P1_MESHLET_BYTES],
            cmds: vec![DynMeshUploadCmd32::default(); P1_MAX_UPLOADS],
            cmd_count: 0,
            weld_gen: 1,
            epoch: 1,
        };
        for m in 0..P1_MESHLETS {
            let (bx, by) = p1_meshlet_origin(m);
            for k in 0..P1_MESHLET_VERTS {
                s.verts[m * P1_MESHLET_VERTS + k] =
                    p1_vertex(&s.heights, bx + k % P1_SIDE_VERTS, by + k / P1_SIDE_VERTS);
            }
            s.refit_meshlet(m);
        }
        // Build complete binary BVH bottom-up once at init
        for node in (0..P1_BVH_LEAF0).rev() {
            p1_refit_internal_node(&mut s.bvh, node);
        }
        s
    }

    fn billed_bytes(&self) -> u64 {
        (self.verts.len() * size_of::<CoreVertexMl16>()
            + self.indices.len()
            + self.meshlets.len() * size_of::<DynMeshletDesc32>()
            + self.bvh.len() * size_of::<DynBvhNode32>()
            + self.weld_table.len() * size_of::<WeldSlot8>()
            + self.staging.len()
            + self.cmds.len() * size_of::<DynMeshUploadCmd32>()) as u64
    }

    fn refit_meshlet(&mut self, m: usize) {
        let verts = &self.verts[m * P1_MESHLET_VERTS..(m + 1) * P1_MESHLET_VERTS];
        p1_refit_meshlet(
            &self.heights,
            m,
            |lx, ly| verts[ly * P1_SIDE_VERTS + lx],
            &mut self.meshlets[m],
            &mut self.bvh[P1_BVH_LEAF0 + m],
        );
        self.meshlets[m].flags_epoch = self.epoch;
    }

    /// Looks a vertex up by position, normal and UV, so hard normals and UV seams stay apart. The
    /// result only counts duplicates: meshlets keep their own copy and no index is remapped.
    #[inline]
    fn weld_insert_or_find(&mut self, pos_q16: [u16; 3], oct_nrm: u16, uv: [u16; 2], vtx_idx: u16) -> (u16, bool) {
        let qx = (pos_q16[0] >> 2) as u32;
        let qy = (pos_q16[1] >> 2) as u32;
        let qz = (pos_q16[2] >> 2) as u32;
        let uv_b = ((uv[0] >> 4) as u32) | (((uv[1] >> 4) as u32) << 12);
        let key = qx
            .wrapping_mul(0x9E37_79B1)
            ^ qy.wrapping_mul(0x85EB_CA77)
            ^ qz.wrapping_mul(0xC2B2_AE3D)
            ^ (oct_nrm as u32).wrapping_mul(0x27D4_EB2F)
            ^ uv_b.wrapping_mul(0x1656_67B1);
        let mask = self.weld_table.len() - 1;
        let mut slot = (key as usize) & mask;
        for _ in 0..32 {
            let e = self.weld_table[slot];
            if e.generation != self.weld_gen {
                self.weld_table[slot] = WeldSlot8 {
                    key_hash: key,
                    vtx_index: vtx_idx,
                    generation: self.weld_gen,
                };
                return (vtx_idx, true);
            }
            if e.key_hash == key {
                return (e.vtx_index, false);
            }
            slot = (slot + 1) & mask;
        }
        (vtx_idx, true)
    }

    /// Sculpts the meshlets of `edited` and uploads every meshlet whose vertices, normals or bounds
    /// change. Returns (hash, work, unique vertices). An edit with more than 16 such meshlets is
    /// refused whole; the caller splits it.
    fn apply_dirty_deform(&mut self, edited: u128, sculpt_scale: i32) -> Result<(u64, u64, usize), ProcGfxError> {
        let affected = p1_affected_meshlets(edited);
        if affected.count_ones() as usize > P1_MAX_UPLOADS {
            return Err(ProcGfxError::PoolCapExceeded);
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.weld_gen = self.weld_gen.wrapping_add(1);
        if self.weld_gen == 0 {
            for s in &mut self.weld_table {
                s.generation = 0;
            }
            self.weld_gen = 1;
        }

        // Phase 1: Update heights in the edited meshlets
        let mut mask = edited;
        while mask != 0 {
            let (bx, by) = p1_meshlet_origin(mask.trailing_zeros() as usize);
            mask &= mask - 1;
            for gy in by..by + P1_SIDE_VERTS {
                for gx in bx..bx + P1_SIDE_VERTS {
                    let vi = gy * P1_GRID_W + gx;
                    self.heights[vi] = self.base_heights[vi] + p1_sculpt_delta_q16(gx, gy) * sculpt_scale;
                }
            }
        }

        // Phase 2: Pack CoreVertexMl16, stage 256B-aligned meshlets, refit their bounds, track dirty BVH parents
        let mut dirty_internal = 0u128; // 127 internal nodes
        let mut unique = 0usize;
        let mut work_units = 0u64;
        self.cmd_count = 0;
        let mut mask = affected;
        while mask != 0 {
            let m = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let (bx, by) = p1_meshlet_origin(m);
            let staging_off = self.cmd_count * P1_MESHLET_BYTES;
            for k in 0..P1_MESHLET_VERTS {
                let v = p1_vertex(&self.heights, bx + k % P1_SIDE_VERTS, by + k / P1_SIDE_VERTS);
                let vi = m * P1_MESHLET_VERTS + k;
                unique += usize::from(self.weld_insert_or_find(v.pos_u16, v.oct_nrm, v.uv_u16, vi as u16).1);
                self.verts[vi] = v;
                self.staging[staging_off + k * 16..staging_off + (k + 1) * 16].copy_from_slice(&v.to_le_bytes());
            }
            self.refit_meshlet(m);
            dirty_internal |= 1 << ((P1_BVH_LEAF0 + m - 1) >> 1);
            self.cmds[self.cmd_count] = DynMeshUploadCmd32 {
                mesh_handle: pack_lutag4_handle64(1, 0, 150), // LUTAG 4 kind 150 << 56
                staging_off: staging_off as u32,
                dst_pool_off: (m * P1_MESHLET_BYTES) as u32,
                byte_len: P1_MESHLET_BYTES as u32,
                meshlet_id: m as u32,
                vtx_count: P1_MESHLET_VERTS as u32,
                flags_epoch: self.epoch,
            };
            self.cmd_count += 1;
            // verts + weld lookups + 16B staging words + tris
            work_units += (3 * P1_MESHLET_VERTS + P1_TRIS_PER_MESHLET) as u64;
        }

        // Phase 3: Bottom-up incremental dirty-node BVH refit (O(K log M))
        while dirty_internal != 0 {
            let node = 127 - dirty_internal.leading_zeros() as usize;
            dirty_internal &= !(1 << node);
            p1_refit_internal_node(&mut self.bvh, node);
            work_units += 1;
            if node > 0 {
                dirty_internal |= 1 << ((node - 1) >> 1);
            }
        }
        Ok((p1_root_hash(&self.bvh), work_units, unique))
    }

    /// True when every vertex, meshlet bound, cone and BVH node equals the full refresh.
    fn matches(&self, base: &P1BaselineState) -> bool {
        let same_verts = self.verts.iter().enumerate().all(|(i, v)| {
            let (bx, by) = p1_meshlet_origin(i / P1_MESHLET_VERTS);
            let k = i % P1_MESHLET_VERTS;
            *v == base.verts[(by + k / P1_SIDE_VERTS) * P1_GRID_W + bx + k % P1_SIDE_VERTS]
        });
        let same_bounds = self.meshlets.iter().zip(&base.meshlets).all(|(a, b)| {
            (a.aabb_min_q16, a.aabb_max_q16, a.cone_i8x4) == (b.aabb_min_q16, b.aabb_max_q16, b.cone_i8x4)
        });
        same_verts && same_bounds && self.bvh == base.bvh
    }

    /// Hash of the mesh and of the last upload. Epochs count calls and stay out.
    fn digest(&self) -> u64 {
        let mut h = Fnv1a64::new();
        for v in &self.verts {
            h.write_bytes(&v.to_le_bytes());
        }
        h.write_bytes(&self.indices);
        for m in &self.meshlets {
            h.write_u32(m.vtx_offset);
            h.write_u32(m.idx_offset);
            for v in m.aabb_min_q16.iter().chain(&m.aabb_max_q16) {
                h.write_u16(*v);
            }
            for v in m.cone_i8x4 {
                h.write_u8(v as u8);
            }
        }
        for n in &self.bvh {
            for v in n.aabb_min_q16.iter().chain(&n.aabb_max_q16) {
                h.write_i32(*v);
            }
        }
        for c in &self.cmds[..self.cmd_count] {
            h.write_u32(c.staging_off);
            h.write_u32(c.dst_pool_off);
            h.write_u32(c.byte_len);
            h.write_u32(c.meshlet_id);
        }
        h.write_bytes(&self.staging[..self.cmd_count * P1_MESHLET_BYTES]);
        h.finish()
    }
}

/// A mesh of `bytes` as the only one in an ML pool, with the handle that the kernel's commands name.
fn p1_mesh_in_pool(
    bytes: usize,
    meshlets: usize,
    epoch: u32,
) -> Result<(DynamicMeshPoolAllocator, DynMeshSlice), ProcGfxError> {
    let mut pool = DynamicMeshPoolAllocator::new(GfxTier::Ml);
    let pool_off = pool.alloc_slice(bytes)?;
    let handle = pack_lutag4_handle64(1, 0, 150);
    Ok((pool, DynMeshSlice { handle, pool_off, bytes, meshlets: meshlets as u32, epoch }))
}

fn p1_dirty_mask() -> u128 {
    P1_DIRTY_MESHLETS.iter().fold(0, |m, &id| m | (1u128 << id))
}

/// Largest error of the stored vertices against the height field: (position in Q16, smallest dot
/// product of stored and exact normal in Q16).
fn p1_pull_error(v2: &P1V2State) -> (i32, i64) {
    let (mut worst, mut lowest) = (0i32, i64::MAX);
    for (i, v) in v2.verts.iter().enumerate() {
        let (bx, by) = p1_meshlet_origin(i / P1_MESHLET_VERTS);
        let k = i % P1_MESHLET_VERTS;
        let (gx, gy) = (bx + k % P1_SIDE_VERTS, by + k / P1_SIDE_VERTS);
        let pulled = CoreVertexMl16::from_words_u32(v.to_words_u32());
        let want = [gx as i32 * Q16_ONE, gy as i32 * Q16_ONE, v2.heights[gy * P1_GRID_W + gx]];
        for (got, want) in p1_dequantize_pos_q16(pulled.pos_u16).iter().zip(want) {
            worst = worst.max((got - want).abs());
        }
        let exact = p1_vertex_normal_q16(&v2.heights, gx, gy);
        let got = oct16_decode_q16(pulled.oct_nrm);
        lowest = lowest.min((0..3).map(|c| i64::from(got[c]) * i64::from(exact[c])).sum::<i64>() >> 16);
    }
    (worst, lowest)
}

fn run_p1() -> KernelResult {
    let mut base = P1BaselineState::new();
    let mut v2 = P1V2State::new();
    let dirty_mask = p1_dirty_mask();

    let (base_us, v2_us, _, v2_hash) = measure_pair_us(
        2,
        8,
        || base.apply_deform_and_refresh(1).0,
        || v2.apply_dirty_deform(dirty_mask, 1).expect("16 meshlets fit one upload").0,
    );
    let (hash, v2_work, unique) = v2.apply_dirty_deform(dirty_mask, 1).expect("16 meshlets fit one upload");
    let (base_hash, baseline_work) = base.apply_deform_and_refresh(1);

    let full_parity = v2.matches(&base) && hash == v2_hash && hash == base_hash;
    // G2 @0 word-pull accuracy: 1/1000 m and 5.7 degrees
    let (pos_err, normal_dot) = p1_pull_error(&v2);
    let pull_ok = pos_err <= Q16_ONE / 1_000 && normal_dot >= i64::from(Q16_ONE) * 995 / 1_000;
    let fits = |cmds: &[DynMeshUploadCmd32], verts: usize, meshlets: usize, epoch: u32, staging: &[u8]| {
        p1_mesh_in_pool(verts * size_of::<CoreVertexMl16>(), meshlets, epoch)
            .is_ok_and(|(pool, mesh)| cmds.iter().all(|c| pool.validate_upload_cmd(c, &mesh, staging.len()).is_ok()))
    };
    let cmds_ok = fits(&v2.cmds[..v2.cmd_count], v2.verts.len(), P1_MESHLETS, v2.epoch, &v2.staging)
        && fits(&[base.cmd], base.verts.len(), 1, 0, &base.staging);
    let uploaded = v2.cmd_count * P1_MESHLET_VERTS;

    let baseline_bytes = base.billed_bytes();
    let v2_bytes = v2.billed_bytes();
    let invariant_ok = full_parity && pull_ok && cmds_ok && v2_bytes <= 256 * 1024 && unique < uploaded;

    KernelResult {
        id: "P1",
        name: "proc_dynamic_mesh_pull_bvh_v2",
        subsystem: "D17/VX1/Stage.mesh",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work,
        v2_work,
        work_reduction_pct: reduction_pct(baseline_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest: v2.digest(),
        invariant_ok,
        notes: format!(
            "CoreVertexMl16=16B G2@0 pull, full_parity={full_parity}, meshlets={} for {} edited, unique={unique} of {uploaded} vertices ({} duplicates found, not remapped), ML_cap={v2_bytes}B<=256KiB",
            v2.cmd_count,
            P1_DIRTY_MESHLETS.len(),
            uploaded - unique,
        ),
    }
}

// ============================================================================
// P2: proc_dynamic_tex_tile_mip_v2 (D17 / UX3a / Stage.render)
// ============================================================================

const P2_W: usize = 256;
const P2_H: usize = 256;
const P2_MIPS: usize = 9;
const P2_TILE: usize = 16;
const P2_TILES_X: usize = P2_W / P2_TILE; // 16
const P2_TILES_Y: usize = P2_H / P2_TILE; // 16

#[derive(Clone, Debug)]
pub struct DynamicTexPoolAllocator {
    tier: GfxTier,
    active: bool,
    used_bytes: usize,
    active_handles: usize,
}

impl DynamicTexPoolAllocator {
    pub fn new(tier: GfxTier) -> Self {
        Self {
            tier,
            active: false,
            used_bytes: 0,
            active_handles: 0,
        }
    }

    pub fn cap_bytes(&self) -> usize {
        match self.tier {
            GfxTier::Ml => 1024 * 1024,
            GfxTier::Mh => 4 * 1024 * 1024,
            GfxTier::Dl => 8 * 1024 * 1024,
            GfxTier::Dh => 16 * 1024 * 1024,
        }
    }

    pub fn resident_bytes(&self) -> usize {
        if self.active {
            self.used_bytes
        } else {
            0
        }
    }

    pub fn alloc_texture(&mut self, w: usize, h: usize, bpp: usize) -> Result<usize, ProcGfxError> {
        let mut bytes = 0usize;
        let (mut mw, mut mh) = (w, h);
        loop {
            bytes = mw
                .checked_mul(mh)
                .and_then(|t| t.checked_mul(bpp))
                .and_then(|b| b.checked_add(bytes))
                .ok_or(ProcGfxError::TexPoolCapExceeded)?;
            if mw <= 1 && mh <= 1 {
                break;
            }
            mw = (mw >> 1).max(1);
            mh = (mh >> 1).max(1);
        }
        let cap_handles = match self.tier {
            GfxTier::Ml => 16,
            GfxTier::Mh => 32,
            GfxTier::Dl => 64,
            GfxTier::Dh => 128,
        };
        if w == 0
            || h == 0
            || bpp == 0
            || self.active_handles >= cap_handles
            || self.used_bytes.checked_add(bytes).is_none_or(|t| t > self.cap_bytes())
        {
            return Err(ProcGfxError::TexPoolCapExceeded);
        }
        let off = self.used_bytes;
        self.active = true;
        self.used_bytes += bytes;
        self.active_handles += 1;
        Ok(off)
    }
}

#[inline]
fn mip_dim(level: usize) -> usize {
    (P2_W >> level).max(1)
}

#[inline]
fn mip_offset_bytes(level: usize) -> usize {
    let mut off = 0usize;
    for m in 0..level {
        let d = mip_dim(m);
        off += d * d * 4;
    }
    off
}

const P2_TOTAL_CHAIN_TEXELS: usize = 87_381; // 256^2 + 128^2 + ... + 1^2
const P2_MIPS_1_TO_8_TEXELS: usize = 21_845;

#[inline]
fn box2x2_rgba8(a: [u8; 4], b: [u8; 4], c: [u8; 4], d: [u8; 4]) -> [u8; 4] {
    [
        ((a[0] as u32 + b[0] as u32 + c[0] as u32 + d[0] as u32 + 2) >> 2) as u8,
        ((a[1] as u32 + b[1] as u32 + c[1] as u32 + d[1] as u32 + 2) >> 2) as u8,
        ((a[2] as u32 + b[2] as u32 + c[2] as u32 + d[2] as u32 + 2) >> 2) as u8,
        ((a[3] as u32 + b[3] as u32 + c[3] as u32 + d[3] as u32 + 2) >> 2) as u8,
    ]
}

/// Rgba16Float 2x2 mip box average in f32: the same bits everywhere for finite input (zero libm, zero
/// FMA). A NaN from any source becomes 0x7E00, because CPUs differ in the NaN bits they produce.
#[inline]
pub fn rgba16f_box2x2_avg(a: [u16; 4], b: [u16; 4], c: [u16; 4], d: [u16; 4]) -> [u16; 4] {
    let mut out = [0u16; 4];
    for ch in 0..4 {
        let sum = f16_bits_to_f32(a[ch])
            + f16_bits_to_f32(b[ch])
            + f16_bits_to_f32(c[ch])
            + f16_bits_to_f32(d[ch]);
        out[ch] = if sum.is_nan() { 0x7E00 } else { f32_to_f16_bits(sum * 0.25) };
    }
    out
}

fn p2_make_initial_chain() -> Vec<u8> {
    let mut chain = vec![0u8; P2_TOTAL_CHAIN_TEXELS * 4];
    for y in 0..P2_H {
        for x in 0..P2_W {
            let h = philox4x32_10([(x >> 2) as u32, y as u32, 0x22, 0], [0xB200_0001, 0x5A99_0002]);
            let v = h[x & 3];
            let p = (y * P2_W + x) * 4;
            chain[p] = (v & 0xFF) as u8;
            chain[p + 1] = ((v >> 8) & 0xFF) as u8;
            chain[p + 2] = ((v >> 16) & 0xFF) as u8;
            chain[p + 3] = 255;
        }
    }
    for m in 0..(P2_MIPS - 1) {
        let sw = mip_dim(m);
        let dw = mip_dim(m + 1);
        let src_off = mip_offset_bytes(m);
        let dst_off = mip_offset_bytes(m + 1);
        for dy in 0..dw {
            for dx in 0..dw {
                let s00 = src_off + ((dy * 2) * sw + (dx * 2)) * 4;
                let s10 = src_off + ((dy * 2) * sw + (dx * 2 + 1)) * 4;
                let s01 = src_off + ((dy * 2 + 1) * sw + (dx * 2)) * 4;
                let s11 = src_off + ((dy * 2 + 1) * sw + (dx * 2 + 1)) * 4;
                let avg = box2x2_rgba8(
                    [chain[s00], chain[s00 + 1], chain[s00 + 2], chain[s00 + 3]],
                    [chain[s10], chain[s10 + 1], chain[s10 + 2], chain[s10 + 3]],
                    [chain[s01], chain[s01 + 1], chain[s01 + 2], chain[s01 + 3]],
                    [chain[s11], chain[s11 + 1], chain[s11 + 2], chain[s11 + 3]],
                );
                let dp = dst_off + (dy * dw + dx) * 4;
                chain[dp..dp + 4].copy_from_slice(&avg);
            }
        }
    }
    chain
}

fn p2_dirty_tile_mask() -> [u64; 4] {
    let mut bits = [0u64; 4];
    let mut set_tile = |tx: usize, ty: usize| {
        let idx = ty * P2_TILES_X + tx;
        bits[idx >> 6] |= 1u64 << (idx & 63);
    };
    // Cluster 1: 3x3 at (2..5, 3..6)
    for ty in 3..6 {
        for tx in 2..5 {
            set_tile(tx, ty);
        }
    }
    // Cluster 2: 2x3 at (10..12, 11..14)
    for ty in 11..14 {
        for tx in 10..12 {
            set_tile(tx, ty);
        }
    }
    // Cluster 3: 1x1 at (14, 1)
    set_tile(14, 1);
    bits
}

fn p2_apply_dirty_edit_mip0(mip0: &mut [u8], dirty: &[u64; 4], stamp: u32) {
    for ty in 0..P2_TILES_Y {
        for tx in 0..P2_TILES_X {
            let idx = ty * P2_TILES_X + tx;
            if (dirty[idx >> 6] & (1u64 << (idx & 63))) == 0 {
                continue;
            }
            for ly in 0..P2_TILE {
                let y = ty * P2_TILE + ly;
                for lx in 0..P2_TILE {
                    let x = tx * P2_TILE + lx;
                    let h = philox4x32_10([x as u32, y as u32, stamp, 7], [0xD177_0001, 0x5A99_0002]);
                    let p = (y * P2_W + x) * 4;
                    mip0[p] = (h[0] & 0xFF) as u8;
                    mip0[p + 1] = ((h[0] >> 8) & 0xFF) as u8;
                    mip0[p + 2] = ((h[0] >> 16) & 0xFF) as u8;
                    mip0[p + 3] = 255;
                }
            }
        }
    }
}

/// Deterministic zero-alloc 2D run-length + vertical band coalescer with strict clean-gap guard.
/// Never merges two dirty runs separated by clean tiles when wasted staging exceeds 256 B.
/// When > 32 disjoint rects arise (e.g. dense checkerboard), deterministically falls back to
/// per-row coalesced bounding bands or single dirty-union bounding box so zero tiles are dropped.
/// Writes minimal `(x, y, w, h)` pixel rects into `out_rects` and returns the rect count (0 heap allocs).
fn coalesce_dirty_tiles_into(
    dirty: &[u64; 4],
    tiles_x: usize,
    tiles_y: usize,
    tile_px: usize,
    out_rects: &mut [(usize, usize, usize, usize); 32],
) -> usize {
    let mut rect_count = 0usize;
    let mut active = [(0usize, 0usize, 0usize, 0usize); 32];
    let mut active_len = 0usize;
    let mut next_active = [(0usize, 0usize, 0usize, 0usize); 32];
    let mut overflowed = false;

    let mut any_dirty = false;
    let mut union_min_tx = usize::MAX;
    let mut union_min_ty = usize::MAX;
    let mut union_max_tx = 0usize;
    let mut union_max_ty = 0usize;

    for ty in 0..tiles_y {
        let mut next_len = 0usize;
        let mut tx = 0usize;
        while tx < tiles_x {
            let idx = ty * tiles_x + tx;
            if (dirty[idx >> 6] & (1u64 << (idx & 63))) == 0 {
                tx += 1;
                continue;
            }
            let tx0 = tx;
            while tx < tiles_x {
                let i2 = ty * tiles_x + tx;
                if (dirty[i2 >> 6] & (1u64 << (i2 & 63))) == 0 {
                    break;
                }
                tx += 1;
            }
            let tx1 = tx;

            any_dirty = true;
            if tx0 < union_min_tx {
                union_min_tx = tx0;
            }
            if tx1 > union_max_tx {
                union_max_tx = tx1;
            }
            if ty < union_min_ty {
                union_min_ty = ty;
            }
            if ty + 1 > union_max_ty {
                union_max_ty = ty + 1;
            }

            if overflowed {
                continue;
            }

            let mut extended = false;
            for band in active[..active_len].iter_mut() {
                if band.0 == tx0 && band.1 == tx1 && band.3 == ty {
                    if next_len < next_active.len() {
                        next_active[next_len] = (band.0, band.1, band.2, ty + 1);
                        next_len += 1;
                    } else {
                        overflowed = true;
                    }
                    band.3 = usize::MAX;
                    extended = true;
                    break;
                }
            }
            if !extended {
                if next_len < next_active.len() {
                    next_active[next_len] = (tx0, tx1, ty, ty + 1);
                    next_len += 1;
                } else {
                    overflowed = true;
                }
            }
        }
        if !overflowed {
            for band in &active[..active_len] {
                if band.3 != usize::MAX {
                    if rect_count < out_rects.len() {
                        out_rects[rect_count] = (
                            band.0 * tile_px,
                            band.2 * tile_px,
                            (band.1 - band.0) * tile_px,
                            (band.3 - band.2) * tile_px,
                        );
                        rect_count += 1;
                    } else {
                        overflowed = true;
                        break;
                    }
                }
            }
            active[..next_len].copy_from_slice(&next_active[..next_len]);
            active_len = next_len;
        }
    }
    if !overflowed {
        for band in &active[..active_len] {
            if rect_count < out_rects.len() {
                out_rects[rect_count] = (
                    band.0 * tile_px,
                    band.2 * tile_px,
                    (band.1 - band.0) * tile_px,
                    (band.3 - band.2) * tile_px,
                );
                rect_count += 1;
            } else {
                overflowed = true;
                break;
            }
        }
    }

    if !overflowed {
        return rect_count;
    }
    if !any_dirty {
        return 0;
    }

    // Overflow fallback 1: coalesce per-row bounding spans vertically into <= 32 rects (0 dropped tiles).
    let mut band_count = 0usize;
    let mut row_overflow = false;
    let mut cur_band: Option<(usize, usize, usize, usize)> = None;
    for ty in union_min_ty..union_max_ty {
        let mut r_min = usize::MAX;
        let mut r_max = 0usize;
        for tx in union_min_tx..union_max_tx {
            let idx = ty * tiles_x + tx;
            if (dirty[idx >> 6] & (1u64 << (idx & 63))) != 0 {
                if tx < r_min {
                    r_min = tx;
                }
                r_max = tx + 1;
            }
        }
        if r_min == usize::MAX {
            continue;
        }
        match cur_band {
            Some((bx0, bx1, by0, by1)) if bx0 == r_min && bx1 == r_max && by1 == ty => {
                cur_band = Some((bx0, bx1, by0, ty + 1));
            }
            Some((bx0, bx1, by0, by1)) => {
                if band_count < out_rects.len() {
                    out_rects[band_count] = (
                        bx0 * tile_px,
                        by0 * tile_px,
                        (bx1 - bx0) * tile_px,
                        (by1 - by0) * tile_px,
                    );
                    band_count += 1;
                    cur_band = Some((r_min, r_max, ty, ty + 1));
                } else {
                    row_overflow = true;
                    break;
                }
            }
            None => {
                cur_band = Some((r_min, r_max, ty, ty + 1));
            }
        }
    }
    if !row_overflow {
        if let Some((bx0, bx1, by0, by1)) = cur_band {
            if band_count < out_rects.len() {
                out_rects[band_count] = (
                    bx0 * tile_px,
                    by0 * tile_px,
                    (bx1 - bx0) * tile_px,
                    (by1 - by0) * tile_px,
                );
                band_count += 1;
                return band_count;
            }
        }
    }

    // Overflow fallback 2: single dirty-union bounding box covering 100% of dirty tiles.
    out_rects[0] = (
        union_min_tx * tile_px,
        union_min_ty * tile_px,
        (union_max_tx - union_min_tx) * tile_px,
        (union_max_ty - union_min_ty) * tile_px,
    );
    1
}

struct P2BaselineState {
    mip_scratch: Vec<u8>, // 21,845 * 4 = 87,380 B
    staging: Vec<u8>,     // 360,192 B (all 9 mips, 256B-aligned rows)
    cmds: Vec<StagedTexCopy32>, // 9 * 32 = 288 B
}

impl P2BaselineState {
    fn new() -> Self {
        let mut total_staging = 0usize;
        for m in 0..P2_MIPS {
            let d = mip_dim(m);
            let bpr = align_up_usize(d * 4, 256);
            total_staging += d * bpr;
        }
        assert_eq!(total_staging, 360_192);
        Self {
            mip_scratch: vec![0u8; P2_MIPS_1_TO_8_TEXELS * 4],
            staging: vec![0u8; total_staging],
            cmds: vec![StagedTexCopy32::default(); P2_MIPS],
        }
    }

    fn billed_bytes(&self) -> u64 {
        (self.staging.len()
            + self.mip_scratch.len()
            + self.cmds.len() * size_of::<StagedTexCopy32>()) as u64
    }

    fn rebuild_and_stage_full(&mut self, mip0: &[u8], epoch: u32) -> u64 {
        // Compute mips 1..8 into mip_scratch
        let mut src_slice_off: Option<usize> = None;
        let mut dst_off = 0usize;
        for m in 0..(P2_MIPS - 1) {
            let sw = mip_dim(m);
            let dw = mip_dim(m + 1);
            if let Some(soff) = src_slice_off {
                for dy in 0..dw {
                    for dx in 0..dw {
                        let s00 = soff + ((dy * 2) * sw + (dx * 2)) * 4;
                        let s10 = soff + ((dy * 2) * sw + (dx * 2 + 1)) * 4;
                        let s01 = soff + ((dy * 2 + 1) * sw + (dx * 2)) * 4;
                        let s11 = soff + ((dy * 2 + 1) * sw + (dx * 2 + 1)) * 4;
                        let avg = box2x2_rgba8(
                            [self.mip_scratch[s00], self.mip_scratch[s00 + 1], self.mip_scratch[s00 + 2], self.mip_scratch[s00 + 3]],
                            [self.mip_scratch[s10], self.mip_scratch[s10 + 1], self.mip_scratch[s10 + 2], self.mip_scratch[s10 + 3]],
                            [self.mip_scratch[s01], self.mip_scratch[s01 + 1], self.mip_scratch[s01 + 2], self.mip_scratch[s01 + 3]],
                            [self.mip_scratch[s11], self.mip_scratch[s11 + 1], self.mip_scratch[s11 + 2], self.mip_scratch[s11 + 3]],
                        );
                        let dp = dst_off + (dy * dw + dx) * 4;
                        self.mip_scratch[dp..dp + 4].copy_from_slice(&avg);
                    }
                }
            } else {
                for dy in 0..dw {
                    for dx in 0..dw {
                        let s00 = ((dy * 2) * sw + (dx * 2)) * 4;
                        let s10 = ((dy * 2) * sw + (dx * 2 + 1)) * 4;
                        let s01 = ((dy * 2 + 1) * sw + (dx * 2)) * 4;
                        let s11 = ((dy * 2 + 1) * sw + (dx * 2 + 1)) * 4;
                        let avg = box2x2_rgba8(
                            [mip0[s00], mip0[s00 + 1], mip0[s00 + 2], mip0[s00 + 3]],
                            [mip0[s10], mip0[s10 + 1], mip0[s10 + 2], mip0[s10 + 3]],
                            [mip0[s01], mip0[s01 + 1], mip0[s01 + 2], mip0[s01 + 3]],
                            [mip0[s11], mip0[s11 + 1], mip0[s11 + 2], mip0[s11 + 3]],
                        );
                        let dp = dst_off + (dy * dw + dx) * 4;
                        self.mip_scratch[dp..dp + 4].copy_from_slice(&avg);
                    }
                }
            }
            src_slice_off = Some(dst_off);
            dst_off += dw * dw * 4;
        }

        // Stage all 9 mips with 256 B row alignment
        let mut st_off = 0usize;
        let mut scratch_off = 0usize;
        for m in 0..P2_MIPS {
            let d = mip_dim(m);
            let row_bytes = d * 4;
            let bpr = align_up_usize(row_bytes, 256);
            self.cmds[m] = StagedTexCopy32 {
                tex_handle: pack_lutag4_handle64(1, 0, 151), // LUTAG 4 kind 151 << 56
                staging_off: st_off as u32,
                bytes_per_row: bpr as u32,
                dst_x: 0,
                dst_y: 0,
                width: d as u16,
                height: d as u16,
                mip_level: m as u8,
                format_id: 1, // Rgba8Unorm
                reserved_zero: 0,
                epoch,
            };
            if m == 0 {
                for y in 0..d {
                    let s = y * row_bytes;
                    self.staging[st_off + y * bpr..st_off + y * bpr + row_bytes]
                        .copy_from_slice(&mip0[s..s + row_bytes]);
                }
            } else {
                for y in 0..d {
                    let s = scratch_off + y * row_bytes;
                    self.staging[st_off + y * bpr..st_off + y * bpr + row_bytes]
                        .copy_from_slice(&self.mip_scratch[s..s + row_bytes]);
                }
                scratch_off += d * row_bytes;
            }
            st_off += d * bpr;
        }

        let mut h = Fnv1a64::new();
        h.write_u32(st_off as u32);
        h.write_bytes(&self.staging[st_off - 256..st_off]);
        h.finish()
    }
}

struct P2V2State {
    staging: Vec<u8>,             // 59,392 B compact SapphireStagingRing slice
    tile_scratch: [u8; 1024],     // 16x16 RGBA8 stack/L1 scratch
    cmds: Vec<StagedTexCopy32>,   // 32 * 32 = 1,024 B
    pending: [[u64; 4]; P2_MIPS], // 288 B per-mip tiles not yet staged
    cmd_count: usize,
    staging_used: usize,
}

impl P2V2State {
    fn new() -> Self {
        Self {
            staging: vec![0u8; 59_392],
            tile_scratch: [0u8; 1024],
            cmds: vec![StagedTexCopy32::default(); 32],
            pending: [[0u64; 4]; P2_MIPS],
            cmd_count: 0,
            staging_used: 0,
        }
    }

    #[cfg(test)]
    fn has_pending(&self) -> bool {
        self.pending.iter().flatten().any(|&w| w != 0)
    }

    fn billed_bytes(&self) -> u64 {
        (self.staging.len()
            + self.tile_scratch.len()
            + self.cmds.len() * size_of::<StagedTexCopy32>()
            + size_of_val(&self.pending)
            + P2_MIPS_1_TO_8_TEXELS * 4) as u64 // `cpu_chain` mips 1..8 persist between edits
    }

    /// Runs 16x16 dirty-tile coalescing + incremental affected-tile mip delta chain.
    /// Updates `cpu_chain` mips 1..8 strictly on affected parent tiles and emits minimal 256B-aligned staging commands.
    fn update_dirty_and_stage(
        &mut self,
        cpu_chain: &mut [u8],
        dirty_mip0: &[u64; 4],
        epoch: u32,
    ) -> (u64, u64) {
        self.cmd_count = 0;
        self.staging_used = 0;

        let mut work_texels = 0u64;
        let mut cur_dirty = *dirty_mip0;

        for m in 0..P2_MIPS {
            let dim = mip_dim(m);
            let tile_px = (P2_TILE >> m).max(1);
            let tiles_x = (dim / tile_px).max(1);
            let tiles_y = (dim / tile_px).max(1);
            let mip_off = mip_offset_bytes(m);

            // Coalesce dirty tiles into minimal rects using stack buffers (0 heap allocs!)
            let mut rects = [(0usize, 0usize, 0usize, 0usize); 32];
            for (p, &d) in self.pending[m].iter_mut().zip(cur_dirty.iter()) {
                *p |= d;
            }
            let mut rect_len = coalesce_dirty_tiles_into(&self.pending[m], tiles_x, tiles_y, tile_px, &mut rects);

            // Enforce global <= 32 commands AND <= staging.len() budget across all 9 mips
            if rect_len > 1 {
                let mut est_staging = self.staging_used;
                for &(_rx, _ry, rw, rh) in &rects[..rect_len] {
                    let bpr = align_up_usize(rw * 4, 256);
                    let st_off = align_up_usize(est_staging, 256);
                    est_staging = st_off.saturating_add(rh * bpr);
                }
                let rem_mips = P2_MIPS - 1 - m;
                if self.cmd_count + rect_len + rem_mips > self.cmds.len()
                    || est_staging > self.staging.len()
                {
                    let mut min_x = usize::MAX;
                    let mut min_y = usize::MAX;
                    let mut max_x = 0usize;
                    let mut max_y = 0usize;
                    for &(rx, ry, rw, rh) in &rects[..rect_len] {
                        min_x = min_x.min(rx);
                        min_y = min_y.min(ry);
                        max_x = max_x.max(rx + rw);
                        max_y = max_y.max(ry + rh);
                    }
                    let full_bytes = align_up_usize(dim * 4, 256) * dim;
                    if est_staging > self.staging.len() && full_bytes <= self.staging.len() {
                        rects[0] = (0, 0, dim, dim);
                    } else {
                        rects[0] = (min_x, min_y, max_x - min_x, max_y - min_y);
                    }
                    rect_len = 1;
                }
            }

            for &(rx, ry, rw, rh) in &rects[..rect_len] {
                if self.cmd_count >= self.cmds.len() {
                    break;
                }
                let row_bytes = rw * 4;
                let bpr = align_up_usize(row_bytes, 256);
                let st_off = align_up_usize(self.staging_used, 256);
                let avail = self.staging.len().saturating_sub(st_off);
                let mut fit_rows = (avail / bpr).min(rh);
                if fit_rows < rh {
                    fit_rows -= fit_rows % tile_px;
                }
                if fit_rows == 0 {
                    break;
                }
                for ty in ry / tile_px..(ry + fit_rows) / tile_px {
                    for tx in rx / tile_px..(rx + rw) / tile_px {
                        let idx = ty * tiles_x + tx;
                        self.pending[m][idx >> 6] &= !(1u64 << (idx & 63));
                    }
                }
                for y in 0..fit_rows {
                    let src = mip_off + ((ry + y) * dim + rx) * 4;
                    let dst = st_off + y * bpr;
                    self.staging[dst..dst + row_bytes]
                        .copy_from_slice(&cpu_chain[src..src + row_bytes]);
                }
                self.cmds[self.cmd_count] = StagedTexCopy32 {
                    tex_handle: pack_lutag4_handle64(1, 0, 151),
                    staging_off: st_off as u32,
                    bytes_per_row: bpr as u32,
                    dst_x: rx as u16,
                    dst_y: ry as u16,
                    width: rw as u16,
                    height: fit_rows as u16,
                    mip_level: m as u8,
                    format_id: 1,
                    reserved_zero: 0,
                    epoch,
                };
                self.cmd_count += 1;
                self.staging_used = st_off + fit_rows * bpr;
            }

            // Propagate ONLY dirty tiles to mip m+1 via exact 2x2 integer box downsample
            if m + 1 < P2_MIPS {
                let next_dim = mip_dim(m + 1);
                let next_tile_px = (P2_TILE >> (m + 1)).max(1);
                let next_tiles_x = (next_dim / next_tile_px).max(1);
                let next_off = mip_offset_bytes(m + 1);
                let mut next_dirty = [0u64; 4];

                let child_span = (tile_px >> 1).max(1);
                for word_i in 0..4 {
                    let mut w = cur_dirty[word_i];
                    while w != 0 {
                        let bit = w.trailing_zeros() as usize;
                        w &= w - 1;
                        let idx = (word_i << 6) + bit;
                        let ty = idx / tiles_x;
                        let tx = idx % tiles_x;
                        if ty >= tiles_y {
                            continue;
                        }
                        let dst_x0 = (tx * tile_px) >> 1;
                        let dst_y0 = (ty * tile_px) >> 1;
                        // Downsample into L1 tile_scratch then commit to next mip
                        for ly in 0..child_span {
                            let dy = dst_y0 + ly;
                            if dy >= next_dim {
                                continue;
                            }
                            for lx in 0..child_span {
                                let dx = dst_x0 + lx;
                                if dx >= next_dim {
                                    continue;
                                }
                                let s00 = mip_off + ((dy * 2) * dim + (dx * 2)) * 4;
                                let s10 = mip_off + ((dy * 2) * dim + (dx * 2 + 1)) * 4;
                                let s01 = mip_off + ((dy * 2 + 1) * dim + (dx * 2)) * 4;
                                let s11 = mip_off + ((dy * 2 + 1) * dim + (dx * 2 + 1)) * 4;
                                let avg = box2x2_rgba8(
                                    [cpu_chain[s00], cpu_chain[s00 + 1], cpu_chain[s00 + 2], cpu_chain[s00 + 3]],
                                    [cpu_chain[s10], cpu_chain[s10 + 1], cpu_chain[s10 + 2], cpu_chain[s10 + 3]],
                                    [cpu_chain[s01], cpu_chain[s01 + 1], cpu_chain[s01 + 2], cpu_chain[s01 + 3]],
                                    [cpu_chain[s11], cpu_chain[s11 + 1], cpu_chain[s11 + 2], cpu_chain[s11 + 3]],
                                );
                                let sc = (ly * child_span + lx) * 4;
                                self.tile_scratch[sc..sc + 4].copy_from_slice(&avg);
                                let dp = next_off + (dy * next_dim + dx) * 4;
                                cpu_chain[dp..dp + 4].copy_from_slice(&avg);
                                work_texels += 1;
                            }
                        }
                        let ntx = dst_x0 / next_tile_px;
                        let nty = dst_y0 / next_tile_px;
                        let nidx = nty * next_tiles_x + ntx;
                        next_dirty[nidx >> 6] |= 1u64 << (nidx & 63);
                    }
                }
                cur_dirty = next_dirty;
            }
        }

        let work_units = work_texels + (self.staging_used as u64 / 16);
        let mut h = Fnv1a64::new();
        h.write_u32(self.cmd_count as u32);
        h.write_u32(self.staging_used as u32);
        for c in &self.cmds[0..self.cmd_count] {
            h.write_u32(c.staging_off);
            h.write_u32(c.bytes_per_row);
            h.write_u16(c.dst_x);
            h.write_u16(c.dst_y);
            h.write_u16(c.width);
            h.write_u16(c.height);
            h.write_u8(c.mip_level);
        }
        h.write_bytes(&self.staging[0..self.staging_used.min(256)]);
        (h.finish(), work_units)
    }
}

/// Copies the staged rectangles into a `P2_W` x `P2_H` mip chain that has the format of the commands.
fn apply_tex_upload_cmds(gpu_chain: &mut [u8], staging: &[u8], cmds: &[StagedTexCopy32]) {
    for c in cmds {
        let dim = mip_dim(c.mip_level as usize);
        let texel = dyn_tex_texel_bytes(c.format_id.into()).expect("`from_wire` refuses other formats") as usize;
        let mip_off = mip_offset_bytes(c.mip_level as usize) / 4 * texel; // that offset is for rgba8
        let row_bytes = (c.width as usize) * texel;
        let bpr = c.bytes_per_row as usize;
        let st_off = c.staging_off as usize;
        for y in 0..(c.height as usize) {
            let src = st_off + y * bpr;
            let dst = mip_off + (((c.dst_y as usize) + y) * dim + (c.dst_x as usize)) * texel;
            gpu_chain[dst..dst + row_bytes].copy_from_slice(&staging[src..src + row_bytes]);
        }
    }
}

fn run_p2() -> KernelResult {
    let initial_chain = p2_make_initial_chain();
    let dirty_mask = p2_dirty_tile_mask();

    let mut edited_chain = initial_chain.clone();
    p2_apply_dirty_edit_mip0(&mut edited_chain[0..P2_W * P2_H * 4], &dirty_mask, 42);
    let mip0_edited = edited_chain[0..P2_W * P2_H * 4].to_vec();

    let mut base = P2BaselineState::new();
    let mut v2 = P2V2State::new();
    let mut v2_chain = initial_chain.clone();
    v2_chain[0..P2_W * P2_H * 4].copy_from_slice(&mip0_edited);

    let (base_us, v2_us, _, v2_digest) = measure_pair_us(
        2,
        16,
        || base.rebuild_and_stage_full(&mip0_edited, 1),
        || v2.update_dirty_and_stage(&mut v2_chain, &dirty_mask, 1).0,
    );

    // Final bit-exact GPU texture mirror verification across all 9 mip levels
    let mut gpu_base = initial_chain.clone();
    let mut gpu_v2 = initial_chain;
    let mut v2_chain_fresh = gpu_v2.clone();
    v2_chain_fresh[0..P2_W * P2_H * 4].copy_from_slice(&mip0_edited);

    let _ = base.rebuild_and_stage_full(&mip0_edited, 1);
    let (final_digest, v2_work) = v2.update_dirty_and_stage(&mut v2_chain_fresh, &dirty_mask, 1);
    apply_tex_upload_cmds(&mut gpu_base, &base.staging, &base.cmds);
    apply_tex_upload_cmds(&mut gpu_v2, &v2.staging, &v2.cmds[0..v2.cmd_count]);

    let exact_9_mips = gpu_base == gpu_v2;
    let align_ok = v2.cmds[0..v2.cmd_count].iter().all(|c| {
        let dim = mip_dim(c.mip_level as usize);
        (c.staging_off & 255) == 0
            && (c.bytes_per_row & 255) == 0
            && (c.dst_x as usize + c.width as usize) <= dim
            && (c.dst_y as usize + c.height as usize) <= dim
    });
    let mip0_rects = v2.cmds[0..v2.cmd_count]
        .iter()
        .filter(|c| c.mip_level == 0)
        .count();

    let baseline_work = (P2_MIPS_1_TO_8_TEXELS as u64) + (base.staging.len() as u64 / 16);
    let baseline_bytes = base.billed_bytes();
    let v2_bytes = v2.billed_bytes();
    let invariant_ok = exact_9_mips && align_ok && mip0_rects == 3 && final_digest == v2_digest;

    KernelResult {
        id: "P2",
        name: "proc_dynamic_tex_tile_mip_v2",
        subsystem: "D17/UX3a/Stage.render",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work,
        v2_work,
        work_reduction_pct: reduction_pct(baseline_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest: final_digest,
        invariant_ok,
        notes: format!(
            "9-mip bit-exact={exact_9_mips}, mip0_rects={mip0_rects}, staged={}B/360192B",
            v2.staging_used
        ),
    }
}

// ============================================================================
// P3: proc_det_noise_soa_v2 (KernelMath / Math / D15 / D17)
// ============================================================================

const P3_W: usize = 64;
const P3_H: usize = 64;
const P3_PIXELS: usize = P3_W * P3_H; // 4,096
const P3_CURL_PERIOD: i32 = 32;

/// Exact 16-entry Q16.16 unit-circle gradient LUT: round(65536 * cos(k*pi/8), sin(k*pi/8)).
const GRAD2_LUT: [(i32, i32); 16] = [
    (65_536, 0),
    (60_547, 25_080),
    (46_341, 46_341),
    (25_080, 60_547),
    (0, 65_536),
    (-25_080, 60_547),
    (-46_341, 46_341),
    (-60_547, 25_080),
    (-65_536, 0),
    (-60_547, -25_080),
    (-46_341, -46_341),
    (-25_080, -60_547),
    (0, -65_536),
    (25_080, -60_547),
    (46_341, -46_341),
    (60_547, -25_080),
];

/// `NoiseKind` ordinals of the wire row.
const P3_KIND_VALUE2: u8 = 0;
const P3_KIND_GRAD2: u8 = 1;
const P3_KIND_GRAD3: u8 = 2;
const P3_KIND_WORLEY2_F1: u8 = 3;
const P3_KIND_WORLEY2_F2: u8 = 4;
const P3_KIND_FBM2: u8 = 5;
const P3_KIND_RIDGED2: u8 = 6;
const P3_KIND_CURL3: u8 = 7;

/// Depth of the sampled slice of the 3D fields.
const P3_Z_Q16: i32 = Q16_ONE + 16_384;
/// 0.5 lattice unit per pixel: a 16x16 micro-tile then spans at most 18x18 Worley cells.
const P3_MAX_STEP_Q16: i32 = 32_768;
/// Every sample lies within 4,096 lattice units of the origin.
const P3_MAX_COORD_Q16: i64 = 4_096 << 16;

/// Kernel arguments that the wire row does not carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct P3Args {
    seed_hi: u32,
    /// Lattice period of the curl field.
    period: i32,
}

/// Checks a request before anything is read or written, and returns the index of its first sample.
fn p3_validate(req: &NoiseTileReq32, args: P3Args, out_len: usize) -> Result<usize, ProcGfxError> {
    let (w, h) = (usize::from(req.tile_w), usize::from(req.tile_h));
    let in_range = |origin: i32, extent: usize| {
        let last = i64::from(origin) + (extent as i64 - 1) * i64::from(req.step_q16);
        i64::from(origin).abs() < P3_MAX_COORD_Q16 && last.abs() < P3_MAX_COORD_Q16
    };
    let first = req.out_offset_bytes as usize / size_of::<NoiseSample8>();
    let ok = (1..=P3_W).contains(&w)
        && (1..=P3_H).contains(&h)
        && (1..=P3_MAX_STEP_Q16).contains(&req.step_q16)
        && in_range(req.origin_x_q16, w)
        && in_range(req.origin_y_q16, h)
        && req.noise_kind <= P3_KIND_CURL3
        && (1..=4).contains(&req.octaves)
        && req.gain_q15 <= 1 << 15
        && (1 << 16..=4 << 16).contains(&req.lacunarity_q16)
        && (4..=1 << 15).contains(&args.period)
        && req.out_offset_bytes as usize % size_of::<NoiseSample8>() == 0
        && first + w * h <= out_len;
    ok.then_some(first).ok_or(ProcGfxError::InvalidRequest)
}

/// Frequency and amplitude of each octave in Q16. The first octave has amplitude 0.5.
fn p3_octave_table(req: &NoiseTileReq32) -> [(i64, i64); 4] {
    let mut table = [(1i64 << 16, 1i64 << 15); 4];
    for k in 1..4 {
        let (freq, amp) = table[k - 1];
        table[k] = ((freq * i64::from(req.lacunarity_q16)) >> 16, (amp * i64::from(req.gain_q15)) >> 15);
    }
    table
}

/// Clamps a Q16 value into the Q15 channel.
#[inline]
fn p3_q16_to_q15(v: i64) -> i16 {
    (v >> 1).clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16
}

#[inline]
fn p3_curl_snorm8(curl_q16: [i32; 3]) -> [i8; 3] {
    curl_q16.map(|v| (v >> 10).clamp(-127, 127) as i8)
}

/// Exact Ken Perlin 16-vector 3D edge-midpoint dot product scaled by Q16_INV_SQRT2 (0 multiplies per corner!).
#[inline]
fn grad3_dot_q16(h: u32, dx: i64, dy: i64, dz: i64) -> i64 {
    let raw = match h & 15 {
        0 => dx + dy,
        1 => -dx + dy,
        2 => dx - dy,
        3 => -dx - dy,
        4 => dx + dz,
        5 => -dx + dz,
        6 => dx - dz,
        7 => -dx - dz,
        8 => dy + dz,
        9 => -dy + dz,
        10 => dy - dz,
        11 => -dy - dz,
        12 => dx + dy,
        13 => -dx + dy,
        14 => -dy + dz,
        _ => -dy - dz,
    };
    (raw * (Q16_INV_SQRT2 as i64)) >> 16
}

#[inline]
fn grad3_vec_q16(h: u32) -> (i64, i64, i64) {
    let s = Q16_INV_SQRT2 as i64;
    match h & 15 {
        0 | 12 => (s, s, 0),
        1 | 13 => (-s, s, 0),
        2 => (s, -s, 0),
        3 => (-s, -s, 0),
        4 => (s, 0, s),
        5 => (-s, 0, s),
        6 => (s, 0, -s),
        7 => (-s, 0, -s),
        8 => (0, s, s),
        9 | 14 => (0, -s, s),
        10 => (0, s, -s),
        _ => (0, -s, -s),
    }
}

/// Amortized 4-lane counter-based lattice hash: pure function of (ix, iy, iz, oct, key).
#[inline]
fn philox_lattice_u32(ix: i32, iy: i32, iz: i32, oct: u32, key: [u32; 2]) -> u32 {
    let bx = ix.div_euclid(4) as u32;
    let lane = ix.rem_euclid(4) as usize;
    philox4x32_10([bx, iy as u32, iz as u32, oct], key)[lane]
}

/// 3D gradient noise in Q16, eight hashed corners.
fn p3_grad3_q16(x_q16: i32, y_q16: i32, z_q16: i32, key: [u32; 2]) -> i64 {
    let cell = [x_q16 >> 16, y_q16 >> 16, z_q16 >> 16];
    let f = [x_q16, y_q16, z_q16].map(|v| i64::from(v & 0xFFFF));
    let u = f.map(|t| i64::from(fade_q16(t as i32)));
    let mut n: [i64; 8] = std::array::from_fn(|k| {
        let d = [k & 1, (k >> 1) & 1, k >> 2];
        let h = philox_lattice_u32(cell[0] + d[0] as i32, cell[1] + d[1] as i32, cell[2] + d[2] as i32, 0x6D03, key);
        grad3_dot_q16(h, f[0] - ((d[0] as i64) << 16), f[1] - ((d[1] as i64) << 16), f[2] - ((d[2] as i64) << 16))
    });
    for (axis, &t) in u.iter().enumerate() {
        for i in 0..4 >> axis {
            n[i] = n[2 * i] + (((n[2 * i + 1] - n[2 * i]) * t) >> 16);
        }
    }
    n[0]
}

/// Analytic Q16.16 3D periodic Bridson curl (nabla x Psi) in a single lattice traversal.
/// Guarantees exact periodicity modulo `period` across all 3 axes and divergence-free field.
pub fn eval_periodic_curl3_analytic_q16(
    x_q16: i32,
    y_q16: i32,
    z_q16: i32,
    period: i32,
    key: [u32; 2],
) -> [i32; 3] {
    let p = period.max(4);
    let ix0 = (x_q16 >> 16).rem_euclid(p);
    let iy0 = (y_q16 >> 16).rem_euclid(p);
    let iz0 = (z_q16 >> 16).rem_euclid(p);
    let ix1 = (ix0 + 1).rem_euclid(p);
    let iy1 = (iy0 + 1).rem_euclid(p);
    let iz1 = (iz0 + 1).rem_euclid(p);

    let fx = (x_q16 & 0xFFFF) as i64;
    let fy = (y_q16 & 0xFFFF) as i64;
    let fz = (z_q16 & 0xFFFF) as i64;
    let ux = fade_q16(fx as i32) as i64;
    let uy = fade_q16(fy as i32) as i64;
    let uz = fade_q16(fz as i32) as i64;
    let dux = fade_deriv_q16(fx as i32) as i64;
    let duy = fade_deriv_q16(fy as i32) as i64;
    let duz = fade_deriv_q16(fz as i32) as i64;

    // Single amortized 8-corner Philox traversal produces all 3 potential components (lanes 0, 1, 2)!
    let c000 = philox4x32_10([ix0 as u32, iy0 as u32, iz0 as u32, 0xC001], key);
    let c100 = philox4x32_10([ix1 as u32, iy0 as u32, iz0 as u32, 0xC001], key);
    let c010 = philox4x32_10([ix0 as u32, iy1 as u32, iz0 as u32, 0xC001], key);
    let c110 = philox4x32_10([ix1 as u32, iy1 as u32, iz0 as u32, 0xC001], key);
    let c001 = philox4x32_10([ix0 as u32, iy0 as u32, iz1 as u32, 0xC001], key);
    let c101 = philox4x32_10([ix1 as u32, iy0 as u32, iz1 as u32, 0xC001], key);
    let c011 = philox4x32_10([ix0 as u32, iy1 as u32, iz1 as u32, 0xC001], key);
    let c111 = philox4x32_10([ix1 as u32, iy1 as u32, iz1 as u32, 0xC001], key);

    let mut dpsi = [[0i64; 3]; 3]; // dpsi[comp][axis]
    for comp in 0..3 {
        let g = [
            grad3_vec_q16(c000[comp]),
            grad3_vec_q16(c100[comp]),
            grad3_vec_q16(c010[comp]),
            grad3_vec_q16(c110[comp]),
            grad3_vec_q16(c001[comp]),
            grad3_vec_q16(c101[comp]),
            grad3_vec_q16(c011[comp]),
            grad3_vec_q16(c111[comp]),
        ];
        let mut n = [0i64; 8];
        let dxs = [fx, fx - 65_536];
        let dys = [fy, fy - 65_536];
        let dzs = [fz, fz - 65_536];
        for iz_b in 0..2 {
            for iy_b in 0..2 {
                for ix_b in 0..2 {
                    let k = (iz_b << 2) | (iy_b << 1) | ix_b;
                    n[k] = (g[k].0 * dxs[ix_b] + g[k].1 * dys[iy_b] + g[k].2 * dzs[iz_b]) >> 16;
                }
            }
        }
        let lerp = |a: i64, b: i64, t: i64| a + (((b - a) * t) >> 16);
        let trilerp_g = |idx: usize| -> i64 {
            let v = [
                if idx == 0 { g[0].0 } else if idx == 1 { g[0].1 } else { g[0].2 },
                if idx == 0 { g[1].0 } else if idx == 1 { g[1].1 } else { g[1].2 },
                if idx == 0 { g[2].0 } else if idx == 1 { g[2].1 } else { g[2].2 },
                if idx == 0 { g[3].0 } else if idx == 1 { g[3].1 } else { g[3].2 },
                if idx == 0 { g[4].0 } else if idx == 1 { g[4].1 } else { g[4].2 },
                if idx == 0 { g[5].0 } else if idx == 1 { g[5].1 } else { g[5].2 },
                if idx == 0 { g[6].0 } else if idx == 1 { g[6].1 } else { g[6].2 },
                if idx == 0 { g[7].0 } else if idx == 1 { g[7].1 } else { g[7].2 },
            ];
            let x00 = lerp(v[0], v[1], ux);
            let x10 = lerp(v[2], v[3], ux);
            let x01 = lerp(v[4], v[5], ux);
            let x11 = lerp(v[6], v[7], ux);
            lerp(lerp(x00, x10, uy), lerp(x01, x11, uy), uz)
        };

        let dx00 = n[1] - n[0];
        let dx10 = n[3] - n[2];
        let dx01 = n[5] - n[4];
        let dx11 = n[7] - n[6];
        let d_dx = trilerp_g(0) + ((lerp(lerp(dx00, dx10, uy), lerp(dx01, dx11, uy), uz) * dux) >> 16);

        let x00 = lerp(n[0], n[1], ux);
        let x10 = lerp(n[2], n[3], ux);
        let x01 = lerp(n[4], n[5], ux);
        let x11 = lerp(n[6], n[7], ux);
        let d_dy = trilerp_g(1) + ((lerp(x10 - x00, x11 - x01, uz) * duy) >> 16);

        let xy0 = lerp(x00, x10, uy);
        let xy1 = lerp(x01, x11, uy);
        let d_dz = trilerp_g(2) + (((xy1 - xy0) * duz) >> 16);

        dpsi[comp] = [d_dx, d_dy, d_dz];
    }

    // curl(Psi) = (dPsi_z/dy - dPsi_y/dz, dPsi_x/dz - dPsi_z/dx, dPsi_y/dx - dPsi_x/dy)
    [
        (dpsi[2][1] - dpsi[1][2]) as i32,
        (dpsi[0][2] - dpsi[2][0]) as i32,
        (dpsi[1][0] - dpsi[0][1]) as i32,
    ]
}

/// One pass per field over the whole tile, with fresh hashes at every corner of every pixel. The
/// fields, gradients and curl are those of v2; it also keeps Worley F2, which `NoiseSample8` cannot
/// hold. Only `fbm2` requests.
struct P3BaselineState {
    fbm_octs: Vec<i32>,          // 4 * 4096 * 4 = 65,536 B
    worley_f1_f2: Vec<i32>,      // 2 * 4096 * 4 = 32,768 B
    out_unpacked: Vec<[i32; 4]>, // 4096 * 16 = 65,536 B: fbm, F1 and cell id, F2, curl
}

impl P3BaselineState {
    fn new() -> Self {
        Self {
            fbm_octs: vec![0i32; 4 * P3_PIXELS],
            worley_f1_f2: vec![0i32; 2 * P3_PIXELS],
            out_unpacked: vec![[0i32; 4]; P3_PIXELS],
        }
    }

    fn billed_bytes(&self) -> u64 {
        (self.fbm_octs.len() * 4 + self.worley_f1_f2.len() * 4 + self.out_unpacked.len() * 16) as u64
    }

    /// Returns the number of lattice hashes.
    fn synthesize_tile(&mut self, req: &NoiseTileReq32, args: P3Args) -> Result<u64, ProcGfxError> {
        p3_validate(req, args, self.out_unpacked.len())?;
        if req.noise_kind != P3_KIND_FBM2 {
            return Err(ProcGfxError::InvalidRequest);
        }
        let key = [req.seed, args.seed_hi];
        let (w, h) = (usize::from(req.tile_w), usize::from(req.tile_h));
        let octaves = p3_octave_table(req);
        let active = usize::from(req.octaves);
        let x_at = |px: usize| req.origin_x_q16 + px as i32 * req.step_q16;
        let y_at = |py: usize| req.origin_y_q16 + py as i32 * req.step_q16;
        let mut hashes = 0u64;

        // Pass 1: one plane of 2D gradient noise per octave
        for (oct, &(freq, _)) in octaves[..active].iter().enumerate() {
            for py in 0..h {
                let wy = (i64::from(y_at(py)) * freq) >> 16;
                let (iy0, fy) = ((wy >> 16) as i32, wy & 0xFFFF);
                let uy = i64::from(fade_q16(fy as i32));
                for px in 0..w {
                    let wx = (i64::from(x_at(px)) * freq) >> 16;
                    let (ix0, fx) = ((wx >> 16) as i32, wx & 0xFFFF);
                    let ux = i64::from(fade_q16(fx as i32));
                    let corner = |dx: i32, dy: i32| {
                        let lane = philox_lattice_u32(ix0 + dx, iy0 + dy, 0, oct as u32, key);
                        let (gx, gy) = GRAD2_LUT[(lane & 15) as usize];
                        (i64::from(gx) * (fx - (i64::from(dx) << 16)) + i64::from(gy) * (fy - (i64::from(dy) << 16)))
                            >> 16
                    };
                    let (d00, d10, d01, d11) = (corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1));
                    hashes += 4;
                    let nx0 = d00 + (((d10 - d00) * ux) >> 16);
                    let nx1 = d01 + (((d11 - d01) * ux) >> 16);
                    self.fbm_octs[oct * P3_PIXELS + py * w + px] = (nx0 + (((nx1 - nx0) * uy) >> 16)) as i32;
                }
            }
        }

        // Pass 2: 2D Worley over the 9 neighbour cells
        for py in 0..h {
            let wy = y_at(py) * 2;
            for px in 0..w {
                let wx = x_at(px) * 2;
                let (mut f1, mut f2, mut best_id) = (u64::MAX, u64::MAX, 0u32);
                for dy in -1..=1i32 {
                    for dx in -1..=1i32 {
                        let cell = [((wx >> 16) + dx) as u32, ((wy >> 16) + dy) as u32, 0x5701, 0];
                        let h4 = philox4x32_10(cell, key);
                        let px_off = i64::from(h4[0] & 0xFFFF) + (i64::from(dx) << 16) - i64::from(wx & 0xFFFF);
                        let py_off = i64::from(h4[1] & 0xFFFF) + (i64::from(dy) << 16) - i64::from(wy & 0xFFFF);
                        let d2 = (px_off * px_off + py_off * py_off) as u64;
                        if d2 < f1 {
                            f2 = f1;
                            f1 = d2;
                            best_id = h4[2] & 0xFF;
                        } else if d2 < f2 {
                            f2 = d2;
                        }
                    }
                }
                hashes += 9;
                let idx = py * w + px;
                self.worley_f1_f2[idx] = (det_isqrt_u64(f1) as i32 & 0x000F_FFFF) | ((best_id as i32) << 20);
                self.worley_f1_f2[P3_PIXELS + idx] = det_isqrt_u64(f2) as i32;
            }
        }

        // Pass 3: analytic curl from 8 hashed corners, combined with the other planes
        for idx in 0..w * h {
            let fbm: i64 = (0..active)
                .map(|oct| (i64::from(self.fbm_octs[oct * P3_PIXELS + idx]) * octaves[oct].1) >> 16)
                .sum();
            let curl = eval_periodic_curl3_analytic_q16(x_at(idx % w), y_at(idx / w), P3_Z_Q16, args.period, key);
            hashes += 8;
            let [cx, cy, cz] = p3_curl_snorm8(curl).map(|v| v as u8);
            self.out_unpacked[idx] = [
                fbm as i32,
                self.worley_f1_f2[idx],
                self.worley_f1_f2[P3_PIXELS + idx],
                i32::from_le_bytes([cx, cy, cz, 0]),
            ];
        }
        Ok(hashes)
    }

    /// Sample `idx` in the format of v2.
    fn packed(&self, idx: usize) -> NoiseSample8 {
        let [fbm, f1_id, _, curl] = self.out_unpacked[idx];
        let [cx, cy, cz, _] = curl.to_le_bytes().map(|b| b as i8);
        NoiseSample8 {
            fbm_q15: p3_q16_to_q15(i64::from(fbm)),
            worley_f1_q12: ((f1_id & 0x000F_FFFF) >> 4).min(65_535) as u16,
            curl_xyz_snorm8: [cx, cy, cz],
            worley_cell_id: (f1_id >> 20) as u8,
        }
    }
}

struct P3V2State {
    out_packed: Vec<NoiseSample8>, // 4096 * 8 = 32,768 B
    soa_scratch: [i32; 1024],      // 4,096 B L1D-hot SoA-8 tile scratch
}

impl P3V2State {
    fn new() -> Self {
        Self {
            out_packed: vec![NoiseSample8::default(); P3_PIXELS],
            soa_scratch: [0i32; 1024],
        }
    }

    fn billed_bytes(&self) -> u64 {
        (self.out_packed.len() * size_of::<NoiseSample8>() + self.soa_scratch.len() * 4) as u64
    }

    /// Evaluates an arbitrary rectangular sub-region `(x0..x0+rw, y0..y0+rh)` into `out_packed`.
    /// Pure function of coordinates -> guaranteed W=1 == W=4 == W=8 bit-identical output!
    /// `fbm_q15` holds the field that `noise_kind` names; Worley F1, its cell id and the curl are always
    /// there. `octaves`, `gain_q15` and `lacunarity_q16` shape `fbm2` and `ridged2`.
    /// Returns the number of lattice hashes. A request outside the limits is refused before any write.
    fn eval_region(
        &mut self,
        req: &NoiseTileReq32,
        args: P3Args,
        x0: usize,
        y0: usize,
        rw: usize,
        rh: usize,
    ) -> Result<u64, ProcGfxError> {
        let first = p3_validate(req, args, self.out_packed.len())?;
        let full_w = usize::from(req.tile_w);
        if x0 + rw > full_w || y0 + rh > usize::from(req.tile_h) {
            return Err(ProcGfxError::InvalidRequest);
        }
        let key = [req.seed, args.seed_hi];
        let kind = req.noise_kind;
        let step = req.step_q16;
        let z_q16 = P3_Z_Q16;
        let period = args.period;
        // Lattice noise on the 2D grid: one octave at full amplitude, a sum of octaves, or none.
        let mut octaves = p3_octave_table(req);
        let active = match kind {
            P3_KIND_FBM2 | P3_KIND_RIDGED2 => usize::from(req.octaves),
            P3_KIND_VALUE2 | P3_KIND_GRAD2 => 1,
            _ => 0,
        };
        if active == 1 && matches!(kind, P3_KIND_VALUE2 | P3_KIND_GRAD2) {
            octaves[0].1 = 1 << 16;
        }
        let mut hash_ops = 0u64;

        // Process in L1D-hot 16x16 micro-tiles, 8-wide SoA-8 horizontal lanes
        let mut ty = y0;
        while ty < y0 + rh {
            let th = (y0 + rh - ty).min(16);
            let mut tx = x0;
            while tx < x0 + rw {
                let tw = (x0 + rw - tx).min(16);

                // Precompute Worley cell features for this micro-tile's 2x-scaled cell span into soa_scratch
                let wx_min = (req.origin_x_q16 + (tx as i32) * step) * 2;
                let wx_max = (req.origin_x_q16 + ((tx + tw - 1) as i32) * step) * 2;
                let wy_min = (req.origin_y_q16 + (ty as i32) * step) * 2;
                let wy_max = (req.origin_y_q16 + ((ty + th - 1) as i32) * step) * 2;
                let cx0 = (wx_min >> 16) - 1;
                let cx1 = (wx_max >> 16) + 1;
                let cy0 = (wy_min >> 16) - 1;
                let cy1 = (wy_max >> 16) + 1;
                let span_x = (cx1 - cx0 + 1) as usize;
                let span_y = (cy1 - cy0 + 1) as usize;
                for sy in 0..span_y {
                    let cy = cy0 + sy as i32;
                    for sx in 0..span_x {
                        let cx = cx0 + sx as i32;
                        let h4 = philox4x32_10([cx as u32, cy as u32, 0x5701, 0], key);
                        let base = (sy * span_x + sx) * 3;
                        self.soa_scratch[base] = (h4[0] & 0xFFFF) as i32;
                        self.soa_scratch[base + 1] = (h4[1] & 0xFFFF) as i32;
                        self.soa_scratch[base + 2] = (h4[2] & 0xFF) as i32;
                        hash_ops += 1;
                    }
                }

                // Process rows in 8-wide SoA-8 strips
                for ly in 0..th {
                    let py = ty + ly;
                    let wy_base = req.origin_y_q16 + (py as i32) * step;

                    // Precompute row iy/fy/uy for all octaves ONCE per row
                    let mut oct_iy = [0i32; 4];
                    let mut oct_fy = [0i64; 4];
                    let mut oct_uy = [0i64; 4];
                    for oct in 0..active {
                        let wy = (i64::from(wy_base) * octaves[oct].0) >> 16;
                        oct_iy[oct] = (wy >> 16) as i32;
                        oct_fy[oct] = wy & 0xFFFF;
                        oct_uy[oct] = fade_q16(oct_fy[oct] as i32) as i64;
                    }

                    let mut lx = 0usize;
                    while lx < tw {
                        let lanes = (tw - lx).min(8);
                        let mut fbm_acc = [0i64; 8];

                        // Fused SoA-8 octaves with amortized 4-lane Philox + 16-entry LUT (0 trig!)
                        for oct in 0..active {
                            let iy0 = oct_iy[oct];
                            let fy = oct_fy[oct];
                            let uy = oct_uy[oct];
                            let (freq, amp) = octaves[oct];
                            let mut cached_bx = i32::MIN;
                            let mut row0_lanes = [0u32; 4];
                            let mut row1_lanes = [0u32; 4];
                            let mut cached_bx1 = i32::MIN;
                            let mut row0_lanes1 = [0u32; 4];
                            let mut row1_lanes1 = [0u32; 4];

                            for l in 0..lanes {
                                let px = tx + lx + l;
                                let wx = (i64::from(req.origin_x_q16 + (px as i32) * step) * freq) >> 16;
                                let ix0 = (wx >> 16) as i32;
                                let ix1 = ix0 + 1;
                                let fx = wx & 0xFFFF;
                                let ux = fade_q16(fx as i32) as i64;

                                let bx0 = ix0.div_euclid(4);
                                if bx0 != cached_bx {
                                    row0_lanes = philox4x32_10([bx0 as u32, iy0 as u32, 0, oct as u32], key);
                                    row1_lanes = philox4x32_10([bx0 as u32, (iy0 + 1) as u32, 0, oct as u32], key);
                                    cached_bx = bx0;
                                    hash_ops += 2;
                                }
                                let bx1 = ix1.div_euclid(4);
                                let (h10, h11) = if bx1 == cached_bx {
                                    let l1 = ix1.rem_euclid(4) as usize;
                                    (row0_lanes[l1], row1_lanes[l1])
                                } else {
                                    if bx1 != cached_bx1 {
                                        row0_lanes1 = philox4x32_10([bx1 as u32, iy0 as u32, 0, oct as u32], key);
                                        row1_lanes1 = philox4x32_10([bx1 as u32, (iy0 + 1) as u32, 0, oct as u32], key);
                                        cached_bx1 = bx1;
                                        hash_ops += 2;
                                    }
                                    let l1 = ix1.rem_euclid(4) as usize;
                                    (row0_lanes1[l1], row1_lanes1[l1])
                                };
                                let l0 = ix0.rem_euclid(4) as usize;
                                let h00 = row0_lanes[l0];
                                let h01 = row1_lanes[l0];

                                let (d00, d10, d01, d11) = if kind == P3_KIND_VALUE2 {
                                    let value = |h: u32| (i64::from(h & 0xFFFF) - 32_768) * 2;
                                    (value(h00), value(h10), value(h01), value(h11))
                                } else {
                                    let (g00x, g00y) = GRAD2_LUT[(h00 & 15) as usize];
                                    let (g10x, g10y) = GRAD2_LUT[(h10 & 15) as usize];
                                    let (g01x, g01y) = GRAD2_LUT[(h01 & 15) as usize];
                                    let (g11x, g11y) = GRAD2_LUT[(h11 & 15) as usize];
                                    (
                                        (g00x as i64 * fx + g00y as i64 * fy) >> 16,
                                        (g10x as i64 * (fx - 65_536) + g10y as i64 * fy) >> 16,
                                        (g01x as i64 * fx + g01y as i64 * (fy - 65_536)) >> 16,
                                        (g11x as i64 * (fx - 65_536) + g11y as i64 * (fy - 65_536)) >> 16,
                                    )
                                };
                                let nx0 = d00 + (((d10 - d00) * ux) >> 16);
                                let nx1 = d01 + (((d11 - d01) * ux) >> 16);
                                let mut v = nx0 + (((nx1 - nx0) * uy) >> 16);
                                if kind == P3_KIND_RIDGED2 {
                                    let ridge = (65_536 - v.abs()).max(0);
                                    v = (ridge * ridge) >> 16;
                                }
                                fbm_acc[l] += (v * amp) >> 16;
                            }
                        }

                        // Worley (cached tile cell features + 1 det_isqrt_u64/px) + Analytic 3D periodic curl
                        let wy2 = wy_base * 2;
                        let wcy = wy2 >> 16;
                        let wfy = (wy2 & 0xFFFF) as i64;
                        let curl_iy0 = (wy_base >> 16).rem_euclid(period);
                        let curl_iy1 = (curl_iy0 + 1).rem_euclid(period);
                        let curl_iz0 = (z_q16 >> 16).rem_euclid(period);
                        let curl_iz1 = (curl_iz0 + 1).rem_euclid(period);
                        let cfy = (wy_base & 0xFFFF) as i64;
                        let cfz = (z_q16 & 0xFFFF) as i64;
                        let cuy = fade_q16(cfy as i32) as i64;
                        let cuz = fade_q16(cfz as i32) as i64;
                        let cduy = fade_deriv_q16(cfy as i32) as i64;
                        let cduz = fade_deriv_q16(cfz as i32) as i64;

                        let mut cached_curl_ix0 = i32::MIN;
                        let mut c_corners = [[0u32; 4]; 8];

                        for l in 0..lanes {
                            let px = tx + lx + l;
                            let wx_base = req.origin_x_q16 + (px as i32) * step;

                            // Cached-feature Worley: squared distance in loop, single isqrt after!
                            let wx2 = wx_base * 2;
                            let wcx = wx2 >> 16;
                            let wfx = (wx2 & 0xFFFF) as i64;
                            let mut d2_min = u64::MAX;
                            let mut d2_second = u64::MAX;
                            let mut best_id = 0u8;
                            for dy in -1..=1 {
                                let sy = (wcy + dy - cy0) as usize;
                                for dx in -1..=1 {
                                    let sx = (wcx + dx - cx0) as usize;
                                    let base = (sy * span_x + sx) * 3;
                                    let px_off = (self.soa_scratch[base] as i64) + (dx as i64) * 65_536 - wfx;
                                    let py_off = (self.soa_scratch[base + 1] as i64) + (dy as i64) * 65_536 - wfy;
                                    let d2 = (px_off * px_off + py_off * py_off) as u64;
                                    if d2 < d2_min {
                                        d2_second = d2_min;
                                        d2_min = d2;
                                        best_id = self.soa_scratch[base + 2] as u8;
                                    } else if d2 < d2_second {
                                        d2_second = d2;
                                    }
                                }
                            }
                            let f1_q16 = det_isqrt_u64(d2_min);
                            let worley_f1_q12 = ((f1_q16 >> 4).min(65_535)) as u16;

                            // Single-pass analytic 3D periodic curl reusing lattice cell hashes across adjacent pixels
                            let cix0 = (wx_base >> 16).rem_euclid(period);
                            if cix0 != cached_curl_ix0 {
                                let cix1 = (cix0 + 1).rem_euclid(period);
                                c_corners[0] = philox4x32_10([cix0 as u32, curl_iy0 as u32, curl_iz0 as u32, 0xC001], key);
                                c_corners[1] = philox4x32_10([cix1 as u32, curl_iy0 as u32, curl_iz0 as u32, 0xC001], key);
                                c_corners[2] = philox4x32_10([cix0 as u32, curl_iy1 as u32, curl_iz0 as u32, 0xC001], key);
                                c_corners[3] = philox4x32_10([cix1 as u32, curl_iy1 as u32, curl_iz0 as u32, 0xC001], key);
                                c_corners[4] = philox4x32_10([cix0 as u32, curl_iy0 as u32, curl_iz1 as u32, 0xC001], key);
                                c_corners[5] = philox4x32_10([cix1 as u32, curl_iy0 as u32, curl_iz1 as u32, 0xC001], key);
                                c_corners[6] = philox4x32_10([cix0 as u32, curl_iy1 as u32, curl_iz1 as u32, 0xC001], key);
                                c_corners[7] = philox4x32_10([cix1 as u32, curl_iy1 as u32, curl_iz1 as u32, 0xC001], key);
                                cached_curl_ix0 = cix0;
                                hash_ops += 8;
                            }
                            let cfx = (wx_base & 0xFFFF) as i64;
                            let cux = fade_q16(cfx as i32) as i64;
                            let cdux = fade_deriv_q16(cfx as i32) as i64;
                            let curl_q16 = eval_curl_from_corners(
                                &c_corners, cfx, cfy, cfz, cux, cuy, cuz, cdux, cduy, cduz,
                            );

                            let field_q16 = match kind {
                                P3_KIND_GRAD3 => {
                                    hash_ops += 8;
                                    p3_grad3_q16(wx_base, wy_base, z_q16, key)
                                }
                                P3_KIND_WORLEY2_F1 => f1_q16 as i64,
                                P3_KIND_WORLEY2_F2 => det_isqrt_u64(d2_second) as i64,
                                P3_KIND_CURL3 => i64::from(curl_q16[0]) >> 1, // +-2 maps to full scale
                                _ => fbm_acc[l],
                            };
                            self.out_packed[first + py * full_w + px] = NoiseSample8 {
                                fbm_q15: p3_q16_to_q15(field_q16),
                                worley_f1_q12,
                                curl_xyz_snorm8: p3_curl_snorm8(curl_q16),
                                worley_cell_id: best_id,
                            };
                        }
                        lx += lanes;
                    }
                }
                tx += tw;
            }
            ty += th;
        }
        Ok(hash_ops)
    }

    fn digest_output(&self) -> u64 {
        let mut h = Fnv1a64::new();
        for s in &self.out_packed {
            h.write_u16(s.fbm_q15 as u16);
            h.write_u16(s.worley_f1_q12);
            h.write_u8(s.curl_xyz_snorm8[0] as u8);
            h.write_u8(s.curl_xyz_snorm8[1] as u8);
            h.write_u8(s.curl_xyz_snorm8[2] as u8);
            h.write_u8(s.worley_cell_id);
        }
        h.finish()
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn eval_curl_from_corners(
    c: &[[u32; 4]; 8],
    fx: i64,
    fy: i64,
    fz: i64,
    ux: i64,
    uy: i64,
    uz: i64,
    dux: i64,
    duy: i64,
    duz: i64,
) -> [i32; 3] {
    let dxs = [fx, fx - 65_536];
    let dys = [fy, fy - 65_536];
    let dzs = [fz, fz - 65_536];
    let lerp = |a: i64, b: i64, t: i64| a + (((b - a) * t) >> 16);
    let mut dpsi = [[0i64; 3]; 3];
    for comp in 0..3 {
        let mut g = [(0i64, 0i64, 0i64); 8];
        let mut n = [0i64; 8];
        for k in 0..8 {
            g[k] = grad3_vec_q16(c[k][comp]);
            n[k] = (g[k].0 * dxs[k & 1] + g[k].1 * dys[(k >> 1) & 1] + g[k].2 * dzs[(k >> 2) & 1]) >> 16;
        }
        let gx = lerp(
            lerp(lerp(g[0].0, g[1].0, ux), lerp(g[2].0, g[3].0, ux), uy),
            lerp(lerp(g[4].0, g[5].0, ux), lerp(g[6].0, g[7].0, ux), uy),
            uz,
        );
        let gy = lerp(
            lerp(lerp(g[0].1, g[1].1, ux), lerp(g[2].1, g[3].1, ux), uy),
            lerp(lerp(g[4].1, g[5].1, ux), lerp(g[6].1, g[7].1, ux), uy),
            uz,
        );
        let gz = lerp(
            lerp(lerp(g[0].2, g[1].2, ux), lerp(g[2].2, g[3].2, ux), uy),
            lerp(lerp(g[4].2, g[5].2, ux), lerp(g[6].2, g[7].2, ux), uy),
            uz,
        );
        let d_dx = gx
            + ((lerp(lerp(n[1] - n[0], n[3] - n[2], uy), lerp(n[5] - n[4], n[7] - n[6], uy), uz) * dux) >> 16);
        let x00 = lerp(n[0], n[1], ux);
        let x10 = lerp(n[2], n[3], ux);
        let x01 = lerp(n[4], n[5], ux);
        let x11 = lerp(n[6], n[7], ux);
        let d_dy = gy + ((lerp(x10 - x00, x11 - x01, uz) * duy) >> 16);
        let xy0 = lerp(x00, x10, uy);
        let xy1 = lerp(x01, x11, uy);
        let d_dz = gz + (((xy1 - xy0) * duz) >> 16);
        dpsi[comp] = [d_dx, d_dy, d_dz];
    }
    [
        (dpsi[2][1] - dpsi[1][2]) as i32,
        (dpsi[0][2] - dpsi[2][0]) as i32,
        (dpsi[1][0] - dpsi[0][1]) as i32,
    ]
}

fn p3_default_req() -> NoiseTileReq32 {
    NoiseTileReq32 {
        seed: MASTER_SEED as u32,
        origin_x_q16: 3 * Q16_ONE,
        origin_y_q16: 5 * Q16_ONE,
        step_q16: 4_096, // 1/16 lattice unit per pixel -> 4 lattice spans across 64px
        tile_w: P3_W as u16,
        tile_h: P3_H as u16,
        noise_kind: P3_KIND_FBM2,
        octaves: 4,
        gain_q15: 16_384,
        lacunarity_q16: 131_072,
        out_offset_bytes: 0,
    }
}

fn p3_default_args() -> P3Args {
    P3Args {
        seed_hi: (MASTER_SEED >> 32) as u32,
        period: P3_CURL_PERIOD,
    }
}

fn run_p3() -> KernelResult {
    let req = p3_default_req();
    let args = p3_default_args();
    let mut base = P3BaselineState::new();
    let mut v2 = P3V2State::new();

    let (base_us, v2_us, _, _) = measure_pair_us(
        2,
        6,
        || {
            base.synthesize_tile(&req, args).expect("the default request is valid");
            base.out_unpacked[0][0] as u64
        },
        || {
            v2.eval_region(&req, args, 0, 0, P3_W, P3_H).expect("the default request is valid");
            v2.out_packed[0].fbm_q15 as u64
        },
    );
    let baseline_work = base.synthesize_tile(&req, args).expect("the default request is valid");
    let v2_work = v2.eval_region(&req, args, 0, 0, P3_W, P3_H).expect("the default request is valid");
    let digest = v2.digest_output();

    // Verify exact parity of all four channels + W=1 == W=4 == W=8 worker invariance
    let mut v2_w8 = P3V2State::new();
    let chunk_order: [(usize, usize); 16] = [
        (48, 48), (0, 16), (32, 0), (16, 48),
        (16, 0), (48, 16), (0, 48), (32, 32),
        (0, 0), (32, 16), (16, 32), (48, 0),
        (48, 32), (16, 16), (0, 32), (32, 48),
    ];
    for &(cx, cy) in &chunk_order {
        v2_w8.eval_region(&req, args, cx, cy, 16, 16).expect("the default request is valid");
    }
    let worker_inv_ok = v2_w8.digest_output() == digest;

    let parity_ok = (0..P3_PIXELS).all(|i| base.packed(i) == v2.out_packed[i]);

    let baseline_bytes = base.billed_bytes();
    let v2_bytes = v2.billed_bytes();
    let invariant_ok = worker_inv_ok && parity_ok;

    KernelResult {
        id: "P3",
        name: "proc_det_noise_soa_v2",
        subsystem: "KernelMath/D15/D17",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work,
        v2_work,
        work_reduction_pct: reduction_pct(baseline_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok,
        notes: format!(
            "Philox4x32-10 SoA-8, W=1==8={worker_inv_ok}, FBM/Worley/curl parity={parity_ok}, P=32 curl, NoiseSample8 has no F2"
        ),
    }
}

// ============================================================================
// P4: proc_tex_graph_tile_eval_v2 (D17 / Stage.render / SC11)
// ============================================================================

const P4_W: usize = 128;
const P4_H: usize = 128;
const P4_PIXELS: usize = P4_W * P4_H; // 16,384
const P4_TILE: usize = 16;
const P4_TILES_X: usize = P4_W / P4_TILE; // 8
const P4_TILES_Y: usize = P4_H / P4_TILE; // 8

// TexOp16 opcodes
const OP_COORD_X: u8 = 1;
const OP_COORD_Y: u8 = 2;
const OP_NOISE2D: u8 = 3;
const OP_ADD_SCALED: u8 = 4;
const OP_MIX: u8 = 5;
const OP_SMOOTHSTEP: u8 = 6;
const OP_MUL_ADD: u8 = 7;
const OP_CLAMP01: u8 = 8;
const OP_LERP_MASK: u8 = 9;
const OP_SOBEL4: u8 = 10;
const OP_REMAP: u8 = 11;
const OP_PACK_RGBA8: u8 = 12;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct AstNode20 {
    opcode: u8,
    src_a: i16,
    src_b: i16,
    src_c: i16,
    imm0_q16: i32,
    imm1_q16: i32,
    seed: u32,
}

const _: () = assert!(size_of::<AstNode20>() == 20);

/// Fast pure-integer Q16.16 2D value noise in [0, 65536] (shared identically by P4 baseline and v2).
#[inline]
fn p4_value_noise_q16(u_q16: i32, v_q16: i32, freq: i32, seed: u32) -> i32 {
    let x = ((u_q16 as i64) * (freq as i64)) as i32;
    let y = ((v_q16 as i64) * (freq as i64)) as i32;
    let ix = x >> 16;
    let iy = y >> 16;
    let fx = (x & 0xFFFF) as i64;
    let fy = (y & 0xFFFF) as i64;
    let ux = fade_q16(fx as i32) as i64;
    let uy = fade_q16(fy as i32) as i64;
    let key = [0x4444_0000 ^ seed, 0x5A99_0004];
    let v00 = (philox_lattice_u32(ix, iy, 0, seed, key) & 0xFFFF) as i64;
    let v10 = (philox_lattice_u32(ix + 1, iy, 0, seed, key) & 0xFFFF) as i64;
    let v01 = (philox_lattice_u32(ix, iy + 1, 0, seed, key) & 0xFFFF) as i64;
    let v11 = (philox_lattice_u32(ix + 1, iy + 1, 0, seed, key) & 0xFFFF) as i64;
    let nx0 = v00 + (((v10 - v00) * ux) >> 16);
    let nx1 = v01 + (((v11 - v01) * ux) >> 16);
    (nx0 + (((nx1 - nx0) * uy) >> 16)) as i32
}

#[inline]
fn p4_smoothstep_q16(x: i32, lo: i32, hi: i32) -> i32 {
    if x <= lo {
        return 0;
    }
    if x >= hi {
        return Q16_ONE;
    }
    let [x, lo, hi] = [x, lo, hi].map(i64::from); // lo < x < hi
    let t = ((x - lo) << 16) / (hi - lo);
    fade_q16(t as i32)
}

#[inline]
fn p4_q16_to_u8(v: i32) -> u8 {
    let c = v.clamp(0, Q16_ONE) as i64;
    ((c * 255 + 32_768) >> 16).clamp(0, 255) as u8
}

#[inline]
fn p4_pack_rgba8(r: i32, g: i32, b: i32, a: i32) -> u32 {
    (p4_q16_to_u8(r) as u32)
        | ((p4_q16_to_u8(g) as u32) << 8)
        | ((p4_q16_to_u8(b) as u32) << 16)
        | ((p4_q16_to_u8(a) as u32) << 24)
}

fn p4_build_24_node_ast() -> Vec<AstNode20> {
    let mk = |opcode, src_a, src_b, src_c, imm0_q16, imm1_q16, seed| AstNode20 {
        opcode,
        src_a,
        src_b,
        src_c,
        imm0_q16,
        imm1_q16,
        seed,
    };
    vec![
        mk(OP_COORD_X, -1, -1, -1, 0, 0, 0),                       // 0: CoordX
        mk(OP_COORD_Y, -1, -1, -1, 0, 0, 0),                       // 1: CoordY
        mk(OP_NOISE2D, 0, 1, -1, 3, 0, 11),                        // 2: WarpNoiseX
        mk(OP_NOISE2D, 0, 1, -1, 3, 0, 12),                        // 3: WarpNoiseY
        mk(OP_ADD_SCALED, 0, 2, -1, 6_144, 0, 0),                  // 4: WarpX
        mk(OP_ADD_SCALED, 1, 3, -1, 6_144, 0, 0),                  // 5: WarpY
        mk(OP_NOISE2D, 4, 5, -1, 2, 0, 13),                        // 6: FbmOct0
        mk(OP_NOISE2D, 4, 5, -1, 4, 0, 14),                        // 7: FbmOct1
        mk(OP_MIX, 6, 7, -1, 18_000, 0, 0),                        // 8: Height (shared!)
        mk(OP_SMOOTHSTEP, 8, -1, -1, 31_000, 34_500, 0),           // 9: Mask (~65% solid 0/1 tiles)
        // StoneBranch (10..14)
        mk(OP_NOISE2D, 4, 5, -1, 16, 0, 21),                       // 10: StoneGrain
        mk(OP_NOISE2D, 0, 1, -1, 8, 0, 22),                        // 11: StoneVein
        mk(OP_MIX, 10, 11, -1, 22_938, 0, 0),                      // 12: StoneLuma
        mk(OP_MUL_ADD, 12, -1, -1, 36_045, 16_384, 0),             // 13: StoneTint
        mk(OP_CLAMP01, 13, -1, -1, 0, Q16_ONE, 0),                 // 14: StoneOut
        // MossBranch (15..19)
        mk(OP_NOISE2D, 4, 5, -1, 16, 0, 31),                       // 15: MossFuzz
        mk(OP_NOISE2D, 0, 1, -1, 12, 0, 32),                       // 16: MossPatch
        mk(OP_MIX, 15, 16, -1, 29_491, 0, 0),                      // 17: MossLuma
        mk(OP_MUL_ADD, 17, -1, -1, 32_768, 22_938, 0),             // 18: MossTint
        mk(OP_CLAMP01, 18, -1, -1, 0, Q16_ONE, 0),                 // 19: MossOut
        // Output stage (20..23)
        mk(OP_LERP_MASK, 14, 19, 9, 0, 0, 0),                      // 20: Albedo
        mk(OP_SOBEL4, 8, -1, -1, 0, 0, 0),                         // 21: SobelNormal
        mk(OP_REMAP, 8, -1, -1, 55_706, -29_491, 0),               // 22: Roughness
        mk(OP_PACK_RGBA8, 20, 21, 9, 22, 0, 0),                    // 23: PackRgba8
    ]
}

/// Operands that an opcode reads.
fn p4_operand_count(opcode: u8) -> Option<usize> {
    match opcode {
        OP_COORD_X | OP_COORD_Y => Some(0),
        OP_SMOOTHSTEP | OP_MUL_ADD | OP_CLAMP01 | OP_SOBEL4 | OP_REMAP => Some(1),
        OP_NOISE2D | OP_ADD_SCALED | OP_MIX => Some(2),
        OP_LERP_MASK => Some(3),
        OP_PACK_RGBA8 => Some(4),
        _ => None,
    }
}

/// Result of one operation at a texel, for every opcode that needs no neighbour and writes no output.
#[inline]
fn p4_apply(opcode: u8, src: [i32; 3], imm: [i32; 2], seed: u32, x: usize, y: usize) -> i32 {
    let [a, b, c] = src.map(i64::from);
    let [imm0, imm1] = imm.map(i64::from);
    match opcode {
        OP_COORD_X => ((x as i32) << 16) / (P4_W as i32),
        OP_COORD_Y => ((y as i32) << 16) / (P4_H as i32),
        OP_NOISE2D => p4_value_noise_q16(src[0], src[1], imm[0], seed),
        OP_ADD_SCALED => (a + ((b * imm0) >> 16)) as i32,
        OP_MIX => (a + (((b - a) * imm0) >> 16)) as i32,
        OP_SMOOTHSTEP => p4_smoothstep_q16(src[0], imm[0], imm[1]),
        OP_MUL_ADD => (((a * imm0) >> 16) + imm1) as i32,
        OP_CLAMP01 => src[0].clamp(0, Q16_ONE),
        OP_LERP_MASK => (a + (((b - a) * c) >> 16)) as i32,
        OP_REMAP => (imm0 + ((a * imm1) >> 16)).clamp(0, i64::from(Q16_ONE)) as i32,
        _ => unreachable!("opcode {opcode} is not a texel operation"),
    }
}

#[inline]
fn p4_sobel(left: i32, right: i32, down: i32, up: i32) -> i32 {
    let [left, right, down, up] = [left, right, down, up].map(i64::from);
    (((right - left) + (up - down)) * 2 + 32_768).clamp(0, i64::from(Q16_ONE)) as i32
}

/// Neighbour texels of the Sobel operator, clamped to the image: left, right, down, up.
#[inline]
fn p4_sobel_taps(x: usize, y: usize) -> [(usize, usize); 4] {
    [
        (x.saturating_sub(1), y),
        ((x + 1).min(P4_W - 1), y),
        (x, y.saturating_sub(1)),
        (x, (y + 1).min(P4_H - 1)),
    ]
}

const P4_HEIGHT_NODE: usize = 8;
const P4_SOBEL_NODE: usize = 21;
const P4_PACK_NODE: usize = 23;

/// The 24 nodes once per texel in topological order. The Sobel channel follows in a second pass over
/// the finished height plane.
struct P4BaselineState {
    ast: Vec<AstNode20>,    // 24 * 20 = 480 B (zero unused padding)
    height_plane: Vec<i32>, // 65,536 B
    out_rgba8: Vec<u32>,    // 65,536 B
}

impl P4BaselineState {
    fn new() -> Self {
        Self {
            ast: p4_build_24_node_ast(),
            height_plane: vec![0i32; P4_PIXELS],
            out_rgba8: vec![0u32; P4_PIXELS],
        }
    }

    fn billed_bytes(&self) -> u64 {
        (self.ast.len() * size_of::<AstNode20>() + (self.height_plane.len() + self.out_rgba8.len()) * 4) as u64
    }

    fn evaluate_full(&mut self) -> (u64, u64) {
        let pack = self.ast[P4_PACK_NODE];
        for idx in 0..P4_PIXELS {
            let mut vals = [0i32; P4_PACK_NODE];
            for (i, n) in self.ast[..P4_PACK_NODE].iter().enumerate() {
                if i != P4_SOBEL_NODE {
                    let src = [n.src_a, n.src_b, n.src_c].map(|s| if s < 0 { 0 } else { vals[s as usize] });
                    vals[i] = p4_apply(n.opcode, src, [n.imm0_q16, n.imm1_q16], n.seed, idx % P4_W, idx / P4_W);
                }
            }
            self.height_plane[idx] = vals[P4_HEIGHT_NODE];
            let [r, b, a] = [i32::from(pack.src_a), i32::from(pack.src_c), pack.imm0_q16].map(|s| vals[s as usize]);
            self.out_rgba8[idx] = p4_pack_rgba8(r, 0, b, a);
        }
        for idx in 0..P4_PIXELS {
            let taps = p4_sobel_taps(idx % P4_W, idx / P4_W);
            let [l, r, d, u] = taps.map(|(x, y)| self.height_plane[y * P4_W + x]);
            self.out_rgba8[idx] |= u32::from(p4_q16_to_u8(p4_sobel(l, r, d, u))) << 8;
        }
        let mut h = Fnv1a64::new();
        h.write_u32_slice(&self.out_rgba8);
        (h.finish(), (self.ast.len() * P4_PIXELS) as u64)
    }
}

/// Bits 24.. of `TexOp16::flags_aux`, set by the compiler.
const P4_TAG_ONLY_A: u32 = 1 << 24; // used by nothing but operand a of the masked LERP
const P4_TAG_ONLY_B: u32 = 1 << 25; // the same for operand b
const P4_TAG_MASK: u32 = 1 << 26; // SMOOTHSTEP that is the mask of that LERP
const P4_TAG_LERP: u32 = 1 << 27;

/// Tags for skipping a branch on tiles where the mask is constant. A graph gets them when it has
/// exactly one LERP and its mask comes from a SMOOTHSTEP.
fn p4_branch_tags(nodes: &[(u8, &[usize], i32, i32, u32)], order: &[usize]) -> Vec<u32> {
    let mut tags = vec![0u32; nodes.len()];
    let mut lerps = (0..nodes.len()).filter(|&i| nodes[i].0 == OP_LERP_MASK);
    let (Some(lerp), None) = (lerps.next(), lerps.next()) else {
        return tags;
    };
    let [a, b, mask] = [0, 1, 2].map(|i| nodes[lerp].1[i]);
    if nodes[mask].0 != OP_SMOOTHSTEP {
        return tags;
    }
    let mut users = vec![Vec::new(); nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        for &dep in n.1 {
            users[dep].push(i);
        }
    }
    // Users come later in the order, so the walk from the end sees them first.
    for (operand, other, tag) in [(a, b, P4_TAG_ONLY_A), (b, a, P4_TAG_ONLY_B)] {
        for &n in order.iter().rev() {
            let only = |&u: &usize| (u == lerp && n == operand && n != other && n != mask) || tags[u] == tag;
            if !users[n].is_empty() && users[n].iter().all(only) {
                tags[n] = tag;
            }
        }
    }
    tags[mask] |= P4_TAG_MASK;
    tags[lerp] |= P4_TAG_LERP;
    tags
}

/// Validates and compiles a DAG into `TexOp16` register bytecode: known opcodes, their exact operand
/// counts, noise seeds of 16 bits, no cycle, and at most `max_regs` live registers. The immediate of a Sobel holds the compiled
/// position of its source.
pub fn compile_tex_graph_ops(
    nodes: &[(u8, &[usize], i32, i32, u32)],
    max_regs: usize,
) -> Result<Vec<TexOp16>, ProcGfxError> {
    let n = nodes.len();
    // 3-color DFS cycle check + opcode validation
    let mut color = vec![0u8; n]; // 0=unvisited, 1=visiting, 2=done
    fn dfs(
        u: usize,
        nodes: &[(u8, &[usize], i32, i32, u32)],
        color: &mut [u8],
        order: &mut Vec<usize>,
    ) -> Result<(), ProcGfxError> {
        let operands = p4_operand_count(nodes[u].0).ok_or(ProcGfxError::InvalidOpcode)?;
        // `flags_aux` holds 16 bits of the seed.
        if nodes[u].1.len() != operands || (nodes[u].0 == OP_NOISE2D && nodes[u].4 > 0xFFFF) {
            return Err(ProcGfxError::InvalidOperands);
        }
        color[u] = 1;
        for &dep in nodes[u].1 {
            // PACK writes the image and has no value to read.
            if dep >= nodes.len() || nodes[dep].0 == OP_PACK_RGBA8 {
                return Err(ProcGfxError::InvalidOperands);
            }
            if color[dep] == 1 {
                return Err(ProcGfxError::GraphCycle);
            }
            if color[dep] == 0 {
                dfs(dep, nodes, color, order)?;
            }
        }
        color[u] = 2;
        order.push(u);
        Ok(())
    }
    let mut order = Vec::with_capacity(n);
    for i in 0..n {
        if color[i] == 0 {
            dfs(i, nodes, &mut color, &mut order)?;
        }
    }

    let tags = p4_branch_tags(nodes, &order);
    let mut position = vec![0usize; n];
    for (pos, &nid) in order.iter().enumerate() {
        position[nid] = pos;
    }

    // Liveness / register allocation check (<= max_regs simultaneously live)
    let mut last_use = vec![0usize; n];
    for (pos, &nid) in order.iter().enumerate() {
        for &dep in nodes[nid].1 {
            if pos > last_use[dep] {
                last_use[dep] = pos;
            }
        }
    }
    let mut reg_owner: Vec<Option<usize>> = vec![None; max_regs];
    let mut node_reg = vec![0u8; n];
    let mut out = Vec::with_capacity(n);

    for (pos, &nid) in order.iter().enumerate() {
        let (op, deps, imm0, imm1, aux) = nodes[nid];
        // Read input register bindings BEFORE releasing registers that expire at `pos` (in-place reuse)
        let src_a = if !deps.is_empty() { node_reg[deps[0]] } else { 0 };
        let src_b = if deps.len() > 1 { node_reg[deps[1]] } else { 0 };
        let src_c = if deps.len() > 2 { node_reg[deps[2]] as u32 } else { 0 };
        let src_d = if deps.len() > 3 { node_reg[deps[3]] as u32 } else { 0 };

        // Free registers whose last use is <= `pos` (all TexOp16 ops read operands before writing dst)
        for slot in &mut reg_owner {
            if let Some(owner) = *slot {
                if last_use[owner] <= pos {
                    *slot = None;
                }
            }
        }
        let free_r = reg_owner.iter().position(|s| s.is_none());
        let r = match free_r {
            Some(idx) => idx,
            None => return Err(ProcGfxError::RegisterOverflow),
        };
        reg_owner[r] = Some(nid);
        node_reg[nid] = r as u8;

        let packed_aux = (aux & 0xFFFF) | ((src_c & 0xF) << 16) | ((src_d & 0xF) << 20) | tags[nid];
        out.push(TexOp16 {
            opcode: op,
            dst_reg: r as u8,
            src_a,
            src_b,
            imm0_q16: if op == OP_SOBEL4 { position[deps[0]] as i32 } else { imm0 },
            imm1_q16: imm1,
            flags_aux: packed_aux,
        });
    }
    Ok(out)
}

struct P4V2State {
    ops: Vec<TexOp16>,           // 24 * 16 = 384 B (compiled via compile_tex_graph_ops)
    regs: [[i32; 256]; 8],       // 8,192 B (8 L1D-hot 16x16 Q16.16 tile registers)
    apron: [i32; 324],           // 1,296 B (18x18 Height apron for 1-pass 4-tap Sobel)
    out_rgba8: Vec<u32>,         // 16,384 * 4 = 65,536 B
    skipped_branch_tiles: usize,
}

impl P4V2State {
    fn new() -> Self {
        Self::from_ast(&p4_build_24_node_ast())
            .expect("24-node PBR texture graph must compile within 8 tile registers")
    }

    /// Compiles a graph that ends in one PACK_RGBA8 node.
    fn from_ast(ast: &[AstNode20]) -> Result<Self, ProcGfxError> {
        if ast.iter().filter(|a| a.opcode == OP_PACK_RGBA8).count() != 1 {
            return Err(ProcGfxError::InvalidOperands);
        }
        let mut dep_vecs: Vec<Vec<usize>> = Vec::with_capacity(ast.len());
        for a in ast {
            let mut deps = Vec::new();
            if a.src_a >= 0 {
                deps.push(a.src_a as usize);
            }
            if a.src_b >= 0 {
                deps.push(a.src_b as usize);
            }
            if a.src_c >= 0 {
                deps.push(a.src_c as usize);
            }
            if a.opcode == OP_PACK_RGBA8 {
                deps.push(a.imm0_q16 as usize);
            }
            dep_vecs.push(deps);
        }
        let dag_desc: Vec<(u8, &[usize], i32, i32, u32)> = ast
            .iter()
            .enumerate()
            .map(|(i, a)| {
                (a.opcode, dep_vecs[i].as_slice(), a.imm0_q16, a.imm1_q16, a.seed)
            })
            .collect();
        let ops = compile_tex_graph_ops(&dag_desc, 8)?;
        Ok(Self {
            ops,
            regs: [[0i32; 256]; 8],
            apron: [0i32; 324],
            out_rgba8: vec![0u32; P4_PIXELS],
            skipped_branch_tiles: 0,
        })
    }

    fn billed_bytes(&self) -> u64 {
        (self.ops.len() * size_of::<TexOp16>()
            + self.regs.len() * 256 * 4
            + self.apron.len() * 4
            + self.out_rgba8.len() * 4) as u64
    }

    /// Runs the compiled ops `[0..=end]` for one texel and returns the value of op `end`: the source of a
    /// Sobel at a border texel of its tile. `work` counts the ops.
    fn eval_prefix(&self, end: usize, x: usize, y: usize, work: &mut u64) -> i32 {
        let mut sreg = [0i32; 8];
        let mut value = 0i32;
        for op in &self.ops[..=end] {
            *work += 1;
            value = match op.opcode {
                OP_PACK_RGBA8 => continue,
                OP_SOBEL4 => {
                    let [l, r, d, u] =
                        p4_sobel_taps(x, y).map(|(x, y)| self.eval_prefix(op.imm0_q16 as usize, x, y, work));
                    p4_sobel(l, r, d, u)
                }
                _ => {
                    let src = [u32::from(op.src_a), u32::from(op.src_b), (op.flags_aux >> 16) & 0xF];
                    let seed = op.flags_aux & 0xFFFF;
                    p4_apply(op.opcode, src.map(|r| sreg[r as usize]), [op.imm0_q16, op.imm1_q16], seed, x, y)
                }
            };
            sreg[usize::from(op.dst_reg)] = value;
        }
        value
    }

    /// True bytecode register-VM evaluator: executes `for &op in &self.ops` over L1D 16x16 tile registers
    /// with interval constant-tile branch early-out and single-pass 18x18 apron Sobel.
    fn evaluate_tiled(&mut self) -> (u64, u64) {
        let mut work_ops = 0u64;
        self.skipped_branch_tiles = 0;

        for ty in 0..P4_TILES_Y {
            let y0 = ty * P4_TILE;
            for tx in 0..P4_TILES_X {
                let x0 = tx * P4_TILE;
                let mut need_a = true;
                let mut need_b = true;

                let op_count = self.ops.len();
                for oi in 0..op_count {
                    let op = self.ops[oi];
                    if (op.flags_aux & P4_TAG_ONLY_A != 0 && !need_a)
                        || (op.flags_aux & P4_TAG_ONLY_B != 0 && !need_b)
                    {
                        continue;
                    }
                    let dst = op.dst_reg as usize;
                    let sa = op.src_a as usize;
                    let sb = op.src_b as usize;
                    let sc = ((op.flags_aux >> 16) & 0xF) as usize;
                    let sd = ((op.flags_aux >> 20) & 0xF) as usize;
                    let seed = op.flags_aux & 0xFFFF;

                    match op.opcode {
                        OP_COORD_X => {
                            for ly in 0..P4_TILE {
                                let row = ly * P4_TILE;
                                for lx in 0..P4_TILE {
                                    self.regs[dst][row + lx] = (((x0 + lx) as i32) << 16) / (P4_W as i32);
                                }
                            }
                            work_ops += 256;
                        }
                        OP_COORD_Y => {
                            for ly in 0..P4_TILE {
                                let cy = (((y0 + ly) as i32) << 16) / (P4_H as i32);
                                let row = ly * P4_TILE;
                                for lx in 0..P4_TILE {
                                    self.regs[dst][row + lx] = cy;
                                }
                            }
                            work_ops += 256;
                        }
                        OP_NOISE2D => {
                            let freq = op.imm0_q16;
                            for k in 0..256 {
                                let u = self.regs[sa][k];
                                let v = self.regs[sb][k];
                                self.regs[dst][k] = p4_value_noise_q16(u, v, freq, seed);
                            }
                            work_ops += 256;
                        }
                        OP_ADD_SCALED => {
                            let scale = op.imm0_q16 as i64;
                            for k in 0..256 {
                                let a = self.regs[sa][k] as i64;
                                let b = self.regs[sb][k] as i64;
                                self.regs[dst][k] = (a + ((b * scale) >> 16)) as i32;
                            }
                            work_ops += 256;
                        }
                        OP_MIX => {
                            let t = op.imm0_q16 as i64;
                            for k in 0..256 {
                                let a = self.regs[sa][k] as i64;
                                let b = self.regs[sb][k] as i64;
                                self.regs[dst][k] = (a + (((b - a) * t) >> 16)) as i32;
                            }
                            work_ops += 256;
                        }
                        OP_SMOOTHSTEP => {
                            let lo = op.imm0_q16;
                            let hi = op.imm1_q16;
                            let mut mmin = i32::MAX;
                            let mut mmax = i32::MIN;
                            for k in 0..256 {
                                let v = p4_smoothstep_q16(self.regs[sa][k], lo, hi);
                                if v < mmin {
                                    mmin = v;
                                }
                                if v > mmax {
                                    mmax = v;
                                }
                                self.regs[dst][k] = v;
                            }
                            if op.flags_aux & P4_TAG_MASK != 0 {
                                need_a = mmin < Q16_ONE;
                                need_b = mmax > 0;
                                self.skipped_branch_tiles += usize::from(!need_a || !need_b);
                            }
                            work_ops += 256;
                        }
                        OP_MUL_ADD => {
                            let mul = op.imm0_q16 as i64;
                            let add = op.imm1_q16 as i64;
                            for k in 0..256 {
                                let a = self.regs[sa][k] as i64;
                                self.regs[dst][k] = (((a * mul) >> 16) + add) as i32;
                            }
                            work_ops += 256;
                        }
                        OP_CLAMP01 => {
                            for k in 0..256 {
                                self.regs[dst][k] = self.regs[sa][k].clamp(0, Q16_ONE);
                            }
                            work_ops += 256;
                        }
                        OP_LERP_MASK => {
                            if op.flags_aux & P4_TAG_LERP == 0 || (need_a && need_b) {
                                for k in 0..256 {
                                    let a = self.regs[sa][k] as i64;
                                    let b = self.regs[sb][k] as i64;
                                    let m = self.regs[sc][k] as i64;
                                    self.regs[dst][k] = (a + (((b - a) * m) >> 16)) as i32;
                                }
                                work_ops += 256;
                            } else if !need_b {
                                if dst != sa {
                                    self.regs[dst] = self.regs[sa];
                                }
                            } else if dst != sb {
                                self.regs[dst] = self.regs[sb];
                            }
                        }
                        OP_SOBEL4 => {
                            // Copy interior tile register into 18x18 apron & evaluate only 64 border texels via bytecode prefix
                            for ly in 0..P4_TILE {
                                let row = ly * P4_TILE;
                                let ap = (ly + 1) * 18 + 1;
                                self.apron[ap..ap + P4_TILE]
                                    .copy_from_slice(&self.regs[sa][row..row + P4_TILE]);
                            }
                            let end = op.imm0_q16 as usize;
                            for lx in 0..P4_TILE {
                                let x = x0 + lx;
                                self.apron[lx + 1] =
                                    self.eval_prefix(end, x, y0.saturating_sub(1), &mut work_ops);
                                self.apron[17 * 18 + (lx + 1)] =
                                    self.eval_prefix(end, x, (y0 + P4_TILE).min(P4_H - 1), &mut work_ops);
                            }
                            for ly in 0..P4_TILE {
                                let y = y0 + ly;
                                self.apron[(ly + 1) * 18] =
                                    self.eval_prefix(end, x0.saturating_sub(1), y, &mut work_ops);
                                self.apron[(ly + 1) * 18 + 17] =
                                    self.eval_prefix(end, (x0 + P4_TILE).min(P4_W - 1), y, &mut work_ops);
                            }
                            for ly in 0..P4_TILE {
                                let ap_row = (ly + 1) * 18;
                                let row = ly * P4_TILE;
                                for lx in 0..P4_TILE {
                                    let hl = self.apron[ap_row + lx];
                                    let hr = self.apron[ap_row + lx + 2];
                                    let hd = self.apron[ap_row - 18 + lx + 1];
                                    let hu = self.apron[ap_row + 18 + lx + 1];
                                    self.regs[dst][row + lx] = p4_sobel(hl, hr, hd, hu);
                                }
                            }
                            work_ops += 256;
                        }
                        OP_REMAP => {
                            let base_v = op.imm0_q16 as i64;
                            let scale = op.imm1_q16 as i64;
                            for k in 0..256 {
                                let a = self.regs[sa][k] as i64;
                                self.regs[dst][k] =
                                    (base_v + ((a * scale) >> 16)).clamp(0, Q16_ONE as i64) as i32;
                            }
                            work_ops += 256;
                        }
                        OP_PACK_RGBA8 => {
                            for ly in 0..P4_TILE {
                                let row_out = (y0 + ly) * P4_W + x0;
                                let row_k = ly * P4_TILE;
                                for lx in 0..P4_TILE {
                                    let k = row_k + lx;
                                    self.out_rgba8[row_out + lx] = p4_pack_rgba8(
                                        self.regs[sa][k],
                                        self.regs[sb][k],
                                        self.regs[sc][k],
                                        self.regs[sd][k],
                                    );
                                }
                            }
                            work_ops += 256;
                        }
                        _ => {}
                    }
                }
            }
        }

        let mut h = Fnv1a64::new();
        h.write_u32_slice(&self.out_rgba8);
        (h.finish(), work_ops)
    }
}

fn run_p4() -> KernelResult {
    let mut base = P4BaselineState::new();
    let mut v2 = P4V2State::new();

    let (base_us, v2_us, _, _) = measure_pair_us(
        1,
        2,
        || base.evaluate_full().0,
        || v2.evaluate_tiled().0,
    );
    let (base_digest, baseline_work) = base.evaluate_full();
    let (v2_digest, v2_work) = v2.evaluate_tiled();

    let exact = (0..P4_PIXELS).filter(|&i| base.out_rgba8[i] == v2.out_rgba8[i]).count();

    let baseline_bytes = base.billed_bytes();
    let v2_bytes = v2.billed_bytes();
    let invariant_ok = exact == P4_PIXELS && base_digest == v2_digest && v2.skipped_branch_tiles >= 32;

    KernelResult {
        id: "P4",
        name: "proc_tex_graph_tile_eval_v2",
        subsystem: "D17/Stage.render/SC11",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work,
        v2_work,
        work_reduction_pct: reduction_pct(baseline_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest: v2_digest,
        invariant_ok,
        notes: format!(
            "{exact}/{P4_PIXELS} bit-exact RGBA8, skipped_branch_tiles={}/64",
            v2.skipped_branch_tiles
        ),
    }
}

// ============================================================================
// P5: proc_mat_vfx_ast_prune_dedup_v2 (D17 / VX4a / Stage.define)
// ============================================================================

const P5_ASSETS: usize = 128;
const P5_TOPOLOGIES: usize = 12;
const P5_NODES: usize = 48;

// Exact D17 §5 surface workflow IDs (workflow:u8 in header_word0 bits 0..7)
const MAT_MODEL_STANDARD_PBR: u8 = 0;
const MAT_MODEL_STYLIZED_PBR: u8 = 1;
#[allow(dead_code)]
const MAT_MODEL_ANIME_CHARACTER: u8 = 2;
const MAT_MODEL_VFX_UBER: u8 = 3;

// header_word0 = [workflow:u8 (0..7) | alpha_mode:u4 (8..11) | ext_map_mode:u4 (12..15) | feature_bits:u16 (16..31)]
// StandardPBR forbids stylized feature_bits 8, 9, 10, 15 (shifted into bits 16..31 -> 0x8700_0000).
const STYLIZED_FORBIDDEN_MASK: u32 = ((1u32 << 8) | (1u32 << 9) | (1u32 << 10) | (1u32 << 15)) << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatNodeKind {
    ParamVec4,
    TexSample,
    MathOp,
    IfConst,
    OutputRoot,
}

/// Kinds by the tag of the canonical IR.
const MAT_NODE_KINDS: [MatNodeKind; 8] = {
    let mut kinds = [MatNodeKind::OutputRoot; 8];
    kinds[MatNodeKind::ParamVec4 as usize] = MatNodeKind::ParamVec4;
    kinds[MatNodeKind::TexSample as usize] = MatNodeKind::TexSample;
    kinds[MatNodeKind::MathOp as usize] = MatNodeKind::MathOp;
    kinds[MatNodeKind::IfConst as usize] = MatNodeKind::IfConst;
    kinds
};

/// Domain prefix of the canonical IR. The workflow byte follows it.
const P5_IR_DOMAIN: &[u8] = b"s7m\0";

#[derive(Clone, Debug)]
pub struct MatGraphAsset {
    pub topology_id: usize,
    pub model: u8,
    pub is_ml_profile: bool,
    pub base_color: [f32; 4],
    pub roughness: f32,
    pub metallic: f32,
    pub header_word0: u32,
    pub atten_ink_u32: u32,
    pub nodes: Vec<(MatNodeKind, u8, u8, u8, u8)>, // (kind, slot/const/param, a, b, c)
}

fn p5_build_128_assets() -> Vec<MatGraphAsset> {
    let mut assets = Vec::with_capacity(P5_ASSETS);
    for i in 0..P5_ASSETS {
        let topo = i % P5_TOPOLOGIES;
        let model = match topo % 3 {
            0 => MAT_MODEL_STANDARD_PBR,
            1 => MAT_MODEL_STYLIZED_PBR,
            _ => MAT_MODEL_VFX_UBER,
        };
        let is_ml = (topo & 1) == 0;
        let mut nodes = Vec::with_capacity(P5_NODES);

        // 0..4: ParamVec4 inputs (param_id 0..3)
        for p in 0..4u8 {
            nodes.push((MatNodeKind::ParamVec4, p, 0, 0, 0));
        }
        // 4..7: Live texture samples (2 or 3 live textures -> strictly <= 3 on ML!)
        let live_tex = if is_ml { 2 + (topo % 2) } else { 3 + (topo % 2) };
        for t in 0..4u8 {
            if (t as usize) < live_tex {
                nodes.push((MatNodeKind::TexSample, t, 0, 0, 0));
            } else {
                nodes.push((MatNodeKind::ParamVec4, t + 4, 0, 0, 0));
            }
        }
        // 8..21: Dead subgraph containing 2 dead texture samples (slots 4, 5) behind IfConst(false)!
        nodes.push((MatNodeKind::TexSample, 4, 0, 0, 0)); // 8: dead tex A
        nodes.push((MatNodeKind::TexSample, 5, 1, 0, 0)); // 9: dead tex B
        for k in 10..22u8 {
            nodes.push((MatNodeKind::MathOp, (k + topo as u8) & 15, k - 2, k - 1, 0));
        }
        // 22..44: Live shading math DAG varying by topology
        for k in 22..45u8 {
            let sa = if k == 22 { 4 } else { k - 1 };
            let sb = if k < 26 { (k - 22) % 4 } else { (4 + (k as usize + topo) % 4) as u8 };
            nodes.push((MatNodeKind::MathOp, ((topo as u8) * 3 + k) & 31, sa, sb, 0));
        }
        // 45: IfConst(false) selecting live node 44 over dead subgraph node 21
        nodes.push((MatNodeKind::IfConst, 0, 21, 44, 0));
        // 46: Final combine
        nodes.push((MatNodeKind::MathOp, 7, 45, 5, 0));
        // 47: OutputRoot
        nodes.push((MatNodeKind::OutputRoot, model, 46, 0, 0));

        // header_word0 = [workflow:u8 | alpha_mode:u4<<8 | ext_map_mode:u4<<12 | feature_bits:u16<<16]
        let header_word0 = match model {
            MAT_MODEL_STANDARD_PBR => MAT_MODEL_STANDARD_PBR as u32, // feature_bits 8,9,10,15 strictly 0
            MAT_MODEL_STYLIZED_PBR => (MAT_MODEL_STYLIZED_PBR as u32) | (0x0300u32 << 16),
            _ => (MAT_MODEL_VFX_UBER as u32) | (0x0001u32 << 16),
        };
        // atten_ink_u32 = [atten_r8 | atten_g8<<8 | atten_b8<<16 | ink_width_q4_4<<24]
        let atten_ink_u32 = if model == MAT_MODEL_STANDARD_PBR {
            0x00FF_FFFFu32 // white attenuation RGB, ink_width_q4_4 == 0
        } else {
            0x18FF_E0D0u32 // stylized ink_width_q4_4 = 0x18 (1.5 px) in top byte
        };

        let tint = ((i % 17) as f32) * 0.05;
        assets.push(MatGraphAsset {
            topology_id: topo,
            model,
            is_ml_profile: is_ml,
            base_color: [0.2 + tint, 0.4 + tint * 0.5, 0.7 - tint * 0.25, 1.0],
            roughness: 0.25 + ((i % 9) as f32) * 0.0625,
            metallic: if (i & 3) == 0 { 0.85 } else { 0.0 },
            header_word0,
            atten_ink_u32,
            nodes,
        });
    }
    assets
}

pub fn pack_material_param_block128(asset: &MatGraphAsset) -> Result<MaterialParamBlock128, ProcGfxError> {
    for &c in &asset.base_color {
        if !c.is_finite() {
            return Err(ProcGfxError::NonFiniteParam);
        }
    }
    if !asset.roughness.is_finite() || !asset.metallic.is_finite() {
        return Err(ProcGfxError::NonFiniteParam);
    }
    if asset.model == MAT_MODEL_STANDARD_PBR {
        let ink_width_q4_4 = (asset.atten_ink_u32 >> 24) & 0xFF;
        if (asset.header_word0 & STYLIZED_FORBIDDEN_MASK) != 0 || ink_width_q4_4 != 0 {
            return Err(ProcGfxError::StandardPbrStylizedBitViolation);
        }
    }
    Ok(MaterialParamBlock128 {
        base_color_factor: asset.base_color,
        emissive_and_alpha: [0.0, 0.0, 0.0, 0.5],
        pbr_core: [asset.metallic, asset.roughness, 1.0, 1.0],
        specular_and_coat: [0.04, 0.0, 0.0, 0.0], // D17 §5 dielectricF0 = 0.04 (IOR 1.5)
        aniso_sss_and_cel: [0.0, 0.0, 0.0, 0.0],
        stylized_rim_sss_color: [0.0, 0.0, 0.0, 0.0],
        transmission_and_ext: [0.0, 1.5, 0.0, 0.0],
        control_words: [asset.header_word0, asset.atten_ink_u32, 0, 0], // no surface material and no variant
    })
}

/// Resolves chains of static `IfConst(cond, a, b)` directly to the taken non-`IfConst` node.
#[inline]
fn resolve_if_const(
    nodes: &[(MatNodeKind, u8, u8, u8, u8)],
    mut u: usize,
) -> Result<usize, ProcGfxError> {
    for _ in 0..nodes.len() {
        if u >= nodes.len() {
            return Err(ProcGfxError::GraphCycle);
        }
        let (kind, cond, a, b, _) = nodes[u];
        if kind == MatNodeKind::IfConst {
            u = if cond != 0 { a as usize } else { b as usize };
        } else {
            return Ok(u);
        }
    }
    Err(ProcGfxError::GraphCycle)
}

/// Prunes static IfConst branches & dead nodes via canonical post-order reachability BEFORE WGSL emission.
/// Folds `IfConst` directly out (never hashing dead branches), applies local CSE + alpha-renumbering `0..K`,
/// and writes domain-prefixed canonical topological IR directly into `scratch` (0 heap allocs).
/// Returns `(live_bitset, live_tex_mask, canonical_bytes_len)`.
pub fn prune_mat_graph_to_scratch(
    asset: &MatGraphAsset,
    scratch: &mut [u8],
) -> Result<(u64, u32, usize), ProcGfxError> {
    let n = asset.nodes.len();
    if n == 0 || n > 64 {
        return Err(ProcGfxError::GraphCycle);
    }
    // Fast-path topological order check: if any edge has dep >= u, run full 3-color DFS cycle check.
    let mut needs_dfs = false;
    for (u, &(kind, _, a, b, _)) in asset.nodes.iter().enumerate() {
        match kind {
            MatNodeKind::ParamVec4 | MatNodeKind::TexSample => {}
            MatNodeKind::OutputRoot => {
                if (a as usize) >= u {
                    needs_dfs = true;
                    break;
                }
            }
            MatNodeKind::MathOp | MatNodeKind::IfConst => {
                if (a as usize) >= u || (b as usize) >= u {
                    needs_dfs = true;
                    break;
                }
            }
        }
    }
    if needs_dfs {
        let mut state = [0u8; 64];
        fn check_acyclic(
            u: usize,
            nodes: &[(MatNodeKind, u8, u8, u8, u8)],
            state: &mut [u8; 64],
        ) -> Result<(), ProcGfxError> {
            state[u] = 1;
            let (kind, _, a, b, _) = nodes[u];
            let deps: [Option<usize>; 2] = match kind {
                MatNodeKind::ParamVec4 | MatNodeKind::TexSample => [None, None],
                MatNodeKind::OutputRoot => [Some(a as usize), None],
                MatNodeKind::MathOp | MatNodeKind::IfConst => [Some(a as usize), Some(b as usize)],
            };
            for d in deps.into_iter().flatten() {
                if d >= nodes.len() || state[d] == 1 {
                    return Err(ProcGfxError::GraphCycle);
                }
                if state[d] == 0 {
                    check_acyclic(d, nodes, state)?;
                }
            }
            state[u] = 2;
            Ok(())
        }
        check_acyclic(n - 1, &asset.nodes, &mut state)?;
    }

    struct CanonEmit<'a> {
        nodes: &'a [(MatNodeKind, u8, u8, u8, u8)],
        canon_id: [u8; 64],
        cse_keys: [u32; 64],
        cse_buckets: [u8; 128],
        canon_count: usize,
        live_bits: u64,
        live_tex_mask: u32,
        scratch: &'a mut [u8],
        pos: usize,
    }

    fn visit_canon(u_raw: usize, st: &mut CanonEmit<'_>) -> Result<u8, ProcGfxError> {
        let u = resolve_if_const(st.nodes, u_raw)?;
        let cached = st.canon_id[u];
        if cached != u8::MAX {
            return Ok(cached);
        }
        let (kind, slot_const, a, b, _) = st.nodes[u];
        if kind == MatNodeKind::TexSample && u32::from(slot_const) >= P5_MAX_TEXTURES {
            return Err(ProcGfxError::TextureLimitExceeded);
        }
        let (ca, cb) = match kind {
            MatNodeKind::ParamVec4 | MatNodeKind::TexSample => (0u8, 0u8),
            MatNodeKind::OutputRoot => (visit_canon(a as usize, st)?, 0u8),
            MatNodeKind::MathOp => {
                let ca = visit_canon(a as usize, st)?;
                let cb = visit_canon(b as usize, st)?;
                (ca, cb)
            }
            MatNodeKind::IfConst => unreachable!("resolved by resolve_if_const"),
        };

        // O(1) CSE lookup via 128-slot open-addressed table (max 64 live nodes -> <= 50% load factor)
        let key: u32 = ((kind as u32) << 24)
            | ((slot_const as u32) << 16)
            | ((ca as u32) << 8)
            | (cb as u32);
        let h0 = (key.wrapping_mul(0x9E37_79B9) >> 25) as usize;
        let mut insert_slot = h0;
        for probe in 0..128usize {
            let bkt = (h0 + probe) & 127;
            let entry = st.cse_buckets[bkt];
            if entry == u8::MAX {
                insert_slot = bkt;
                break;
            }
            if st.cse_keys[entry as usize] == key {
                st.canon_id[u] = entry;
                return Ok(entry);
            }
        }

        let new_id = st.canon_count as u8;
        st.cse_keys[st.canon_count] = key;
        st.cse_buckets[insert_slot] = new_id;
        st.canon_count += 1;
        st.canon_id[u] = new_id;
        st.live_bits |= 1u64 << u;

        if st.pos + 4 > st.scratch.len() {
            return Err(ProcGfxError::RegisterOverflow);
        }
        match kind {
            MatNodeKind::TexSample => {
                st.live_tex_mask |= 1u32 << (slot_const & 31);
                if slot_const < 31 {
                    st.scratch[st.pos] = ((kind as u8) << 5) | slot_const;
                    st.pos += 1;
                } else {
                    st.scratch[st.pos] = ((kind as u8) << 5) | 31;
                    st.scratch[st.pos + 1] = slot_const;
                    st.pos += 2;
                }
            }
            MatNodeKind::ParamVec4 => {
                if slot_const < 31 {
                    st.scratch[st.pos] = ((kind as u8) << 5) | slot_const;
                    st.pos += 1;
                } else {
                    st.scratch[st.pos] = ((kind as u8) << 5) | 31;
                    st.scratch[st.pos + 1] = slot_const;
                    st.pos += 2;
                }
            }
            MatNodeKind::OutputRoot => {
                if slot_const < 31 {
                    st.scratch[st.pos] = ((kind as u8) << 5) | slot_const;
                    st.scratch[st.pos + 1] = ca;
                    st.pos += 2;
                } else {
                    st.scratch[st.pos] = ((kind as u8) << 5) | 31;
                    st.scratch[st.pos + 1] = slot_const;
                    st.scratch[st.pos + 2] = ca;
                    st.pos += 3;
                }
            }
            MatNodeKind::MathOp => {
                // Canonical alpha-renumbered IR: [kind:3|slot:5, canon_a:8, canon_b:8]
                if slot_const < 31 {
                    st.scratch[st.pos] = ((kind as u8) << 5) | slot_const;
                    st.scratch[st.pos + 1] = ca;
                    st.scratch[st.pos + 2] = cb;
                    st.pos += 3;
                } else {
                    st.scratch[st.pos] = ((kind as u8) << 5) | 31;
                    st.scratch[st.pos + 1] = slot_const;
                    st.scratch[st.pos + 2] = ca;
                    st.scratch[st.pos + 3] = cb;
                    st.pos += 4;
                }
            }
            MatNodeKind::IfConst => unreachable!("resolved by resolve_if_const"),
        }
        Ok(new_id)
    }

    if scratch.len() < P5_IR_DOMAIN.len() + 1 {
        return Err(ProcGfxError::RegisterOverflow);
    }
    scratch[..P5_IR_DOMAIN.len()].copy_from_slice(P5_IR_DOMAIN);
    scratch[P5_IR_DOMAIN.len()] = asset.model;

    let mut st = CanonEmit {
        nodes: &asset.nodes,
        canon_id: [u8::MAX; 64],
        cse_keys: [0u32; 64],
        cse_buckets: [u8::MAX; 128],
        canon_count: 0,
        live_bits: 0,
        live_tex_mask: 0,
        scratch,
        pos: P5_IR_DOMAIN.len() + 1,
    };
    let _ = visit_canon(n - 1, &mut st)?;

    let live_tex_count = st.live_tex_mask.count_ones();
    if asset.is_ml_profile && live_tex_count > 3 {
        return Err(ProcGfxError::MlTextureSlotOverflow);
    }
    Ok((st.live_bits, st.live_tex_mask, st.pos))
}

/// Module text in a fixed buffer. Text that does not fit is an error, never a cut module.
struct WgslText<'a> {
    buf: &'a mut [u8],
    len: usize,
    full: bool,
}

impl WgslText<'_> {
    fn s(&mut self, text: &str) -> &mut Self {
        let end = self.len + text.len();
        self.full |= end > self.buf.len();
        if !self.full {
            self.buf[self.len..end].copy_from_slice(text.as_bytes());
            self.len = end;
        }
        self
    }

    fn n(&mut self, v: u8) -> &mut Self {
        let digits = [b'0' + v / 100, b'0' + v / 10 % 10, b'0' + v % 10];
        let skip = usize::from(v < 100) + usize::from(v < 10);
        self.s(core::str::from_utf8(&digits[skip..]).expect("decimal digits are ASCII"))
    }

    /// Bindings of a surface module and the head of its entry point.
    fn head(&mut self, model: u8, tex_mask: u32) {
        self.s("const WORKFLOW = ").n(model).s("u;\n@group(2) @binding(3) var<storage, read> mat: array<vec4f>;\n");
        self.s("@group(3) @binding(16) var samp: sampler;\n");
        for slot in (0..16u8).filter(|s| tex_mask & (1 << s) != 0) {
            self.s("@group(3) @binding(").n(slot).s(") var tex_").n(slot).s(": texture_2d<f32>;\n");
        }
        self.s("@fragment fn fs_main(@location(0) uv: vec2f) -> @location(0) vec4f {\n");
    }

    /// One statement for a node. `id`, `a` and `b` number the values of the module.
    fn node(&mut self, kind: MatNodeKind, slot: u8, id: u8, a: u8, b: u8) {
        if kind == MatNodeKind::OutputRoot {
            self.s("return v").n(a).s(";\n}\n");
            return;
        }
        self.s("let v").n(id).s("=");
        match kind {
            MatNodeKind::ParamVec4 => self.s("mat[").n(slot).s("];\n"),
            MatNodeKind::TexSample => self.s("textureSample(tex_").n(slot).s(",samp,uv);\n"),
            MatNodeKind::MathOp => self.s("mix(v").n(a).s(",v").n(b).s(",").n(slot).s(".0/32.0);\n"),
            _ => self.s("select(v").n(b).s(",v").n(a).s(if slot != 0 { ",true);\n" } else { ",false);\n" }),
        };
    }

    fn finish(self) -> Result<usize, ProcGfxError> {
        if self.full {
            return Err(ProcGfxError::PoolCapExceeded);
        }
        Ok(self.len)
    }
}

/// Module of a source graph as it stands, dead nodes included. Returns (length, texture mask).
fn emit_source_wgsl(buf: &mut [u8], asset: &MatGraphAsset) -> Result<(usize, u32), ProcGfxError> {
    let tex_mask = asset
        .nodes
        .iter()
        .filter(|n| n.0 == MatNodeKind::TexSample)
        .fold(0u32, |m, n| m | (1 << (n.1 & 31)));
    let mut out = WgslText { buf, len: 0, full: false };
    out.head(asset.model, tex_mask);
    for (u, &(kind, slot, a, b, _)) in asset.nodes.iter().enumerate() {
        out.node(kind, slot, u as u8, a, b);
    }
    Ok((out.finish()?, tex_mask))
}

/// Module of a canonical IR. The text depends on nothing but the IR, so equal IR gives equal text.
fn emit_canonical_wgsl(buf: &mut [u8], ir: &[u8], tex_mask: u32) -> Result<usize, ProcGfxError> {
    let mut out = WgslText { buf, len: 0, full: false };
    out.head(ir[P5_IR_DOMAIN.len()], tex_mask);
    let mut at = P5_IR_DOMAIN.len() + 1;
    let mut id = 0u8;
    while at < ir.len() {
        let kind = MAT_NODE_KINDS[usize::from(ir[at] >> 5)];
        let mut slot = ir[at] & 31;
        at += 1;
        if slot == 31 {
            slot = ir[at];
            at += 1;
        }
        let operands = match kind {
            MatNodeKind::MathOp => 2,
            MatNodeKind::OutputRoot => 1,
            _ => 0,
        };
        let arg = |i: usize| if i < operands { ir[at + i] } else { 0 };
        out.node(kind, slot, id, arg(0), arg(1));
        at += operands;
        id += 1;
    }
    out.finish()
}

/// Sampled textures that WebGPU guarantees per stage. The budget of 4 is for custom shaders only.
const P5_MAX_TEXTURES: u32 = 16;
const P5_SOURCE_WGSL: usize = 2_048;
const P5_CANON_WGSL: usize = 1_536;

/// Compiled modules by BLAKE3 key: open addressing over 64 buckets.
struct ModuleCache {
    hashes: [[u8; 32]; P5_TOPOLOGIES],
    buckets: [u8; 64],
    lens: [usize; P5_TOPOLOGIES],
    tex_masks: [u32; P5_TOPOLOGIES],
    asset_module_idx: [u8; P5_ASSETS],
    count: usize,
}

impl ModuleCache {
    fn new() -> Self {
        Self {
            hashes: [[0u8; 32]; P5_TOPOLOGIES],
            buckets: [0xFF; 64],
            lens: [0; P5_TOPOLOGIES],
            tex_masks: [0; P5_TOPOLOGIES],
            asset_module_idx: [0; P5_ASSETS],
            count: 0,
        }
    }

    fn billed_bytes(&self) -> u64 {
        (size_of_val(&self.hashes)
            + size_of_val(&self.buckets)
            + size_of_val(&self.lens)
            + size_of_val(&self.tex_masks)
            + size_of_val(&self.asset_module_idx)) as u64
    }

    fn clear(&mut self) {
        self.buckets.fill(0xFF);
        self.count = 0;
    }

    /// Module of `key`, and whether it is new.
    fn find_or_add(&mut self, key: [u8; 32]) -> Result<(usize, bool), ProcGfxError> {
        let mut bucket = usize::from(key[0]) & 63;
        while self.buckets[bucket] != 0xFF {
            let slot = usize::from(self.buckets[bucket]);
            if self.hashes[slot] == key {
                return Ok((slot, false));
            }
            bucket = (bucket + 1) & 63;
        }
        if self.count == P5_TOPOLOGIES {
            return Err(ProcGfxError::SlotCensusOverflow);
        }
        let slot = self.count;
        self.hashes[slot] = key;
        self.buckets[bucket] = slot as u8;
        self.count += 1;
        Ok((slot, true))
    }
}

/// Text of a module and the check of its limits. The lexer reads tokens and limits. It knows no names
/// or types: those need a WGSL compiler. `test_m7_wgsl_naga.py` runs Naga over the modules of this kernel.
fn p5_validate(text: &[u8], scratch: &mut [u8]) -> Result<(), ProcGfxError> {
    let text = core::str::from_utf8(text).map_err(|_| ProcGfxError::BannedWebGpuToken)?;
    verify_wgsl_limits(text, false, scratch, P5_MAX_TEXTURES).map(|_| ())
}

/// A module cache keyed by the source text. Each asset is emitted as it stands and hashed; each new
/// text is validated and kept. Dead nodes and dead textures stay in the modules.
struct P5BaselineState {
    param_blocks: Vec<MaterialParamBlock128>, // 128 * 128 = 16,384 B
    wgsl: Vec<[u8; P5_SOURCE_WGSL]>,          // 12 * 2,048 = 24,576 B
    text: [u8; P5_SOURCE_WGSL],               // 2,048 B
    validator_scratch: [u8; 1024],
    cache: ModuleCache,
}

impl P5BaselineState {
    fn new() -> Self {
        Self {
            param_blocks: vec![MaterialParamBlock128::default(); P5_ASSETS],
            wgsl: vec![[0u8; P5_SOURCE_WGSL]; P5_TOPOLOGIES],
            text: [0u8; P5_SOURCE_WGSL],
            validator_scratch: [0u8; 1024],
            cache: ModuleCache::new(),
        }
    }

    fn billed_bytes(&self) -> u64 {
        (self.param_blocks.len() * size_of::<MaterialParamBlock128>()
            + self.wgsl.len() * P5_SOURCE_WGSL
            + self.text.len()
            + self.validator_scratch.len()) as u64
            + self.cache.billed_bytes()
    }

    /// Work: 3 per node visited, and 1 per 16 B written, hashed or validated.
    fn cook_all_by_text(&mut self, assets: &[MatGraphAsset]) -> Result<u64, ProcGfxError> {
        self.cache.clear();
        let mut work = 0u64;
        for (i, a) in assets.iter().enumerate() {
            self.param_blocks[i] = pack_material_param_block128(a)?;
            let (len, tex_mask) = emit_source_wgsl(&mut self.text, a)?;
            work += 3 * a.nodes.len() as u64 + 2 * (len as u64 / 16);
            let (slot, is_new) = self.cache.find_or_add(blake3_256(&self.text[..len]))?;
            if is_new {
                p5_validate(&self.text[..len], &mut self.validator_scratch)?;
                self.wgsl[slot][..len].copy_from_slice(&self.text[..len]);
                self.cache.lens[slot] = len;
                self.cache.tex_masks[slot] = tex_mask;
                work += len as u64 / 16;
            }
            self.cache.asset_module_idx[i] = slot as u8;
        }
        Ok(work)
    }
}

struct P5V2State {
    param_blocks: Vec<MaterialParamBlock128>, // 128 * 128 = 16,384 B
    dedup_wgsl: Vec<[u8; P5_CANON_WGSL]>,     // 12 * 1,536 = 18,432 B
    validator_scratch: [u8; 2048],            // 2,048 B: canonical IR, then lexer workspace
    cache: ModuleCache,
}

impl P5V2State {
    fn new() -> Self {
        Self {
            param_blocks: vec![MaterialParamBlock128::default(); P5_ASSETS],
            dedup_wgsl: vec![[0u8; P5_CANON_WGSL]; P5_TOPOLOGIES],
            validator_scratch: [0u8; 2048],
            cache: ModuleCache::new(),
        }
    }

    fn billed_bytes(&self) -> u64 {
        (self.param_blocks.len() * size_of::<MaterialParamBlock128>()
            + self.dedup_wgsl.len() * P5_CANON_WGSL
            + self.validator_scratch.len()) as u64
            + self.cache.billed_bytes()
    }

    fn module_text(&self, slot: usize) -> &[u8] {
        &self.dedup_wgsl[slot][..self.cache.lens[slot]]
    }

    /// Work in the units of the baseline.
    fn cook_all_pruned_dedup(&mut self, assets: &[MatGraphAsset]) -> Result<u64, ProcGfxError> {
        self.cache.clear();
        let mut work = 0u64;
        let (ir, lexer) = self.validator_scratch.split_at_mut(1024);
        for (i, a) in assets.iter().enumerate() {
            self.param_blocks[i] = pack_material_param_block128(a)?;
            let (live_bits, tex_mask, canon_len) = prune_mat_graph_to_scratch(a, ir)?;
            // Zero-alloc BLAKE3-256 directly over domain-prefixed scratch buffer
            let (slot, is_new) = self.cache.find_or_add(blake3_256(&ir[..canon_len]))?;
            work += 3 * a.nodes.len() as u64 + 2 * (canon_len as u64 / 16);
            if is_new {
                let len = emit_canonical_wgsl(&mut self.dedup_wgsl[slot], &ir[..canon_len], tex_mask)?;
                p5_validate(&self.dedup_wgsl[slot][..len], lexer)?;
                self.cache.lens[slot] = len;
                self.cache.tex_masks[slot] = tex_mask;
                work += 3 * u64::from(live_bits.count_ones()) + 2 * (len as u64 / 16);
            }
            self.cache.asset_module_idx[i] = slot as u8;
        }
        Ok(work)
    }

    fn digest(&self) -> u64 {
        let mut h = Fnv1a64::new();
        for (i, &slot) in self.cache.asset_module_idx.iter().enumerate() {
            h.write_u8(slot);
            h.write_u32(self.cache.tex_masks[usize::from(slot)]);
            h.write_u32(self.param_blocks[i].control_words[0]);
        }
        for slot in 0..self.cache.count {
            h.write_bytes(self.module_text(slot));
        }
        h.finish()
    }
}

/// True when no two modules have the same text.
fn p5_texts_differ(v2: &P5V2State) -> bool {
    (0..v2.cache.count).all(|i| (0..i).all(|j| v2.module_text(i) != v2.module_text(j)))
}

fn run_p5() -> KernelResult {
    let assets = p5_build_128_assets();
    let mut base = P5BaselineState::new();
    let mut v2 = P5V2State::new();

    let (base_us, v2_us, _, _) = measure_pair_us(
        2,
        12,
        || base.cook_all_by_text(&assets).expect("the assets are valid"),
        || v2.cook_all_pruned_dedup(&assets).expect("the assets are valid"),
    );
    let baseline_work = base.cook_all_by_text(&assets).expect("the assets are valid");
    let v2_work = v2.cook_all_pruned_dedup(&assets).expect("the assets are valid");

    // Verify invariants: 128 -> 12 unique modules, 0 dead IfConst(false) textures (slots 4/5), live parity, ML <= 3
    let dead_mask = (1u32 << 4) | (1u32 << 5);
    let mask_of = |c: &ModuleCache, i: usize| c.tex_masks[usize::from(c.asset_module_idx[i])];
    let clean = assets.iter().enumerate().all(|(i, a)| {
        let (b, v) = (mask_of(&base.cache, i), mask_of(&v2.cache, i));
        b & dead_mask == dead_mask && v == b & !dead_mask && (!a.is_ml_profile || v.count_ones() <= 3)
    });
    let texts_differ = p5_texts_differ(&v2);
    let text_bytes = |c: &ModuleCache| c.lens[..c.count].iter().sum::<usize>();

    let baseline_bytes = base.billed_bytes();
    let v2_bytes = v2.billed_bytes();
    let invariant_ok = v2.cache.count == P5_TOPOLOGIES && clean && texts_differ;

    KernelResult {
        id: "P5",
        name: "proc_mat_vfx_ast_prune_dedup_v2",
        subsystem: "D17/VX4a/Stage.define",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work,
        v2_work,
        work_reduction_pct: reduction_pct(baseline_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest: v2.digest(),
        invariant_ok,
        notes: format!(
            "validator runs 128->{} (baseline {}), WGSL {}B (baseline {}B), dead_IfConst_tex=0, distinct texts={texts_differ}, names and types not checked",
            v2.cache.count,
            base.cache.count,
            text_bytes(&v2.cache),
            text_bytes(&base.cache),
        ),
    }
}

// ============================================================================
// P6: proc_custom_wgsl_census_fallback_v2 (D17 / VX4 / Stage.define / Stage.render)
// ============================================================================

const P6_DISPATCHES: usize = 512;
const P6_DH_CUSTOM_MAX: usize = 8; // <= 4 render + <= 4 compute
const P6_DL_CUSTOM_MAX: usize = 4; // <= 2 render + <= 2 compute

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PsoCensusReport {
    pub core_active: usize,
    pub custom_slots: usize,
    pub total_active: usize,
    /// Most pipelines that can exist at once: the 4x and 1x union on ML, the extended set on DH.
    pub largest_set: usize,
    pub hard_ceiling: usize,
    pub compute_total: usize,
}

/// Core pipelines per tier as in the PSO manifest of `render_core_v2.rs`, plus the custom slots.
pub fn pso_census_for_tier(tier: GfxTier, custom_render: usize, custom_compute: usize) -> PsoCensusReport {
    match tier {
        GfxTier::Ml => PsoCensusReport {
            core_active: 30,
            custom_slots: 0,
            total_active: 30,
            largest_set: 36,
            hard_ceiling: 45,
            compute_total: 1, // strictly L6_SKINNING
        },
        GfxTier::Mh => PsoCensusReport {
            core_active: 35,
            custom_slots: 0,
            total_active: 35,
            largest_set: 35,
            hard_ceiling: 70,
            compute_total: 1, // strictly L6_SKINNING
        },
        GfxTier::Dl => PsoCensusReport {
            core_active: 41,
            custom_slots: custom_render + custom_compute,
            total_active: 41 + custom_render + custom_compute,
            largest_set: 41 + custom_render + custom_compute,
            hard_ceiling: 90,
            compute_total: 8 + custom_compute,
        },
        GfxTier::Dh => PsoCensusReport {
            core_active: 45,
            custom_slots: custom_render + custom_compute,
            total_active: 45 + custom_render + custom_compute,
            // VX4_DH_CUSTOM_ESCAPE is one of the 51 extended pipelines and one of the custom slots.
            largest_set: 51 + custom_render.saturating_sub(1) + custom_compute,
            hard_ceiling: 100,
            compute_total: 9 + custom_compute,
        },
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CustomShaderSpec<'a> {
    pub key: &'a str,
    pub is_compute: bool,
    pub is_ugc_mod: bool,
    pub mobile_fallback_kernel_id: u32,
    pub fallback_uber_id: u32,
    pub wgsl: &'a str,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
struct SealedCustomSlot64 {
    handle_h64: u64,
    key_hash: u64,
    mobile_fallback_kernel_id: u32,
    fallback_uber_id: u32,
    is_compute: u8,
    ssbo_count: u8,
    slot_id: u16,
    workgroup_sram_bytes: u32,
    wgsl_blake3: [u8; 32],
}

const _: () = assert!(size_of::<SealedCustomSlot64>() == 64);

/// `slot_id` of an entry that has only its fallback, as every entry on MH and ML.
const P6_NO_PSO: u16 = u16::MAX;
/// Group count per axis that every WebGPU device accepts.
const WEBGPU_MAX_GROUPS_PER_AXIS: u32 = 65_535;
const P6_MAX_PARAM_BYTES: u32 = 256;
/// Bits of `CustomDispatchCmd32::flags` that a row may set.
const P6_FLAGS: u16 = 0x3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchOutcome {
    SubmittedGpu(u16),
    TierFallbackRequired(u32),
    FuelDeferred,
}

/// Returns `(byte_size, byte_align)` for built-in WGSL types or previously parsed `struct`s.
fn wgsl_type_layout(tok: &[u8], structs: &[(u64, Option<(u32, u32)>)], struct_cnt: usize) -> Option<(u32, u32)> {
    match tok {
        b"u32" | b"i32" | b"f32" | b"bool" | b"atomic" => Some((4, 4)),
        b"vec2" | b"vec2f" | b"vec2u" | b"vec2i" => Some((8, 8)),
        b"vec3" | b"vec3f" | b"vec3u" | b"vec3i" => Some((12, 16)),
        b"vec4" | b"vec4f" | b"vec4u" | b"vec4i" => Some((16, 16)),
        b"mat2x2" | b"mat2x2f" => Some((16, 8)),
        b"mat2x3" | b"mat2x3f" | b"mat2x4" | b"mat2x4f" => Some((32, 16)),
        b"mat4x2" | b"mat4x2f" => Some((32, 8)),
        b"mat3x2" | b"mat3x2f" => Some((24, 8)),
        b"mat3x3" | b"mat3x3f" | b"mat3x4" | b"mat3x4f" => Some((48, 16)),
        b"mat4x3" | b"mat4x3f" | b"mat4x4" | b"mat4x4f" => Some((64, 16)),
        _ => {
            let h = fnv1a64(tok);
            for i in 0..struct_cnt {
                if structs[i].0 == h {
                    return structs[i].1;
                }
            }
            None
        }
    }
}

/// Strips `//` line comments and nested `/* ... */` block comments BEFORE lexical scanning.
/// Preserves token separation via single ASCII space (`' '`) / newline (`'\n'`).
fn strip_wgsl_comments(bytes: &[u8]) -> Result<Vec<u8>, ProcGfxError> {
    let n = bytes.len();
    let mut out = Vec::with_capacity(n);
    let mut i = 0usize;
    let mut block_depth = 0u32;
    while i < n {
        let b = bytes[i];
        if block_depth > 0 {
            if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                block_depth += 1;
                i += 2;
            } else if b == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                block_depth -= 1;
                i += 2;
                if block_depth == 0 {
                    out.push(b' ');
                }
            } else {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            block_depth = 1;
            i += 2;
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            while i < n && !is_wgsl_line_break(&bytes[i..]) {
                i += 1;
            }
            out.push(b' ');
            continue;
        }
        out.push(b);
        i += 1;
    }
    if block_depth != 0 {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    }
    Ok(out)
}

/// Validates static bounded `for (var i = <int>; i < <int>; i += <step>)` (max 256 iterations)
/// on already comment-stripped WGSL bytes, enforcing checked `i128` bounds and unsigned countdown safety.
fn validate_wgsl_for_header(
    bytes: &[u8],
    after_for_idx: usize,
) -> Result<(usize, Vec<u8>, u64), ProcGfxError> {
    let n = bytes.len();
    let mut i = after_for_idx;
    while i < n && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= n || bytes[i] != b'(' {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    }
    let header_start = i + 1;
    let mut paren_depth = 1i32;
    i += 1;
    let mut header_end = None;
    while i < n {
        let b = bytes[i];
        if b == b'(' {
            paren_depth += 1;
        } else if b == b')' {
            paren_depth -= 1;
            if paren_depth == 0 {
                header_end = Some(i);
                break;
            }
        }
        i += 1;
    }
    let header_end = header_end.ok_or(ProcGfxError::UnboundedLoopForbidden)?;
    let header_str = core::str::from_utf8(&bytes[header_start..header_end])
        .map_err(|_| ProcGfxError::UnboundedLoopForbidden)?;
    let mut parts = header_str.split(';');
    let init = parts.next().unwrap_or("").trim();
    let cond = parts.next().unwrap_or("").trim();
    let upd = parts.next().unwrap_or("").trim();
    if parts.next().is_some() || init.is_empty() || cond.is_empty() || upd.is_empty() {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    }

    // Returns (value_i128, suffix: Some(true)='u', Some(false)='i', None=unsuffixed)
    let parse_int = |mut s: &str| -> Option<(i128, Option<bool>)> {
        s = s.trim();
        let suffix = if let Some(rest) = s.strip_suffix('u') {
            s = rest;
            Some(true)
        } else if let Some(rest) = s.strip_suffix('i') {
            s = rest;
            Some(false)
        } else {
            None
        };
        if s.is_empty()
            || s.starts_with("0x")
            || s.starts_with("0X")
            || s.starts_with("-0x")
            || s.starts_with("-0X")
        {
            return None;
        }
        let v = s.parse::<i128>().ok()?;
        if suffix == Some(true) && v < 0 {
            return None;
        }
        Some((v, suffix))
    };

    // init: `var <name> [: <ty>] = <int>`
    let init_rest = init
        .strip_prefix("var")
        .filter(|r| r.starts_with(|c: char| c.is_ascii_whitespace()))
        .ok_or(ProcGfxError::UnboundedLoopForbidden)?
        .trim();
    let eq_pos = init_rest.find('=').ok_or(ProcGfxError::UnboundedLoopForbidden)?;
    let lhs = init_rest[..eq_pos].trim();
    let rhs = init_rest[eq_pos + 1..].trim();
    let (var_name, decl_ty) = if let Some(colon) = lhs.find(':') {
        let vn = lhs[..colon].trim();
        let ty = lhs[colon + 1..].trim();
        if ty != "u32" && ty != "i32" {
            return Err(ProcGfxError::UnboundedLoopForbidden);
        }
        (vn, Some(ty))
    } else {
        (lhs, None)
    };
    if var_name.is_empty()
        || var_name.as_bytes()[0].is_ascii_digit()
        || !var_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    }
    let (start_val, start_suf) = parse_int(rhs).ok_or(ProcGfxError::UnboundedLoopForbidden)?;

    // cond: `<var_name> <cmp> <int>`
    let cond_rest = cond
        .strip_prefix(var_name)
        .ok_or(ProcGfxError::UnboundedLoopForbidden)?
        .trim();
    let (is_inc, inclusive, end_s) = if let Some(s) = cond_rest.strip_prefix("<=") {
        (true, true, s)
    } else if let Some(s) = cond_rest.strip_prefix('<') {
        (true, false, s)
    } else if let Some(s) = cond_rest.strip_prefix(">=") {
        (false, true, s)
    } else if let Some(s) = cond_rest.strip_prefix('>') {
        (false, false, s)
    } else {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    };
    let (end_val, end_suf) = parse_int(end_s).ok_or(ProcGfxError::UnboundedLoopForbidden)?;

    // upd: `<var>++` | `++<var>` | `<var> += <k>` | `<var> = <var> + <k>` (or `-`)
    let (step, step_suf): (i128, Option<bool>) = if let Some(s) = upd.strip_prefix(var_name) {
        let s = s.trim();
        if s == "++" && is_inc {
            (1, None)
        } else if s == "--" && !is_inc {
            (1, None)
        } else if let Some(k) = s.strip_prefix("+=").filter(|_| is_inc) {
            parse_int(k).ok_or(ProcGfxError::UnboundedLoopForbidden)?
        } else if let Some(k) = s.strip_prefix("-=").filter(|_| !is_inc) {
            parse_int(k).ok_or(ProcGfxError::UnboundedLoopForbidden)?
        } else if let Some(expr) = s.strip_prefix('=') {
            let expr = expr
                .trim()
                .strip_prefix(var_name)
                .ok_or(ProcGfxError::UnboundedLoopForbidden)?
                .trim();
            if is_inc {
                let k = expr
                    .strip_prefix('+')
                    .ok_or(ProcGfxError::UnboundedLoopForbidden)?;
                parse_int(k).ok_or(ProcGfxError::UnboundedLoopForbidden)?
            } else {
                let k = expr
                    .strip_prefix('-')
                    .ok_or(ProcGfxError::UnboundedLoopForbidden)?;
                parse_int(k).ok_or(ProcGfxError::UnboundedLoopForbidden)?
            }
        } else {
            return Err(ProcGfxError::UnboundedLoopForbidden);
        }
    } else if is_inc && upd == format!("++{var_name}") {
        (1, None)
    } else if !is_inc && upd == format!("--{var_name}") {
        (1, None)
    } else {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    };
    if step <= 0 {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    }

    // Reconcile signedness (`u32` vs `i32`); reject conflicting type annotations/suffixes
    let has_u = start_suf == Some(true) || end_suf == Some(true) || step_suf == Some(true);
    let has_i = start_suf == Some(false) || end_suf == Some(false) || step_suf == Some(false);
    if has_u && has_i {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    }
    if decl_ty == Some("u32") && (has_i || start_val < 0 || end_val < 0) {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    }
    if decl_ty == Some("i32") && has_u {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    }
    let is_unsigned = decl_ty == Some("u32") || has_u;
    if is_unsigned {
        if start_val < 0
            || end_val < 0
            || start_val > i128::from(u32::MAX)
            || end_val > i128::from(u32::MAX)
            || step > i128::from(u32::MAX)
        {
            return Err(ProcGfxError::UnboundedLoopForbidden);
        }
        // Ban unsigned countdowns with `>= 0u` or `>= 0` (wrap 0u - step -> u32::MAX)
        if !is_inc && inclusive && end_val <= 0 {
            return Err(ProcGfxError::UnboundedLoopForbidden);
        }
    }

    let adj: i128 = if inclusive { 1 } else { 0 };
    let diff = if is_inc {
        end_val.checked_sub(start_val).and_then(|d| d.checked_add(adj))
    } else {
        start_val.checked_sub(end_val).and_then(|d| d.checked_add(adj))
    }
    .ok_or(ProcGfxError::UnboundedLoopForbidden)?;

    let iters = if diff <= 0 {
        0i128
    } else {
        diff.checked_add(step - 1)
            .ok_or(ProcGfxError::UnboundedLoopForbidden)?
            / step
    };
    if iters > 256 {
        return Err(ProcGfxError::UnboundedLoopForbidden);
    }
    if iters > 0 {
        let last_off = (iters - 1)
            .checked_mul(step)
            .ok_or(ProcGfxError::UnboundedLoopForbidden)?;
        if is_inc {
            let last_val = start_val
                .checked_add(last_off)
                .ok_or(ProcGfxError::UnboundedLoopForbidden)?;
            let next_val = last_val
                .checked_add(step)
                .ok_or(ProcGfxError::UnboundedLoopForbidden)?;
            let max_v = if is_unsigned {
                i128::from(u32::MAX)
            } else {
                i128::from(i32::MAX)
            };
            if next_val > max_v {
                return Err(ProcGfxError::UnboundedLoopForbidden);
            }
        } else {
            let last_val = start_val
                .checked_sub(last_off)
                .ok_or(ProcGfxError::UnboundedLoopForbidden)?;
            let next_val = last_val
                .checked_sub(step)
                .ok_or(ProcGfxError::UnboundedLoopForbidden)?;
            let min_v = if is_unsigned { 0i128 } else { i128::from(i32::MIN) };
            if next_val < min_v {
                return Err(ProcGfxError::UnboundedLoopForbidden);
            }
        }
    }
    Ok((header_end + 1, var_name.as_bytes().to_vec(), iters as u64))
}

/// Loop bodies plus user-function calls that one invocation may execute, summed over the module's
/// most expensive entry point. Nested loops multiply and a call costs its callee's work plus one.
pub const WGSL_MAX_LOOP_WORK: u64 = 4_096;
/// Longest chain of calls, those in a loop of 0 rounds included, which add no work. It bounds the stack of
/// `wgsl_fn_work`.
const WGSL_MAX_CALL_CHAIN: usize = 4_096;

#[derive(Default)]
struct WgslFn {
    name: u64,
    loop_bodies: u64,
    calls: Vec<(u64, u64)>, // callee name hash, executions of the call site
    total: Option<(u64, usize)>, // work, calls in the longest chain from here
}

/// Returns the work of function `f` and the calls in the longest chain that starts there. None for a recursive call
/// (which WGSL forbids) and for a chain above `WGSL_MAX_CALL_CHAIN`, whatever the order of the functions.
fn wgsl_fn_work(fns: &mut [WgslFn], f: usize, depth: usize) -> Option<(u64, usize)> {
    if let Some(t) = fns[f].total {
        return Some(t);
    }
    if depth > fns.len().min(WGSL_MAX_CALL_CHAIN) {
        return None;
    }
    let (mut total, mut chain) = (fns[f].loop_bodies, 0);
    for c in 0..fns[f].calls.len() {
        let (callee, times) = fns[f].calls[c];
        if let Some(g) = fns.iter().position(|g| g.name == callee) {
            let (work, calls) = wgsl_fn_work(fns, g, depth + 1)?;
            total = total.saturating_add(times.saturating_mul(work.saturating_add(1)));
            chain = chain.max(calls + 1);
        }
    }
    if chain > WGSL_MAX_CALL_CHAIN {
        return None;
    }
    fns[f].total = Some((total, chain));
    fns[f].total
}

/// WGSL lexer over a copy of the source without its comments. It reads tokens and limits in one pass; only the
/// memory rule looks names up by reading again, `MAX_READ_BYTES` at most. It is a filter in front of a WGSL
/// compiler, which checks names and types.
/// Enforces:
/// - 0 `override`, 0 `alias`, 0 `enable`, ASCII source outside comments
/// - 0 banned tokens: names that start with `subgroup` or `quad`, `num_subgroups`, `immediate`, `push_constant`, `binding_array`, half precision and 64-bit types and literals, `map_read`
/// - <= 16 structs; no struct or function with the name of a built-in type
/// - <= 127 open braces and <= 127 open brackets (`WgslNesting`, which `R12` shares)
/// - `var<private>` <= 8,192 B for one entry point and variables <= 8,192 B in one function, as in section 2.4 "Limits" of the WGSL specification (`WgslMemory`, which `R12` shares)
/// - `var<workgroup>` SRAM <= 4,096 B (handles scalars/vecs/mats/atomics/structs AND `array<Elem, N>`, rejects hex/non-decimal/unknown/nested `array<array<...>>`)
/// - `@workgroup_size(x, y, z)` product <= 128 AND axis limits `x <= 128, y <= 128, z <= 64` (universal WebGPU-Core floor)
/// - `var<storage` <= 4 SSBOs and all sampled/depth/storage/multisampled/cube textures <= 4
/// - at most 1 `discard` and no nested `return` in a fragment entry point (98fa7be), 0 `loop {}` / `while (...) {}`, static `for` bound <= 256 and `WGSL_MAX_LOOP_WORK`
///
/// It does not check the index of a bind group, the number of samplers, the size, number or layout of uniform buffers
/// or the number of storage textures on their own. The cook reads these from Naga reflection and compares them with
/// the tier limits.
pub fn verify_custom_wgsl_single_pass(
    wgsl: &str,
    is_compute: bool,
    scratch: &mut [u8],
) -> Result<(u8, u32, u64), ProcGfxError> {
    let (ssbo, sram, hash, _) = verify_wgsl_limits(wgsl, is_compute, scratch, 4)?;
    Ok((ssbo, sram, hash))
}

/// The same checks with another texture budget. Also returns whether the source has an entry point of
/// the stage.
fn verify_wgsl_limits(
    wgsl: &str,
    is_compute: bool,
    scratch: &mut [u8],
    max_textures: u32,
) -> Result<(u8, u32, u64, bool), ProcGfxError> {
    let stripped = strip_wgsl_comments(wgsl.as_bytes())?;
    let bytes = stripped.as_slice();
    let n = bytes.len();
    let mut i = 0usize;
    let mut brace_depth = 0u32;
    let mut nesting = WgslNesting::default();
    let mut ssbo_count = 0u32;
    let mut tex_count = 0u32;
    let mut sram_bytes = 0u32;
    // WebGPU counts each workgroup variable with its size rounded up to 16 B.
    let limit_bytes = |size: u32| size.div_ceil(16).saturating_mul(16);
    let mut discard_count = 0u32;

    // Struct layout table for `var<workgroup> v: MyStruct` / `array<MyStruct, N>`
    let mut structs: [(u64, Option<(u32, u32)>); 16] = [(0, None); 16];
    let mut struct_cnt = 0usize;
    let mut saw_struct_kw = false;
    let mut in_struct_body = false;
    let mut struct_brace_depth = 0u32;
    let mut cur_struct_hash = 0u64;
    let mut cur_struct_size = 0u32;
    let mut cur_struct_align = 1u32;
    let mut cur_struct_valid = true;
    let mut struct_after_colon = false;
    let mut struct_in_array = false;
    let mut struct_angle_depth = 0i32;
    let mut struct_expect_count = false;
    let mut struct_elem_layout: Option<(u32, u32)> = None;
    let mut struct_field_done = false;

    // var<workgroup> parser state
    let mut saw_var_kw = false;
    let mut in_var_addr = false;
    let mut var_addr_angle = 0i32;
    let mut saw_var_workgroup = false;
    let mut wg_after_colon = false;
    let mut wg_in_array = false;
    let mut wg_angle_depth = 0i32;
    let mut wg_expect_count = false;
    let mut wg_array_elem_bytes = 0u32;
    let mut wg_type_bytes = 0u32;
    let mut wg_has_type = false;

    // @workgroup_size(x, y, z) parser state
    let mut saw_wg_size_attr = false;
    let mut in_wg_size_parens = false;
    let mut wg_size_prod = 1u32;
    let mut wg_size_args = 0u32;

    // Bounded `for` loop body variable-mutation guard
    let mut for_var_stack: [([u8; 32], usize, u32); 4] = [([0u8; 32], 0, 0); 4];
    let mut for_stack_len = 0usize;
    let mut pending_for_var: Option<([u8; 32], usize, u64)> = None;
    let mut loop_execs = [1u64; 5]; // executions of the body at each `for` depth
    let mut fns: Vec<WgslFn> = Vec::new();
    let mut saw_fn_kw = false;
    let mut in_fn_header = false; // from `fn` to the body

    let mut tok_len = 0usize;
    let mut frag_pending = false;
    let mut has_entry = false;
    let mut frag_depth = 0u32;
    let mut h = Fnv1a64::new();

    while i < n {
        let b = bytes[i];
        if !b.is_ascii() {
            return Err(ProcGfxError::BannedWebGpuToken);
        }
        if !nesting.see(&bytes[i..=i]) {
            return Err(ProcGfxError::NestingLimitExceeded);
        }
        if in_wg_size_parens && !(b.is_ascii_digit() || b.is_ascii_whitespace() || b == b',' || b == b')') {
            return Err(ProcGfxError::WorkgroupSizeExceeded);
        }
        if pending_for_var.is_some() && !b.is_ascii_whitespace() && b != b'{' {
            return Err(ProcGfxError::UnboundedLoopForbidden);
        }

        if b == b'{' {
            brace_depth += 1;
            in_fn_header = false;
            if frag_pending {
                frag_pending = false;
                frag_depth = brace_depth;
            }
            if let Some((vbuf, vlen, iters)) = pending_for_var.take() {
                if for_stack_len >= for_var_stack.len() {
                    return Err(ProcGfxError::UnboundedLoopForbidden);
                }
                for_var_stack[for_stack_len] = (vbuf, vlen, brace_depth);
                for_stack_len += 1;
                let execs = loop_execs[for_stack_len - 1].saturating_mul(iters);
                loop_execs[for_stack_len] = execs;
                let f = fns.last_mut().ok_or(ProcGfxError::UnboundedLoopForbidden)?;
                f.loop_bodies = f.loop_bodies.saturating_add(execs);
            }
            if saw_struct_kw && cur_struct_hash != 0 {
                saw_struct_kw = false;
                in_struct_body = true;
                struct_brace_depth = brace_depth;
                cur_struct_size = 0;
                cur_struct_align = 1;
                cur_struct_valid = true;
                struct_after_colon = false;
                struct_in_array = false;
                struct_angle_depth = 0;
                struct_expect_count = false;
                struct_elem_layout = None;
                struct_field_done = false;
            }
        } else if b == b'}' {
            if in_struct_body && brace_depth == struct_brace_depth {
                if struct_after_colon && !struct_field_done {
                    if let Some((sz, al)) = struct_elem_layout {
                        if !struct_in_array {
                            let off = align_up_usize(cur_struct_size as usize, al as usize) as u32;
                            cur_struct_size = off.saturating_add(sz);
                            cur_struct_align = cur_struct_align.max(al);
                        } else {
                            cur_struct_valid = false;
                        }
                    } else {
                        cur_struct_valid = false;
                    }
                }
                let final_layout = if cur_struct_valid && cur_struct_size > 0 {
                    Some((
                        align_up_usize(cur_struct_size as usize, cur_struct_align as usize) as u32,
                        cur_struct_align,
                    ))
                } else {
                    None
                };
                if struct_cnt == structs.len() {
                    return Err(ProcGfxError::StructLimitExceeded);
                }
                structs[struct_cnt] = (cur_struct_hash, final_layout);
                struct_cnt += 1;
                in_struct_body = false;
                cur_struct_hash = 0;
            }
            if for_stack_len > 0 && for_var_stack[for_stack_len - 1].2 == brace_depth {
                for_stack_len -= 1;
            }
            if frag_depth == brace_depth {
                frag_depth = 0;
            }
            brace_depth = brace_depth.saturating_sub(1);
        } else if b == b':' {
            saw_var_kw = false;
            if saw_var_workgroup {
                wg_after_colon = true;
            } else if in_struct_body {
                struct_after_colon = true;
                struct_in_array = false;
                struct_angle_depth = 0;
                struct_expect_count = false;
                struct_elem_layout = None;
                struct_field_done = false;
            }
        } else if b == b';' {
            saw_var_kw = false;
            in_var_addr = false;
            var_addr_angle = 0;
            if saw_var_workgroup {
                if !wg_has_type {
                    return Err(ProcGfxError::WorkgroupSramExceeded);
                }
                if !wg_in_array {
                    sram_bytes = sram_bytes.saturating_add(limit_bytes(wg_type_bytes));
                    if sram_bytes > 4_096 {
                        return Err(ProcGfxError::WorkgroupSramExceeded);
                    }
                }
            }
            saw_var_workgroup = false;
            wg_after_colon = false;
            wg_in_array = false;
            wg_angle_depth = 0;
            wg_expect_count = false;
            wg_array_elem_bytes = 0;
            wg_type_bytes = 0;
            wg_has_type = false;
            if in_struct_body && struct_after_colon {
                if !struct_field_done {
                    if let Some((sz, al)) = struct_elem_layout {
                        if !struct_in_array {
                            let off = align_up_usize(cur_struct_size as usize, al as usize) as u32;
                            cur_struct_size = off.saturating_add(sz);
                            cur_struct_align = cur_struct_align.max(al);
                        } else {
                            cur_struct_valid = false;
                        }
                    } else {
                        cur_struct_valid = false;
                    }
                }
                struct_after_colon = false;
                struct_in_array = false;
                struct_field_done = false;
            }
        } else if b == b',' && in_struct_body && struct_after_colon && struct_angle_depth == 0 {
            if !struct_field_done {
                if let Some((sz, al)) = struct_elem_layout {
                    if !struct_in_array {
                        let off = align_up_usize(cur_struct_size as usize, al as usize) as u32;
                        cur_struct_size = off.saturating_add(sz);
                        cur_struct_align = cur_struct_align.max(al);
                    } else {
                        cur_struct_valid = false;
                    }
                } else {
                    cur_struct_valid = false;
                }
            }
            struct_after_colon = false;
            struct_in_array = false;
            struct_field_done = false;
        } else if in_var_addr {
            if b == b'<' {
                var_addr_angle += 1;
            } else if b == b'>' {
                var_addr_angle -= 1;
                if var_addr_angle <= 0 {
                    in_var_addr = false;
                    var_addr_angle = 0;
                    saw_var_kw = false;
                }
            }
        } else if saw_var_kw && b == b'<' {
            in_var_addr = true;
            var_addr_angle = 1;
        } else if in_struct_body && struct_after_colon && (b == b'<' || struct_in_array || struct_angle_depth > 0) {
            if b == b'<' {
                struct_angle_depth += 1;
            } else if b == b'>' {
                struct_angle_depth -= 1;
                if struct_angle_depth <= 0 {
                    if struct_in_array && !struct_field_done {
                        cur_struct_valid = false;
                    }
                    struct_in_array = false;
                    struct_angle_depth = 0;
                    struct_expect_count = false;
                }
            } else if b == b',' && struct_in_array && struct_angle_depth == 1 {
                struct_expect_count = true;
            }
        } else if saw_var_workgroup && wg_after_colon && (b == b'<' || wg_in_array || wg_angle_depth > 0) {
            if b == b'<' {
                wg_angle_depth += 1;
            } else if b == b'>' {
                wg_angle_depth -= 1;
                if wg_angle_depth <= 0 {
                    if wg_in_array && !wg_has_type {
                        return Err(ProcGfxError::WorkgroupSramExceeded);
                    }
                    wg_in_array = false;
                    wg_angle_depth = 0;
                    wg_expect_count = false;
                }
            } else if b == b',' && wg_in_array && wg_angle_depth == 1 {
                wg_expect_count = true;
            }
        } else if saw_wg_size_attr && b == b'(' {
            in_wg_size_parens = true;
            saw_wg_size_attr = false;
            wg_size_prod = 1;
            wg_size_args = 0;
        } else if in_wg_size_parens && b == b')' {
            in_wg_size_parens = false;
            if wg_size_args == 0 || wg_size_args > 3 || wg_size_prod == 0 || wg_size_prod > 128 {
                return Err(ProcGfxError::WorkgroupSizeExceeded);
            }
        }

        if b.is_ascii_alphanumeric() || b == b'_' {
            let start = i;
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let tok = &bytes[start..i];
            h.write_bytes(tok);
            // White space may stand between `@` and the name of the attribute.
            let is_attribute =
                bytes[..start].iter().rev().find(|b| !b.is_ascii_whitespace()) == Some(&b'@');
            has_entry |= is_attribute && tok == (if is_compute { &b"compute"[..] } else { &b"fragment"[..] });
            let copy_n = tok.len().min(scratch.len().saturating_sub(tok_len));
            if copy_n > 0 {
                scratch[tok_len..tok_len + copy_n].copy_from_slice(&tok[..copy_n]);
                tok_len = (tok_len + copy_n) % scratch.len().max(1);
            }

            if saw_fn_kw {
                saw_fn_kw = false;
                if is_wgsl_type_name(tok) {
                    return Err(ProcGfxError::BannedWebGpuToken);
                }
                fns.push(WgslFn { name: fnv1a64(tok), ..WgslFn::default() });
            } else if tok == b"fn" {
                (saw_fn_kw, in_fn_header) = (true, true);
            } else if brace_depth > 0 && !fns.is_empty() {
                let mut k = i;
                while k < n && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < n && bytes[k] == b'(' {
                    let execs = loop_execs[for_stack_len];
                    fns.last_mut().unwrap().calls.push((fnv1a64(tok), execs));
                }
            }
            if tok == b"override" {
                return Err(ProcGfxError::RuntimeOverrideForbidden);
            }
            if is_banned_wgsl_name(tok) || tok == b"map_read" {
                return Err(ProcGfxError::BannedWebGpuToken);
            }
            if in_struct_body
                && !struct_after_colon
                && (tok == b"size" || tok == b"align")
                && is_attribute
            {
                return Err(ProcGfxError::WorkgroupSramExceeded);
            }
            if tok == b"fragment" && is_attribute {
                frag_pending = true;
            } else if tok == b"return" && frag_depth != 0 && brace_depth > frag_depth {
                return Err(ProcGfxError::MultiExitDiscardViolation);
            }
            if tok == b"loop" || tok == b"while" {
                return Err(ProcGfxError::UnboundedLoopForbidden);
            }
            if tok == b"for" {
                let (next_i, vbytes, iters) = validate_wgsl_for_header(bytes, i)?;
                if vbytes.len() > 32 {
                    return Err(ProcGfxError::UnboundedLoopForbidden);
                }
                let mut vbuf = [0u8; 32];
                let vl = vbytes.len().min(32);
                vbuf[..vl].copy_from_slice(&vbytes[..vl]);
                pending_for_var = Some((vbuf, vl, iters));
                i = next_i;
                continue;
            }
            // Check if a bounded `for` loop variable is mutated inside its body (all WGSL mutation ops & `&var`)
            if for_stack_len > 0 {
                let mut is_field_access = false;
                let mut p_dot = start;
                while p_dot > 0 && bytes[p_dot - 1].is_ascii_whitespace() {
                    p_dot -= 1;
                }
                if p_dot > 0 && bytes[p_dot - 1] == b'.' {
                    is_field_access = true;
                }
                if !is_field_access {
                    for fidx in 0..for_stack_len {
                        let (ref vbuf, vl, _) = for_var_stack[fidx];
                        if tok == &vbuf[..vl] {
                            let mut k = i;
                            while k < n && (bytes[k].is_ascii_whitespace() || bytes[k] == b')') {
                                k += 1;
                            }
                            let post_mut = k < n
                                && ((bytes[k] == b'=' && (k + 1 >= n || bytes[k + 1] != b'='))
                                    || (k + 1 < n
                                        && matches!(
                                            &bytes[k..k + 2],
                                            b"++"
                                                | b"--"
                                                | b"+="
                                                | b"-="
                                                | b"*="
                                                | b"/="
                                                | b"%="
                                                | b"&="
                                                | b"|="
                                                | b"^="
                                        ))
                                    || (k + 2 < n
                                        && (&bytes[k..k + 3] == b"<<=" || &bytes[k..k + 3] == b">>=")));
                            // Also catch prefix `++var`, `--var`, and unary address-of `&var` (incl. `&(var)`)
                            let mut p = start;
                            while p > 0 && bytes[p - 1].is_ascii_whitespace() {
                                p -= 1;
                            }
                            let pre_inc_dec = p >= 2
                                && (&bytes[p - 2..p] == b"++" || &bytes[p - 2..p] == b"--");
                            let mut q = p;
                            while q > 0 && (bytes[q - 1].is_ascii_whitespace() || bytes[q - 1] == b'(') {
                                q -= 1;
                            }
                            let addr_of = if q >= 1 && bytes[q - 1] == b'&' {
                                let mut r = q - 1;
                                while r > 0 && bytes[r - 1].is_ascii_whitespace() {
                                    r -= 1;
                                }
                                if r == 0 {
                                    true
                                } else {
                                    let prev_b = bytes[r - 1];
                                    if prev_b == b'&' {
                                        false // `&&` logical AND
                                    } else if !prev_b.is_ascii_alphanumeric()
                                        && prev_b != b'_'
                                        && prev_b != b')'
                                        && prev_b != b']'
                                    {
                                        true
                                    } else {
                                        // Check for `return &var`
                                        let mut t0 = r;
                                        while t0 > 0
                                            && (bytes[t0 - 1].is_ascii_alphanumeric() || bytes[t0 - 1] == b'_')
                                        {
                                            t0 -= 1;
                                        }
                                        &bytes[t0..r] == b"return"
                                    }
                                }
                            } else {
                                false
                            };
                            if post_mut || pre_inc_dec || addr_of {
                                return Err(ProcGfxError::UnboundedLoopForbidden);
                            }
                        }
                    }
                }
            }

            if tok == b"workgroup_size" {
                saw_wg_size_attr = true;
            } else if in_wg_size_parens {
                let mut val = 0u32;
                for &d in tok {
                    if !d.is_ascii_digit() {
                        return Err(ProcGfxError::WorkgroupSizeExceeded);
                    }
                    val = val.saturating_mul(10).saturating_add((d - b'0') as u32);
                }
                wg_size_args += 1;
                let axis_cap = match wg_size_args {
                    1 | 2 => 128,
                    3 => 64,
                    _ => return Err(ProcGfxError::WorkgroupSizeExceeded),
                };
                if val == 0 || val > axis_cap {
                    return Err(ProcGfxError::WorkgroupSizeExceeded);
                }
                wg_size_prod = wg_size_prod.saturating_mul(val);
                if wg_size_prod > 128 {
                    return Err(ProcGfxError::WorkgroupSizeExceeded);
                }
            } else if tok == b"struct" && !in_struct_body {
                saw_struct_kw = true;
                cur_struct_hash = 0;
            } else if saw_struct_kw {
                // WGSL lets a struct take the name of a built-in type, which has another size here.
                if is_wgsl_type_name(tok) {
                    return Err(ProcGfxError::BannedWebGpuToken);
                }
                cur_struct_hash = fnv1a64(tok);
            } else if in_struct_body && struct_after_colon {
                if tok == b"array" {
                    if struct_in_array {
                        cur_struct_valid = false;
                    } else {
                        struct_in_array = true;
                        struct_angle_depth = 0;
                        struct_expect_count = false;
                        struct_elem_layout = None;
                    }
                } else if struct_in_array && struct_expect_count && struct_angle_depth == 1 {
                    let mut count = 0u32;
                    let mut digits_ok = !tok.is_empty();
                    for &d in tok {
                        if !d.is_ascii_digit() {
                            digits_ok = false;
                            break;
                        }
                        count = count.saturating_mul(10).saturating_add((d - b'0') as u32);
                    }
                    if digits_ok && count > 0 {
                        let mut k = i;
                        while k < n && bytes[k].is_ascii_whitespace() {
                            k += 1;
                        }
                        if k >= n || !matches!(bytes[k], b'>' | b',') {
                            return Err(ProcGfxError::WorkgroupSramExceeded);
                        }
                        if let Some((esz, eal)) = struct_elem_layout {
                            let stride = align_up_usize(esz as usize, eal as usize) as u32;
                            let off = align_up_usize(cur_struct_size as usize, eal as usize) as u32;
                            cur_struct_size = off.saturating_add(count.saturating_mul(stride));
                            cur_struct_align = cur_struct_align.max(eal);
                            struct_field_done = true;
                        } else {
                            cur_struct_valid = false;
                        }
                    } else {
                        cur_struct_valid = false;
                    }
                    struct_expect_count = false;
                } else if struct_in_array && struct_angle_depth == 1 && !struct_expect_count {
                    struct_elem_layout = wgsl_type_layout(tok, &structs, struct_cnt);
                } else if !struct_in_array && struct_angle_depth == 0 && !struct_field_done {
                    struct_elem_layout = wgsl_type_layout(tok, &structs, struct_cnt);
                }
            } else if tok == b"var" {
                saw_var_kw = true;
            } else if in_var_addr && tok == b"workgroup" {
                saw_var_workgroup = true;
                wg_after_colon = false;
                wg_in_array = false;
                wg_angle_depth = 0;
                wg_expect_count = false;
                wg_array_elem_bytes = 0;
                wg_type_bytes = 0;
                wg_has_type = false;
            } else if in_var_addr && tok == b"storage" {
                ssbo_count += 1;
                if ssbo_count > 4 {
                    return Err(ProcGfxError::SsboLimitExceeded);
                }
            } else if is_wgsl_texture_type(tok) && !in_fn_header {
                tex_count += 1;
                if tex_count > max_textures {
                    return Err(ProcGfxError::TextureLimitExceeded);
                }
            } else if tok == b"discard" {
                discard_count += 1;
                if is_compute || discard_count > 1 || brace_depth > 2 {
                    return Err(ProcGfxError::MultiExitDiscardViolation);
                }
            } else if saw_var_workgroup && wg_after_colon {
                if tok == b"array" {
                    if wg_in_array {
                        // Nested array<array<...>> forbidden in bounded workgroup SRAM!
                        return Err(ProcGfxError::WorkgroupSramExceeded);
                    }
                    wg_in_array = true;
                    wg_angle_depth = 0;
                    wg_expect_count = false;
                    wg_array_elem_bytes = 0;
                    wg_has_type = false;
                } else if wg_in_array && wg_expect_count && wg_angle_depth == 1 {
                    // Reject hex (0x...), non-decimal counts, or unknown element types!
                    if wg_array_elem_bytes == 0 {
                        return Err(ProcGfxError::WorkgroupSramExceeded);
                    }
                    let mut count = 0u32;
                    for &d in tok {
                        if !d.is_ascii_digit() {
                            return Err(ProcGfxError::WorkgroupSramExceeded);
                        }
                        count = count.saturating_mul(10).saturating_add((d - b'0') as u32);
                    }
                    let mut k = i;
                    while k < n && bytes[k].is_ascii_whitespace() {
                        k += 1;
                    }
                    if count == 0 || k >= n || !matches!(bytes[k], b'>' | b',') {
                        return Err(ProcGfxError::WorkgroupSramExceeded);
                    }
                    sram_bytes = sram_bytes.saturating_add(limit_bytes(count.saturating_mul(wg_array_elem_bytes)));
                    if sram_bytes > 4_096 {
                        return Err(ProcGfxError::WorkgroupSramExceeded);
                    }
                    wg_has_type = true;
                    wg_expect_count = false;
                } else if wg_in_array && wg_angle_depth == 1 && !wg_expect_count {
                    // Outer element type ONLY (depth == 1 so `<f32>` of `vec4<f32>` at depth == 2 never overwrites!)
                    if let Some((sz, al)) = wgsl_type_layout(tok, &structs, struct_cnt) {
                        wg_array_elem_bytes = align_up_usize(sz as usize, al as usize) as u32;
                    } else {
                        return Err(ProcGfxError::WorkgroupSramExceeded);
                    }
                } else if !wg_in_array && wg_angle_depth == 0 && !wg_has_type {
                    // Non-array var<workgroup> (e.g. mat4x4<f32>, vec4<f32>, atomic<u32>, BigStruct)
                    if let Some((sz, _)) = wgsl_type_layout(tok, &structs, struct_cnt) {
                        wg_type_bytes = sz;
                        wg_has_type = true;
                    } else {
                        return Err(ProcGfxError::WorkgroupSramExceeded);
                    }
                }
            }
            continue;
        }
        i += 1;
    }

    for f in 0..fns.len() {
        if wgsl_fn_work(&mut fns, f, 0).is_none_or(|(work, _)| work > WGSL_MAX_LOOP_WORK) {
            return Err(ProcGfxError::UnboundedLoopForbidden);
        }
    }

    if saw_var_workgroup {
        if !wg_has_type {
            return Err(ProcGfxError::WorkgroupSramExceeded);
        }
        if !wg_in_array {
            sram_bytes = sram_bytes.saturating_add(limit_bytes(wg_type_bytes));
            if sram_bytes > 4_096 {
                return Err(ProcGfxError::WorkgroupSramExceeded);
            }
        }
    }

    if !variable_memory_fits(bytes) {
        return Err(ProcGfxError::VariableMemoryExceeded);
    }

    Ok((ssbo_count as u8, sram_bytes, h.finish(), has_entry))
}

/// Private and function memory, counted by the code that `R12` runs too.
fn variable_memory_fits(source: &[u8]) -> bool {
    let lexed = Cell::new(0u64);
    let mut t = WgslLexer::new(source, &lexed);
    let mut memory = WgslMemory::new(&t);
    while let Some(tok) = t.token() {
        memory.see(tok, &t);
    }
    !t.unclosed && memory.finish()
}

/// The census behind a table of shader names. Each draw names its shader, so each draw hashes the
/// name and looks its handle up. The rest is the same code as in v2.
struct P6BaselineState {
    census: CustomWgslCensusV2,
    names: [(u64, u64); 16], // (name hash, handle), open addressing, 256 B
}

impl P6BaselineState {
    fn new(tier: GfxTier, specs: &[CustomShaderSpec<'_>]) -> Result<Self, ProcGfxError> {
        let mut state = Self { census: CustomWgslCensusV2::new(tier), names: [(0, 0); 16] };
        for sp in specs {
            let handle = state.census.register_cook_shader(sp)?;
            let hash = fnv1a64(sp.key.as_bytes());
            let mut at = hash as usize & 15;
            while state.names[at].1 != 0 {
                at = (at + 1) & 15;
            }
            state.names[at] = (hash, handle);
        }
        state.census.seal_warmup();
        Ok(state)
    }

    fn billed_bytes(&self) -> u64 {
        self.census.billed_bytes() + size_of_val(&self.names) as u64
    }

    /// Handle of a name, or 0, which no shader has.
    fn find(&self, key: &str) -> u64 {
        let hash = fnv1a64(key.as_bytes());
        let mut at = hash as usize & 15;
        while self.names[at].1 != 0 && self.names[at].0 != hash {
            at = (at + 1) & 15;
        }
        self.names[at].1
    }

    /// Work: that of v2, plus 1 per lookup and 1 per 8 B of the name.
    fn dispatch_batch(&mut self, keys: &[&str], handles: &mut Vec<u64>) -> (u64, u64) {
        handles.clear();
        handles.extend(keys.iter().map(|k| self.find(k)));
        let lookups: u64 = keys.iter().map(|k| 1 + k.len().div_ceil(8) as u64).sum();
        let (digest, work) = self.census.dispatch_batch(handles);
        (digest, work + lookups)
    }
}

pub struct CustomWgslCensusV2 {
    tier: GfxTier,
    boot_warmup_sealed: bool,
    slots: [SealedCustomSlot64; P6_DH_CUSTOM_MAX], // 8 * 64 = 512 B (zero reserved padding)
    slot_count: usize,
    render_count: usize,
    compute_count: usize,
    cmd_ring: Vec<StagedDispatch32>,         // 512 * 32 = 16,384 B
    cmd_len: usize,
    fallback_queue: Vec<FallbackJobEntry16>,    // 512 * 16 = 8,192 B
    fallback_len: usize,
    lexer_scratch: [u8; 512],                   // 512 B
    offline_lex_bytes: u64,
}

impl CustomWgslCensusV2 {
    pub fn new(tier: GfxTier) -> Self {
        Self {
            tier,
            boot_warmup_sealed: false,
            slots: [SealedCustomSlot64::default(); P6_DH_CUSTOM_MAX],
            slot_count: 0,
            render_count: 0,
            compute_count: 0,
            cmd_ring: vec![StagedDispatch32::default(); P6_DISPATCHES],
            cmd_len: 0,
            fallback_queue: vec![FallbackJobEntry16::default(); P6_DISPATCHES],
            fallback_len: 0,
            lexer_scratch: [0u8; 512],
            offline_lex_bytes: 0,
        }
    }

    pub fn billed_bytes(&self) -> u64 {
        (self.cmd_ring.len() * size_of::<StagedDispatch32>()
            + self.slots.len() * size_of::<SealedCustomSlot64>()
            + self.fallback_queue.len() * size_of::<FallbackJobEntry16>()
            + self.lexer_scratch.len()) as u64
    }

    pub fn register_cook_shader(&mut self, spec: &CustomShaderSpec<'_>) -> Result<u64, ProcGfxError> {
        if self.boot_warmup_sealed {
            return Err(ProcGfxError::WarmupSealed);
        }
        if spec.is_ugc_mod {
            return Err(ProcGfxError::UntrustedUgcCustomWgsl);
        }
        if spec.is_compute && spec.mobile_fallback_kernel_id == 0 {
            return Err(ProcGfxError::MissingMobileFallback);
        }
        if !spec.is_compute && spec.fallback_uber_id == 0 {
            return Err(ProcGfxError::MissingMobileFallback);
        }
        if spec.mobile_fallback_kernel_id.max(spec.fallback_uber_id) > u32::from(u16::MAX) {
            return Err(ProcGfxError::InvalidRequest);
        }
        // MH and ML take the entries of the largest tier, but each stands for its fallback only.
        let (max_total, max_half) = match self.tier {
            GfxTier::Dl => (P6_DL_CUSTOM_MAX, 2),
            GfxTier::Dh | GfxTier::Mh | GfxTier::Ml => (P6_DH_CUSTOM_MAX, 4),
        };
        if self.slot_count >= max_total
            || (spec.is_compute && self.compute_count >= max_half)
            || (!spec.is_compute && self.render_count >= max_half)
        {
            return Err(ProcGfxError::SlotCensusOverflow);
        }
        let key_hash = fnv1a64(spec.key.as_bytes());
        if self.slots[..self.slot_count].iter().any(|s| s.key_hash == key_hash) {
            return Err(ProcGfxError::DuplicateShaderKey);
        }

        let (ssbo, sram, _, has_entry) =
            verify_wgsl_limits(spec.wgsl, spec.is_compute, &mut self.lexer_scratch, 4)?;
        if !has_entry {
            return Err(ProcGfxError::MissingEntryPoint);
        }
        self.offline_lex_bytes += spec.wgsl.len() as u64;

        let idx = self.slot_count;
        let kind_tag: u8 = if spec.is_compute { 153 } else { 152 }; // LUTAG 4 kinds 152/153
        let handle = pack_lutag4_handle64(idx as u32, 0x5A99, kind_tag);
        self.slots[idx] = SealedCustomSlot64 {
            handle_h64: handle,
            key_hash,
            mobile_fallback_kernel_id: spec.mobile_fallback_kernel_id,
            fallback_uber_id: spec.fallback_uber_id,
            is_compute: spec.is_compute as u8,
            ssbo_count: ssbo,
            slot_id: if self.is_mobile() { P6_NO_PSO } else { idx as u16 },
            workgroup_sram_bytes: sram,
            wgsl_blake3: blake3_domain_256(b"sapphire.m7.custom_wgsl.v1", spec.wgsl.as_bytes()),
        };
        self.slot_count += 1;
        if spec.is_compute {
            self.compute_count += 1;
        } else {
            self.render_count += 1;
        }
        Ok(handle)
    }

    fn is_mobile(&self) -> bool {
        matches!(self.tier, GfxTier::Ml | GfxTier::Mh)
    }

    /// Custom pipelines that this census builds, as (render, compute).
    pub fn custom_psos(&self) -> (usize, usize) {
        if self.is_mobile() { (0, 0) } else { (self.render_count, self.compute_count) }
    }

    pub fn seal_warmup(&mut self) {
        self.boot_warmup_sealed = true;
    }

    pub fn reset_frame(&mut self) {
        self.cmd_len = 0;
        self.fallback_len = 0;
    }

    /// Takes one wire row. `param_off` is where the parameters of the row start in the frame buffer.
    pub fn dispatch_runtime(
        &mut self,
        row: &CustomDispatchCmd32,
        param_off: u32,
        stage_job_fuel: &mut u32,
    ) -> Result<DispatchOutcome, ProcGfxError> {
        if !self.boot_warmup_sealed {
            return Err(ProcGfxError::WarmupNotSealed);
        }
        let slot_idx = (row.target_h64 as u32) as usize;
        if slot_idx >= self.slot_count || self.slots[slot_idx].handle_h64 != row.target_h64 {
            return Err(ProcGfxError::InvalidHandle);
        }
        let slot = self.slots[slot_idx];
        let is_compute = slot.is_compute != 0;
        if row.flags & !P6_FLAGS != 0
            || row.bind_crc32 != 0
            || row.param_bytes > P6_MAX_PARAM_BYTES
            || row.pass_kind > 2
            || (row.pass_kind == 0) != is_compute
        {
            return Err(ProcGfxError::InvalidRequest);
        }
        let (gx, gy, gz) = (row.groups_x_or_mesh_slot, row.groups_y, row.groups_z);
        if is_compute && [gx, gy, gz].iter().any(|g| !(1..=WEBGPU_MAX_GROUPS_PER_AXIS).contains(g)) {
            return Err(ProcGfxError::InvalidRequest);
        }
        let is_mobile = self.is_mobile();
        if is_mobile && is_compute {
            let group_count = gx
                .checked_mul(gy)
                .and_then(|v| v.checked_mul(gz))
                .ok_or(ProcGfxError::InvalidRequest)?;
            let cost = group_count.saturating_mul(4);
            if *stage_job_fuel < cost || self.fallback_len >= self.fallback_queue.len() {
                return Ok(DispatchOutcome::FuelDeferred);
            }
            *stage_job_fuel -= cost;
            self.fallback_queue[self.fallback_len] = FallbackJobEntry16 {
                job_kernel_id: slot.mobile_fallback_kernel_id,
                group_count,
                param_off,
                fuel_cost: cost,
            };
            self.fallback_len += 1;
            return Ok(DispatchOutcome::TierFallbackRequired(slot.mobile_fallback_kernel_id));
        }
        // On ML/MH, custom_shader deterministically routes to prewarmed fallback_uber_id (never Desktop slot_id!)
        let target_slot = if is_mobile {
            slot.fallback_uber_id as u16
        } else {
            slot.slot_id
        };
        if self.cmd_len >= self.cmd_ring.len() {
            return Err(ProcGfxError::CommandRingFull);
        }
        self.cmd_ring[self.cmd_len] = StagedDispatch32 {
            handle_h64: row.target_h64,
            slot_id: target_slot,
            flags: if is_mobile { 1 } else { 0 },
            gx,
            gy,
            gz,
            bind_buf_off: (target_slot as u32) * 256,
            param_buf_off: param_off,
        };
        self.cmd_len += 1;
        Ok(DispatchOutcome::SubmittedGpu(target_slot))
    }

    /// Runs a frame of dispatches. The digest covers every outcome and every record written.
    /// Work: 2 per dispatch, the check of the row and the record.
    fn dispatch_batch(&mut self, handles: &[u64]) -> (u64, u64) {
        self.reset_frame();
        let mut fuel = 100_000u32;
        let mut h = Fnv1a64::new();
        for (i, &handle) in handles.iter().enumerate() {
            let row = CustomDispatchCmd32 {
                target_h64: handle,
                groups_x_or_mesh_slot: 8 + (i as u32 & 7),
                groups_y: 1,
                groups_z: 1,
                bind_crc32: 0,
                pass_kind: u16::from((handle >> 56) as u8 != 153),
                flags: 0,
                param_bytes: 64,
            };
            let (tag, value) = match self.dispatch_runtime(&row, (i as u32) * 64, &mut fuel) {
                Ok(DispatchOutcome::SubmittedGpu(slot)) => (1, u32::from(slot)),
                Ok(DispatchOutcome::TierFallbackRequired(kernel)) => (2, kernel),
                Ok(DispatchOutcome::FuelDeferred) => (3, 0),
                Err(e) => (4, e as u32),
            };
            h.write_u32(tag);
            h.write_u32(value);
        }
        for c in &self.cmd_ring[..self.cmd_len] {
            h.write_u64(c.handle_h64);
            for w in [c.slot_id.into(), c.flags.into(), c.gx, c.gy, c.gz, c.bind_buf_off, c.param_buf_off] {
                h.write_u32(w);
            }
        }
        for j in &self.fallback_queue[..self.fallback_len] {
            for w in [j.job_kernel_id, j.group_count, j.param_off, j.fuel_cost] {
                h.write_u32(w);
            }
        }
        (h.finish(), (handles.len() as u64) * 2)
    }
}

fn p6_valid_specs() -> [CustomShaderSpec<'static>; 8] {
    const RENDER_WGSL: &str = r#"
/* Audited Sapphire M7 Desktop Custom Render Pass */
@group(2) @binding(0) var<storage, read> verts: array<u32>;
@group(2) @binding(1) var<storage, read> params: array<vec4<f32>>;
@fragment fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    var col = vec4<f32>(uv.x, uv.y, 0.5, 1.0);
    if (uv.x < 0.0) { discard; }
    return col;
}
"#;
    const COMPUTE_WGSL: &str = r#"
/* Audited Sapphire M7 Desktop Custom Compute Kernel (<= 4 KiB SRAM, <= 4 SSBO) */
@group(0) @binding(0) var<storage, read> src_buf: array<u32>;
@group(0) @binding(1) var<storage, read_write> dst_buf: array<u32>;
var<workgroup> tile_mem: array<u32, 512>;
@compute @workgroup_size(64, 1, 1)
fn cs_main(@builtin(local_invocation_id) lid: vec3<u32>) {
    tile_mem[lid.x] = src_buf[lid.x];
    workgroupBarrier();
    dst_buf[lid.x] = tile_mem[lid.x];
}
"#;
    [
        CustomShaderSpec { key: "custom_render_water_foam", is_compute: false, is_ugc_mod: false, mobile_fallback_kernel_id: 0, fallback_uber_id: 1, wgsl: RENDER_WGSL },
        CustomShaderSpec { key: "custom_render_hologram", is_compute: false, is_ugc_mod: false, mobile_fallback_kernel_id: 0, fallback_uber_id: 2, wgsl: RENDER_WGSL },
        CustomShaderSpec { key: "custom_render_portal_rim", is_compute: false, is_ugc_mod: false, mobile_fallback_kernel_id: 0, fallback_uber_id: 2, wgsl: RENDER_WGSL },
        CustomShaderSpec { key: "custom_render_cloth_sheen", is_compute: false, is_ugc_mod: false, mobile_fallback_kernel_id: 0, fallback_uber_id: 1, wgsl: RENDER_WGSL },
        CustomShaderSpec { key: "custom_compute_curl_advect", is_compute: true, is_ugc_mod: false, mobile_fallback_kernel_id: 101, fallback_uber_id: 0, wgsl: COMPUTE_WGSL },
        CustomShaderSpec { key: "custom_compute_foliage_bend", is_compute: true, is_ugc_mod: false, mobile_fallback_kernel_id: 102, fallback_uber_id: 0, wgsl: COMPUTE_WGSL },
        CustomShaderSpec { key: "custom_compute_ribbon_extrude", is_compute: true, is_ugc_mod: false, mobile_fallback_kernel_id: 103, fallback_uber_id: 0, wgsl: COMPUTE_WGSL },
        CustomShaderSpec { key: "custom_compute_snow_deform", is_compute: true, is_ugc_mod: false, mobile_fallback_kernel_id: 104, fallback_uber_id: 0, wgsl: COMPUTE_WGSL },
    ]
}

/// Sources that the verifier must refuse, with the error of each.
fn p6_hostile_sources() -> Vec<(bool, String, ProcGfxError)> {
    use ProcGfxError::*;
    const CS: &str = "@compute @workgroup_size(1) fn main() {}";
    const FS: &str = "fn main(@location(0) u: f32) -> @location(0) vec4f";
    let mut set = Vec::new();
    // Every line break of WGSL ends a line comment. The last three are not ASCII, which is refused first.
    for (end, error) in [
        ("\n", UnboundedLoopForbidden),
        ("\u{0B}", UnboundedLoopForbidden),
        ("\u{0C}", UnboundedLoopForbidden),
        ("\r", UnboundedLoopForbidden),
        ("\u{85}", BannedWebGpuToken),
        ("\u{2028}", BannedWebGpuToken),
        ("\u{2029}", BannedWebGpuToken),
    ] {
        set.push((true, format!("// x{end}fn f() {{ while (true) {{}} }} {CS}"), error));
    }
    let long = "a".repeat(40);
    for body in [
        format!("for (var {long} = 0u; {long} < 4u; {long}++) {{ {long} = 0u; }}"),
        "for (var i = 0u; i < 4u; i++) { (i) = 0u; }".into(),
        "for (var i = 0u; i < 4u; i++) { (i)--; }".into(),
        "for (var a = 0u; a < 256u; a++) { for (var b = 0u; b < 256u; b++) { for (var c = 0u; c < 256u; c++) { \
         for (var d = 0u; d < 256u; d++) {} } } }"
            .into(),
    ] {
        set.push((true, format!("{CS} fn f() {{ {body} }}"), UnboundedLoopForbidden));
    }
    for size in ["8<<5", "8 * 64", "0x100"] {
        set.push((true, format!("@compute @workgroup_size({size}) fn main() {{}}"), WorkgroupSizeExceeded));
    }
    for decl in [
        "var<workgroup> b: array<u32, 4<<10>;",
        "var<workgroup> b: array<u32, 1024 * 64>;",
        "struct S { @size(65536) a: u32, } var<workgroup> b: S;",
        "struct S { @align(65536) a: u32, } var<workgroup> b: S;",
        "struct S { @ /* */ size(65536) a: u32, } var<workgroup> b: S;",
    ] {
        set.push((true, format!("{decl} {CS}"), WorkgroupSramExceeded));
    }
    for at in ["@", "@ "] {
        set.push((
            false,
            format!("{at}fragment {FS} {{ if (u < 0.1) {{ return vec4f(0.0); }} return vec4f(u); }}"),
            MultiExitDiscardViolation,
        ));
    }
    for decl in [
        "struct \u{e9} { a: u32, } var<workgroup> b: array<u32, 100000>;",
        "alias T = texture_2d<f32>;",
        "var<immediate> p: u32;",
        "var<push_constant> p: u32;",
        "fn f() { let a = subgroupMin(1u); }",
        "fn f() { let a = subgroupBallot(true); }",
        "fn f() { let a = subgroupShuffle(1u, 0u); }",
        "fn f() { let a = subgroupBroadcastFirst(1u); }",
        "fn f() { let a = quadBroadcast(1u, 0u); }",
        "fn f(@builtin(subgroup_size) s: u32) {}",
        "fn f(@builtin(num_subgroups) s: u32) {}",
    ] {
        set.push((true, format!("{decl} {CS}"), BannedWebGpuToken));
    }
    set.push((true, String::new(), MissingEntryPoint));
    set.push((false, CS.into(), MissingEntryPoint));
    set
}

/// Hostile registrations and dispatches as (case, result, expected error).
fn p6_hostile_controls() -> Vec<(String, Result<(), ProcGfxError>, ProcGfxError)> {
    use ProcGfxError::*;
    let valid = p6_valid_specs();
    let mut set = Vec::new();
    let register = |spec: CustomShaderSpec<'_>| {
        CustomWgslCensusV2::new(GfxTier::Dh).register_cook_shader(&spec).map(|_| ())
    };
    for (is_compute, wgsl, error) in p6_hostile_sources() {
        let spec = CustomShaderSpec { wgsl: &wgsl, ..valid[if is_compute { 4 } else { 0 }] };
        set.push((format!("source: {wgsl}"), register(spec), error));
    }
    set.push(("mod".into(), register(CustomShaderSpec { is_ugc_mod: true, ..valid[0] }), UntrustedUgcCustomWgsl));
    for (case, spec, error) in [
        ("no kernel fallback", CustomShaderSpec { mobile_fallback_kernel_id: 0, ..valid[4] }, MissingMobileFallback),
        ("no shader fallback", CustomShaderSpec { fallback_uber_id: 0, ..valid[0] }, MissingMobileFallback),
        ("wide kernel fallback", CustomShaderSpec { mobile_fallback_kernel_id: 65_536, ..valid[4] }, InvalidRequest),
        ("wide shader fallback", CustomShaderSpec { fallback_uber_id: 65_543, ..valid[0] }, InvalidRequest),
    ] {
        set.push((case.into(), register(spec), error));
    }

    let mut census = CustomWgslCensusV2::new(GfxTier::Dh);
    let render = census.register_cook_shader(&valid[0]).unwrap_or(0);
    let compute = census.register_cook_shader(&valid[4]).unwrap_or(0);
    let again = census.register_cook_shader(&valid[4]).map(|_| ());
    set.push(("same key twice".into(), again, DuplicateShaderKey));
    let row = CustomDispatchCmd32 {
        target_h64: compute,
        groups_x_or_mesh_slot: 1,
        groups_y: 1,
        groups_z: 1,
        ..CustomDispatchCmd32::default()
    };
    let mut fuel = 0u32;
    let early = census.dispatch_runtime(&row, 0, &mut fuel).map(|_| ());
    set.push(("dispatch before the seal".into(), early, WarmupNotSealed));
    census.seal_warmup();
    let late = census.register_cook_shader(&valid[1]).map(|_| ());
    set.push(("registration after the seal".into(), late, WarmupSealed));
    for (case, bad, error) in [
        ("unknown handle", CustomDispatchCmd32 { target_h64: compute ^ (1 << 32), ..row }, InvalidHandle),
        ("0 groups", CustomDispatchCmd32 { groups_x_or_mesh_slot: 0, ..row }, InvalidRequest),
        ("65,536 groups", CustomDispatchCmd32 { groups_z: 65_536, ..row }, InvalidRequest),
        ("readback", CustomDispatchCmd32 { flags: 0x4000, ..row }, InvalidRequest),
        ("raw WGSL", CustomDispatchCmd32 { flags: 0x8000, ..row }, InvalidRequest),
        ("undefined flag", CustomDispatchCmd32 { flags: 0x4, ..row }, InvalidRequest),
        ("hash of a binding table", CustomDispatchCmd32 { bind_crc32: 1, ..row }, InvalidRequest),
        ("257 B of parameters", CustomDispatchCmd32 { param_bytes: 257, ..row }, InvalidRequest),
        ("kernel as a pass", CustomDispatchCmd32 { pass_kind: 1, ..row }, InvalidRequest),
        ("pass as a kernel", CustomDispatchCmd32 { target_h64: render, ..row }, InvalidRequest),
        ("unknown pass kind", CustomDispatchCmd32 { target_h64: render, pass_kind: 3, ..row }, InvalidRequest),
    ] {
        set.push((case.into(), census.dispatch_runtime(&bad, 0, &mut fuel).map(|_| ()), error));
    }
    for _ in 0..P6_DISPATCHES {
        let _ = census.dispatch_runtime(&row, 0, &mut fuel);
    }
    let full = census.dispatch_runtime(&row, 0, &mut fuel).map(|_| ());
    set.push(("dispatch 513".into(), full, CommandRingFull));
    set
}

fn run_p6() -> KernelResult {
    let specs = p6_valid_specs();
    let census_with_handles = |tier: GfxTier| {
        let mut census = CustomWgslCensusV2::new(tier);
        let handles = specs.map(|sp| census.register_cook_shader(&sp).expect("the shaders are valid"));
        census.seal_warmup();
        (census, handles)
    };
    let (mut v2, handles) = census_with_handles(GfxTier::Dh);
    let mut base = P6BaselineState::new(GfxTier::Dh, &specs).expect("the shaders are valid");

    // Build deterministic 512-draw dispatch sequence
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x0606);
    let picks: Vec<usize> = (0..P6_DISPATCHES).map(|_| (rng.next_u32() as usize) & 7).collect();
    let draw_keys: Vec<&str> = picks.iter().map(|&i| specs[i].key).collect();
    let draw_handles: Vec<u64> = picks.iter().map(|&i| handles[i]).collect();
    let mut looked_up = Vec::with_capacity(P6_DISPATCHES);

    let (base_us, v2_us, _, _) = measure_pair_us(
        2,
        16,
        || base.dispatch_batch(&draw_keys, &mut looked_up).0,
        || v2.dispatch_batch(&draw_handles).0,
    );
    let (base_digest, base_frame_work) = base.dispatch_batch(&draw_keys, &mut looked_up);
    let (v2_digest, v2_frame_work) = v2.dispatch_batch(&draw_handles);
    let baseline_work = base.census.offline_lex_bytes + base_frame_work;
    let v2_work = v2.offline_lex_bytes + v2_frame_work;
    let desktop_ok = v2.cmd_len == P6_DISPATCHES && v2.fallback_len == 0 && v2.custom_psos() == (4, 4);

    // The same frame on ML: no custom pipeline, compute goes to the job queue
    let (mut ml_v2, ml_handles) = census_with_handles(GfxTier::Ml);
    let ml_draws: Vec<u64> = picks.iter().map(|&i| ml_handles[i]).collect();
    let (ml_digest, _) = ml_v2.dispatch_batch(&ml_draws);
    let compute_draws = picks.iter().filter(|&&i| specs[i].is_compute).count();
    let ml_fallback_ok = ml_v2.custom_psos() == (0, 0)
        && ml_v2.fallback_len == compute_draws
        && ml_v2.cmd_len == P6_DISPATCHES - compute_draws;

    // Verify PSO census bounds across all 4 tiers
    let ml = pso_census_for_tier(GfxTier::Ml, 0, 0);
    let mh = pso_census_for_tier(GfxTier::Mh, 0, 0);
    let dl = pso_census_for_tier(GfxTier::Dl, 2, 2);
    let dh = pso_census_for_tier(GfxTier::Dh, 4, 4);
    let census_ok = [ml, mh, dl, dh].iter().all(|c| c.largest_set <= c.hard_ceiling)
        && (ml.total_active, ml.largest_set, ml.compute_total) == (30, 36, 1)
        && (mh.total_active, mh.compute_total) == (35, 1)
        && dl.total_active == 45
        && (dh.total_active, dh.largest_set) == (53, 58);

    let hostile = p6_hostile_controls();
    let refused = hostile.iter().filter(|(_, got, want)| *got == Err(*want)).count();

    let baseline_bytes = base.billed_bytes();
    let v2_bytes = v2.billed_bytes();
    let invariant_ok = base_digest == v2_digest
        && desktop_ok
        && ml_fallback_ok
        && census_ok
        && refused == hostile.len();
    let mut digest = Fnv1a64::new();
    digest.write_u64(v2_digest);
    digest.write_u64(ml_digest);

    KernelResult {
        id: "P6",
        name: "proc_custom_wgsl_census_fallback_v2",
        subsystem: "D17/VX4/Stage.render",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work,
        v2_work,
        work_reduction_pct: reduction_pct(baseline_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest: digest.finish(),
        invariant_ok,
        notes: format!(
            "PSO with custom slots DH {}({})/DL {}/MH {}/ML {} (ML/MH compute=1), {refused}/{} hostile cases refused, ML_fallback={ml_fallback_ok}",
            dh.total_active,
            dh.largest_set,
            dl.total_active,
            mh.total_active,
            ml.total_active,
            hostile.len(),
        ),
    }
}

// ============================================================================
// Public Module Runner (P1..P6)
// ============================================================================

/// Id, name and entry point of each kernel.
pub const KERNELS: [(&str, &str, fn() -> KernelResult); 6] = [
    ("P1", "proc_dynamic_mesh_pull_bvh_v2", run_p1),
    ("P2", "proc_dynamic_tex_tile_mip_v2", run_p2),
    ("P3", "proc_det_noise_soa_v2", run_p3),
    ("P4", "proc_tex_graph_tile_eval_v2", run_p4),
    ("P5", "proc_mat_vfx_ast_prune_dedup_v2", run_p5),
    ("P6", "proc_custom_wgsl_census_fallback_v2", run_p6),
];

// ============================================================================
// Mandatory Unit, Parity & Hostile Negative-Control Test Suite
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    // ---- P1 Tests ----

    #[test]
    fn test_p1_abi_sizes() {
        check_abi_layouts();
        assert_eq!(size_of::<CoreVertexMl16>(), 16);
        assert_eq!(size_of::<DynMeshletDesc32>(), 32);
        assert_eq!(size_of::<DynBvhNode32>(), 32);
        assert_eq!(size_of::<DynMeshUploadCmd32>(), 32);
        assert_eq!(align_of::<DynMeshUploadCmd32>(), 16);
    }

    #[test]
    fn test_p1_bvh_and_vertex_parity() {
        let mut base = P1BaselineState::new();
        let mut v2 = P1V2State::new();
        // Every vertex, bound, cone and node, after an edit, a steeper one, its opposite and an undo.
        for scale in [1, 4, -1, 0] {
            let _ = base.apply_deform_and_refresh(scale);
            let (_, _, unique) = v2.apply_dirty_deform(p1_dirty_mask(), scale).unwrap();
            assert_eq!((v2.cmd_count, unique), (16, 29 * 29), "seam vertices must be found (scale {scale})");
            assert!(v2.matches(&base), "a stale vertex, bound or node after scale {scale}");
        }
        let (pos_err, normal_dot) = p1_pull_error(&v2);
        assert!(pos_err <= Q16_ONE / 1_000, "position error {pos_err}");
        assert!(normal_dot >= i64::from(Q16_ONE) * 995 / 1_000, "oct16 normal dot {normal_dot}");
    }

    #[test]
    fn test_p1_affected_ring_stays_on_the_grid() {
        let near = |a: usize, b: usize| {
            (a % P1_PATCH_X).abs_diff(b % P1_PATCH_X) <= 1 && (a / P1_PATCH_X).abs_diff(b / P1_PATCH_X) <= 1
        };
        for m in 0..P1_MESHLETS {
            let want = (0..P1_MESHLETS).filter(|&n| near(m, n)).fold(0u128, |s, n| s | (1 << n));
            assert_eq!(p1_affected_meshlets(1 << m), want, "meshlet {m}");
        }
        // Too large for one upload: refused, and nothing has moved.
        let mut v2 = P1V2State::new();
        let before = v2.digest();
        assert_eq!(v2.apply_dirty_deform(0xFFFF, 1), Err(ProcGfxError::PoolCapExceeded));
        assert_eq!(v2.digest(), before);
    }

    #[test]
    fn test_p1_upload_replay_draws_the_edited_mesh() {
        // A pool that only ever sees the upload commands must hold the triangles of a full refresh.
        let mut v2 = P1V2State::new();
        let mut pool: Vec<u8> = v2.verts.iter().flat_map(|v| v.to_le_bytes()).collect();
        v2.apply_dirty_deform(p1_dirty_mask(), 1).unwrap();
        let (cap, mesh) = p1_mesh_in_pool(pool.len(), P1_MESHLETS, v2.epoch).unwrap();
        for (i, c) in v2.cmds[..v2.cmd_count].iter().enumerate() {
            cap.validate_upload_cmd(c, &mesh, v2.staging.len()).unwrap();
            assert!(v2.cmds[..i].iter().all(|o| o.meshlet_id != c.meshlet_id));
            assert_eq!(c.dst_pool_off, v2.meshlets[c.meshlet_id as usize].vtx_offset * 16);
            let (src, dst, len) = (c.staging_off as usize, c.dst_pool_off as usize, c.byte_len as usize);
            pool[dst..dst + len].copy_from_slice(&v2.staging[src..src + len]);
        }
        let mut base = P1BaselineState::new();
        let _ = base.apply_deform_and_refresh(1);
        for (m, desc) in v2.meshlets.iter().enumerate() {
            for i in 0..usize::from(desc.tri_count) * 3 {
                let local = usize::from(v2.indices[desc.idx_offset as usize + i]);
                assert!(local < usize::from(desc.vtx_count));
                let at = (desc.vtx_offset as usize + local) * 16;
                let want = base.verts[usize::from(base.indices[m * P1_TRIS_PER_MESHLET * 3 + i])];
                assert_eq!(pool[at..at + 16], want.to_le_bytes(), "meshlet {m}, index {i}");
            }
        }
    }

    fn p1_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// Corners and normal of a triangle of meshlet `m`, from the height field.
    fn p1_face(state: &P1V2State, m: usize, tri: usize) -> ([[f64; 3]; 3], [f64; 3]) {
        let (bx, by) = p1_meshlet_origin(m);
        let q = tri / 2;
        let p: [[f64; 3]; 3] = std::array::from_fn(|i| {
            let (dx, dy) = P1_QUAD_CORNERS[tri % 2 * 3 + i];
            let (gx, gy) = (bx + q % 7 + dx, by + q / 7 + dy);
            [gx as f64, gy as f64, f64::from(state.heights[gy * P1_GRID_W + gx]) / 65_536.0]
        });
        let [u, v] = [1, 2].map(|i| [0, 1, 2].map(|c| p[i][c] - p[0][c]));
        (p, [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]])
    }

    fn p1_cone_axis(desc: &DynMeshletDesc32) -> [f64; 3] {
        let axis: [f64; 3] = std::array::from_fn(|c| f64::from(desc.cone_i8x4[c]));
        let len = p1_dot(axis, axis).sqrt();
        axis.map(|a| a / len)
    }

    /// A mesh of ramps of 6 quads up and one steep drop, where the drop faces away from the mean normal,
    /// and the sample mesh with a strong sculpt.
    fn p1_cone_meshes() -> [P1V2State; 2] {
        let ridge = |vi: usize| ((vi % P1_GRID_W % 7) as i32 * 2 - 3) * Q16_ONE;
        let mut steep = P1V2State::with_heights((0..P1_VERTS).map(ridge).collect());
        steep.apply_dirty_deform(p1_dirty_mask(), 1).unwrap();
        let mut sculpted = P1V2State::new();
        sculpted.apply_dirty_deform(p1_dirty_mask(), 5).unwrap();
        [steep, sculpted]
    }

    #[test]
    fn test_p1_cone_cull_never_hides_a_front_face() {
        let mut culled = [0usize; 2];
        for (state, culled) in p1_cone_meshes().iter().zip(&mut culled) {
            for (m, desc) in state.meshlets.iter().enumerate() {
                let axis = p1_cone_axis(desc);
                let cutoff = f64::from(desc.cone_i8x4[3]) / 127.0;
                let faces: Vec<_> = (0..P1_TRIS_PER_MESHLET).map(|t| p1_face(state, m, t)).collect();
                let [lo, hi] = [desc.aabb_min_q16, desc.aabb_max_q16]
                    .map(|q| p1_dequantize_pos_q16(q).map(|v| f64::from(v) / 65_536.0));
                let centre: [f64; 3] = std::array::from_fn(|c| (lo[c] + hi[c]) * 0.5);
                // One millimetre more than the box covers the rounding of the stored bounds.
                let radius = 0.001 + 0.5 * (0..3).map(|c| (hi[c] - lo[c]) * (hi[c] - lo[c])).sum::<f64>().sqrt();
                for view in 0..600u32 {
                    let h = philox4x32_10([view, m as u32, 0, 0], [7, 11]);
                    let d: [f64; 3] = std::array::from_fn(|c| f64::from(h[c] >> 16) / 32_768.0 - 1.0);
                    let len = p1_dot(d, d).sqrt();
                    let dist = radius * [1.05, 4.0, 60.0][view as usize % 3];
                    let to_centre = d.map(|v| v / len * dist);
                    let away = cutoff < 1.0
                        && dist > radius
                        && p1_dot(to_centre, axis) > cutoff * dist + radius * (1.0 + cutoff);
                    if !away {
                        continue;
                    }
                    *culled += 1;
                    let camera: [f64; 3] = std::array::from_fn(|c| centre[c] - to_centre[c]);
                    for (p, n) in &faces {
                        let to_face: [f64; 3] = std::array::from_fn(|c| p[0][c] - camera[c]);
                        assert!(p1_dot(to_face, *n) >= 0.0, "meshlet {m}, view {view}: a front face was culled");
                    }
                }
            }
        }
        assert!(culled[1] > 1_000, "the cones of the sample mesh cull {} views", culled[1]);
    }

    #[test]
    fn test_p1_normal_cone_holds_every_face() {
        let [steep, sculpted] = p1_cone_meshes();
        let mut off = [0usize; 2];
        for (state, off) in [&steep, &sculpted].into_iter().zip(&mut off) {
            for (m, desc) in state.meshlets.iter().enumerate() {
                let axis = p1_cone_axis(desc);
                // Largest angle between the axis and a face normal.
                let (mut sine, mut backwards) = (0.0f64, false);
                for tri in 0..P1_TRIS_PER_MESHLET {
                    let (_, n) = p1_face(state, m, tri);
                    let cosine = p1_dot(n, axis) / p1_dot(n, n).sqrt();
                    backwards |= cosine <= 0.0;
                    sine = sine.max((1.0 - cosine * cosine).max(0.0).sqrt());
                }
                let cutoff = f64::from(desc.cone_i8x4[3]) / 127.0;
                if desc.cone_i8x4[3] == 127 {
                    *off += 1;
                    assert!(backwards || sine > 124.0 / 127.0, "meshlet {m} lost a usable cone");
                } else {
                    assert!(!backwards && sine < cutoff, "meshlet {m}: a face lies outside the cone");
                    assert!(cutoff - sine < 3.1 / 127.0, "meshlet {m}: the cone is too wide");
                }
            }
        }
        assert!(off[0] > 100, "a cone that spans 180 degrees must be switched off");
    }

    #[test]
    fn test_p1_spatial_weld_preserves_uv_seams() {
        let mut v2 = P1V2State::new();
        let pos = [1000, 2000, 3000];
        let oct = oct16_encode_q16(0, 0, Q16_ONE);
        // Same pos/normal/uv -> welds to first index
        let (idx_a, new_a) = v2.weld_insert_or_find(pos, oct, [1000, 1000], 10);
        let (idx_b, new_b) = v2.weld_insert_or_find(pos, oct, [1000, 1000], 11);
        assert!(new_a);
        assert!(!new_b);
        assert_eq!(idx_a, idx_b);
        // Same pos/normal but different UV seam -> MUST stay distinct
        let (idx_c, new_c) = v2.weld_insert_or_find(pos, oct, [40_000, 1000], 12);
        assert!(new_c);
        assert_eq!(idx_c, 12);
    }

    #[test]
    fn test_p1_negative_pool_cap_exceeded() {
        let mut pool = DynamicMeshPoolAllocator::new(GfxTier::Ml);
        assert_eq!(pool.resident_bytes(), 0, "inactive pool must occupy 0 B");
        assert!(pool.alloc_slice(P1V2State::new().billed_bytes() as usize).is_ok());
        assert!(pool.resident_bytes() <= 256 * 1024);
        assert_eq!(pool.alloc_slice(80 * 1024), Err(ProcGfxError::PoolCapExceeded));
        for bytes in [usize::MAX - 255, usize::MAX] {
            assert_eq!(pool.alloc_slice(bytes), Err(ProcGfxError::PoolCapExceeded));
        }
        // Small slices run out of handles, not of bytes.
        for (tier, handles) in [(GfxTier::Ml, 32), (GfxTier::Mh, 64), (GfxTier::Dl, 128), (GfxTier::Dh, 256)] {
            let mut pool = DynamicMeshPoolAllocator::new(tier);
            assert_eq!((0..handles).filter(|_| pool.alloc_slice(16).is_ok()).count(), handles);
            assert_eq!(pool.alloc_slice(16), Err(ProcGfxError::PoolCapExceeded));
        }
    }

    #[test]
    fn test_p1_upload_check_holds_every_range_to_the_mesh() {
        // The second of two meshes in the pool: 4 meshlets of 1,024 B at 2,048
        let mut pool = DynamicMeshPoolAllocator::new(GfxTier::Ml);
        pool.alloc_slice(2_000).unwrap();
        let handle = pack_lutag4_handle64(7, 3, 150);
        let mesh = DynMeshSlice { handle, pool_off: pool.alloc_slice(4_096).unwrap(), bytes: 4_096, meshlets: 4, epoch: 9 };
        assert_eq!(mesh.pool_off, 2_048);
        let last = DynMeshUploadCmd32 {
            mesh_handle: handle,
            staging_off: 1_024,
            dst_pool_off: 2_048 + 3_072,
            byte_len: 1_024,
            meshlet_id: 3,
            vtx_count: 64,
            flags_epoch: 9,
        };
        let check = |c: DynMeshUploadCmd32| pool.validate_upload_cmd(&c, &mesh, 2_048);
        assert_eq!(check(last), Ok(()), "it ends at the last byte of the mesh and of staging");
        assert_eq!(check(DynMeshUploadCmd32 { dst_pool_off: 2_048, byte_len: 16, vtx_count: 1, ..last }), Ok(()));
        for (what, bad) in [
            ("one vertex past the mesh and staging", DynMeshUploadCmd32 { byte_len: 1_040, vtx_count: 65, ..last }),
            ("past staging only", DynMeshUploadCmd32 { staging_off: 1_280, ..last }),
            ("past the mesh only", DynMeshUploadCmd32 { staging_off: 0, dst_pool_off: 2_048 + 3_328, ..last }),
            ("before the mesh, in its neighbour", DynMeshUploadCmd32 { dst_pool_off: 1_792, ..last }),
            ("a count that is not the length", DynMeshUploadCmd32 { vtx_count: 63, ..last }),
            ("a length that is no whole vertex", DynMeshUploadCmd32 { byte_len: 1_023, ..last }),
            ("nothing", DynMeshUploadCmd32 { byte_len: 0, vtx_count: 0, ..last }),
            ("a count whose u32 product wraps", DynMeshUploadCmd32 { vtx_count: (1 << 28) + 64, ..last }),
            ("the largest count and length", DynMeshUploadCmd32 { vtx_count: u32::MAX, byte_len: u32::MAX, ..last }),
            ("a meshlet that the mesh lacks", DynMeshUploadCmd32 { meshlet_id: 4, ..last }),
            ("the largest meshlet", DynMeshUploadCmd32 { meshlet_id: u32::MAX, ..last }),
            ("the largest source offset", DynMeshUploadCmd32 { staging_off: 0xFFFF_FF00, ..last }),
            ("the largest target offset", DynMeshUploadCmd32 { dst_pool_off: 0xFFFF_FF00, ..last }),
        ] {
            assert_eq!(check(bad), Err(ProcGfxError::InvalidRequest), "{what}");
        }
        for bad in [
            DynMeshUploadCmd32 { flags_epoch: 8, ..last },
            DynMeshUploadCmd32 { flags_epoch: u32::MAX, ..last },
            DynMeshUploadCmd32 { mesh_handle: 0, ..last },
            DynMeshUploadCmd32 { mesh_handle: pack_lutag4_handle64(7, 2, 150), ..last },
        ] {
            assert_eq!(check(bad), Err(ProcGfxError::InvalidHandle), "{bad:?}");
        }
        for bad in [
            DynMeshUploadCmd32 { staging_off: 128, ..last },
            DynMeshUploadCmd32 { dst_pool_off: 2_048 + 16, ..last },
        ] {
            assert_eq!(check(bad), Err(ProcGfxError::UnalignedStaging), "{bad:?}");
        }
        // A slice that is not allocated in this pool
        let outside = DynMeshSlice { bytes: 4_352, ..mesh };
        assert_eq!(pool.validate_upload_cmd(&last, &outside, 2_048), Err(ProcGfxError::InvalidRequest));
        let outside = DynMeshSlice { bytes: usize::MAX, ..mesh };
        assert_eq!(pool.validate_upload_cmd(&last, &outside, 2_048), Err(ProcGfxError::InvalidRequest));
    }

    #[test]
    fn test_p1_zero_normal() {
        // Degenerate zero normal -> deterministic +Z (0, 0)
        let enc = oct16_encode_q16(0, 0, 0);
        assert_eq!(enc, 0);
        assert_eq!(oct16_decode_q16(enc), [0, 0, Q16_ONE]);
    }

    #[test]
    fn test_p1_half_float16_mode_roundtrip() {
        let v = p1_pack_half_float_vertex([1.5, -2.25, 16.0], [0, 0, Q16_ONE], [0, 65_535], 0xFFFF_FFFF);
        assert_eq!(f16_bits_to_f32(v.pos_u16[0]), 1.5);
        assert_eq!(f16_bits_to_f32(v.pos_u16[1]), -2.25);
        assert_eq!(f16_bits_to_f32(v.pos_u16[2]), 16.0);
    }

    // ---- P2 Tests ----

    #[test]
    fn test_p2_abi_sizes() {
        assert_eq!(size_of::<StagedTexCopy32>(), 32);
        assert_eq!(align_of::<StagedTexCopy32>(), 16);
    }

    const P2_TEX: DynTexDesc = DynTexDesc {
        handle: pack_lutag4_handle64(3, 1, 151),
        width: P2_W as u16,
        height: P2_H as u16,
        mip_count: P2_MIPS as u8,
        format_id: 1,
    };

    #[test]
    fn test_p2_every_wire_format_is_copied_whole() {
        for (format_id, texel) in [(0u8, 1usize), (1, 4), (2, 8)] {
            let tex = DynTexDesc { format_id, ..P2_TEX };
            let whole = DynTexUploadCmd32 { tex_h64: tex.handle, w: 256, h: 2, format_u16: format_id.into(), ..Default::default() };
            let part = DynTexUploadCmd32 { x: 64, y: 32, w: 64, h: 3, src_byte_offset: 256, src_row_stride: 512, mip_level: 1, ..whole };
            // (row, source stride, first texel in the chain, texels of a level row)
            for (row, stride, first, dim) in [(whole, 256 * texel, 0, 256), (part, 512, 256 * 256 + 32 * 128 + 64, 128)] {
                let row_bytes = usize::from(row.w) * texel;
                let src = |y: usize| row.src_byte_offset as usize + y * stride;
                let need = src(usize::from(row.h) - 1) + row_bytes;
                let staging: Vec<u8> = (0..need).map(|i| (i % 251) as u8 + 1).collect();
                let copy = StagedTexCopy32::from_wire(&row, &tex, need, 0).unwrap();
                assert!(StagedTexCopy32::from_wire(&row, &tex, need - 1, 0).is_err());
                let mut want = vec![0u8; P2_TOTAL_CHAIN_TEXELS * texel];
                let mut gpu = want.clone();
                for y in 0..usize::from(row.h) {
                    let dst = (first + y * dim) * texel;
                    want[dst..dst + row_bytes].copy_from_slice(&staging[src(y)..src(y) + row_bytes]);
                }
                apply_tex_upload_cmds(&mut gpu, &staging, &[copy]);
                assert!(gpu == want, "format {format_id}, mip {}", row.mip_level);
            }
        }
    }

    #[test]
    fn test_p2_wire_row_becomes_a_staged_copy() {
        let row = DynTexUploadCmd32 {
            tex_h64: P2_TEX.handle,
            x: 16,
            y: 32,
            w: 48,
            h: 32,
            src_byte_offset: 512,
            src_row_stride: 256,
            format_u16: 1,
            flags: 0,
            mip_level: 2,
        };
        // It ends at the last texel of the 64x64 mip, and its last row of 192 B at the last source byte
        let need = 512 + 31 * 256 + 48 * 4;
        let copy = StagedTexCopy32::from_wire(&row, &P2_TEX, need, 9).unwrap();
        assert_eq!((copy.tex_handle, copy.staging_off, copy.bytes_per_row), (row.tex_h64, 512, 256));
        assert_eq!((copy.dst_x, copy.dst_y, copy.width, copy.height), (16, 32, 48, 32));
        assert_eq!((copy.mip_level, copy.format_id, copy.epoch), (2, 1, 9));
        let (mut gpu, staging) = (vec![0u8; P2_TOTAL_CHAIN_TEXELS * 4], vec![1u8; need]);
        apply_tex_upload_cmds(&mut gpu, &staging, &[copy]);
        assert_eq!(gpu.iter().filter(|&&b| b == 1).count(), 48 * 32 * 4);
        assert!(gpu[..mip_offset_bytes(2)].iter().chain(&gpu[mip_offset_bytes(3)..]).all(|&b| b == 0));

        let refused = |row: DynTexUploadCmd32| StagedTexCopy32::from_wire(&row, &P2_TEX, need, 0).unwrap_err();
        assert_eq!(StagedTexCopy32::from_wire(&row, &P2_TEX, need - 1, 0), Err(ProcGfxError::InvalidRequest));
        for bad in [
            DynTexUploadCmd32 { x: 17, ..row },
            DynTexUploadCmd32 { y: 33, ..row },
            DynTexUploadCmd32 { x: u16::MAX, ..row },
            DynTexUploadCmd32 { y: u16::MAX, ..row },
            DynTexUploadCmd32 { w: 49, ..row },
            DynTexUploadCmd32 { w: u16::MAX, ..row },
            DynTexUploadCmd32 { h: 33, ..row },
            DynTexUploadCmd32 { h: u16::MAX, ..row },
            DynTexUploadCmd32 { w: 0, ..row },
            DynTexUploadCmd32 { h: 0, ..row },
            DynTexUploadCmd32 { src_byte_offset: 768, ..row },
            DynTexUploadCmd32 { src_byte_offset: 0xFFFF_FF00, ..row },
            DynTexUploadCmd32 { src_row_stride: 512, ..row },
            DynTexUploadCmd32 { src_row_stride: 0xFFFF_FF00, ..row },
            DynTexUploadCmd32 { src_row_stride: 191, ..row },
            DynTexUploadCmd32 { format_u16: 0, ..row },
            DynTexUploadCmd32 { format_u16: 2, ..row },
            DynTexUploadCmd32 { format_u16: 255, ..row },
            DynTexUploadCmd32 { format_u16: 257, ..row },
            DynTexUploadCmd32 { mip_level: 3, ..row },
            DynTexUploadCmd32 { mip_level: 9, x: 0, y: 0, w: 1, h: 1, ..row },
            DynTexUploadCmd32 { mip_level: 200, x: 0, y: 0, w: 1, h: 1, ..row },
            DynTexUploadCmd32 { mip_level: 258, ..row },
            DynTexUploadCmd32 { mip_level: u32::MAX, x: 0, y: 0, w: 1, h: 1, ..row },
        ] {
            assert_eq!(refused(bad), ProcGfxError::InvalidRequest, "{bad:?}");
        }
        for bit in 0..15 {
            assert_eq!(refused(DynTexUploadCmd32 { flags: 1 << bit, ..row }), ProcGfxError::InvalidRequest, "flag {bit}");
        }
        assert_eq!(refused(DynTexUploadCmd32 { flags: 0x8000, ..row }), ProcGfxError::So6Denied);
        // An old generation, another slot, another kind and no handle
        for (slot, generation, kind) in [(3, 0, 151), (4, 1, 151), (3, 1, 150), (0, 0, 0)] {
            let tex_h64 = pack_lutag4_handle64(slot, generation, kind);
            assert_eq!(refused(DynTexUploadCmd32 { tex_h64, ..row }), ProcGfxError::InvalidHandle, "{tex_h64:#x}");
        }
        assert_eq!(refused(DynTexUploadCmd32 { src_byte_offset: 128, ..row }), ProcGfxError::UnalignedStaging);
        assert_eq!(refused(DynTexUploadCmd32 { src_row_stride: 200, ..row }), ProcGfxError::UnalignedStaging);

        // The last mip has one texel
        let one = DynTexUploadCmd32 { mip_level: 8, x: 0, y: 0, w: 1, h: 1, ..row };
        assert!(StagedTexCopy32::from_wire(&one, &P2_TEX, 516, 0).is_ok());
        assert_eq!(refused(DynTexUploadCmd32 { x: 1, ..one }), ProcGfxError::InvalidRequest);
        // Packed rows: stride 0 becomes the row's own bytes, 64 texels of 4 B
        let packed = DynTexUploadCmd32 { x: 0, w: 64, src_row_stride: 0, ..row };
        let copy = StagedTexCopy32::from_wire(&packed, &P2_TEX, 512 + 32 * 256, 0).unwrap();
        assert_eq!(copy.bytes_per_row, 256);
        assert_eq!(refused(DynTexUploadCmd32 { src_row_stride: 0, ..row }), ProcGfxError::UnalignedStaging);
    }

    #[test]
    fn test_p2_bit_exact_mip_parity() {
        let initial = p2_make_initial_chain();
        let dirty = p2_dirty_tile_mask();
        let mut edited = initial.clone();
        p2_apply_dirty_edit_mip0(&mut edited[0..P2_W * P2_H * 4], &dirty, 99);
        let mip0 = edited[0..P2_W * P2_H * 4].to_vec();

        let mut base = P2BaselineState::new();
        let mut v2 = P2V2State::new();
        let mut gpu_base = initial.clone();
        let mut gpu_v2 = initial.clone();
        let mut cpu_v2 = initial;
        cpu_v2[0..P2_W * P2_H * 4].copy_from_slice(&mip0);

        let _ = base.rebuild_and_stage_full(&mip0, 2);
        let _ = v2.update_dirty_and_stage(&mut cpu_v2, &dirty, 2);
        apply_tex_upload_cmds(&mut gpu_base, &base.staging, &base.cmds);
        apply_tex_upload_cmds(&mut gpu_v2, &v2.staging, &v2.cmds[0..v2.cmd_count]);
        assert_eq!(gpu_base, gpu_v2, "all 9 mip levels must match bit-for-bit");
    }

    #[test]
    fn test_p2_alignment_and_clean_gap_guard() {
        // Two dirty tiles separated by a 4-tile clean gap MUST produce 2 separate rects (0 heap allocs)!
        let mut gap_mask = [0u64; 4];
        gap_mask[0] |= 1u64 << (2 * P2_TILES_X + 1);
        gap_mask[0] |= 1u64 << (2 * P2_TILES_X + 6);
        let mut rects = [(0usize, 0usize, 0usize, 0usize); 32];
        let n = coalesce_dirty_tiles_into(&gap_mask, P2_TILES_X, P2_TILES_Y, P2_TILE, &mut rects);
        assert_eq!(n, 2, "clean-gap guard must never merge across 4 clean tiles");
        assert_eq!(rects[0], (16, 32, 16, 16));
        assert_eq!(rects[1], (96, 32, 16, 16));
    }

    #[test]
    fn test_p2_overflow_gt_32_dirty_rects_zero_drops() {
        // 1. 128 disjoint dirty tiles (16x16 checkerboard -> 4x 32-rect limit!) MUST coalesce with 0 dropped tiles!
        let mut checker = [0u64; 4];
        for ty in 0..P2_TILES_Y {
            for tx in 0..P2_TILES_X {
                if ((tx ^ ty) & 1) == 0 {
                    let idx = ty * P2_TILES_X + tx;
                    checker[idx >> 6] |= 1u64 << (idx & 63);
                }
            }
        }
        let mut rects = [(0usize, 0usize, 0usize, 0usize); 32];
        let n = coalesce_dirty_tiles_into(&checker, P2_TILES_X, P2_TILES_Y, P2_TILE, &mut rects);
        assert!((1..=32).contains(&n), "overflow fallback must fit <= 32 rects (got {n})");
        for ty in 0..P2_TILES_Y {
            for tx in 0..P2_TILES_X {
                if ((tx ^ ty) & 1) == 0 {
                    let px0 = tx * P2_TILE;
                    let py0 = ty * P2_TILE;
                    let covered = rects[..n].iter().any(|&(rx, ry, rw, rh)| {
                        px0 >= rx && px0 + P2_TILE <= rx + rw && py0 >= ry && py0 + P2_TILE <= ry + rh
                    });
                    assert!(covered, "dirty tile ({tx},{ty}) was silently dropped on >32 overflow!");
                }
            }
        }

        // 2. Tall 1x64 alternating rows (> 32 row bands!) triggers single dirty-union bounding box fallback.
        let mut tall = [0u64; 4];
        for ty in (0..64usize).step_by(2) {
            // 1 tile wide, 64 rows -> 32 active rows, plus row 65 -> 33 disjoint bands (> 32)!
            tall[ty >> 6] |= 1u64 << (ty & 63);
        }
        tall[64 >> 6] |= 1u64 << (64 & 63);
        let n_tall = coalesce_dirty_tiles_into(&tall, 1, 66, 8, &mut rects);
        assert_eq!(n_tall, 1);
        assert_eq!(rects[0], (0, 0, 8, 65 * 8));
    }

    #[test]
    fn test_p2_update_dirty_and_stage_checkerboard_overflow() {
        // Feed the exact 16x16 checkerboard dirty mask directly into P2V2State::update_dirty_and_stage!
        let mut checker = [0u64; 4];
        for ty in 0..P2_TILES_Y {
            for tx in 0..P2_TILES_X {
                if ((tx ^ ty) & 1) == 0 {
                    let idx = ty * P2_TILES_X + tx;
                    checker[idx >> 6] |= 1u64 << (idx & 63);
                }
            }
        }
        let initial = p2_make_initial_chain();
        let mut edited = initial.clone();
        p2_apply_dirty_edit_mip0(&mut edited[0..P2_W * P2_H * 4], &checker, 77);
        let mut cpu_v2 = edited.clone();
        let mut v2 = P2V2State::new();
        let (digest, work) = v2.update_dirty_and_stage(&mut cpu_v2, &checker, 7);
        assert_ne!(digest, 0);
        assert!(work > 0);
        assert!(v2.cmd_count >= 1 && v2.cmd_count <= 32, "cmd_count={}", v2.cmd_count);
        assert!(v2.staging_used <= 59_392, "staging_used={}", v2.staging_used);
        for c in &v2.cmds[..v2.cmd_count] {
            let dim = mip_dim(c.mip_level as usize);
            assert_eq!(c.staging_off & 255, 0);
            assert_eq!(c.bytes_per_row & 255, 0);
            assert!((c.dst_x as usize + c.width as usize) <= dim);
            assert!((c.dst_y as usize + c.height as usize) <= dim);
            assert!(
                c.staging_off as usize + (c.height as usize) * (c.bytes_per_row as usize)
                    <= v2.staging.len()
            );
        }
        let mut gpu_v2 = initial.clone();
        apply_tex_upload_cmds(&mut gpu_v2, &v2.staging, &v2.cmds[..v2.cmd_count]);

        // Also test >32 command overflow within 59,392 B staging budget (7 disjoint tiles in [0..5, 0..5] -> >32 across mips)
        let mut sparse_gt32 = [0u64; 4];
        for &(tx, ty) in &[(0usize, 0usize), (2, 0), (4, 0), (0, 2), (2, 2), (4, 2), (0, 4)] {
            let idx = ty * P2_TILES_X + tx;
            sparse_gt32[idx >> 6] |= 1u64 << (idx & 63);
        }
        let mut edited2 = initial.clone();
        p2_apply_dirty_edit_mip0(&mut edited2[0..P2_W * P2_H * 4], &sparse_gt32, 88);
        let mip0_2 = edited2[0..P2_W * P2_H * 4].to_vec();
        let mut base = P2BaselineState::new();
        let mut gpu_base2 = initial.clone();
        let mut gpu_v2_2 = initial.clone();
        let mut cpu_v2_2 = initial;
        cpu_v2_2[0..P2_W * P2_H * 4].copy_from_slice(&mip0_2);
        let _ = base.rebuild_and_stage_full(&mip0_2, 3);
        let mut v2 = P2V2State::new();
        let _ = v2.update_dirty_and_stage(&mut cpu_v2_2, &sparse_gt32, 3);
        assert!(v2.cmd_count <= 32);
        assert!(v2.staging_used <= 59_392);
        apply_tex_upload_cmds(&mut gpu_base2, &base.staging, &base.cmds);
        apply_tex_upload_cmds(&mut gpu_v2_2, &v2.staging, &v2.cmds[..v2.cmd_count]);
        assert_eq!(gpu_base2, gpu_v2_2, ">32 sparse overflow must preserve bit-exact 9-mip parity");
    }

    #[test]
    fn test_p2_negative_pool_cap_and_inactive_zero() {
        let mut pool = DynamicTexPoolAllocator::new(GfxTier::Ml);
        assert_eq!(pool.resident_bytes(), 0, "inactive DynamicTexPool must occupy 0 B");
        for d in [256, 256, 128, 128] {
            assert!(pool.alloc_texture(d, d, 4).is_ok());
        }
        assert_eq!(pool.resident_bytes(), 873_808);
        assert_eq!(
            pool.alloc_texture(256, 256, 4),
            Err(ProcGfxError::TexPoolCapExceeded)
        );
    }

    #[test]
    fn test_p2_rgba16f_mip_average() {
        let one = f32_to_f16_bits(1.0);
        let three = f32_to_f16_bits(3.0);
        let avg = rgba16f_box2x2_avg([one; 4], [three; 4], [one; 4], [three; 4]);
        assert_eq!(f16_bits_to_f32(avg[0]), 2.0);
        assert_eq!(f16_bits_to_f32(avg[3]), 2.0);
        // Infinities of opposite sign and NaN payloads give one NaN pattern.
        let (inf, neg_inf) = (0x7C00u16, 0xFC00u16);
        let avg = rgba16f_box2x2_avg([inf, inf, 0x7E01, 0xFFFF], [neg_inf, inf, one, one], [one; 4], [one; 4]);
        assert_eq!(avg, [0x7E00, inf, 0x7E00, 0x7E00]);
    }

    // ---- P3 Tests ----

    #[test]
    fn test_p3_abi_sizes() {
        assert_eq!(size_of::<NoiseTileReq32>(), 32);
        assert_eq!(align_of::<NoiseTileReq32>(), 16);
        assert_eq!(size_of::<NoiseSample8>(), 8);
        assert_eq!(align_of::<NoiseSample8>(), 4);
    }

    #[test]
    fn test_p3_philox4x32_10_official_kat() {
        // Salmon et al. (SC'11) Known-Answer Test vectors
        assert_eq!(
            philox4x32_10([0, 0, 0, 0], [0, 0]),
            [0x6627_e8d5, 0xe169_c58d, 0xbc57_ac4c, 0x9b00_dbd8]
        );
        assert_eq!(
            philox4x32_10([0xFFFF_FFFF; 4], [0xFFFF_FFFF; 2]),
            [0x408f_276d, 0x41c8_3b0e, 0xa20b_c7c6, 0x6d54_51fd]
        );
    }

    #[test]
    fn test_p3_worker_count_invariance() {
        let (req, args) = (p3_default_req(), p3_default_args());
        let mut w1 = P3V2State::new();
        w1.eval_region(&req, args, 0, 0, 64, 64).unwrap();

        let mut w4 = P3V2State::new();
        for strip in 0..4 {
            w4.eval_region(&req, args, strip * 16, 0, 16, 64).unwrap();
        }

        let mut w8 = P3V2State::new();
        for cy in (0..4).rev() {
            for cx in (0..4).rev() {
                w8.eval_region(&req, args, cx * 16, cy * 16, 16, 16).unwrap();
            }
        }
        assert_eq!(w1.out_packed, w4.out_packed);
        assert_eq!(w1.out_packed, w8.out_packed);
        assert_eq!(w1.digest_output(), w8.digest_output());
    }

    #[test]
    fn test_p3_periodic_curl_and_div_free() {
        let key = [0x1234_5678, 0x9ABC_DEF0];
        let p = P3_CURL_PERIOD;
        for sample in 0..16 {
            let a = sample * 12_345;
            let b = sample * 23_456 + 7_777;
            // Exact periodicity across all 3 axes (x=0 == x=32, etc.)
            assert_eq!(
                eval_periodic_curl3_analytic_q16(0, a, b, p, key),
                eval_periodic_curl3_analytic_q16(p * Q16_ONE, a, b, p, key)
            );
            assert_eq!(
                eval_periodic_curl3_analytic_q16(a, 0, b, p, key),
                eval_periodic_curl3_analytic_q16(a, p * Q16_ONE, b, p, key)
            );
            assert_eq!(
                eval_periodic_curl3_analytic_q16(a, b, 0, p, key),
                eval_periodic_curl3_analytic_q16(a, b, p * Q16_ONE, p, key)
            );
        }
        // Discrete divergence check: |d(vx)/dx + d(vy)/dy + d(vz)/dz| stays tightly bounded
        let h = 2_048i32;
        let x = 5 * Q16_ONE + 24_000;
        let y = 7 * Q16_ONE + 31_000;
        let z = 3 * Q16_ONE + 19_000;
        let dvx = eval_periodic_curl3_analytic_q16(x + h, y, z, p, key)[0]
            - eval_periodic_curl3_analytic_q16(x - h, y, z, p, key)[0];
        let dvy = eval_periodic_curl3_analytic_q16(x, y + h, z, p, key)[1]
            - eval_periodic_curl3_analytic_q16(x, y - h, z, p, key)[1];
        let dvz = eval_periodic_curl3_analytic_q16(x, y, z + h, p, key)[2]
            - eval_periodic_curl3_analytic_q16(x, y, z - h, p, key)[2];
        let div_scaled = (dvx as i64 + dvy as i64 + dvz as i64).abs();
        assert!(div_scaled < 512, "discrete curl divergence {div_scaled} too large");
    }

    #[test]
    fn test_p3_fbm_worley_curl_parity() {
        // The one-pass-per-field baseline gives the same bits, also away from the default shape.
        let shapes = [(4u8, 16_384u16, 131_072u32), (1, 16_384, 131_072), (3, 20_000, 131_072), (4, 32_768, 170_001)];
        for (octaves, gain_q15, lacunarity_q16) in shapes {
            for origin_x_q16 in [3 * Q16_ONE, -4_095 * Q16_ONE] {
                let req = NoiseTileReq32 { octaves, gain_q15, lacunarity_q16, origin_x_q16, ..p3_default_req() };
                let mut base = P3BaselineState::new();
                let mut v2 = P3V2State::new();
                base.synthesize_tile(&req, p3_default_args()).unwrap();
                v2.eval_region(&req, p3_default_args(), 0, 0, P3_W, P3_H).unwrap();
                for i in 0..P3_PIXELS {
                    assert_eq!(v2.out_packed[i], base.packed(i), "pixel {i} of {req:?}");
                }
            }
        }
    }

    #[test]
    fn test_p3_every_request_field_reaches_the_output() {
        let eval = |req: NoiseTileReq32, args: P3Args| {
            let mut v2 = P3V2State::new();
            v2.eval_region(&req, args, 0, 0, usize::from(req.tile_w), usize::from(req.tile_h)).unwrap();
            v2.out_packed
        };
        let (req, args) = (p3_default_req(), p3_default_args());
        let mut seen = vec![eval(req, args)];
        for changed in [
            NoiseTileReq32 { seed: req.seed ^ 1, ..req },
            NoiseTileReq32 { origin_x_q16: req.origin_x_q16 + 1_000, ..req },
            NoiseTileReq32 { origin_y_q16: req.origin_y_q16 + 1_000, ..req },
            NoiseTileReq32 { step_q16: req.step_q16 + 1, ..req },
            NoiseTileReq32 { octaves: 1, ..req },
            NoiseTileReq32 { octaves: 2, ..req },
            NoiseTileReq32 { octaves: 3, ..req },
            NoiseTileReq32 { gain_q15: 20_000, ..req },
            NoiseTileReq32 { lacunarity_q16: 150_000, ..req },
            NoiseTileReq32 { tile_w: 32, tile_h: 32, ..req },
            NoiseTileReq32 { tile_w: 32, tile_h: 32, out_offset_bytes: 8_192, ..req },
            NoiseTileReq32 { noise_kind: P3_KIND_VALUE2, ..req },
            NoiseTileReq32 { noise_kind: P3_KIND_GRAD2, ..req },
            NoiseTileReq32 { noise_kind: P3_KIND_GRAD3, ..req },
            NoiseTileReq32 { noise_kind: P3_KIND_WORLEY2_F1, ..req },
            NoiseTileReq32 { noise_kind: P3_KIND_WORLEY2_F2, ..req },
            NoiseTileReq32 { noise_kind: P3_KIND_RIDGED2, ..req },
            NoiseTileReq32 { noise_kind: P3_KIND_CURL3, ..req },
        ] {
            let out = eval(changed, args);
            assert!(!seen.contains(&out), "{changed:?} gives the output of another request");
            seen.push(out);
        }
        assert!(!seen.contains(&eval(req, P3Args { seed_hi: args.seed_hi ^ 1, ..args })));
        assert!(!seen.contains(&eval(req, P3Args { period: 5, ..args })));
        // The offset only moves the tile.
        assert_eq!(seen[11][1_024..2_048], seen[10][..1_024]);
        assert!(seen[11][..1_024].iter().all(|s| *s == NoiseSample8::default()));
    }

    #[test]
    fn test_p3_noise_kinds_hold_their_definition() {
        let args = p3_default_args();
        let eval = |noise_kind: u8, octaves: u8| {
            let req = NoiseTileReq32 { noise_kind, octaves, ..p3_default_req() };
            let mut v2 = P3V2State::new();
            v2.eval_region(&req, args, 0, 0, P3_W, P3_H).unwrap();
            v2.out_packed
        };
        let mut base = P3BaselineState::new();
        base.synthesize_tile(&p3_default_req(), args).unwrap();
        let one_octave = eval(P3_KIND_FBM2, 1);
        let kinds: Vec<_> = (0..8).map(|k| eval(k, 4)).collect();
        for i in 0..P3_PIXELS {
            let at = |kind: u8| i32::from(kinds[usize::from(kind)][i].fbm_q15);
            assert!((at(P3_KIND_GRAD2) - 2 * i32::from(one_octave[i].fbm_q15)).abs() <= 2);
            let [_, f1_id, f2, _] = base.out_unpacked[i];
            assert_eq!(at(P3_KIND_WORLEY2_F1), ((f1_id & 0x000F_FFFF) >> 1).min(32_767));
            assert_eq!(at(P3_KIND_WORLEY2_F2), (f2 >> 1).min(32_767));
            assert!(at(P3_KIND_WORLEY2_F1) <= at(P3_KIND_WORLEY2_F2));
            assert!(at(P3_KIND_RIDGED2) >= 0);
            assert!((at(P3_KIND_CURL3) >> 8).abs_diff(i32::from(kinds[7][i].curl_xyz_snorm8[0])) <= 1);
            // The other channels do not depend on the kind.
            let s = |k: usize| (kinds[k][i].worley_f1_q12, kinds[k][i].curl_xyz_snorm8, kinds[k][i].worley_cell_id);
            assert!((0..8).all(|k| s(k) == s(5)));
        }
        // Gradient noise is zero on the lattice, value noise is not. Pixel (0, 0) lies on it in 2D.
        assert_eq!(kinds[usize::from(P3_KIND_GRAD2)][0].fbm_q15, 0);
        assert_ne!(kinds[usize::from(P3_KIND_VALUE2)][0].fbm_q15, 0);
        let key = [1, 2];
        assert_eq!(p3_grad3_q16(5 * Q16_ONE, -3 * Q16_ONE, Q16_ONE, key), 0);
        let near = [0i32, 1].map(|d| p3_grad3_q16(6 * Q16_ONE - d, 20_000, 40_000, key));
        assert!((near[0] - near[1]).abs() <= 8, "3D noise jumps at a cell face");
    }

    #[test]
    fn test_p3_requests_outside_the_limits_are_refused() {
        let (req, args) = (p3_default_req(), p3_default_args());
        let edge = 4_096 * Q16_ONE;
        let mut v2 = P3V2State::new();
        // The largest step and the outermost origins work without a panic or an overflow.
        for (origin, step_q16) in [(edge - 63 * 32_768 - 1, 32_768), (1 - edge, 32_768), (0, 1)] {
            let far = NoiseTileReq32 { origin_x_q16: origin, origin_y_q16: origin, step_q16, ..req };
            v2.eval_region(&far, args, 0, 0, P3_W, P3_H).unwrap();
        }
        let before = v2.out_packed.clone();
        for bad in [
            NoiseTileReq32 { step_q16: 0, ..req },
            NoiseTileReq32 { step_q16: -4_096, ..req },
            NoiseTileReq32 { step_q16: 32_769, ..req },
            NoiseTileReq32 { origin_x_q16: edge, ..req },
            NoiseTileReq32 { origin_y_q16: -edge, ..req },
            NoiseTileReq32 { origin_x_q16: i32::MIN, ..req },
            NoiseTileReq32 { origin_y_q16: edge - 63 * 4_096, ..req },
            NoiseTileReq32 { octaves: 0, ..req },
            NoiseTileReq32 { octaves: 5, ..req },
            NoiseTileReq32 { gain_q15: 32_769, ..req },
            NoiseTileReq32 { lacunarity_q16: 65_535, ..req },
            NoiseTileReq32 { lacunarity_q16: u32::MAX, ..req },
            NoiseTileReq32 { noise_kind: 8, ..req },
            NoiseTileReq32 { tile_w: 0, ..req },
            NoiseTileReq32 { tile_w: 65, tile_h: 1, ..req }, // 65 samples fit in the buffer
            NoiseTileReq32 { tile_w: 1, tile_h: 65, ..req },
            NoiseTileReq32 { out_offset_bytes: 4, ..req },
            NoiseTileReq32 { out_offset_bytes: 8, ..req },
        ] {
            assert_eq!(v2.eval_region(&bad, args, 0, 0, 1, 1), Err(ProcGfxError::InvalidRequest), "{bad:?}");
        }
        for period in [-1, 0, 3, 40_000] {
            assert!(v2.eval_region(&req, P3Args { period, ..args }, 0, 0, 1, 1).is_err());
        }
        assert!(v2.eval_region(&req, args, 60, 0, 5, 1).is_err());
        assert_eq!(v2.out_packed, before);
    }

    // ---- P4 Tests ----

    #[test]
    fn test_p4_abi_sizes() {
        assert_eq!(size_of::<TexOp16>(), 16);
        assert_eq!(align_of::<TexOp16>(), 16);
    }

    #[test]
    fn test_p4_bit_exact_texel_parity() {
        let mut base = P4BaselineState::new();
        let mut v2 = P4V2State::new();
        let (bd, _) = base.evaluate_full();
        let (vd, _) = v2.evaluate_tiled();
        assert_eq!(bd, vd, "P4 baseline and v2 digests must match bit-for-bit");
        assert_eq!(base.out_rgba8, v2.out_rgba8);
        assert_eq!(p4_reference_image(&p4_build_24_node_ast()), v2.out_rgba8);
    }

    /// Value of a node straight from its definition, with no order, register or tile.
    fn p4_eval_ast_recursive(ast: &[AstNode20], node: usize, x: usize, y: usize) -> i32 {
        let n = ast[node];
        if n.opcode == OP_SOBEL4 {
            let [l, r, d, u] =
                p4_sobel_taps(x, y).map(|(x, y)| p4_eval_ast_recursive(ast, n.src_a as usize, x, y));
            return p4_sobel(l, r, d, u);
        }
        let src = [n.src_a, n.src_b, n.src_c]
            .map(|s| if s < 0 { 0 } else { p4_eval_ast_recursive(ast, s as usize, x, y) });
        p4_apply(n.opcode, src, [n.imm0_q16, n.imm1_q16], n.seed, x, y)
    }

    fn p4_reference_image(ast: &[AstNode20]) -> Vec<u32> {
        let pack = ast.iter().find(|n| n.opcode == OP_PACK_RGBA8).unwrap();
        let src = [i32::from(pack.src_a), i32::from(pack.src_b), i32::from(pack.src_c), pack.imm0_q16];
        (0..P4_PIXELS)
            .map(|i| {
                let [r, g, b, a] = src.map(|s| p4_eval_ast_recursive(ast, s as usize, i % P4_W, i / P4_W));
                p4_pack_rgba8(r, g, b, a)
            })
            .collect()
    }

    fn p4_node(opcode: u8, src: [i16; 3], imm0_q16: i32, imm1_q16: i32, seed: u32) -> AstNode20 {
        let [src_a, src_b, src_c] = src;
        AstNode20 { opcode, src_a, src_b, src_c, imm0_q16, imm1_q16, seed }
    }

    #[test]
    fn test_p4_other_graphs_match_their_definition() {
        let sample = p4_build_24_node_ast();
        // 1. Eleven nodes, Sobel on node 6.
        let eleven = vec![
            p4_node(OP_COORD_X, [-1; 3], 0, 0, 0),
            p4_node(OP_COORD_Y, [-1; 3], 0, 0, 0),
            p4_node(OP_NOISE2D, [0, 1, -1], 5, 0, 41),
            p4_node(OP_ADD_SCALED, [0, 2, -1], 9_000, 0, 0),
            p4_node(OP_NOISE2D, [3, 1, -1], 7, 0, 42),
            p4_node(OP_MUL_ADD, [4, -1, -1], 50_000, 5_000, 0),
            p4_node(OP_REMAP, [5, -1, -1], 60_000, -40_000, 0),
            p4_node(OP_SOBEL4, [6, -1, -1], 0, 0, 0),
            p4_node(OP_CLAMP01, [4, -1, -1], 0, 0, 0),
            p4_node(OP_MIX, [2, 8, -1], 30_000, 0, 0),
            p4_node(OP_PACK_RGBA8, [9, 7, 6], 8, 0, 0),
        ];
        // 2. Four nodes and no Sobel.
        let four = vec![
            p4_node(OP_COORD_X, [-1; 3], 0, 0, 0),
            p4_node(OP_COORD_Y, [-1; 3], 0, 0, 0),
            p4_node(OP_NOISE2D, [0, 1, -1], 5, 0, 41),
            p4_node(OP_PACK_RGBA8, [2, 0, 1], 2, 0, 0),
        ];
        // 3. A second SMOOTHSTEP inside a branch must not decide which branch runs.
        let mut two_steps = sample.clone();
        two_steps[13] = p4_node(OP_SMOOTHSTEP, [12, -1, -1], 60_000, 64_000, 0);
        // 4. A branch node with a second user outside the branch must always run.
        let shared = vec![
            p4_node(OP_COORD_X, [-1; 3], 0, 0, 0),
            p4_node(OP_COORD_Y, [-1; 3], 0, 0, 0),
            p4_node(OP_NOISE2D, [0, 1, -1], 2, 0, 51),
            p4_node(OP_SMOOTHSTEP, [2, -1, -1], 31_000, 34_500, 0),
            p4_node(OP_NOISE2D, [0, 1, -1], 9, 0, 52),
            p4_node(OP_NOISE2D, [0, 1, -1], 11, 0, 53),
            p4_node(OP_LERP_MASK, [4, 5, 3], 0, 0, 0),
            p4_node(OP_PACK_RGBA8, [6, 4, 3], 6, 0, 0),
        ];
        // 5. The LERP blends by the noise itself: the SMOOTHSTEP says nothing about its branches.
        let mut other_mask = shared.clone();
        other_mask[6].src_c = 2;
        other_mask[7].src_b = 6;
        // 6. A Sobel of a Sobel.
        let mut nested = eleven.clone();
        nested[8] = p4_node(OP_SOBEL4, [7, -1, -1], 0, 0, 0);
        // 7. The widest limits a SMOOTHSTEP can have, and the largest seed.
        let mut wide_step = shared.clone();
        wide_step[3] = p4_node(OP_SMOOTHSTEP, [2, -1, -1], i32::MIN, i32::MAX, 0);
        wide_step[4].seed = 0xFFFF;
        // 8. A Sobel of a plane that jumps between the ends of i32.
        let mut cliff = four.clone();
        cliff[3] = p4_node(OP_MUL_ADD, [2, -1, -1], i32::MAX, i32::MIN, 0);
        cliff.push(p4_node(OP_SOBEL4, [3, -1, -1], 0, 0, 0));
        cliff.push(p4_node(OP_PACK_RGBA8, [2, 4, 1], 2, 0, 0));
        // A seed of more than 16 bits does not fit the bytecode: refused, not cut.
        let mut long_seed = four.clone();
        long_seed[2].seed = 65_577; // 41 + 65,536
        assert!(matches!(P4V2State::from_ast(&long_seed), Err(ProcGfxError::InvalidOperands)));
        let graphs = [eleven, four, two_steps, shared, other_mask, nested, wide_step, cliff];
        for (i, graph) in graphs.iter().enumerate() {
            let mut v2 = P4V2State::from_ast(graph).unwrap();
            v2.evaluate_tiled();
            let want = p4_reference_image(graph);
            let wrong = (0..P4_PIXELS).filter(|&p| want[p] != v2.out_rgba8[p]).count();
            assert_eq!(wrong, 0, "graph {}: wrong texels", i + 1);
        }
    }

    #[test]
    fn test_p4_operand_counts_are_checked() {
        for opcode in OP_COORD_X..=OP_PACK_RGBA8 {
            let count = p4_operand_count(opcode).unwrap();
            for given in 0..6usize {
                let deps = vec![0usize; given];
                let graph: [(u8, &[usize], i32, i32, u32); 2] = [(OP_COORD_X, &[], 0, 0, 0), (opcode, &deps, 0, 0, 0)];
                let want = if given == count { None } else { Some(ProcGfxError::InvalidOperands) };
                assert_eq!(compile_tex_graph_ops(&graph, 8).err(), want, "opcode {opcode}, {given} operands");
            }
        }
        // Unknown nodes and the image itself are no operands.
        let missing: &[(u8, &[usize], i32, i32, u32)] = &[(OP_REMAP, &[1], 0, 0, 0)];
        assert_eq!(compile_tex_graph_ops(missing, 8), Err(ProcGfxError::InvalidOperands));
        let mut after_pack = p4_build_24_node_ast();
        after_pack.push(p4_node(OP_REMAP, [23, -1, -1], 0, 0, 0));
        assert!(matches!(P4V2State::from_ast(&after_pack), Err(ProcGfxError::InvalidOperands)));
        assert!(matches!(P4V2State::from_ast(&after_pack[..23]), Err(ProcGfxError::InvalidOperands)));
    }

    #[test]
    fn test_p4_early_out_proven() {
        let mut v2 = P4V2State::new();
        let _ = v2.evaluate_tiled();
        assert!(
            v2.skipped_branch_tiles >= 32,
            "expected >= 32 early-out tiles out of 64, got {}",
            v2.skipped_branch_tiles
        );
    }

    #[test]
    fn test_p4_negative_graph_cycle() {
        let cyclic: &[(u8, &[usize], i32, i32, u32)] = &[
            (OP_COORD_X, &[], 0, 0, 0),
            (OP_MIX, &[0, 2], 0, 0, 0),
            (OP_MIX, &[0, 1], 0, 0, 0),
        ];
        assert_eq!(compile_tex_graph_ops(cyclic, 8), Err(ProcGfxError::GraphCycle));
    }

    #[test]
    fn test_p4_negative_register_overflow_and_invalid_opcode() {
        // 9 simultaneously live registers (nodes 0..9 are all consumed after node 8) -> RegisterOverflow when max_regs = 8
        let overflow_dag: &[(u8, &[usize], i32, i32, u32)] = &[
            (OP_COORD_X, &[], 0, 0, 0),
            (OP_COORD_Y, &[], 0, 0, 0),
            (OP_COORD_X, &[], 0, 0, 0),
            (OP_COORD_Y, &[], 0, 0, 0),
            (OP_COORD_X, &[], 0, 0, 0),
            (OP_COORD_Y, &[], 0, 0, 0),
            (OP_COORD_X, &[], 0, 0, 0),
            (OP_COORD_Y, &[], 0, 0, 0),
            (OP_COORD_X, &[], 0, 0, 0),
            (OP_MIX, &[0, 1], 0, 0, 0),
            (OP_MIX, &[2, 3], 0, 0, 0),
            (OP_MIX, &[4, 5], 0, 0, 0),
            (OP_MIX, &[6, 7], 0, 0, 0),
            (OP_MIX, &[8, 9], 0, 0, 0),
        ];
        assert_eq!(
            compile_tex_graph_ops(overflow_dag, 8),
            Err(ProcGfxError::RegisterOverflow)
        );
        assert!(compile_tex_graph_ops(overflow_dag, 9).is_ok());
        let bad_op: &[(u8, &[usize], i32, i32, u32)] = &[(99, &[], 0, 0, 0)];
        assert_eq!(compile_tex_graph_ops(bad_op, 8), Err(ProcGfxError::InvalidOpcode));
    }

    // ---- P5 Tests ----

    #[test]
    fn test_p5_material_param_block128_abi() {
        assert_eq!(size_of::<MaterialParamBlock128>(), 128);
        assert_eq!(align_of::<MaterialParamBlock128>(), 16);
        assert_eq!(offset_of!(MaterialParamBlock128, base_color_factor), 0);
        assert_eq!(offset_of!(MaterialParamBlock128, emissive_and_alpha), 16);
        assert_eq!(offset_of!(MaterialParamBlock128, pbr_core), 32);
        assert_eq!(offset_of!(MaterialParamBlock128, specular_and_coat), 48);
        assert_eq!(offset_of!(MaterialParamBlock128, aniso_sss_and_cel), 64);
        assert_eq!(offset_of!(MaterialParamBlock128, stylized_rim_sss_color), 80);
        assert_eq!(offset_of!(MaterialParamBlock128, transmission_and_ext), 96);
        assert_eq!(offset_of!(MaterialParamBlock128, control_words), 112);
    }

    #[test]
    fn test_p5_prune_and_dedup_exact() {
        let assets = p5_build_128_assets();
        let mut base = P5BaselineState::new();
        let mut v2 = P5V2State::new();
        base.cook_all_by_text(&assets).unwrap();
        v2.cook_all_pruned_dedup(&assets).unwrap();
        assert_eq!((v2.cache.count, base.cache.count), (P5_TOPOLOGIES, P5_TOPOLOGIES));
        let dead_mask = (1u32 << 4) | (1u32 << 5);
        for (i, a) in assets.iter().enumerate() {
            let mask = |c: &ModuleCache| c.tex_masks[usize::from(c.asset_module_idx[i])];
            assert_eq!(mask(&base.cache) & dead_mask, dead_mask);
            assert_eq!(mask(&v2.cache), mask(&base.cache) & !dead_mask);
            if a.is_ml_profile {
                assert!(mask(&v2.cache).count_ones() <= 3);
            }
        }
    }

    /// Checks names: every module-scope name is declared once, and every value and texture that a
    /// statement reads was declared before it.
    fn p5_check_names(text: &str) {
        let mut declared = std::collections::BTreeSet::new();
        let mut sampled = std::collections::BTreeSet::new();
        for line in text.lines() {
            let words: Vec<&str> =
                line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|w| !w.is_empty()).collect();
            let new = match words.iter().position(|w| ["let", "var", "const"].contains(w)) {
                Some(i) if words[i] == "var" && words[i + 1] == "storage" => Some(words[i + 3]),
                Some(i) => Some(words[i + 1]),
                None => None,
            };
            for w in &words {
                let is_value = w.starts_with('v') && w[1..].bytes().all(|b| b.is_ascii_digit()) && w.len() > 1;
                if Some(*w) != new && (is_value || w.starts_with("tex_") || *w == "samp" || *w == "mat") {
                    assert!(declared.contains(*w), "{w} is read before its declaration: {line}");
                    sampled.insert(w.to_string());
                }
            }
            if let Some(name) = new {
                assert!(declared.insert(name.to_string()), "{name} is declared twice");
            }
        }
        assert!(declared.iter().filter(|n| n.starts_with("tex_")).all(|n| sampled.contains(n)));
        assert!(text.ends_with("}\n") && text.contains("return v"));
    }

    #[test]
    fn test_p5_module_text_follows_the_graph() {
        let assets = p5_build_128_assets();
        let mut base = P5BaselineState::new();
        let mut v2 = P5V2State::new();
        base.cook_all_by_text(&assets).unwrap();
        v2.cook_all_pruned_dedup(&assets).unwrap();
        assert!(p5_texts_differ(&v2), "12 topologies need 12 texts");
        for slot in 0..P5_TOPOLOGIES {
            let text = core::str::from_utf8(v2.module_text(slot)).unwrap();
            p5_check_names(text);
            assert!(!text.contains("select("), "a static branch reached the module");
            p5_check_names(core::str::from_utf8(&base.wgsl[slot][..base.cache.lens[slot]]).unwrap());
        }
        // One changed live operand or operation changes the text; one changed dead node does not.
        let cook = |asset: &MatGraphAsset| {
            let mut v2 = P5V2State::new();
            v2.cook_all_pruned_dedup(std::slice::from_ref(asset)).unwrap();
            v2.module_text(0).to_vec()
        };
        let text = cook(&assets[0]);
        for (node, same) in [(30usize, false), (15, true)] {
            for field in 0..2 {
                let mut changed = assets[0].clone();
                let n = &mut changed.nodes[node];
                if field == 0 { n.1 ^= 1 } else { n.3 = 0 };
                assert_eq!(cook(&changed) == text, same, "node {node}, field {field}");
            }
        }
        // The text of a module that does not fit is refused, not cut.
        assert_eq!(emit_source_wgsl(&mut [0u8; 1_000], &assets[0]), Err(ProcGfxError::PoolCapExceeded));
        let mut far = assets[0].clone();
        far.nodes[4].1 = 16;
        assert_eq!(prune_mat_graph_to_scratch(&far, &mut [0u8; 1024]), Err(ProcGfxError::TextureLimitExceeded));
    }

    #[test]
    fn test_p5_negative_cycle_and_nonfinite_param() {
        let mut a = p5_build_128_assets()[0].clone();
        a.roughness = f32::NAN;
        assert_eq!(pack_material_param_block128(&a), Err(ProcGfxError::NonFiniteParam));

        let mut cyc = p5_build_128_assets()[0].clone();
        cyc.nodes[22] = (MatNodeKind::MathOp, 1, 23, 0, 0);
        cyc.nodes[23] = (MatNodeKind::MathOp, 1, 22, 0, 0);
        let mut scratch = [0u8; 4096];
        assert_eq!(
            prune_mat_graph_to_scratch(&cyc, &mut scratch),
            Err(ProcGfxError::GraphCycle)
        );
    }

    #[test]
    fn test_p5_negative_standard_pbr_stylized_bits_and_ml_tex_cap() {
        let mut pbr = p5_build_128_assets()[0].clone();
        pbr.model = MAT_MODEL_STANDARD_PBR;
        // Positive control: alpha_mode in bits 8..11 + non-zero RGB attenuation (ink_width_q4_4 == 0) MUST succeed
        pbr.header_word0 = (MAT_MODEL_STANDARD_PBR as u32) | (1u32 << 8);
        pbr.atten_ink_u32 = 0x0080_4020u32;
        let ok_blk = pack_material_param_block128(&pbr).unwrap();
        assert_eq!(ok_blk.specular_and_coat[0], 0.04);
        // Word 3 is [surface_mat_id:u16 | cooked_variant_tag:u8 | 0:u8]; the workflow is in word 0 only.
        let stylized = pack_material_param_block128(&p5_build_128_assets()[1]).unwrap();
        assert_eq!((stylized.control_words[0] & 0xFF, stylized.control_words[3]), (1, 0));

        // Negative 1: FEAT_ANIME_INK bit 10 in feature_bits (bits 16..31) on StandardPBR -> reject!
        pbr.header_word0 = (1u32 << 10) << 16;
        pbr.atten_ink_u32 = 0x00FF_FFFFu32;
        assert_eq!(
            pack_material_param_block128(&pbr),
            Err(ProcGfxError::StandardPbrStylizedBitViolation)
        );
        // Negative 2: non-zero ink_width_q4_4 in top byte (bits 24..31) of atten_ink_u32 on StandardPBR -> reject!
        pbr.header_word0 = MAT_MODEL_STANDARD_PBR as u32;
        pbr.atten_ink_u32 = 0x10FF_FFFFu32;
        assert_eq!(
            pack_material_param_block128(&pbr),
            Err(ProcGfxError::StandardPbrStylizedBitViolation)
        );

        // ML material with 4 live textures -> Err(MlTextureSlotOverflow)
        let mut ml4 = p5_build_128_assets()[0].clone();
        ml4.is_ml_profile = true;
        ml4.nodes[4] = (MatNodeKind::TexSample, 0, 0, 0, 0);
        ml4.nodes[5] = (MatNodeKind::TexSample, 1, 0, 0, 0);
        ml4.nodes[6] = (MatNodeKind::TexSample, 2, 0, 0, 0);
        ml4.nodes[7] = (MatNodeKind::TexSample, 3, 0, 0, 0);
        ml4.nodes[22] = (MatNodeKind::MathOp, 1, 4, 5, 0);
        ml4.nodes[23] = (MatNodeKind::MathOp, 1, 6, 7, 0);
        ml4.nodes[24] = (MatNodeKind::MathOp, 1, 22, 23, 0);
        ml4.nodes[46] = (MatNodeKind::MathOp, 1, 24, 5, 0);
        let mut scratch = [0u8; 4096];
        assert_eq!(
            prune_mat_graph_to_scratch(&ml4, &mut scratch),
            Err(ProcGfxError::MlTextureSlotOverflow)
        );
    }

    #[test]
    fn test_p5_if_const_false_hashes_live_branch_without_dead_collision() {
        // Construct two graphs with identical dead `a` and DIFFERENT live `b`: MUST produce different BLAKE3 digests!
        let base_a = p5_build_128_assets()[0].clone();
        let mut diff_b = base_a.clone();
        diff_b.nodes[44] = (MatNodeKind::MathOp, 19, diff_b.nodes[44].2, diff_b.nodes[44].3, 0);

        let mut s1 = [0u8; 2048];
        let mut s2 = [0u8; 2048];
        let (_, mask1, len1) = prune_mat_graph_to_scratch(&base_a, &mut s1).unwrap();
        let (_, mask2, len2) = prune_mat_graph_to_scratch(&diff_b, &mut s2).unwrap();
        let h1 = blake3_256(&s1[..len1]);
        let h2 = blake3_256(&s2[..len2]);
        assert_ne!(h1, h2, "IfConst(false, a, b1) vs IfConst(false, a, b2) collided on dead branch a!");
        assert_eq!(mask1, mask2);

        // Construct direct graph `b` WITHOUT `IfConst(false)` and WITHOUT dead subgraph `a`,
        // plus a second `IfConst(false, different_dead_a, b)`: ALL THREE MUST hash identically to `b`!
        let direct_b = MatGraphAsset {
            topology_id: 0,
            model: MAT_MODEL_STANDARD_PBR,
            is_ml_profile: true,
            base_color: [0.5; 4],
            roughness: 0.5,
            metallic: 0.0,
            header_word0: MAT_MODEL_STANDARD_PBR as u32,
            atten_ink_u32: 0x00FF_FFFF,
            nodes: vec![
                (MatNodeKind::ParamVec4, 0, 0, 0, 0),  // 0
                (MatNodeKind::TexSample, 1, 0, 0, 0),  // 1
                (MatNodeKind::MathOp, 7, 1, 0, 0),     // 2: live `b`
                (MatNodeKind::OutputRoot, MAT_MODEL_STANDARD_PBR, 2, 0, 0),
            ],
        };
        let with_if_const_dead1 = MatGraphAsset {
            nodes: vec![
                (MatNodeKind::TexSample, 4, 0, 0, 0),  // 0: dead a1 (slot 4)
                (MatNodeKind::ParamVec4, 0, 0, 0, 0),  // 1
                (MatNodeKind::TexSample, 1, 0, 0, 0),  // 2
                (MatNodeKind::MathOp, 7, 2, 1, 0),     // 3: live `b`
                (MatNodeKind::IfConst, 0, 0, 3, 0),    // 4: IfConst(false, a1=0, b=3)
                (MatNodeKind::OutputRoot, MAT_MODEL_STANDARD_PBR, 4, 0, 0),
            ],
            ..direct_b.clone()
        };
        let with_if_const_dead2 = MatGraphAsset {
            nodes: vec![
                (MatNodeKind::TexSample, 5, 0, 0, 0),  // 0: dead a2 (slot 5)
                (MatNodeKind::MathOp, 11, 0, 0, 0),    // 1: dead a2 op
                (MatNodeKind::ParamVec4, 0, 0, 0, 0),  // 2
                (MatNodeKind::TexSample, 1, 0, 0, 0),  // 3
                (MatNodeKind::MathOp, 7, 3, 2, 0),     // 4: live `b`
                (MatNodeKind::IfConst, 0, 1, 4, 0),    // 5: IfConst(false, a2=1, b=4)
                (MatNodeKind::OutputRoot, MAT_MODEL_STANDARD_PBR, 5, 0, 0),
            ],
            ..direct_b.clone()
        };

        let (_, _, l_direct) = prune_mat_graph_to_scratch(&direct_b, &mut s1).unwrap();
        let h_direct = blake3_256(&s1[..l_direct]);
        let (_, m_ic1, l_ic1) = prune_mat_graph_to_scratch(&with_if_const_dead1, &mut s2).unwrap();
        let h_ic1 = blake3_256(&s2[..l_ic1]);
        let (_, m_ic2, l_ic2) = prune_mat_graph_to_scratch(&with_if_const_dead2, &mut s2).unwrap();
        let h_ic2 = blake3_256(&s2[..l_ic2]);
        assert_eq!(h_ic1, h_direct, "IfConst(false, a1, b) must hash identically to live branch b");
        assert_eq!(h_ic2, h_direct, "IfConst(false, a2, b) must hash identically to live branch b");
        assert_eq!(m_ic1, 1u32 << 1);
        assert_eq!(m_ic2, 1u32 << 1);
    }

    // ---- P6 Tests ----

    #[test]
    fn test_p6_abi_sizes_and_closed_set_pso_census() {
        assert_eq!(size_of::<StagedDispatch32>(), 32);
        assert_eq!(align_of::<StagedDispatch32>(), 16);
        assert_eq!(size_of::<FallbackJobEntry16>(), 16);
        assert_eq!(align_of::<FallbackJobEntry16>(), 16);

        let ml = pso_census_for_tier(GfxTier::Ml, 0, 0);
        assert_eq!((ml.total_active, ml.largest_set, ml.compute_total), (30, 36, 1));
        assert!(ml.largest_set <= 45);
        let mh = pso_census_for_tier(GfxTier::Mh, 0, 0);
        assert_eq!((mh.total_active, mh.compute_total), (35, 1));
        assert!(mh.total_active <= 70);
        let dl = pso_census_for_tier(GfxTier::Dl, 2, 2);
        assert_eq!(dl.total_active, 45);
        assert!(dl.total_active <= 90);
        let dh = pso_census_for_tier(GfxTier::Dh, 4, 4);
        assert_eq!((dh.total_active, dh.largest_set), (53, 58));
        assert!(dh.largest_set <= 100);
    }

    #[test]
    fn test_p6_hostile_negative_controls_all_8() {
        let valid = p6_valid_specs();

        // 1. Register after boot_warmup_sealed == true -> WarmupSealed
        let mut c1 = CustomWgslCensusV2::new(GfxTier::Dh);
        c1.seal_warmup();
        assert_eq!(c1.register_cook_shader(&valid[0]), Err(ProcGfxError::WarmupSealed));

        // 2. WGSL containing `override` -> RuntimeOverrideForbidden
        let mut c2 = CustomWgslCensusV2::new(GfxTier::Dh);
        let mut sp2 = valid[0];
        sp2.wgsl = "override SCALE: f32 = 1.0; @fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(SCALE); }";
        assert_eq!(c2.register_cook_shader(&sp2), Err(ProcGfxError::RuntimeOverrideForbidden));

        // 3. Untrusted .sapphireugc mod -> UntrustedUgcCustomWgsl
        let mut c3 = CustomWgslCensusV2::new(GfxTier::Dh);
        let mut sp3 = valid[0];
        sp3.is_ugc_mod = true;
        assert_eq!(c3.register_cook_shader(&sp3), Err(ProcGfxError::UntrustedUgcCustomWgsl));

        // 4. var<workgroup> SRAM > 4,096 B (array<u32, 1025> = 4,100 B) -> WorkgroupSramExceeded
        let mut c4 = CustomWgslCensusV2::new(GfxTier::Dh);
        let mut sp4 = valid[4];
        sp4.wgsl = "var<workgroup> big: array<u32, 1025>; @compute @workgroup_size(64,1,1) fn cs_main() {}";
        assert_eq!(c4.register_cook_shader(&sp4), Err(ProcGfxError::WorkgroupSramExceeded));

        // 5. Binding 5 storage buffers (> 4) -> SsboLimitExceeded
        let mut c5 = CustomWgslCensusV2::new(GfxTier::Dh);
        let mut sp5 = valid[4];
        sp5.wgsl = r#"
            @group(0) @binding(0) var<storage, read> s0: array<u32>;
            @group(0) @binding(1) var<storage, read> s1: array<u32>;
            @group(0) @binding(2) var<storage, read> s2: array<u32>;
            @group(0) @binding(3) var<storage, read> s3: array<u32>;
            @group(0) @binding(4) var<storage, read_write> s4: array<u32>;
            @compute @workgroup_size(64,1,1) fn cs_main() {}
        "#;
        assert_eq!(c5.register_cook_shader(&sp5), Err(ProcGfxError::SsboLimitExceeded));

        // 6. Multi-exit fragment discard (98fa7be violation) -> MultiExitDiscardViolation
        let mut c6 = CustomWgslCensusV2::new(GfxTier::Dh);
        let mut sp6 = valid[0];
        sp6.wgsl = "@fragment fn fs_main(@location(0) u: f32) -> @location(0) vec4<f32> { if (u < 0.1) { discard; } if (u > 0.9) { discard; } return vec4<f32>(u); }";
        assert_eq!(c6.register_cook_shader(&sp6), Err(ProcGfxError::MultiExitDiscardViolation));

        // 7. compute_kernel missing mobile_fallback -> MissingMobileFallback
        let mut c7 = CustomWgslCensusV2::new(GfxTier::Dh);
        let mut sp7 = valid[4];
        sp7.mobile_fallback_kernel_id = 0;
        assert_eq!(c7.register_cook_shader(&sp7), Err(ProcGfxError::MissingMobileFallback));

        // 8. Slot cap overflow: 9th DH slot and 5th DL slot -> SlotCensusOverflow
        let mut c_dh = CustomWgslCensusV2::new(GfxTier::Dh);
        for sp in &valid {
            assert!(c_dh.register_cook_shader(sp).is_ok());
        }
        assert_eq!(c_dh.register_cook_shader(&valid[0]), Err(ProcGfxError::SlotCensusOverflow));

        let mut c_dl = CustomWgslCensusV2::new(GfxTier::Dl);
        assert!(c_dl.register_cook_shader(&valid[0]).is_ok());
        assert!(c_dl.register_cook_shader(&valid[1]).is_ok());
        assert!(c_dl.register_cook_shader(&valid[4]).is_ok());
        assert!(c_dl.register_cook_shader(&valid[5]).is_ok());
        assert_eq!(c_dl.register_cook_shader(&valid[2]), Err(ProcGfxError::SlotCensusOverflow));

        // MH and ML take all 8 as fallback entries and build no pipeline for them.
        for tier in [GfxTier::Mh, GfxTier::Ml] {
            let mut c = CustomWgslCensusV2::new(tier);
            for sp in &valid {
                assert!(c.register_cook_shader(sp).is_ok());
            }
            assert_eq!(c.custom_psos(), (0, 0));
            assert!(c.slots.iter().all(|s| s.slot_id == P6_NO_PSO));
            assert_eq!(c.register_cook_shader(&valid[0]), Err(ProcGfxError::SlotCensusOverflow));
        }
    }

    #[test]
    fn test_p6_every_hostile_case_is_refused() {
        let set = p6_hostile_controls();
        assert!(set.len() >= 50, "{}", set.len());
        for (case, got, want) in set {
            assert_eq!(got, Err(want), "{case}");
        }
        // Close to the hostile sources, and valid.
        let mut scratch = [0u8; 512];
        for (is_compute, src) in [
            (true, "@compute @workgroup_size(1) fn m() { for (var i = 0u; i < 4u; i++) { let x = (i) + 1u; } }"),
            (true, "struct S { a: array<u32, 16>, b: vec4<f32>, } var<workgroup> s: S; @compute @workgroup_size(8, 8) fn m() {}"),
            (true, "// caf\u{e9}\n@compute @workgroup_size(1) fn m() {}"),
            (false, "fn h(u: f32) -> f32 { if (u < 0.5) { return 0.0; } return u; } @fragment fn m() -> @location(0) vec4f { return vec4f(h(1.0)); }"),
        ] {
            assert!(verify_custom_wgsl_single_pass(src, is_compute, &mut scratch).is_ok(), "{src}");
        }
    }

    /// (name, module, answer) of each case of `wgsl_gate_cases.txt`; `column` 1 holds the answer of R12, 2 that of P6.
    fn wgsl_gate_cases(column: usize) -> Vec<(&'static str, &'static str, bool)> {
        let parts = include_str!("../wgsl_gate_cases.txt").split("\n== ").skip(1);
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
    fn test_p6_judges_the_shared_cases_as_listed() {
        let mut scratch = [0u8; 512];
        let cases = wgsl_gate_cases(2);
        assert!(cases.len() >= 102, "{}", cases.len());
        for (name, text, accepted) in cases {
            let got = verify_custom_wgsl_single_pass(text, !text.contains("@fragment"), &mut scratch);
            assert_eq!(got.is_ok(), accepted, "{name}: {got:?}");
        }
    }

    #[test]
    fn test_p6_bounds_the_bytes_that_the_memory_rule_reads() {
        let mut scratch = [0u8; 512];
        let variables: String = (0..200).map(|i| format!("var a{i}: S; ")).collect();
        let module = format!("struct S {{ a: f32 }}\n@compute @workgroup_size(1) fn main() {{ {variables}}}");
        let blanks = " ".repeat(1 << 20);
        assert!((blanks.len() * 200) as u64 > wgsl_rules::MAX_READ_BYTES);
        // A comment is one space to the lexer.
        for source in [module.clone(), format!("/*{blanks}*/{module}")] {
            assert!(verify_custom_wgsl_single_pass(&source, true, &mut scratch).is_ok());
        }
        assert_eq!(
            verify_custom_wgsl_single_pass(&(blanks + &module), true, &mut scratch),
            Err(ProcGfxError::VariableMemoryExceeded)
        );
    }

    #[test]
    fn test_p6_bounds_nesting_and_call_chains() {
        let mut scratch = [0u8; 512];
        let mut check = |source: String| verify_custom_wgsl_single_pass(&source, true, &mut scratch).map(|_| ());
        let source = |braces: usize, brackets: usize| {
            let value = "(".repeat(brackets) + "1.0" + &")".repeat(brackets);
            // The body of the function is the first of the braces. Those of a comment do not count.
            format!("@compute @workgroup_size(1) fn main() {{ /* {{{{(( */ {}let a = {value};{} }}", "{ ".repeat(braces - 1), " }".repeat(braces - 1))
        };
        assert_eq!(check(source(127, 127)), Ok(()));
        for (braces, brackets) in [(128, 1), (1, 128), (100_000, 1), (1, 100_000)] {
            assert_eq!(check(source(braces, brackets)), Err(ProcGfxError::NestingLimitExceeded));
        }
        let n = 100_000;
        let nested = "vec2(0.0, ".repeat(n) + "1.0" + &")".repeat(n);
        assert_eq!(check(format!("fn main() {{ let a = {nested}; }}")), Err(ProcGfxError::NestingLimitExceeded));

        // A chain of 4,096 calls is the longest, whichever function comes first. Calls in a loop of 0 rounds are no
        // work, but they are part of the chain.
        let chain = |calls: usize, idle: bool, order: &dyn Fn(usize) -> usize| -> String {
            (0..=calls).map(|i| match order(i) {
                last if last == calls => format!("fn g{last}() {{ }}\n"),
                i if idle => format!("fn g{i}() {{ for (var i = 0; i < 0; i++) {{ g{}(); }} }}\n", i + 1),
                i => format!("fn g{i}() {{ g{}(); }}\n", i + 1),
            }).collect()
        };
        for idle in [false, true] {
            for (calls, answer) in [(4_096, Ok(())), (4_097, Err(ProcGfxError::UnboundedLoopForbidden)), (20_000, Err(ProcGfxError::UnboundedLoopForbidden))] {
                let orders: [&dyn Fn(usize) -> usize; 3] = [&|i| i, &|i| calls - i, &|i| (i + calls / 2) % (calls + 1)];
                for order in orders {
                    assert_eq!(check(chain(calls, idle, order)), answer, "{calls} {idle}");
                }
            }
        }
        for call in ["g();", "for (var i = 0; i < 0; i++) { g(); }"] {
            assert_eq!(check(format!("fn f() {{ {call} }}\nfn g() {{ f(); }}")), Err(ProcGfxError::UnboundedLoopForbidden));
        }
    }

    #[test]
    fn test_p6_name_lookup_baseline_writes_the_same_commands() {
        let specs = p6_valid_specs();
        for tier in [GfxTier::Dh, GfxTier::Mh, GfxTier::Ml] {
            let mut base = P6BaselineState::new(tier, &specs).unwrap();
            let mut v2 = CustomWgslCensusV2::new(tier);
            let handles = specs.map(|sp| v2.register_cook_shader(&sp).unwrap());
            v2.seal_warmup();
            let picks: Vec<usize> = (0..P6_DISPATCHES).map(|i| (i * 5 + i / 9) & 7).collect();
            let keys: Vec<&str> = picks.iter().map(|&i| specs[i].key).collect();
            let draws: Vec<u64> = picks.iter().map(|&i| handles[i]).collect();
            assert_eq!(base.dispatch_batch(&keys, &mut Vec::new()).0, v2.dispatch_batch(&draws).0);
            assert_eq!(base.census.cmd_ring, v2.cmd_ring);
            assert_eq!(base.census.fallback_queue, v2.fallback_queue);
            assert_eq!(v2.cmd_len + v2.fallback_len, P6_DISPATCHES);
            assert_eq!(base.find("no such shader"), 0);
            // A dispatch that fails changes the digest.
            let good = v2.dispatch_batch(&draws).0;
            let mut bad = draws.clone();
            bad[7] ^= 1 << 32;
            assert_ne!(v2.dispatch_batch(&bad).0, good);
        }
    }

    /// A wire row for one dispatch of `handle`.
    fn p6_row(handle: u64, gx: u32, gy: u32, gz: u32) -> CustomDispatchCmd32 {
        CustomDispatchCmd32 {
            target_h64: handle,
            groups_x_or_mesh_slot: gx,
            groups_y: gy,
            groups_z: gz,
            pass_kind: u16::from((handle >> 56) as u8 == 152),
            ..CustomDispatchCmd32::default()
        }
    }

    #[test]
    fn test_p6_mobile_fallback_queue_and_fuel_cap() {
        let valid = p6_valid_specs();
        let mut census = CustomWgslCensusV2::new(GfxTier::Ml);
        let comp_h = census.register_cook_shader(&valid[4]).unwrap();
        census.seal_warmup();

        let mut fuel = 64u32;
        // gx=8 -> cost=32 <= 64 -> TierFallbackRequired + enqueues FallbackJobEntry16
        let out1 = census.dispatch_runtime(&p6_row(comp_h, 8, 1, 1), 128, &mut fuel).unwrap();
        assert_eq!(out1, DispatchOutcome::TierFallbackRequired(101));
        assert_eq!(fuel, 32);
        assert_eq!(census.fallback_len, 1);
        assert_eq!(census.fallback_queue[0].job_kernel_id, 101);
        assert_eq!(census.fallback_queue[0].fuel_cost, 32);

        // gx=16 -> cost=64 > remaining 32 -> FuelDeferred
        let out2 = census.dispatch_runtime(&p6_row(comp_h, 16, 1, 1), 256, &mut fuel).unwrap();
        assert_eq!(out2, DispatchOutcome::FuelDeferred);
        assert_eq!(census.fallback_len, 1);

        // All three axes count: 8 * 8 * 4 = 256 groups cost 1,024.
        let mut fuel = 1_024u32;
        let row = p6_row(comp_h, 8, 8, 4);
        assert_eq!(census.dispatch_runtime(&row, 0, &mut fuel), Ok(DispatchOutcome::TierFallbackRequired(101)));
        assert_eq!((fuel, census.fallback_queue[1].group_count, census.fallback_queue[1].fuel_cost), (0, 256, 1_024));
        let huge = p6_row(comp_h, 65_535, 65_535, 2);
        assert_eq!(census.dispatch_runtime(&huge, 0, &mut fuel), Err(ProcGfxError::InvalidRequest));
        assert_eq!(census.cmd_len, 0);
    }

    #[test]
    fn test_p6_wgsl_sram_vec4_workgroup_size_and_render_fallback_hardening() {
        let valid = p6_valid_specs();
        let mut scratch = [0u8; 512];

        // 1. array<vec4<f32>, 300> = 4,800 B > 4,096 B MUST reject (inner <f32> must NOT clobber vec4 stride!)
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "var<workgroup> buf: array<vec4<f32>, 300>; @compute @workgroup_size(64,1,1) fn cs() {}",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::WorkgroupSramExceeded)
        );
        // array<vec4<f32>, 1024> = 16,384 B MUST reject!
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "var<workgroup> buf: array<vec4<f32>, 1024>; @compute @workgroup_size(64,1,1) fn cs() {}",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::WorkgroupSramExceeded)
        );
        // Hex count & nested array<array<...>> MUST reject!
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "var<workgroup> buf: array<u32, 0x1000>; @compute @workgroup_size(64,1,1) fn cs() {}",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::WorkgroupSramExceeded)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "var<workgroup> buf: array<array<u32, 64>, 32>; @compute @workgroup_size(64,1,1) fn cs() {}",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::WorkgroupSramExceeded)
        );
        // Valid array<vec4<f32>, 256> = 4,096 B MUST pass!
        assert!(verify_custom_wgsl_single_pass(
            "var<workgroup> buf: array<vec4<f32>, 256>; @compute @workgroup_size(64,1,1) fn cs() {}",
            true,
            &mut scratch
        )
        .is_ok());

        // 2. @workgroup_size universal 128-thread WebGPU-Core floor & axis limits (128/128/64)!
        assert!(verify_custom_wgsl_single_pass(
            "@compute @workgroup_size(128, 1, 1) fn cs() {}",
            true,
            &mut scratch
        )
        .is_ok());
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "@compute @workgroup_size(256, 1, 1) fn cs() {}",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::WorkgroupSizeExceeded)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "@compute @workgroup_size(16, 16, 1) fn cs() {}",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::WorkgroupSizeExceeded)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "@compute @workgroup_size(1, 1, 128) fn cs() {}",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::WorkgroupSizeExceeded)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "@compute @workgroup_size(512, 1, 1) fn cs() {}",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::WorkgroupSizeExceeded)
        );
        // 3. Banned WebGPU-Core tokens, unbounded loops (`loop`, `while`, `for (;;)`, `> 256`), > 4 textures MUST reject!
        assert_eq!(
            verify_custom_wgsl_single_pass("var<push_constant> pc: u32;", false, &mut scratch),
            Err(ProcGfxError::BannedWebGpuToken)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass("enable subgroups; fn cs() {}", true, &mut scratch),
            Err(ProcGfxError::BannedWebGpuToken)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass("fn cs() { loop { break; } }", true, &mut scratch),
            Err(ProcGfxError::UnboundedLoopForbidden)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass("fn cs() { while (true) {} }", true, &mut scratch),
            Err(ProcGfxError::UnboundedLoopForbidden)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass("fn cs() { for (;;) {} }", true, &mut scratch),
            Err(ProcGfxError::UnboundedLoopForbidden)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "fn cs() { for (var i = 0u; i < 257u; i += 1u) {} }",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::UnboundedLoopForbidden)
        );
        assert!(verify_custom_wgsl_single_pass(
            "fn cs() { for (var i = 0u; i < 64u; i += 1u) {} }",
            true,
            &mut scratch
        )
        .is_ok());

        // 3a. RT-2 P0-1 WGSL bounded-loop sandbox attack vectors MUST ALL be rejected!
        let loop_attacks = [
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { i /* c */ = 0u; } }",
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { i // line\n = 0u; } }",
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { i &= 0u; } }",
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { i |= 1u; } }",
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { i ^= 1u; } }",
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { i %= 2u; } }",
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { i <<= 1u; } }",
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { i >>= 1u; } }",
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { let p = &i; } }",
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { ++i; } }",
            "fn cs() { for (var i: u32 = 0u; i < 10u; i += 1u) { --i; } }",
            "fn cs() { for (var i = 10u; i >= 0u; i--) {} }",
            "fn cs() { for (var i: u32 = 10; i >= 0; i -= 1) {} }",
            "fn cs() { for (var i = 10u; i >= 2u; i -= 4u) {} }",
            "fn cs() { for (var i = -5000000000000000000; i < 5000000000000000000; i += 1) {} }",
        ];
        // Nested loops, sequential loops and calls share one budget of 4,096.
        let nest = |a: u32, b: u32| {
            format!("fn cs() {{ for (var i = 0u; i < {a}u; i++) {{ for (var j = 0u; j < {b}u; j++) {{}} }} }}")
        };
        let calls = |k: u32| {
            format!("fn cs() {{ for (var i = 0u; i < {k}u; i++) {{ h(); }} }} fn h() {{ for (var j = 0u; j < 15u; j++) {{}} }}")
        };
        // 63 * 64 + 63 = 4,095 and 240 * (1 + 16) = 4,080 pass; 64 * 64 + 64 and 241 * 17 do not.
        for (src, ok) in [(nest(63, 64), true), (nest(64, 64), false), (calls(240), true), (calls(241), false)] {
            assert_eq!(verify_custom_wgsl_single_pass(&src, true, &mut scratch).is_ok(), ok, "{src}");
        }
        // A call tree without loops doubles at every level.
        let mut tree = String::from("fn f12() {} fn cs() { f0(); }");
        for d in 0..12 {
            tree += &format!(" fn f{d}() {{ f{0}(); f{0}(); }}", d + 1);
        }
        for src in [tree.as_str(), "fn a() { b(); } fn b() { a(); }"] {
            assert_eq!(
                verify_custom_wgsl_single_pass(src, true, &mut scratch),
                Err(ProcGfxError::UnboundedLoopForbidden)
            );
        }
        for atk in &loop_attacks {
            assert_eq!(
                verify_custom_wgsl_single_pass(atk, true, &mut scratch),
                Err(ProcGfxError::UnboundedLoopForbidden),
                "attack bypassed WGSL loop verifier: {atk}"
            );
        }
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "var t0: texture_2d<f32>; var t1: texture_2d<f32>; var t2: texture_2d<f32>; var t3: texture_2d<f32>; var t4: texture_2d<f32>;",
                false,
                &mut scratch
            ),
            Err(ProcGfxError::TextureLimitExceeded)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "var t0: texture_depth_2d; var t1: texture_storage_2d<rgba8unorm, write>; var t2: texture_multisampled_2d<f32>; var t3: texture_cube_array<f32>; var t4: texture_2d<f32>;",
                false,
                &mut scratch
            ),
            Err(ProcGfxError::TextureLimitExceeded)
        );

        // A texture parameter is no binding.
        assert!(verify_custom_wgsl_single_pass(
            "var t0: texture_2d<f32>; fn a(t: texture_2d<f32>) {} fn b(t: texture_2d<f32>) {} fn c(t: texture_2d<f32>) {} fn d(t: texture_2d<f32>) {}",
            false,
            &mut scratch
        )
        .is_ok());
        // A vec3 leaves room for a scalar in its last 4 B.
        assert!(matches!(
            verify_custom_wgsl_single_pass("struct P { p: vec3f, w: f32 } var<workgroup> m: array<P, 256>;", true, &mut scratch),
            Ok((0, 4_096, _))
        ));
        // A mat4x2 aligns to 8 B, so this struct has 40 B.
        assert!(matches!(
            verify_custom_wgsl_single_pass("struct P { m: mat4x2f, v: vec2f } var<workgroup> m: array<P, 102>;", true, &mut scratch),
            Ok((0, 4_080, _))
        ));
        // A struct with the name of a built-in type would be counted with the size of that type.
        for name in ["u32", "vec2f", "mat2x2f", "atomic"] {
            let source = format!("struct {name} {{ a: array<i32, 2000> }} var<workgroup> m: {name};");
            assert_eq!(verify_custom_wgsl_single_pass(&source, true, &mut scratch), Err(ProcGfxError::BannedWebGpuToken));
        }

        // 3b. Non-array var<workgroup> & struct SRAM accounting bypasses MUST reject (> 4,096 B)!
        let mut sixty_five_mats = String::new();
        for idx in 0..65usize {
            sixty_five_mats.push_str(&format!("var<workgroup> m{idx}: mat4x4<f32>;\n"));
        }
        sixty_five_mats.push_str("@compute @workgroup_size(64,1,1) fn cs() {}");
        assert_eq!(
            verify_custom_wgsl_single_pass(&sixty_five_mats, true, &mut scratch),
            Err(ProcGfxError::WorkgroupSramExceeded)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "struct BigStruct { a: vec4<f32>, b: mat4x4<f32> }; var<workgroup> arr: array<BigStruct, 256>; @compute @workgroup_size(64,1,1) fn cs() {}",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::WorkgroupSramExceeded)
        );
        assert_eq!(
            verify_custom_wgsl_single_pass(
                "var<workgroup> unk: UndeclaredBigStruct; @compute @workgroup_size(64,1,1) fn cs() {}",
                true,
                &mut scratch
            ),
            Err(ProcGfxError::WorkgroupSramExceeded)
        );

        // Each workgroup variable counts with its size rounded up to 16 B, so 256 small ones fill the budget.
        for ty in ["u32", "array<u32, 1>"] {
            let vars = |count: u32| (0..count).map(|i| format!("var<workgroup> w{i}: {ty};\n")).collect::<String>();
            assert!(matches!(verify_custom_wgsl_single_pass(&vars(256), true, &mut scratch), Ok((0, 4_096, _))));
            for count in [257, 1_024] {
                assert_eq!(
                    verify_custom_wgsl_single_pass(&vars(count), true, &mut scratch),
                    Err(ProcGfxError::WorkgroupSramExceeded)
                );
            }
        }

        // 3c. LUTAG 4 Handle64 bit shift MUST place HandleKind at bits 56..63 (<< 56, NOT << 48)!
        let mut census_h = CustomWgslCensusV2::new(GfxTier::Dh);
        let rh = census_h.register_cook_shader(&valid[0]).unwrap();
        let ch = census_h.register_cook_shader(&valid[4]).unwrap();
        assert_eq!((rh >> 56) as u8, 152, "CustomPassHandle kind 152 must occupy bits 56..63");
        assert_eq!(((rh >> 32) & 0x00FF_FFFF) as u32, 0x5A99);
        assert_eq!((rh & 0xFFFF_FFFF) as u32, 0);
        assert_eq!((ch >> 56) as u8, 153, "ComputeKernelHandle kind 153 must occupy bits 56..63");
        assert_eq!(((ch >> 32) & 0x00FF_FFFF) as u32, 0x5A99);
        assert_eq!((ch & 0xFFFF_FFFF) as u32, 1);
        let mesh_h = pack_lutag4_handle64(1, 0, 150);
        let tex_h = pack_lutag4_handle64(1, 0, 151);
        assert_eq!((mesh_h >> 56) as u8, 150);
        assert_eq!((tex_h >> 56) as u8, 151);

        // 4. custom_shader missing fallback_uber_id -> Err(MissingMobileFallback)
        let mut census = CustomWgslCensusV2::new(GfxTier::Ml);
        let mut no_fb = valid[0];
        no_fb.fallback_uber_id = 0;
        assert_eq!(
            census.register_cook_shader(&no_fb),
            Err(ProcGfxError::MissingMobileFallback)
        );

        // 5. ML runtime custom_shader routes StagedDispatch32.slot_id AND outcome to fallback_uber_id!
        let mut custom_render = valid[1]; // fallback_uber_id = 2
        custom_render.fallback_uber_id = 42;
        let render_h = census.register_cook_shader(&custom_render).unwrap();
        census.seal_warmup();
        let mut fuel = 1000u32;
        let out = census
            .dispatch_runtime(&p6_row(render_h, 1, 1, 1), 0, &mut fuel)
            .unwrap();
        assert_eq!(out, DispatchOutcome::SubmittedGpu(42));
        assert_eq!(census.cmd_ring[0].slot_id, 42);
        assert_eq!(census.cmd_ring[0].flags, 1);
    }

    #[test]
    fn test_p2_dense_edits_drain_over_several_calls() {
        let init = p2_make_initial_chain();
        let mut checker = [0u64; 4];
        for t in (0..256usize).filter(|t| (t ^ (t >> 4)) & 1 == 0) {
            checker[t >> 6] |= 1 << (t & 63);
        }
        for mask in [checker, [u64::MAX; 4]] {
            let (mut cpu, mut gpu) = (init.clone(), init.clone());
            p2_apply_dirty_edit_mip0(&mut cpu[0..P2_W * P2_H * 4], &mask, 77);
            let mut v2 = P2V2State::new();
            let (mut dirty, mut calls) = (mask, 0);
            loop {
                let _ = v2.update_dirty_and_stage(&mut cpu, &dirty, 7);
                apply_tex_upload_cmds(&mut gpu, &v2.staging, &v2.cmds[..v2.cmd_count]);
                dirty = [0; 4];
                calls += 1;
                assert!(calls <= 8, "the pending set must drain");
                if !v2.has_pending() {
                    break;
                }
            }
            assert!(calls > 1 && gpu == cpu);
        }
    }
}
