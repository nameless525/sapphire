//! WorldRenderCore v2 — Submodule 4: G14–G18 (D38 Creatures, Mounts, Swarms, Slimes & D39 Open-World GI/RF1/HI3/HI5/HI7/HI9).
//!
//! Compiled under `#![forbid(unsafe_code)]`, `std`-only, zero external crates,
//! zero FMA, zero host `libm`, zero fused multiply-add intrinsics, zero fixed-step heap allocations
//! inside timed `v2` kernels.

use crate::{
    canon_zero_f32, canon_zero_f64, det_atan2_f32, det_cbrt_f32, det_ceil_i32, det_exp_f32,
    det_floor_i32, det_floor_i64, det_round_rne_i32, det_sin_cos_f32, det_sqrt_f32, det_sqrt_f64,
    f16_bits_to_f32, f32_to_f16_bits, fnv_mix_f32, fnv_mix_u32, fnv_mix_u64, pack_rgb9e5,
    paired_bench, pct_reduction, pct_reduction_u64, unpack_rgb9e5,
    KernelResult, SplitMix64, FNV_OFFSET, MASTER_SEED,
};
use std::mem::{align_of, offset_of, size_of};

// ============================================================================
// 1. Pure-Rust Zero-Libm, Zero-FMA Deterministic Math & Geometry Primitives
// ============================================================================

#[inline]
fn det_abs_f32(x: f32) -> f32 {
    f32::from_bits(x.to_bits() & 0x7FFF_FFFF)
}

#[inline]
fn det_abs_f64(x: f64) -> f64 {
    f64::from_bits(x.to_bits() & 0x7FFF_FFFF_FFFF_FFFF)
}

#[inline]
fn det_ceil_i64(x: f64) -> i64 {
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
    if (t as f64) < x {
        t.saturating_add(1)
    } else {
        t
    }
}

#[inline]
fn det_round_rne_i64(x: f64) -> i64 {
    if x.is_nan() {
        return 0;
    }
    if x <= (i64::MIN as f64) {
        return i64::MIN;
    }
    if x >= (i64::MAX as f64) {
        return i64::MAX;
    }
    let f = det_floor_i64(x);
    let frac = x - (f as f64);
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

/// Pure-Rust zero-libm f64 exponential via Cody-Waite range reduction.
#[inline]
fn det_exp_f64(x: f64) -> f64 {
    if x <= -708.0 {
        return 0.0;
    }
    if x >= 709.0 {
        return f64::INFINITY;
    }
    const INV_LN2: f64 = 1.442_695_040_888_963_4;
    const LN2_HI: f64 = 0.693_147_180_559_945_3;
    const LN2_LO: f64 = 2.319_046_813_846_299_6e-17;
    let kf = x * INV_LN2;
    let k = if kf >= 0.0 {
        (kf + 0.5) as i64
    } else {
        (kf - 0.5) as i64
    };
    let r = (x - (k as f64) * LN2_HI) - (k as f64) * LN2_LO;
    let p = 1.0
        + r * (1.0
            + r * (0.5
                + r * (0.166_666_666_666_666_66
                    + r * (0.041_666_666_666_666_664
                        + r * (0.008_333_333_333_333_333
                            + r * (0.001_388_888_888_888_889
                                + r * (0.000_198_412_698_412_698_4
                                    + r * (2.480_158_730_158_73e-5
                                        + r * (2.755_731_922_398_589e-6
                                            + r * 2.755_731_922_398_589e-7)))))))));
    let scale = f64::from_bits(((k + 1023) as u64) << 52);
    p * scale
}

#[inline]
fn det_cosh_f64(x: f64) -> f64 {
    0.5 * (det_exp_f64(x) + det_exp_f64(-x))
}

#[inline]
fn det_sinh_f64(x: f64) -> f64 {
    0.5 * (det_exp_f64(x) - det_exp_f64(-x))
}

/// Pure-Rust zero-libm f64 sin/cos via Cody-Waite range reduction.
#[inline]
fn det_sin_cos_f64(x: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    const INV_FRAC_PI_2: f64 = 0.636_619_772_367_581_4;
    const PI_2_HI: f64 = 1.570_796_326_794_896_6;
    const PI_2_LO: f64 = 6.123_233_995_736_766e-17;
    let q_f = x * INV_FRAC_PI_2;
    let q = if q_f >= 0.0 {
        (q_f + 0.5) as i64
    } else {
        (q_f - 0.5) as i64
    };
    let qf = q as f64;
    let r = (x - qf * PI_2_HI) - qf * PI_2_LO;
    let r2 = r * r;
    let s = r * (1.0
        + r2 * (-0.166_666_666_666_666_66
            + r2 * (0.008_333_333_333_333_333
                + r2 * (-0.000_198_412_698_412_698_4
                    + r2 * (2.755_731_922_398_589e-6
                        + r2 * (-2.505_210_838_544_172e-8 + r2 * 1.605_904_383_682_161_3e-10))))));
    let c = 1.0
        + r2 * (-0.5
            + r2 * (0.041_666_666_666_666_664
                + r2 * (-0.001_388_888_888_888_889
                    + r2 * (2.480_158_730_158_73e-5
                        + r2 * (-2.755_731_922_398_589e-7 + r2 * 2.087_675_698_786_81e-9)))));
    let (sv, cv) = match q.rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    };
    (canon_zero_f64(sv), canon_zero_f64(cv))
}

#[inline]
fn det_sqrt_f32x4(v: [f32; 4]) -> [f32; 4] {
    [
        det_sqrt_f32(v[0]),
        det_sqrt_f32(v[1]),
        det_sqrt_f32(v[2]),
        det_sqrt_f32(v[3]),
    ]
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
fn v3_len(a: [f32; 3]) -> f32 {
    det_sqrt_f32(v3_dot(a, a))
}

#[inline]
fn v3_norm(a: [f32; 3]) -> [f32; 3] {
    let l2 = v3_dot(a, a);
    if l2 > 1e-20 {
        let inv = 1.0 / det_sqrt_f32(l2);
        [a[0] * inv, a[1] * inv, a[2] * inv]
    } else {
        [1.0, 0.0, 0.0]
    }
}

#[inline]
fn v3_dot_f64(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn v3_cross_f64(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn v3_sub_f64(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn v3_scale_f64(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
fn v3_norm_f64(a: [f64; 3]) -> [f64; 3] {
    let l2 = v3_dot_f64(a, a);
    if l2 > 1e-28 {
        let inv = 1.0 / det_sqrt_f64(l2);
        [a[0] * inv, a[1] * inv, a[2] * inv]
    } else {
        [1.0, 0.0, 0.0]
    }
}

#[derive(Clone, Copy, Debug)]
struct Quat {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}

impl Quat {
    const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    #[inline]
    fn normalize(self) -> Self {
        let n2 = self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w;
        if n2 > 1e-20 {
            let inv = 1.0 / det_sqrt_f32(n2);
            Self {
                x: self.x * inv,
                y: self.y * inv,
                z: self.z * inv,
                w: self.w * inv,
            }
        } else {
            Self::IDENTITY
        }
    }

    #[inline]
    fn rotate(self, v: [f32; 3]) -> [f32; 3] {
        let q = [self.x, self.y, self.z];
        let t = v3_scale(v3_cross(q, v), 2.0);
        v3_add(v3_add(v, v3_scale(t, self.w)), v3_cross(q, t))
    }

    /// Zero-trig algebraic half-angle quaternion from unit `from` to unit `to`.
    #[inline]
    fn from_to_unit(from: [f32; 3], to: [f32; 3]) -> Self {
        let d = v3_dot(from, to);
        if d < -0.999_999 {
            let ortho = if det_abs_f32(from[0]) < 0.9 {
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
}

#[derive(Clone, Copy)]
struct Digest(u64);

impl Digest {
    #[inline]
    fn new() -> Self {
        Self(FNV_OFFSET)
    }

    #[inline]
    fn push_u32(&mut self, v: u32) {
        self.0 = fnv_mix_u32(self.0, v);
    }

    #[inline]
    fn push_u64(&mut self, v: u64) {
        self.0 = fnv_mix_u64(self.0, v);
    }

    #[inline]
    fn push_f32(&mut self, v: f32) {
        self.0 = fnv_mix_f32(self.0, v);
    }

    #[inline]
    fn push_f64(&mut self, v: f64) {
        self.push_u64(canon_zero_f64(v).to_bits());
    }

    #[inline]
    fn finish(self) -> u64 {
        self.0
    }
}

// ============================================================================
// 2. Canonical #[repr(C)] Binary ABIs & Compile-Time Layout Proofs (>= 22)
// ============================================================================

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct CreatureLimbState16 {
    pub foot_xyz_rel: [f32; 3],
    pub limb_idx: u8,
    pub loaded: u8,
    pub load_q8: u8,
    pub flags: u8,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct CreatureSpringTile4 {
    pub pos_local_q12: [[i16; 3]; 4],
    pub omega_f16: [[u16; 3]; 4],
    pub bone_and_desc_idx: [u32; 4],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct SlimeState256V2 {
    pub pos_local: [[f32; 3]; 12],
    pub vel_f16: [[u16; 3]; 12],
    pub actor_gen: u64,
    pub sim_epoch_hash: u64,
    pub root_origin_xyz: [f32; 3],
    pub v_rest: f32,
    pub flags: u32,
    pub pad_u32: u32,
}

impl Default for SlimeState256V2 {
    fn default() -> Self {
        Self {
            pos_local: [[0.0; 3]; 12],
            vel_f16: [[0; 3]; 12],
            actor_gen: 1,
            sim_epoch_hash: 1,
            root_origin_xyz: [0.0; 3],
            v_rest: 1.0,
            flags: 0,
            pad_u32: 0,
        }
    }
}

#[repr(C, align(2))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ak17ResidueRow6 {
    pub phase: u16,
    pub unload_mask: u16,
    pub load_mask: u16,
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwarmClusterProxy24 {
    pub chunk_xz: [i16; 2],
    pub local_xyz_q4: [i16; 3],
    pub alive_mask: u16,
    pub realm_id: u16,
    pub habitat_id: u16,
    pub species_and_flags: u16,
    pub y_band_and_meta: u16,
    pub goal_poly_and_vel: u32,
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bs1HarvestEscrow12 {
    pub escrowed_mass: u32,
    pub committed_harvest: u32,
    pub habitat_id: u16,
    pub species_id: u16,
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug)]
pub struct FlightAttitudeState24 {
    /// Body to world, `[x, y, z, w]`. The body looks along +x, its up is +y and its right wing is +z.
    pub quat: [f32; 4],
    /// Turn rate about the body axes: roll right, yaw left, nose up.
    pub omega_q8: [i16; 3],
    pub stall_flags: u16,
}

impl Default for FlightAttitudeState24 {
    fn default() -> Self {
        Self { quat: [0.0, 0.0, 0.0, 1.0], omega_q8: [0; 3], stall_flags: 0 }
    }
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
/// `flags` bit 0: the clip does not loop. `vert_mode`: 1 DeltaVat16, 2 the 24-column fallback (not in this
/// kernel), 3 a versioned bank with exact static positions. `aabb_scale_pad`: half extents of the box centred on the model origin, 3 x 10 bits and a 2-bit
/// exponent, `h = s * 2^e / 1024` m. This kernel compares positions in the unit box and leaves it at 0.
pub struct SwarmClipDesc8 {
    pub start_col: u8,
    pub frame_count: u8,
    pub flags: u8,
    pub vert_mode: u8,
    pub aabb_scale_pad: u32,
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default)]
pub struct SwarmInstancePrefix24 {
    pub rel_pos: [f32; 3],
    pub quat_s3: u32,
    pub scale_u16: u16,
    pub clip: u8,
    pub flags: u8,
    pub phase: u16,
    pub tint: u16,
}

/// GPU record of temporal desktop profiles. The script wire record `SwarmInstanceData32` has another
/// layout and is converted, never copied into this one.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default)]
pub struct SwarmInstanceGpu32 {
    pub base: SwarmInstancePrefix24,
    pub delta_pos_10_10_10_2: u32,
    pub prev_packed: u32,
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WingSliceWord4(pub u32);

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct Gi1ViewUbo256 {
    pub c0_origin_xyz_valid: [i32; 4],
    pub c1_origin_xyz_valid: [i32; 4],
    pub c0_box_min: [i32; 4],
    pub c0_box_max: [i32; 4],
    pub c1_box_min: [i32; 4],
    pub c1_box_max: [i32; 4],
    pub spacing_and_gen: [u32; 4],
    pub reserved: [[u32; 4]; 9],
}

impl Default for Gi1ViewUbo256 {
    fn default() -> Self {
        Self {
            c0_origin_xyz_valid: [0; 4],
            c1_origin_xyz_valid: [0; 4],
            c0_box_min: [0; 4],
            c0_box_max: [0; 4],
            c1_box_min: [0; 4],
            c1_box_max: [0; 4],
            spacing_and_gen: [0; 4],
            reserved: [[0; 4]; 9],
        }
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct ObbProbeRecord96 {
    pub inv_row0: [f32; 4],
    pub inv_row1: [f32; 4],
    pub inv_row2: [f32; 4],
    pub half_extents_fade: [f32; 4],
    pub capture_origin_layer: [f32; 4],
    pub center_and_flags: [f32; 4],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct ObbProbeUbo2048 {
    pub header: [u32; 8],
    pub records: [ObbProbeRecord96; 12],
    pub tail_pad: [u32; 216],
}

impl Default for ObbProbeUbo2048 {
    fn default() -> Self {
        Self {
            header: [0; 8],
            records: [ObbProbeRecord96::default(); 12],
            tail_pad: [0; 216],
        }
    }
}

#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Aq1Action8 {
    pub generation: u32,
    pub phase_step: u16,
    pub subphase: u8,
    pub flags: u8,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct NearPlaneHermite64 {
    pub h_coeffs: [f32; 4],
    pub meta_params: [f32; 4],
    pub wave_state: [f32; 4],
    pub flags_and_pad: [u32; 4],
}

/// Zero-implicit-pad cell-relative `SpellImpulse64V2` (`64 B`, explicit `pad_u32` at `60..64`).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct SpellImpulse64V2 {
    pub origin_rel_xyz: [f32; 3],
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
    pub reserved_u16: u16,
    pub cell_y_and_meta: u32,
    pub pad_u32: u32,
}

/// WGSL std140-legal `array<vec4<u32>, 64>` ML decal bitmask (`1,024 B`, 2 tiles per `vec4`).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct MlDecalUboVec4 {
    pub tiles: [[u32; 4]; 64],
}

impl Default for MlDecalUboVec4 {
    fn default() -> Self {
        Self {
            tiles: [[0; 4]; 64],
        }
    }
}

/// WGSL std140-legal `array<vec4<u32>, 8>` ML 8-light bitmask (`128 B`, 16 tiles per `vec4`).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct MlLightUboVec4 {
    pub masks: [[u32; 4]; 8],
}

/// A body part way through a portal. The transit fraction is computed again from the endpoints, their
/// fine residuals and the pinned plane, and is not stored.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PortalCont96 {
    pub rel_p0_q12: [i32; 3],
    pub rel_p1_q12: [i32; 3],
    pub vel_q12: [i32; 3],
    pub safe_pt_q12: [i32; 3],
    /// Normal times 4,096 and offset in 1/4,096 m.
    pub pinned_plane_q12: [i32; 4],
    pub src_realm_plane_gen: u64,
    /// Residual of the endpoint in 1/1,875 of a Q12 step.
    pub rem_end_fine: [i16; 3],
    pub body_slot: u16,
    pub proj_gen: u32,
    pub portal_pair_id: u32,
    pub deadline_tick: u32,
    pub body_and_d42_flags: u32,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MountSeatRow16 {
    pub rider: u64,
    pub seat: u16,
    pub flags: u16,
    pub link_gen_lo: u32,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct SwarmClusterRow32 {
    pub origin_xyz: [f32; 3],
    pub radius_m: f32,
    pub swarm: u64,
    pub alive_count: u16,
    pub species_id: u16,
    pub habitat_id: u16,
    pub flags: u16,
}

const ABI_PROOF_COUNT: usize = 22;

const _: () = {
    assert!(size_of::<CreatureLimbState16>() == 16);
    assert!(align_of::<CreatureLimbState16>() == 16);

    assert!(size_of::<CreatureSpringTile4>() == 64);
    assert!(align_of::<CreatureSpringTile4>() == 16);

    assert!(size_of::<SlimeState256V2>() == 256);
    assert!(align_of::<SlimeState256V2>() == 16);
    assert!(offset_of!(SlimeState256V2, vel_f16) == 144);
    assert!(offset_of!(SlimeState256V2, actor_gen) == 216);

    assert!(size_of::<Ak17ResidueRow6>() == 6);
    assert!(size_of::<SwarmClusterProxy24>() == 24);
    assert!(align_of::<SwarmClusterProxy24>() == 8);
    assert!(offset_of!(SwarmClusterProxy24, goal_poly_and_vel) == 20);

    assert!(size_of::<Bs1HarvestEscrow12>() == 12);
    assert!(size_of::<FlightAttitudeState24>() == 24);
    assert!(offset_of!(FlightAttitudeState24, omega_q8) == 16);

    assert!(size_of::<SwarmClipDesc8>() == 8);
    assert!(size_of::<SwarmInstancePrefix24>() == 24);
    assert!(size_of::<SwarmInstanceGpu32>() == 32);
    assert!(offset_of!(SwarmInstanceGpu32, delta_pos_10_10_10_2) == 24);
    assert!(offset_of!(SwarmInstanceGpu32, prev_packed) == 28);

    assert!(size_of::<WingSliceWord4>() == 4);
    assert!(size_of::<Gi1ViewUbo256>() == 256);
    assert!(size_of::<ObbProbeRecord96>() == 96);
    assert!(size_of::<ObbProbeUbo2048>() == 2048);
    assert!(align_of::<ObbProbeUbo2048>() == 16);

    assert!(size_of::<Aq1Action8>() == 8);
    assert!(size_of::<NearPlaneHermite64>() == 64);
    assert!(align_of::<NearPlaneHermite64>() == 16);

    assert!(size_of::<SpellImpulse64V2>() == 64);
    assert!(align_of::<SpellImpulse64V2>() == 16);
    assert!(offset_of!(SpellImpulse64V2, pad_u32) == 60);
    // Exact sum of explicit field sizes == 64 (zero implicit compiler padding).
    let spell_field_sum = size_of::<[f32; 3]>()
        + size_of::<f32>()
        + size_of::<[f32; 3]>()
        + size_of::<f32>()
        + size_of::<f32>()
        + size_of::<u8>()
        + size_of::<u8>()
        + size_of::<u16>()
        + size_of::<u16>()
        + size_of::<u16>()
        + size_of::<u32>()
        + size_of::<[i16; 2]>()
        + size_of::<u16>()
        + size_of::<u16>()
        + size_of::<u32>()
        + size_of::<u32>();
    assert!(spell_field_sum == 64);

    assert!(size_of::<MlDecalUboVec4>() == 1024);
    assert!(align_of::<MlDecalUboVec4>() == 16);
    assert!(size_of::<MlLightUboVec4>() == 128);
    assert!(align_of::<MlLightUboVec4>() == 16);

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
    assert!(size_of::<MountSeatRow16>() == 16);
    assert!(size_of::<SwarmClusterRow32>() == 32);
};

pub fn abi_proof_count() -> usize {
    ABI_PROOF_COUNT
}

// ============================================================================
// 3. G14 · CR1/CR4 Creature IK, Wang RMF, AK17 Gaits & 12-Node Slime
// ============================================================================

#[derive(Clone, Copy, Debug)]
struct LimbIkSpec {
    l0: f32,
    l1: f32,
    l2: f32,
    kind: u8, // 0 = CoxaPlanar3, 1 = DigitigradeZ3, 2 = CfoldWingArm3
    u_coxa: [f32; 3],
    bind_dir: [f32; 3],
    last_valid_dir: [f32; 3],
}

#[derive(Clone, Copy, Debug)]
struct LimbIkOut {
    p1: [f32; 3],
    p2: [f32; 3],
    end: [f32; 3],
    q0: Quat,
    sqrt_ops: u64,
    trig_ops: u64,
}

#[inline]
fn solve_coxa_planar3_scalar(spec: &LimbIkSpec, target: [f32; 3]) -> LimbIkOut {
    let dot_tu = v3_dot(target, spec.u_coxa);
    let t_proj = v3_sub(target, v3_scale(spec.u_coxa, dot_tu));
    let t_proj_sq = v3_dot(t_proj, t_proj);
    let mut sqrts = 0u64;
    let dir_h = if t_proj_sq < 1e-10 {
        if v3_dot(spec.last_valid_dir, spec.last_valid_dir) > 0.5 {
            spec.last_valid_dir
        } else {
            spec.bind_dir
        }
    } else {
        sqrts += 1;
        v3_scale(t_proj, 1.0 / det_sqrt_f32(t_proj_sq))
    };
    let p1 = v3_scale(dir_h, spec.l0);
    let rel = v3_sub(target, p1);
    let x = v3_dot(rel, dir_h);
    let y = v3_dot(rel, spec.u_coxa);
    let d2 = x * x + y * y;
    let d_raw = det_sqrt_f32(d2.max(1e-12));
    sqrts += 1;
    let d_min = det_abs_f32(spec.l1 - spec.l2) + 1e-4;
    let d_max = spec.l1 + spec.l2 - 1e-4;
    let d = if d_raw > 0.98 * d_max {
        let span = 0.02 * d_max;
        let t_s = (d_raw - 0.98 * d_max) / span;
        (0.98 * d_max + (t_s / (1.0 + t_s)) * span).clamp(d_min, d_max)
    } else {
        d_raw.clamp(d_min, d_max)
    };
    let cos_a = ((spec.l1 * spec.l1 + d * d - spec.l2 * spec.l2) / (2.0 * spec.l1 * d)).clamp(-1.0, 1.0);
    let sin_a = det_sqrt_f32((1.0 - cos_a * cos_a).max(0.0));
    sqrts += 1;
    let inv_dr = 1.0 / d_raw.max(1e-6);
    let ux = x * inv_dr;
    let uy = y * inv_dr;
    let fx = ux * cos_a - uy * sin_a;
    let fy = ux * sin_a + uy * cos_a;
    let p2 = v3_add(p1, v3_add(v3_scale(dir_h, spec.l1 * fx), v3_scale(spec.u_coxa, spec.l1 * fy)));
    let target_clamped = v3_add(p1, v3_add(v3_scale(dir_h, ux * d), v3_scale(spec.u_coxa, uy * d)));
    let tib = v3_sub(target_clamped, p2);
    let tib_len = det_sqrt_f32(v3_dot(tib, tib).max(1e-12));
    sqrts += 1;
    let end = v3_add(p2, v3_scale(tib, spec.l2 / tib_len));
    let q0 = Quat::from_to_unit(spec.bind_dir, dir_h);
    sqrts += 1;
    LimbIkOut {
        p1,
        p2,
        end,
        q0,
        sqrt_ops: sqrts,
        trig_ops: 0,
    }
}

#[inline]
fn solve_digitigrade_or_cfold_scalar(spec: &LimbIkSpec, target: [f32; 3]) -> LimbIkOut {
    let dir_w = v3_norm(target);
    let d_raw = v3_len(target);
    let d_min = (det_abs_f32(spec.l0 - spec.l1) + 0.05 * spec.l2).max(1e-4);
    let d_max = spec.l0 + spec.l1 + spec.l2 - 1e-4;
    let d = d_raw.clamp(d_min, d_max);
    let target_c = v3_scale(dir_w, d);
    let up = spec.u_coxa;
    let ortho_raw = v3_sub(up, v3_scale(dir_w, v3_dot(up, dir_w)));
    let ortho = if v3_dot(ortho_raw, ortho_raw) > 1e-10 {
        v3_norm(ortho_raw)
    } else {
        spec.bind_dir
    };
    let fold_bias = if spec.kind == 1 { 0.35 } else { 0.25 };
    let ankle_dir = v3_norm(v3_add(v3_scale(dir_w, 0.85), v3_scale(ortho, -fold_bias)));
    let p2 = v3_sub(target_c, v3_scale(ankle_dir, spec.l2));
    let r2 = v3_dot(p2, p2);
    let d12 = det_sqrt_f32(r2.max(1e-12)).clamp(det_abs_f32(spec.l0 - spec.l1) + 1e-4, spec.l0 + spec.l1 - 1e-4);
    let dir12 = v3_norm(p2);
    let cos_b = ((spec.l0 * spec.l0 + d12 * d12 - spec.l1 * spec.l1) / (2.0 * spec.l0 * d12)).clamp(-1.0, 1.0);
    let sin_b = det_sqrt_f32((1.0 - cos_b * cos_b).max(0.0));
    let bend_pole = v3_norm(v3_sub(ortho, v3_scale(dir12, v3_dot(ortho, dir12))));
    let p1 = v3_add(v3_scale(dir12, spec.l0 * cos_b), v3_scale(bend_pole, spec.l0 * sin_b));
    let tib = v3_norm(v3_sub(p2, p1));
    let p2_exact = v3_add(p1, v3_scale(tib, spec.l1));
    let end = v3_add(p2_exact, v3_scale(v3_norm(v3_sub(target_c, p2_exact)), spec.l2));
    let q0 = Quat::from_to_unit(spec.bind_dir, v3_norm(p1));
    LimbIkOut {
        p1,
        p2: p2_exact,
        end,
        q0,
        sqrt_ops: 12,
        trig_ops: 0,
    }
}

#[inline]
fn solve_limb_scalar(spec: &LimbIkSpec, target: [f32; 3]) -> LimbIkOut {
    if spec.kind == 0 {
        solve_coxa_planar3_scalar(spec, target)
    } else {
        solve_digitigrade_or_cfold_scalar(spec, target)
    }
}

/// 4-wide non-FMA exact-`det_sqrt_f32` CoxaPlanar3 SIMD-lane batch (0 rsqrt, collinear guarded).
/// Also returns the square roots taken, counted by lane.
fn solve_coxa_planar3_batch4(specs: &[LimbIkSpec; 4], targets: &[[f32; 3]; 4]) -> ([LimbIkOut; 4], u64) {
    let mut dot_tu = [0.0f32; 4];
    let mut t_proj = [[0.0f32; 3]; 4];
    let mut t_proj_sq = [0.0f32; 4];
    for k in 0..4 {
        dot_tu[k] = v3_dot(targets[k], specs[k].u_coxa);
        t_proj[k] = v3_sub(targets[k], v3_scale(specs[k].u_coxa, dot_tu[k]));
        t_proj_sq[k] = v3_dot(t_proj[k], t_proj[k]);
    }
    let proj_len = det_sqrt_f32x4([
        t_proj_sq[0].max(1e-12),
        t_proj_sq[1].max(1e-12),
        t_proj_sq[2].max(1e-12),
        t_proj_sq[3].max(1e-12),
    ]);
    let mut dir_h = [[0.0f32; 3]; 4];
    let mut p1 = [[0.0f32; 3]; 4];
    let mut x = [0.0f32; 4];
    let mut y = [0.0f32; 4];
    let mut d2 = [0.0f32; 4];
    for k in 0..4 {
        dir_h[k] = if t_proj_sq[k] < 1e-10 {
            if v3_dot(specs[k].last_valid_dir, specs[k].last_valid_dir) > 0.5 {
                specs[k].last_valid_dir
            } else {
                specs[k].bind_dir
            }
        } else {
            v3_scale(t_proj[k], 1.0 / proj_len[k])
        };
        p1[k] = v3_scale(dir_h[k], specs[k].l0);
        let rel = v3_sub(targets[k], p1[k]);
        x[k] = v3_dot(rel, dir_h[k]);
        y[k] = v3_dot(rel, specs[k].u_coxa);
        d2[k] = (x[k] * x[k] + y[k] * y[k]).max(1e-12);
    }
    let d_raw = det_sqrt_f32x4(d2);
    let mut cos_a = [0.0f32; 4];
    let mut sin_sq = [0.0f32; 4];
    let mut d_clamped = [0.0f32; 4];
    for k in 0..4 {
        let d_min = det_abs_f32(specs[k].l1 - specs[k].l2) + 1e-4;
        let d_max = specs[k].l1 + specs[k].l2 - 1e-4;
        d_clamped[k] = if d_raw[k] > 0.98 * d_max {
            let span = 0.02 * d_max;
            let t_s = (d_raw[k] - 0.98 * d_max) / span;
            (0.98 * d_max + (t_s / (1.0 + t_s)) * span).clamp(d_min, d_max)
        } else {
            d_raw[k].clamp(d_min, d_max)
        };
        cos_a[k] = ((specs[k].l1 * specs[k].l1 + d_clamped[k] * d_clamped[k]
            - specs[k].l2 * specs[k].l2)
            / (2.0 * specs[k].l1 * d_clamped[k]))
            .clamp(-1.0, 1.0);
        sin_sq[k] = (1.0 - cos_a[k] * cos_a[k]).max(0.0);
    }
    let sin_a = det_sqrt_f32x4(sin_sq);
    let mut p2 = [[0.0f32; 3]; 4];
    let mut tib = [[0.0f32; 3]; 4];
    let mut tib_d2 = [0.0f32; 4];
    for k in 0..4 {
        let inv_dr = 1.0 / d_raw[k].max(1e-6);
        let ux = x[k] * inv_dr;
        let uy = y[k] * inv_dr;
        let fx = ux * cos_a[k] - uy * sin_a[k];
        let fy = ux * sin_a[k] + uy * cos_a[k];
        p2[k] = v3_add(
            p1[k],
            v3_add(
                v3_scale(dir_h[k], specs[k].l1 * fx),
                v3_scale(specs[k].u_coxa, specs[k].l1 * fy),
            ),
        );
        let target_c = v3_add(
            p1[k],
            v3_add(
                v3_scale(dir_h[k], ux * d_clamped[k]),
                v3_scale(specs[k].u_coxa, uy * d_clamped[k]),
            ),
        );
        tib[k] = v3_sub(target_c, p2[k]);
        tib_d2[k] = v3_dot(tib[k], tib[k]).max(1e-12);
    }
    let tib_len = det_sqrt_f32x4(tib_d2);
    let mut out = [LimbIkOut {
        p1: [0.0; 3],
        p2: [0.0; 3],
        end: [0.0; 3],
        q0: Quat::IDENTITY,
        sqrt_ops: 5,
        trig_ops: 0,
    }; 4];
    for k in 0..4 {
        let end = v3_add(p2[k], v3_scale(tib[k], specs[k].l2 / tib_len[k]));
        let q0 = Quat::from_to_unit(specs[k].bind_dir, dir_h[k]);
        out[k] = LimbIkOut {
            p1: p1[k],
            p2: p2[k],
            end,
            q0,
            sqrt_ops: 5,
            trig_ops: 0,
        };
    }
    // Four lanes of four square roots, and one in each quaternion.
    (out, 20)
}

/// Baseline limb: a coxa yaw step in the plane across `u_coxa`, then M6's `two_bone`
/// (`sapphire_body_pose/src/ik/solve.rs`) with full weight, no pole and no softening. M6 solves two-bone
/// limbs only, so the coxa step is what it lacks. The limb starts from a right angle, knee up.
fn solve_two_bone_baseline(spec: &LimbIkSpec, target: [f32; 3]) -> LimbIkOut {
    const TINY: f32 = 1e-6;
    const STRAIGHT: f32 = 0.34;
    const HALF_RIGHT: f32 = 0.707_106_77;
    let mut sqrt_ops = 0u64;
    let mut length = |v: [f32; 3]| {
        sqrt_ops += 1;
        v3_len(v)
    };
    let mut unit_or = |v: [f32; 3], fallback: [f32; 3]| {
        let l = length(v);
        if l > TINY { v3_scale(v, 1.0 / l) } else { fallback }
    };
    let up = spec.u_coxa;
    let out = unit_or(v3_sub(target, v3_scale(up, v3_dot(target, up))), spec.bind_dir);
    let q0 = Quat::from_to_unit(spec.bind_dir, out);

    let a = v3_scale(out, spec.l0);
    let upper = v3_scale(v3_add(out, up), HALF_RIGHT * spec.l1);
    let lower = v3_scale(v3_sub(out, up), HALF_RIGHT * spec.l2);
    let along_upper = unit_or(upper, out);
    let along_lower = unit_or(lower, out);
    let to_target = v3_sub(target, a);
    let direction = unit_or(to_target, along_upper);
    let distance = v3_dot(to_target, direction);
    let reach = distance.min(spec.l1 + spec.l2).max(det_abs_f32(spec.l1 - spec.l2) + TINY);

    let bend = v3_cross(along_upper, along_lower);
    let hinted = unit_or(v3_cross(up, along_upper), [0.0; 3]);
    let bend_length = v3_dot(unit_or(bend, [0.0; 3]), bend);
    let hinge = unit_or(v3_add(bend, v3_scale(hinted, (STRAIGHT - bend_length).max(0.0))), hinted);
    let cosine = ((spec.l1 * spec.l1 + spec.l2 * spec.l2 - reach * reach) / (2.0 * spec.l1 * spec.l2)).clamp(-1.0, 1.0);
    let angle = det_atan2_f32(det_sqrt_f32((1.0 - cosine * cosine).max(0.0)), cosine);
    let (sine, cosine) = det_sin_cos_f32(angle);
    let bent = v3_add(v3_scale(along_upper, -cosine), v3_scale(v3_cross(hinge, along_upper), sine));
    let mid_turn = Quat::from_to_unit(along_lower, bent);
    let lower = mid_turn.rotate(lower);
    let root_turn = Quat::from_to_unit(unit_or(v3_add(upper, lower), direction), direction);
    let p2 = v3_add(a, root_turn.rotate(upper));
    let end = v3_add(p2, root_turn.rotate(lower));
    // The arc cosine and the three turns take four more square roots.
    LimbIkOut { p1: a, p2, end, q0, sqrt_ops: sqrt_ops + 4, trig_ops: 2 }
}

/// Wang Double-Reflection Bishop RMF in `f64` with 4-segment checkpoints.
#[derive(Clone, Copy, Debug)]
struct RmfFrame64 {
    t: [f64; 3],
    r: [f64; 3],
}

#[derive(Clone, Copy, Debug)]
struct SpineRmfState64 {
    checkpoints: [RmfFrame64; 12], // 48 / 4 = 12 checkpoints
    frames: [RmfFrame64; 49],
}

impl SpineRmfState64 {
    fn new() -> Self {
        let f = RmfFrame64 {
            t: [0.0, 0.0, 1.0],
            r: [1.0, 0.0, 0.0],
        };
        Self {
            checkpoints: [f; 12],
            frames: [f; 49],
        }
    }

    /// Recompute the frames from the checkpoint at or before `dirty_seg`, the first segment that changed.
    /// Only `frames[start..=48]` of the returned `start` are valid. The frames before it are left as they
    /// were, and in a shared scratch they belong to another spine. Also returns the largest drift.
    fn eval_from_checkpoint(
        &mut self,
        pts: &[[f64; 3]; 49],
        tangents: &[[f64; 3]; 49],
        dirty_seg: usize,
        init_r: [f64; 3],
    ) -> (usize, f64) {
        let start_seg = if dirty_seg == 0 {
            let t0 = v3_norm_f64(tangents[0]);
            let r0 = v3_norm_f64(v3_sub_f64(init_r, v3_scale_f64(t0, v3_dot_f64(init_r, t0))));
            self.frames[0] = RmfFrame64 { t: t0, r: r0 };
            self.checkpoints[0] = self.frames[0];
            0
        } else {
            let cp = (dirty_seg / 4).min(11);
            let seg = cp * 4;
            self.frames[seg] = self.checkpoints[cp];
            seg
        };

        let mut max_drift = 0.0f64;
        for i in start_seg..48 {
            let prev = self.frames[i];
            let t_next = v3_norm_f64(tangents[i + 1]);
            let v1 = v3_sub_f64(pts[i + 1], pts[i]);
            let c1 = v3_dot_f64(v1, v1);
            let mut r_next = if c1 < 1e-24 {
                prev.r
            } else {
                let r_l = v3_sub_f64(
                    prev.r,
                    v3_scale_f64(v1, (2.0 / c1) * v3_dot_f64(v1, prev.r)),
                );
                let t_l = v3_sub_f64(
                    prev.t,
                    v3_scale_f64(v1, (2.0 / c1) * v3_dot_f64(v1, prev.t)),
                );
                let v2 = v3_sub_f64(t_next, t_l);
                let c2 = v3_dot_f64(v2, v2);
                if c2 < 1e-12 {
                    r_l
                } else {
                    v3_sub_f64(r_l, v3_scale_f64(v2, (2.0 / c2) * v3_dot_f64(v2, r_l)))
                }
            };
            // Explicit Gram-Schmidt re-projection
            r_next = v3_norm_f64(v3_sub_f64(
                r_next,
                v3_scale_f64(t_next, v3_dot_f64(r_next, t_next)),
            ));
            let s_next = v3_cross_f64(t_next, r_next);
            let d_rt = det_abs_f64(v3_dot_f64(r_next, t_next));
            let d_rn = det_abs_f64(det_sqrt_f64(v3_dot_f64(r_next, r_next)) - 1.0);
            let d_sn = det_abs_f64(det_sqrt_f64(v3_dot_f64(s_next, s_next)) - 1.0);
            max_drift = max_drift.max(d_rt).max(d_rn).max(d_sn);
            self.frames[i + 1] = RmfFrame64 {
                t: t_next,
                r: r_next,
            };
            if (i + 1) % 4 == 0 && (i + 1) / 4 < 12 {
                self.checkpoints[(i + 1) / 4] = self.frames[i + 1];
            }
        }
        (start_seg, max_drift)
    }
}

/// Baseline Frenet-Serret spine (full 48-seg recompute into `[f32; 16]` matrices).
fn eval_frenet_trig_baseline(pts: &[[f64; 3]; 49], out_mats: &mut [[f32; 16]; 49]) -> (u64, u32) {
    let mut ops = 0u64;
    let mut gimbal_flips = 0u32;
    let mut prev_n = [1.0f32, 0.0, 0.0];
    for i in 0..49 {
        let p_prev = pts[if i == 0 { 0 } else { i - 1 }];
        let p_curr = pts[i];
        let p_next = pts[if i == 48 { 48 } else { i + 1 }];
        let t = v3_norm([
            (p_next[0] - p_prev[0]) as f32,
            (p_next[1] - p_prev[1]) as f32,
            (p_next[2] - p_prev[2]) as f32,
        ]);
        let d2 = [
            (p_next[0] - 2.0 * p_curr[0] + p_prev[0]) as f32,
            (p_next[1] - 2.0 * p_curr[1] + p_prev[1]) as f32,
            (p_next[2] - 2.0 * p_curr[2] + p_prev[2]) as f32,
        ];
        let n = if v3_dot(d2, d2) > 1e-10 {
            v3_norm(v3_sub(d2, v3_scale(t, v3_dot(d2, t))))
        } else {
            prev_n
        };
        if i > 0 && v3_dot(n, prev_n) < -0.5 {
            gimbal_flips += 1;
        }
        prev_n = n;
        let b = v3_cross(t, n);
        ops += 2;
        out_mats[i] = [
            n[0],
            n[1],
            n[2],
            0.0,
            b[0],
            b[1],
            b[2],
            0.0,
            t[0],
            t[1],
            t[2],
            0.0,
            p_curr[0] as f32,
            p_curr[1] as f32,
            p_curr[2] as f32,
            1.0,
        ];
    }
    (ops, gimbal_flips)
}

/// 12 limbs, each with its own phase to load and to unload. More markers fit while they share phases.
const AK17_MAX_ROWS: usize = 24;

/// SoA AK17 gait cursor with `u128` phase bitmask + SoA Euclidean `(d, r)` marker recovery.
#[derive(Clone, Debug)]
struct Ak17PeriodicGaitSoA {
    period: u16,
    phase_mask: u128,
    rows: [Ak17ResidueRow6; AK17_MAX_ROWS],
    row_by_phase: [u8; 128],
    quotients: [i64; 12],
    remainders: [u16; 12],
    limb_ids: [u8; 12],
    limb_count: usize,
    // Cursor state across contiguous forward spans:
    active: bool,
    cur_tick: i64,
    next_phase: u16,
    dist_to_next: u16,
    cycle: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ak17Event {
    tick: i64,
    limb: u8,
    loaded: bool,
    marker: u16,
    loop_idx: i64,
}

impl Ak17PeriodicGaitSoA {
    fn compile(period: u16, tracks: &[(u8, i64, &[(u16, bool)])]) -> Result<Self, &'static str> {
        if period == 0 || period > 128 || tracks.len() < 2 || tracks.len() > 12 {
            return Err("invalid period or track count");
        }
        let p_i64 = i64::from(period);
        let mut quotients = [0i64; 12];
        let mut remainders = [0u16; 12];
        let mut limb_ids = [0u8; 12];
        let mut phase_mask = 0u128;
        let mut unload_by_res = [0u16; 128];
        let mut load_by_res = [0u16; 128];
        for (slot, &(limb, offset, markers)) in tracks.iter().enumerate() {
            limb_ids[slot] = limb;
            quotients[slot] = offset.div_euclid(p_i64);
            remainders[slot] = offset.rem_euclid(p_i64) as u16;
            for &(phase, load) in markers {
                if phase >= period {
                    return Err("marker out of period");
                }
                let res = ((i64::from(phase) - offset).rem_euclid(p_i64)) as usize;
                phase_mask |= 1u128 << res;
                if load {
                    load_by_res[res] |= 1u16 << slot;
                } else {
                    unload_by_res[res] |= 1u16 << slot;
                }
                if load_by_res[res] & unload_by_res[res] != 0 {
                    return Err("limb loads and unloads at one phase");
                }
            }
        }
        let mut rows = [Ak17ResidueRow6::default(); AK17_MAX_ROWS];
        let mut row_by_phase = [0u8; 128];
        let mut row_count = 0usize;
        let mut m = phase_mask;
        while m != 0 {
            let p = m.trailing_zeros() as usize;
            m &= m - 1;
            if row_count >= rows.len() {
                return Err("too many residue rows");
            }
            row_by_phase[p] = row_count as u8;
            rows[row_count] = Ak17ResidueRow6 {
                phase: p as u16,
                unload_mask: unload_by_res[p],
                load_mask: load_by_res[p],
            };
            row_count += 1;
        }
        Ok(Self {
            period,
            phase_mask,
            rows,
            row_by_phase,
            quotients,
            remainders,
            limb_ids,
            limb_count: tracks.len(),
            active: false,
            cur_tick: 0,
            next_phase: 0,
            dist_to_next: 0,
            cycle: 0,
        })
    }

    fn reset_cursor(&mut self) {
        self.active = false;
    }

    fn advance_span(
        &mut self,
        start: i64,
        end: i64,
        out: &mut [Ak17Event],
    ) -> Result<(usize, u64), &'static str> {
        if end < start {
            self.active = false;
            return Err("reversed gait span");
        }
        if start == end || self.phase_mask == 0 {
            if start != self.cur_tick {
                self.active = false;
            }
            self.cur_tick = end;
            return Ok((0, 0));
        }
        let p_i64 = i64::from(self.period);
        let mut checks = 0u64;
        if !self.active || start != self.cur_tick {
            let mut cyc = start.div_euclid(p_i64);
            let p0 = start.rem_euclid(p_i64) as u32;
            let higher = if p0 + 1 < u32::from(self.period) {
                self.phase_mask & (!0u128 << (p0 + 1))
            } else {
                0
            };
            let next_p = if higher != 0 {
                higher.trailing_zeros() as u16
            } else {
                cyc += 1;
                self.phase_mask.trailing_zeros() as u16
            };
            let dist = if i64::from(next_p) > i64::from(p0) {
                next_p - (p0 as u16)
            } else {
                next_p + self.period - (p0 as u16)
            };
            self.active = true;
            self.cur_tick = start;
            self.next_phase = next_p;
            self.dist_to_next = dist;
            self.cycle = cyc;
            checks += 1;
        }

        let mut tick = start;
        let mut count = 0usize;
        checks += 1;
        while i64::from(self.dist_to_next) <= end - tick {
            tick += i64::from(self.dist_to_next);
            let row_idx = self.row_by_phase[usize::from(self.next_phase)] as usize;
            let row = self.rows[row_idx];
            let mut changed = row.unload_mask | row.load_mask;
            while changed != 0 {
                let slot = changed.trailing_zeros() as usize;
                changed &= changed - 1;
                if slot < self.limb_count {
                    if count == out.len() {
                        self.active = false;
                        return Err("gait event overflow");
                    }
                    let turns = self.quotients[slot];
                    let off_r = self.remainders[slot];
                    let mut loop_idx = self.cycle + turns;
                    let mut marker = row.phase + off_r;
                    if marker >= self.period {
                        loop_idx += 1;
                        marker -= self.period;
                    }
                    out[count] = Ak17Event {
                        tick,
                        limb: self.limb_ids[slot],
                        loaded: ((row.load_mask >> slot) & 1) != 0,
                        marker,
                        loop_idx,
                    };
                    count += 1;
                }
            }
            // Advance u128 bitmask cursor to next phase
            let cur_p = u32::from(self.next_phase);
            let higher = if cur_p + 1 < u32::from(self.period) {
                self.phase_mask & (!0u128 << (cur_p + 1))
            } else {
                0
            };
            let (nxt_p, nxt_dist) = if higher != 0 {
                let np = higher.trailing_zeros() as u16;
                (np, np - self.next_phase)
            } else {
                self.cycle += 1;
                let np = self.phase_mask.trailing_zeros() as u16;
                (np, np + self.period - self.next_phase)
            };
            self.next_phase = nxt_p;
            self.dist_to_next = nxt_dist;
            checks += 1;
        }
        self.dist_to_next -= (end - tick) as u16;
        self.cur_tick = end;
        Ok((count, checks))
    }

    /// Checked `i128`/`u128` owner-time mapping (guards against `i64` overflow under DyadicClockQ40_24).
    #[inline]
    fn map_owner_time_i128(
        tick: i64,
        span_start: i64,
        span_end: i64,
        a: i64,
        b: i64,
        n: i64,
    ) -> Result<(i64, i128, i128), &'static str> {
        if span_end <= span_start || n <= 0 || a > b {
            return Err("invalid owner interval");
        }
        let width = i128::from(span_end) - i128::from(span_start);
        let into_span = i128::from(tick) - i128::from(span_start);
        let delta = i128::from(b) - i128::from(a);
        // Products of two 65-bit values can pass `i128`, and so can 800 times the numerator.
        let product = |x: i128, y: i128| x.checked_mul(y).ok_or("owner time overflow");
        let denom = product(i128::from(n), width)?;
        let num = product(i128::from(a), width)?.checked_add(product(delta, into_span)?).ok_or("owner time overflow")?;
        let sample = product(800, num)?.div_euclid(denom);
        Ok((i64::try_from(sample).map_err(|_| "owner sample overflow")?, num, denom))
    }
}

/// Zero-alloc scalar oracle into caller-owned buffer for AK17 gait boundary crossings.
fn ak17_scalar_oracle_into(
    period: u16,
    tracks: &[(u8, i64, &[(u16, bool)])],
    start: i64,
    end: i64,
    events: &mut Vec<Ak17Event>,
) -> (u64, u64) {
    events.clear();
    let p_i64 = i64::from(period);
    let mut checks = 0u64;
    let mut divs = 0u64;
    for &(limb, offset, markers) in tracks {
        for &(phase, loaded) in markers {
            let mut loop_idx = (start + offset - i64::from(phase)).div_euclid(p_i64) + 1;
            let first = loop_idx * p_i64 + i64::from(phase) - offset;
            checks += 1;
            divs += 1;
            if first <= end {
                let mut tick = first;
                while tick <= end {
                    events.push(Ak17Event {
                        tick,
                        limb,
                        loaded,
                        marker: phase,
                        loop_idx,
                    });
                    loop_idx += 1;
                    tick += p_i64;
                    divs += 1;
                }
            }
        }
    }
    events.sort_by_key(|e| (e.tick, e.limb));
    (checks, divs)
}

/// Scalar oracle for AK17 gait boundary crossings (tests every `(limb, marker)` on every span).
fn ak17_scalar_oracle(
    period: u16,
    tracks: &[(u8, i64, &[(u16, bool)])],
    start: i64,
    end: i64,
) -> (Vec<Ak17Event>, u64, u64) {
    let mut events = Vec::new();
    let (checks, divs) = ak17_scalar_oracle_into(period, tracks, start, end, &mut events);
    (events, checks, divs)
}

// Canonical 30 edges (packed into 8 quads; last 2 slots padded with (0,0) zero-force edge)
const SLIME_EDGE_QUADS_8: [[(u8, u8); 4]; 8] = [
    [(0, 2), (0, 4), (0, 5), (0, 8)],
    [(0, 9), (1, 3), (1, 4), (1, 5)],
    [(1, 10), (1, 11), (2, 6), (2, 7)],
    [(2, 8), (2, 9), (3, 6), (3, 7)],
    [(3, 10), (3, 11), (4, 5), (4, 8)],
    [(4, 10), (5, 9), (5, 11), (6, 7)],
    [(6, 8), (6, 10), (7, 9), (7, 11)],
    [(8, 10), (9, 11), (0, 0), (0, 0)],
];

// Canonical 20 oriented outward icosahedron faces (packed into 5 quads)
const SLIME_FACE_QUADS_5: [[(u8, u8, u8); 4]; 5] = [
    [(0, 2, 8), (0, 9, 2), (0, 4, 5), (0, 8, 4)],
    [(0, 5, 9), (1, 10, 3), (1, 3, 11), (1, 5, 4)],
    [(1, 4, 10), (1, 11, 5), (2, 7, 6), (2, 6, 8)],
    [(2, 9, 7), (3, 6, 7), (3, 10, 6), (3, 7, 11)],
    [(4, 8, 10), (5, 11, 9), (6, 10, 8), (7, 9, 11)],
];

fn slime_rest_icosahedron(radius: f32) -> ([[f32; 3]; 12], f32, f32) {
    let phi = 1.618_033_988_749_895_f32;
    let inv = 1.0 / det_sqrt_f32(1.0 + phi * phi);
    let r = radius * inv;
    let p = r * phi;
    let pos = [
        [0.0, r, p],
        [0.0, r, -p],
        [0.0, -r, p],
        [0.0, -r, -p],
        [r, p, 0.0],
        [-r, p, 0.0],
        [r, -p, 0.0],
        [-r, -p, 0.0],
        [p, 0.0, r],
        [-p, 0.0, r],
        [p, 0.0, -r],
        [-p, 0.0, -r],
    ];
    let l_rest = v3_len(v3_sub(pos[2], pos[0]));
    let v_rest = slime_signed_volume(&pos);
    (pos, l_rest, v_rest)
}

#[inline]
fn slime_signed_volume(pos: &[[f32; 3]; 12]) -> f32 {
    let mut mean = [0.0f32; 3];
    for p in pos {
        mean[0] += p[0];
        mean[1] += p[1];
        mean[2] += p[2];
    }
    let inv12 = 1.0 / 12.0;
    mean = v3_scale(mean, inv12);
    let mut q = [[0.0f32; 3]; 12];
    for i in 0..12 {
        q[i] = v3_sub(pos[i], mean);
    }
    let mut six_v = 0.0f32;
    for quad in &SLIME_FACE_QUADS_5 {
        let mut dots = [0.0f32; 4];
        for k in 0..4 {
            let (a, b, c) = quad[k];
            let qa = q[usize::from(a)];
            let qb = q[usize::from(b)];
            let qc = q[usize::from(c)];
            dots[k] = v3_dot(qa, v3_cross(qb, qc));
        }
        six_v += dots[0] + dots[1] + dots[2] + dots[3];
    }
    six_v * (1.0 / 6.0)
}

/// Set after a collapse until the next step that holds its volume.
const SLIME_COLLAPSED: u32 = 1;

/// 8-quad `f32x4` undirected-edge spring kernel (0-ULP canonical scatter). `rest` is the cage at rest
/// around its centre. Returns the volume, the square roots taken (counted by lane) and whether the cage
/// had collapsed to a tenth of its volume. The first collapse goes back to the last valid pose, and a
/// second in a row starts again from the rest cage at the last centre. Both stop the cage.
fn slime_step_v2(
    state: &mut SlimeState256V2,
    rest: &[[f32; 3]; 12],
    l_rest: f32,
    k_stiff: f32,
    dt: f32,
    floor_y: f32,
    wall_x_max: f32,
    use_uniform_cbrt: bool,
    ext_accel: [f32; 3],
) -> (f32, u64, bool) {
    let last_valid = *state;
    let mut pos = state.pos_local;
    let mut vel = [[0.0f32; 3]; 12];
    for i in 0..12 {
        vel[i] = [
            f16_bits_to_f32(state.vel_f16[i][0]),
            f16_bits_to_f32(state.vel_f16[i][1]),
            f16_bits_to_f32(state.vel_f16[i][2]),
        ];
    }

    // 8-quad 4-wide edge spring evaluation (8 4-wide sqrt calls vs 60 directed scalar sqrts).
    let mut forces = [[0.0f32; 3]; 12];
    let mut sqrt_lanes = 0u64;
    for (q_idx, quad) in SLIME_EDGE_QUADS_8.iter().enumerate() {
        let mut dx = [0.0f32; 4];
        let mut dy = [0.0f32; 4];
        let mut dz = [0.0f32; 4];
        let mut d2 = [0.0f32; 4];
        for k in 0..4 {
            let (a, b) = quad[k];
            dx[k] = pos[usize::from(b)][0] - pos[usize::from(a)][0];
            dy[k] = pos[usize::from(b)][1] - pos[usize::from(a)][1];
            dz[k] = pos[usize::from(b)][2] - pos[usize::from(a)][2];
            d2[k] = (dx[k] * dx[k] + dy[k] * dy[k] + dz[k] * dz[k]).max(1e-12);
        }
        let len4 = det_sqrt_f32x4(d2);
        sqrt_lanes += 4;
        let lane_cap = if q_idx == 7 { 2 } else { 4 };
        for k in 0..lane_cap {
            let (a, b) = quad[k];
            let l = len4[k];
            let coeff = if l > 1e-6 {
                k_stiff * (l - l_rest) / l
            } else {
                0.0
            };
            let fx = coeff * dx[k];
            let fy = coeff * dy[k];
            let fz = coeff * dz[k];
            let ia = usize::from(a);
            let ib = usize::from(b);
            forces[ia][0] += fx;
            forces[ia][1] += fy;
            forces[ia][2] += fz;
            forces[ib][0] -= fx;
            forces[ib][1] -= fy;
            forces[ib][2] -= fz;
        }
    }

    // Integrate velocities and positions (damped semi-implicit Euler)
    let damp = 1.0 / (1.0 + 4.0 * dt);
    for i in 0..12 {
        vel[i][0] = (vel[i][0] + (forces[i][0] + ext_accel[0]) * dt) * damp;
        vel[i][1] = (vel[i][1] + (forces[i][1] + ext_accel[1]) * dt) * damp;
        vel[i][2] = (vel[i][2] + (forces[i][2] + ext_accel[2]) * dt) * damp;
        pos[i][0] += vel[i][0] * dt;
        pos[i][1] += vel[i][1] * dt;
        pos[i][2] += vel[i][2] * dt;
    }

    // Floor-first & wall projection BEFORE volume restoration (0 floor penetration!)
    for p in &mut pos {
        if p[1] < floor_y {
            p[1] = floor_y;
        }
        if p[0] > wall_x_max {
            p[0] = wall_x_max;
        }
    }

    let v_cur = slime_signed_volume(&pos);
    let collapsed = |v: f32| !v.is_finite() || v <= 0.1 * last_valid.v_rest;
    if collapsed(v_cur) {
        recover_slime(state, rest, floor_y, wall_x_max);
        return (slime_signed_volume(&state.pos_local), sqrt_lanes, true);
    }

    let mut mean = [0.0f32; 3];
    for p in &pos {
        mean = v3_add(mean, *p);
    }
    mean = v3_scale(mean, 1.0 / 12.0);
    if use_uniform_cbrt {
        // Kahan bit-seeded 2-step non-FMA Halley cbrt (0 sqrt calls)
        let s_xyz = det_cbrt_f32(state.v_rest / v_cur);
        for p in &mut pos {
            p[0] = (mean[0] + (p[0] - mean[0]) * s_xyz).min(wall_x_max);
            p[1] = (mean[1] + (p[1] - mean[1]) * s_xyz).max(floor_y);
            p[2] = mean[2] + (p[2] - mean[2]) * s_xyz;
        }
    } else {
        // Exact lateral s_xz bounded against corner wall
        let mut s_wall_cap = 2.0f32;
        for p in &pos {
            let dx_m = p[0] - mean[0];
            if dx_m > 1e-4 {
                s_wall_cap = s_wall_cap.min((wall_x_max - mean[0]) / dx_m);
            }
        }
        let s_xz = det_sqrt_f32(state.v_rest / v_cur).min(s_wall_cap.max(1.0));
        sqrt_lanes += 1;
        for p in &mut pos {
            p[0] = (mean[0] + (p[0] - mean[0]) * s_xz).min(wall_x_max);
            p[2] = mean[2] + (p[2] - mean[2]) * s_xz;
        }
    }

    // The clamps after the scaling can crush the cage again.
    let v_end = slime_signed_volume(&pos);
    if collapsed(v_end) {
        recover_slime(state, rest, floor_y, wall_x_max);
        return (slime_signed_volume(&state.pos_local), sqrt_lanes, true);
    }
    state.flags &= !SLIME_COLLAPSED;
    for i in 0..12 {
        state.pos_local[i] = pos[i];
        state.vel_f16[i] = [
            f32_to_f16_bits(vel[i][0].clamp(-65_504.0, 65_504.0)),
            f32_to_f16_bits(vel[i][1].clamp(-65_504.0, 65_504.0)),
            f32_to_f16_bits(vel[i][2].clamp(-65_504.0, 65_504.0)),
        ];
    }
    (v_end, sqrt_lanes, false)
}

/// Undo a collapse. `state` still holds the last valid pose.
fn recover_slime(state: &mut SlimeState256V2, rest: &[[f32; 3]; 12], floor_y: f32, wall_x_max: f32) {
    state.vel_f16 = [[0; 3]; 12];
    if state.flags & SLIME_COLLAPSED == 0 {
        state.flags |= SLIME_COLLAPSED;
        return;
    }
    state.flags &= !SLIME_COLLAPSED;
    let mut centre = v3_scale(state.pos_local.iter().fold([0.0; 3], |m, p| v3_add(m, *p)), 1.0 / 12.0);
    let widest = rest.iter().fold(0.0f32, |m, p| m.max(p[0]));
    let lowest = rest.iter().fold(0.0f32, |m, p| m.min(p[1]));
    centre[0] = centre[0].min(wall_x_max - widest);
    centre[1] = centre[1].max(floor_y - lowest);
    for (p, r) in state.pos_local.iter_mut().zip(rest) {
        *p = v3_add(centre, *r);
        p[0] = p[0].min(wall_x_max);
        p[1] = p[1].max(floor_y);
    }
}

/// Scalar 30-undirected-edge reference force scatter (verifies exact 0-ULP parity with 8-quad v2).
fn slime_forces_scalar30(pos: &[[f32; 3]; 12], l_rest: f32, k_stiff: f32) -> [[f32; 3]; 12] {
    let mut forces = [[0.0f32; 3]; 12];
    for (q_idx, quad) in SLIME_EDGE_QUADS_8.iter().enumerate() {
        let lane_cap = if q_idx == 7 { 2 } else { 4 };
        for k in 0..lane_cap {
            let (a, b) = quad[k];
            let ia = usize::from(a);
            let ib = usize::from(b);
            let dx = pos[ib][0] - pos[ia][0];
            let dy = pos[ib][1] - pos[ia][1];
            let dz = pos[ib][2] - pos[ia][2];
            let l = det_sqrt_f32((dx * dx + dy * dy + dz * dz).max(1e-12));
            let coeff = if l > 1e-6 {
                k_stiff * (l - l_rest) / l
            } else {
                0.0
            };
            let fx = coeff * dx;
            let fy = coeff * dy;
            let fz = coeff * dz;
            forces[ia][0] += fx;
            forces[ia][1] += fy;
            forces[ia][2] += fz;
            forces[ib][0] -= fx;
            forces[ib][1] -= fy;
            forces[ib][2] -= fz;
        }
    }
    forces
}

/// Every edge from both of its ends, as a solver that gathers forces node by node visits them.
const SLIME_DIRECTED_EDGES_60: [(u8, u8); 60] = {
    let mut directed = [(0u8, 0u8); 60];
    let mut i = 0usize;
    while i < 30 {
        let (a, b) = SLIME_EDGE_QUADS_8[i / 4][i % 4];
        directed[2 * i] = (a, b);
        directed[2 * i + 1] = (b, a);
        i += 1;
    }
    directed
};

/// Baseline 60-directed-edge slime + `i16` velocity + `sqrt`-seeded cbrt + post-volume floor clamp.
fn slime_step_baseline_60(
    pos: &mut [[f32; 3]; 12],
    vel_i16: &mut [[i16; 3]; 12],
    l_rest: f32,
    v_rest: f32,
    k_stiff: f32,
    dt: f32,
    floor_y: f32,
    ext_accel: [f32; 3],
) -> u64 {
    let mut forces = [[0.0f32; 3]; 12];
    let mut sqrts = 0u64;
    for &(a, b) in &SLIME_DIRECTED_EDGES_60 {
        let ia = usize::from(a);
        let ib = usize::from(b);
        let d = v3_sub(pos[ib], pos[ia]);
        let l = det_sqrt_f32(v3_dot(d, d).max(1e-12));
        sqrts += 1;
        let coeff = k_stiff * (l - l_rest) / l;
        forces[ia][0] += coeff * d[0];
        forces[ia][1] += coeff * d[1];
        forces[ia][2] += coeff * d[2];
    }
    // i16 quantization at ±64 m/s (LSB = 64 / 32767 = 0.001953 m/s)
    const V_SCALE: f32 = 32767.0 / 64.0;
    const INV_V_SCALE: f32 = 64.0 / 32767.0;
    let damp = 1.0 / (1.0 + 4.0 * dt);
    for i in 0..12 {
        let vx = (vel_i16[i][0] as f32) * INV_V_SCALE;
        let vy = (vel_i16[i][1] as f32) * INV_V_SCALE;
        let vz = (vel_i16[i][2] as f32) * INV_V_SCALE;
        let nx = (vx + (forces[i][0] + ext_accel[0]) * dt) * damp;
        let ny = (vy + (forces[i][1] + ext_accel[1]) * dt) * damp;
        let nz = (vz + (forces[i][2] + ext_accel[2]) * dt) * damp;
        vel_i16[i][0] = det_round_rne_i32((nx * V_SCALE).clamp(-32767.0, 32767.0)) as i16;
        vel_i16[i][1] = det_round_rne_i32((ny * V_SCALE).clamp(-32767.0, 32767.0)) as i16;
        vel_i16[i][2] = det_round_rne_i32((nz * V_SCALE).clamp(-32767.0, 32767.0)) as i16;
        pos[i][0] += ((vel_i16[i][0] as f32) * INV_V_SCALE) * dt;
        pos[i][1] += ((vel_i16[i][1] as f32) * INV_V_SCALE) * dt;
        pos[i][2] += ((vel_i16[i][2] as f32) * INV_V_SCALE) * dt;
    }
    let v_cur = slime_signed_volume(pos).max(1e-4);
    let a = v_rest / v_cur;
    // Legacy sqrt-seeded 2-step Halley (incurs extra sqrt and 6.6% error at small a)
    let mut y = det_sqrt_f32(a);
    sqrts += 1;
    for _ in 0..2 {
        let y3 = y * y * y;
        y = y * (y3 + 2.0 * a) / (2.0 * y3 + a);
    }
    let mut mean = [0.0f32; 3];
    for p in pos.iter() {
        mean = v3_add(mean, *p);
    }
    mean = v3_scale(mean, 1.0 / 12.0);
    // Post-volume floor clamp (leaks volume after clamping!)
    for p in pos.iter_mut() {
        p[0] = mean[0] + (p[0] - mean[0]) * y;
        p[1] = (mean[1] + (p[1] - mean[1]) * y).max(floor_y);
        p[2] = mean[2] + (p[2] - mean[2]) * y;
    }
    sqrts
}

/// Legacy sqrt-seeded 2-step Halley cbrt (for negative-control comparison against Kahan seed).
#[cfg(test)]
fn legacy_sqrt_seeded_cbrt(a: f32) -> f32 {
    let mut y = det_sqrt_f32(a);
    for _ in 0..2 {
        let y3 = y * y * y;
        y = y * (y3 + 2.0 * a) / (2.0 * y3 + a);
    }
    y
}

/// What both arms produce for one creature: 49 spine matrices and four joints of 12 limbs.
#[repr(C)]
#[derive(Clone, Copy)]
struct G14Pose {
    spine: [[f32; 16]; 49],
    joints: [[[f32; 4]; 4]; 12],
}

impl G14Pose {
    fn set_limb(&mut self, limb: usize, out: &LimbIkOut) {
        for (joint, p) in self.joints[limb][1..].iter_mut().zip([out.p1, out.p2, out.end]) {
            *joint = [p[0], p[1], p[2], 1.0];
        }
    }

    fn set_spine(&mut self, i: usize, frame: &RmfFrame64, at: &[f64; 3]) {
        let s = v3_cross_f64(frame.t, frame.r);
        let row = |v: &[f64; 3], w: f32| [v[0] as f32, v[1] as f32, v[2] as f32, w];
        for (to, from) in self.spine[i].chunks_exact_mut(4).zip([row(&frame.r, 0.0), row(&s, 0.0), row(&frame.t, 0.0), row(at, 1.0)]) {
            to.copy_from_slice(&from);
        }
    }

    fn push_to(&self, d: &mut Digest) {
        for v in self.spine.iter().flatten().chain(self.joints.iter().flatten().flatten()) {
            d.push_f32(*v);
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct G14BaseSlime {
    pos: [[f32; 3]; 12],
    vel_i16: [[i16; 3]; 12],
}

/// Spine points and tangents on a helix, with joints from `bend_from` on turned further along it.
fn build_bent_spine(phase: f64, bend_from: usize) -> ([[f64; 3]; 49], [[f64; 3]; 49]) {
    let mut pts = [[0.0f64; 3]; 49];
    let mut tangents = [[0.0f64; 3]; 49];
    for i in 0..49 {
        let bend = if i >= bend_from { 0.01 * ((i - bend_from + 1) as f64) } else { 0.0 };
        let u = (i as f64) * 0.22 + phase + bend;
        let (sn, cs) = det_sin_cos_f64(u);
        let (s2, c2) = det_sin_cos_f64(2.0 * u);
        // Figure-8 banking S-inflection: discrete d2 reverses 180 deg across u = k*pi
        // (Frenet gimbal flips) while smooth C^inf tangent preserves <1e-13 f64 Wang RMF.
        pts[i] = [2.5 * sn, 0.7 * s2, 1.8 * u];
        tangents[i] = v3_norm_f64([2.5 * cs, 1.4 * c2, 1.8]);
    }
    (pts, tangents)
}

#[cfg(test)]
fn build_helix_spine(phase: f64) -> ([[f64; 3]; 49], [[f64; 3]; 49]) {
    build_bent_spine(phase, 49)
}

/// The first segment that a pose change touches: the one that ends at the first moved joint.
fn first_dirty_segment(old: &([[f64; 3]; 49], [[f64; 3]; 49]), new: &([[f64; 3]; 49], [[f64; 3]; 49])) -> usize {
    let moved = (0..49).find(|&i| old.0[i] != new.0[i] || old.1[i] != new.1[i]);
    moved.unwrap_or(48).saturating_sub(1)
}

/// Every event of one span, with the owner sample of its first.
fn push_gait_events(d: &mut Digest, span: i64, events: &[Ak17Event]) {
    d.push_u32(events.len() as u32);
    let Some(first) = events.first() else { return };
    if let Ok((sample, _, _)) = Ak17PeriodicGaitSoA::map_owner_time_i128(first.tick, span, span + 1, 1 << 20, 1 << 21, 1 << 21) {
        d.push_u64(sample as u64);
    }
    for e in events {
        d.push_u64((e.tick as u64) << 32 | u64::from(e.marker) << 16 | u64::from(e.limb) << 1 | u64::from(e.loaded));
    }
}

fn run_g14() -> KernelResult {
    const N_CREATURES: usize = 32;
    const N_SLIMES: usize = 24;
    const N_SPANS: usize = 64;

    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x14);
    let mut specs = [LimbIkSpec {
        l0: 0.35,
        l1: 0.95,
        l2: 1.05,
        kind: 0,
        u_coxa: [0.0, 1.0, 0.0],
        bind_dir: [1.0, 0.0, 0.0],
        last_valid_dir: [1.0, 0.0, 0.0],
    }; 12];
    let mut targets = [[0.0f32; 3]; 12];
    for i in 0..12 {
        let ang = (i as f32) * 0.52;
        let (sa, ca) = det_sin_cos_f32(ang);
        specs[i].bind_dir = v3_norm([ca, 0.0, sa]);
        specs[i].last_valid_dir = specs[i].bind_dir;
        targets[i] = [ca * 1.45, -0.35 + 0.1 * rng.f32_01(), sa * 1.45];
    }

    let gait_tracks: [(u8, i64, &[(u16, bool)]); 12] = [
        (0, 0, &[(0, true), (8, false)]),
        (1, 0, &[(0, true), (8, false)]),
        (2, 8, &[(0, true), (8, false)]),
        (3, 8, &[(0, true), (8, false)]),
        (4, 0, &[(0, true), (8, false)]),
        (5, 0, &[(0, true), (8, false)]),
        (6, 8, &[(0, true), (8, false)]),
        (7, 8, &[(0, true), (8, false)]),
        (8, 0, &[(0, true), (8, false)]),
        (9, 0, &[(0, true), (8, false)]),
        (10, 8, &[(0, true), (8, false)]),
        (11, 8, &[(0, true), (8, false)]),
    ];
    let mut gait_v2 = Ak17PeriodicGaitSoA::compile(16, &gait_tracks).unwrap();
    let (rest_pos, l_rest, v_rest) = slime_rest_icosahedron(0.75);

    // Each creature moves its spine from joint 0, 13, 25 or 37 on.
    let old_spine = build_bent_spine(0.25, 49);
    let spines: Vec<_> = [0usize, 13, 25, 37].map(|joint| build_bent_spine(0.25, joint)).into();
    let dirty_segs: Vec<usize> = spines.iter().map(|new| first_dirty_segment(&old_spine, new)).collect();
    let mut rmf_scratch = SpineRmfState64::new();
    rmf_scratch.eval_from_checkpoint(&old_spine.0, &old_spine.1, 0, [1.0, 0.0, 0.0]);
    let init_checkpoints = rmf_scratch.checkpoints;
    let mut old_pose = G14Pose { spine: [[0.0; 16]; 49], joints: [[[0.0; 4]; 4]; 12] };
    for i in 0..49 {
        old_pose.set_spine(i, &rmf_scratch.frames[i], &old_spine.0[i]);
    }

    let mut base_poses = vec![old_pose; N_CREATURES];
    let mut v2_poses = vec![old_pose; N_CREATURES];
    let mut v2_checkpoints = vec![init_checkpoints; N_CREATURES];
    let mut base_events: Vec<Ak17Event> = Vec::with_capacity(12);
    let mut v2_events = [Ak17Event {
        tick: 0,
        limb: 0,
        loaded: false,
        marker: 0,
        loop_idx: 0,
    }; 12];
    let start_pos = rest_pos.map(|p| [p[0], p[1] + 0.72, p[2]]);
    let base_slime_start = G14BaseSlime { pos: start_pos, vel_i16: [[0; 3]; 12] };
    let v2_slime_start = SlimeState256V2 { pos_local: start_pos, v_rest, ..SlimeState256V2::default() };
    let mut base_slimes = vec![base_slime_start; N_SLIMES];
    let mut v2_slimes = vec![v2_slime_start; N_SLIMES];

    // Both arms bill their poses, the limb specs, one span of gait events, the slimes and the faces.
    let shared_bytes = N_CREATURES * size_of::<G14Pose>()
        + size_of::<[LimbIkSpec; 12]>()
        + size_of::<[Ak17Event; 12]>()
        + size_of::<[[(u8, u8, u8); 4]; 5]>();
    let baseline_bytes = (shared_bytes
        + size_of_val(&gait_tracks)
        + base_slimes.len() * size_of::<G14BaseSlime>()
        + size_of_val(&SLIME_DIRECTED_EDGES_60)) as u64;
    let v2_bytes = (shared_bytes
        + size_of::<Ak17PeriodicGaitSoA>()
        + v2_checkpoints.len() * size_of::<[RmfFrame64; 12]>()
        + size_of::<SpineRmfState64>()
        + v2_slimes.len() * size_of::<SlimeState256V2>()
        + size_of::<[[(u8, u8); 4]; 8]>()) as u64;

    let outputs = |poses: &[G14Pose], slimes: &[SlimeState256V2]| {
        let mut d = Digest::new();
        for p in poses {
            p.push_to(&mut d);
        }
        for s in slimes {
            for v in s.pos_local.iter().flatten() {
                d.push_f32(*v);
            }
            for v in s.vel_f16.iter().flatten() {
                d.push_u32(u32::from(*v));
            }
            d.push_u32(s.flags);
        }
        d
    };
    let mut first_outputs = None;

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut max_rmf_drift = 0.0f64;
    let mut base_frenet_flips = 0u32;

    let (base_us, v2_us) = paired_bench(
        7,
        3,
        || {
            let mut d = Digest::new();
            let mut work = 0u64;
            let mut flips = 0u32;
            for (c_idx, pose) in base_poses.iter_mut().enumerate() {
                let (pts, _) = &spines[c_idx & 3];
                for l in 0..12 {
                    let out = solve_two_bone_baseline(&specs[l], targets[l]);
                    pose.set_limb(l, &out);
                    work += out.sqrt_ops + out.trig_ops;
                    d.push_f32(out.end[0] + out.end[1] + out.end[2] + out.q0.w);
                }
                let (t_ops, f_cnt) = eval_frenet_trig_baseline(pts, &mut pose.spine);
                work += t_ops;
                flips += f_cnt;
                d.push_f32(pose.spine[48][0] + pose.spine[48][5]);
                for span in 0..N_SPANS as i64 {
                    let (chk, divs) = ak17_scalar_oracle_into(16, &gait_tracks, span, span + 1, &mut base_events);
                    work += chk + divs;
                    push_gait_events(&mut d, span, &base_events);
                }
            }
            for s in base_slimes.iter_mut() {
                *s = base_slime_start;
                for _ in 0..4 {
                    let sq = slime_step_baseline_60(
                        &mut s.pos,
                        &mut s.vel_i16,
                        l_rest,
                        v_rest,
                        180.0,
                        1.0 / 240.0,
                        0.0,
                        [0.0, -9.81, 0.0],
                    );
                    work += sq;
                }
                d.push_f32(s.pos[0][1]);
            }
            base_work = work;
            base_frenet_flips = flips;
            d.finish()
        },
        || {
            let mut d = Digest::new();
            let mut work = 0u64;
            let mut drift_max = 0.0f64;
            for (c_idx, pose) in v2_poses.iter_mut().enumerate() {
                for batch in 0..3 {
                    let b = batch * 4;
                    let batch_specs = [specs[b], specs[b + 1], specs[b + 2], specs[b + 3]];
                    let batch_targets = [targets[b], targets[b + 1], targets[b + 2], targets[b + 3]];
                    let (outs, sq) = solve_coxa_planar3_batch4(&batch_specs, &batch_targets);
                    work += sq;
                    for (k, out) in outs.iter().enumerate() {
                        pose.set_limb(b + k, out);
                        d.push_f32(out.end[0] + out.end[1] + out.end[2] + out.q0.w);
                    }
                }
                let (pts, tangents) = &spines[c_idx & 3];
                rmf_scratch.checkpoints = init_checkpoints;
                let (start, dr) = rmf_scratch.eval_from_checkpoint(pts, tangents, dirty_segs[c_idx & 3], [1.0, 0.0, 0.0]);
                v2_checkpoints[c_idx] = rmf_scratch.checkpoints;
                for i in start..=48 {
                    pose.set_spine(i, &rmf_scratch.frames[i], &pts[i]);
                }
                drift_max = drift_max.max(dr);
                // Five square roots a segment: two unit vectors, the reprojection and two drift checks.
                work += (48 - start) as u64 * 5;
                d.push_f32(pose.spine[48][0] + pose.spine[48][5]);

                gait_v2.reset_cursor();
                for span in 0..N_SPANS as i64 {
                    let (cnt, chk) = gait_v2.advance_span(span, span + 1, &mut v2_events).unwrap();
                    work += chk;
                    push_gait_events(&mut d, span, &v2_events[..cnt]);
                }
            }
            for s in v2_slimes.iter_mut() {
                *s = v2_slime_start;
                for _ in 0..4 {
                    let (_vol, sqrts, _rst) = slime_step_v2(
                        s,
                        &rest_pos,
                        l_rest,
                        180.0,
                        1.0 / 240.0,
                        0.0,
                        2.5,
                        false,
                        [0.0, -9.81, 0.0],
                    );
                    work += sqrts;
                }
                d.push_f32(s.pos_local[0][1]);
            }
            v2_work = work;
            max_rmf_drift = drift_max;
            // The first round is the one the medians can spare.
            first_outputs.get_or_insert_with(|| outputs(&v2_poses, &v2_slimes).finish());
            d.finish()
        },
    );

    // Deterministic invariant verification (separate from timing)
    let mut ik_max_err_mm = 0.0f32;
    // The baseline must put knee and foot where v2 does.
    let mut two_bone_err_mm = 0.0f32;
    for batch in 0..3 {
        let b = batch * 4;
        let bs = [specs[b], specs[b + 1], specs[b + 2], specs[b + 3]];
        let bt = [targets[b], targets[b + 1], targets[b + 2], targets[b + 3]];
        let (bo, _) = solve_coxa_planar3_batch4(&bs, &bt);
        for k in 0..4 {
            let so = solve_limb_scalar(&specs[b + k], targets[b + k]);
            let err_mm = v3_len(v3_sub(bo[k].end, so.end)) * 1000.0;
            ik_max_err_mm = ik_max_err_mm.max(err_mm);
            let m6 = solve_two_bone_baseline(&specs[b + k], targets[b + k]);
            for (x, y) in [(m6.p1, bo[k].p1), (m6.p2, bo[k].p2), (m6.end, bo[k].end)] {
                two_bone_err_mm = two_bone_err_mm.max(v3_len(v3_sub(x, y)) * 1000.0);
            }
        }
    }
    let digi_spec = LimbIkSpec {
        l0: 0.65,
        l1: 0.70,
        l2: 0.55,
        kind: 1,
        ..specs[0]
    };
    let wing_spec = LimbIkSpec {
        l0: 0.65,
        l1: 0.70,
        l2: 0.55,
        kind: 2,
        ..specs[0]
    };
    for &sp in &[digi_spec, wing_spec] {
        let o = solve_limb_scalar(&sp, [1.2, -0.35, 0.4]);
        let r_err = v3_len(v3_sub(o.end, [1.2, -0.35, 0.4])) * 1000.0;
        ik_max_err_mm = ik_max_err_mm.max(r_err);
    }
    let collinear_out = solve_coxa_planar3_scalar(&specs[0], [0.0, 5.0, 0.0]);
    let collinear_ok = collinear_out.end[0].is_finite()
        && collinear_out.end[1].is_finite()
        && collinear_out.end[2].is_finite();

    // 30-edge vs 8-quad 0-ULP slime parity + floor-first volume check
    let scalar_f = slime_forces_scalar30(&rest_pos, l_rest, 180.0);
    let mut quad_f = [[0.0f32; 3]; 12];
    for (q_idx, quad) in SLIME_EDGE_QUADS_8.iter().enumerate() {
        let mut d2 = [0.0f32; 4];
        let mut dx = [0.0f32; 4];
        let mut dy = [0.0f32; 4];
        let mut dz = [0.0f32; 4];
        for k in 0..4 {
            let (a, b) = quad[k];
            dx[k] = rest_pos[usize::from(b)][0] - rest_pos[usize::from(a)][0];
            dy[k] = rest_pos[usize::from(b)][1] - rest_pos[usize::from(a)][1];
            dz[k] = rest_pos[usize::from(b)][2] - rest_pos[usize::from(a)][2];
            d2[k] = (dx[k] * dx[k] + dy[k] * dy[k] + dz[k] * dz[k]).max(1e-12);
        }
        let len4 = det_sqrt_f32x4(d2);
        let cap = if q_idx == 7 { 2 } else { 4 };
        for k in 0..cap {
            let (a, b) = quad[k];
            let coeff = 180.0 * (len4[k] - l_rest) / len4[k];
            quad_f[usize::from(a)][0] += coeff * dx[k];
            quad_f[usize::from(a)][1] += coeff * dy[k];
            quad_f[usize::from(a)][2] += coeff * dz[k];
            quad_f[usize::from(b)][0] -= coeff * dx[k];
            quad_f[usize::from(b)][1] -= coeff * dy[k];
            quad_f[usize::from(b)][2] -= coeff * dz[k];
        }
    }
    let slime_zero_ulp = (0..12).all(|i| {
        (0..3).all(|k| canon_zero_f32(quad_f[i][k]).to_bits() == canon_zero_f32(scalar_f[i][k]).to_bits())
    });

    // AK17 bit-exact parity across 64 spans
    let mut gait_check = Ak17PeriodicGaitSoA::compile(16, &gait_tracks).unwrap();
    let mut v2_all = Vec::new();
    for s in 0..N_SPANS {
        let mut buf = [Ak17Event {
            tick: 0,
            limb: 0,
            loaded: false,
            marker: 0,
            loop_idx: 0,
        }; 12];
        let (cnt, _) = gait_check.advance_span(s as i64, (s + 1) as i64, &mut buf).unwrap();
        v2_all.extend_from_slice(&buf[..cnt]);
    }
    let (oracle_all, _, _) = ak17_scalar_oracle(16, &gait_tracks, 0, N_SPANS as i64);
    let ak17_exact = v2_all == oracle_all;

    let min_slime_y = v2_slimes
        .iter()
        .flat_map(|s| s.pos_local.iter().map(|p| p[1]))
        .fold(f32::INFINITY, f32::min);
    let slime_floor_ok = min_slime_y >= 0.0;
    // Every spine matrix, kept or recomputed, must equal that of a full pass bit for bit.
    let rmf_checkpoint_parity = (0..4).all(|c| {
        let (pts, tangents) = &spines[c];
        let mut full = SpineRmfState64::new();
        full.eval_from_checkpoint(pts, tangents, 0, [1.0, 0.0, 0.0]);
        let mut pose = old_pose;
        for i in 0..49 {
            pose.set_spine(i, &full.frames[i], &pts[i]);
        }
        pose.spine == v2_poses[c].spine
    });

    let invariant_ok = ik_max_err_mm < 0.0059
        && collinear_ok
        && max_rmf_drift < 1e-13
        && rmf_checkpoint_parity
        && ak17_exact
        && slime_zero_ulp
        && slime_floor_ok
        && two_bone_err_mm < 0.01
        && first_outputs == Some(outputs(&v2_poses, &v2_slimes).finish());

    let mut dig = outputs(&v2_poses, &v2_slimes);
    for e in &v2_all {
        push_gait_events(&mut dig, 0, std::slice::from_ref(e));
        dig.push_u64(e.loop_idx as u64);
    }
    // One slime step each, counted by lane.
    let v2_sqrts = slime_step_v2(&mut v2_slime_start.clone(), &rest_pos, l_rest, 180.0, 1.0 / 240.0, 0.0, 2.5, true, [0.0; 3]).1;
    let base_sqrts = {
        let mut s = base_slime_start;
        slime_step_baseline_60(&mut s.pos, &mut s.vel_i16, l_rest, v_rest, 180.0, 1.0 / 240.0, 0.0, [0.0; 3])
    };

    KernelResult {
        id: "G14",
        name: "cr1_cr4_creature_ik_rmf_slime_v2",
        subsystem: "D38/CR1-4",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: pct_reduction(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: dig.finish(),
        invariant_ok,
        notes: format!(
            "ik_err={ik_max_err_mm:.4}mm, rmf_drift={max_rmf_drift:.2e}(frenet_flips={base_frenet_flips}->0), ak17_exact={ak17_exact}, slime_0ulp={slime_zero_ulp}, slime_sqrts={v2_sqrts}v{base_sqrts}"
        ),
    }
}

// ============================================================================
// 4. G15 · CR2/CR3 Swarm, AeroFlight, Holden/Pade/SO3 & DeltaVat16/WingSettle
// ============================================================================

impl SwarmClusterProxy24 {
    fn from_world(world_pos: [f64; 3], alive_mask: u16, realm_id: u16, habitat_id: u16) -> Self {
        let cx = det_floor_i64(world_pos[0] / 64.0)
            .clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
        let cz = det_floor_i64(world_pos[2] / 64.0)
            .clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
        let cy = det_floor_i64(world_pos[1] / 256.0).clamp(-128, 127) as i8;
        let lx = det_round_rne_i64((world_pos[0] - (cx as f64) * 64.0) * 16.0)
            .clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
        let ly = det_round_rne_i64((world_pos[1] - (cy as f64) * 256.0) * 16.0)
            .clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
        let lz = det_round_rne_i64((world_pos[2] - (cz as f64) * 64.0) * 16.0)
            .clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
        Self {
            chunk_xz: [cx, cz],
            local_xyz_q4: [lx, ly, lz],
            alive_mask,
            realm_id,
            habitat_id,
            species_and_flags: 1,
            y_band_and_meta: ((cy as u8) as u16) << 8,
            goal_poly_and_vel: 0,
        }
    }

    /// Reconstructs exact `i32` world Q4 coordinates across `±50 km` and `+4.5 km` sky islands.
    #[inline]
    fn to_world_q4_i32(self) -> [i32; 3] {
        let cy = (self.y_band_and_meta >> 8) as u8 as i8;
        [
            i32::from(self.chunk_xz[0]) * 1024 + i32::from(self.local_xyz_q4[0]),
            i32::from(cy) * 4096 + i32::from(self.local_xyz_q4[1]),
            i32::from(self.chunk_xz[1]) * 1024 + i32::from(self.local_xyz_q4[2]),
        ]
    }
}

/// Legacy `SwarmClusterProxy16` negative control (overflows `i16` Q4 beyond `±2,047.9375 m`).
fn legacy_cluster_proxy16_overflows(world_pos: [f64; 3]) -> bool {
    world_pos[0].abs() > 2047.9375 || world_pos[1].abs() > 2047.9375 || world_pos[2].abs() > 2047.9375
}

/// Swarm units keep apart inside this distance.
const SEPARATION_RADIUS_M: f32 = 1.0;
/// Units that one unit may look at in a tick of the v2 hash.
const SEPARATION_VISIT_CAP: usize = 64;

#[inline]
fn separation(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let d = v3_sub(a, b);
    let d2 = v3_dot(d, d);
    if d2 >= SEPARATION_RADIUS_M * SEPARATION_RADIUS_M {
        return [0.0; 3];
    }
    v3_scale(d, 1.0 / (d2 + 0.04))
}

/// The baseline's uniform grid: 1 m cells over the 32 m around the cluster, sorted by counting.
struct UnitGrid1m {
    start: [u16; 32 * 32 + 1],
    order: Vec<u16>,
}

impl UnitGrid1m {
    #[inline]
    fn cell(p: f32) -> usize {
        // Translate the integer, not the float. Adding 16 first can round
        // 1-eps up to 1 and put two points less than 1 m apart two cells apart.
        (det_floor_i32(p).clamp(-16, 15) + 16) as usize
    }

    fn fill(&mut self, units: &[SwarmInstancePrefix24]) {
        self.start.fill(0);
        for u in units {
            self.start[Self::cell(u.rel_pos[2]) * 32 + Self::cell(u.rel_pos[0]) + 1] += 1;
        }
        for c in 0..32 * 32 {
            self.start[c + 1] += self.start[c];
        }
        // `start` keeps the first unit of each cell. `next` moves forward while the cells fill.
        self.order.resize(units.len(), 0);
        let mut next = self.start;
        for (i, u) in units.iter().enumerate() {
            let c = Self::cell(u.rel_pos[2]) * 32 + Self::cell(u.rel_pos[0]);
            self.order[usize::from(next[c])] = i as u16;
            next[c] += 1;
        }
    }

    /// Separation of unit `i` and the pairs tested.
    fn separation_of(&self, units: &[SwarmInstancePrefix24], i: usize) -> ([f32; 3], u64) {
        let p = units[i].rel_pos;
        let (cx, cz) = (Self::cell(p[0]), Self::cell(p[2]));
        let (mut sum, mut tests) = ([0.0; 3], 0);
        for z in cz.saturating_sub(1)..=(cz + 1).min(31) {
            let row = usize::from(self.start[z * 32 + cx.saturating_sub(1)])..usize::from(self.start[z * 32 + (cx + 1).min(31) + 1]);
            for &j in &self.order[row] {
                if usize::from(j) != i {
                    sum = v3_add(sum, separation(p, units[usize::from(j)].rel_pos));
                    tests += 1;
                }
            }
        }
        (sum, tests)
    }
}

/// Historical 64-visit control.
#[cfg(test)]
struct SwarmHash2m {
    head: [u16; 256],
    next: Vec<u16>,
}

#[cfg(test)]
impl SwarmHash2m {
    #[inline]
    fn cell(p: f32) -> usize {
        det_floor_i32((p + 16.0) * 0.5).clamp(0, 15) as usize
    }

    fn fill(&mut self, units: &[SwarmInstancePrefix24]) {
        self.head.fill(u16::MAX);
        self.next.resize(units.len(), u16::MAX);
        for (i, u) in units.iter().enumerate() {
            let c = Self::cell(u.rel_pos[2]) * 16 + Self::cell(u.rel_pos[0]);
            self.next[i] = self.head[c];
            self.head[c] = i as u16;
        }
    }

    /// Separation of unit `i`, the pairs tested, and whether the visit cap left some out.
    fn separation_of(&self, units: &[SwarmInstancePrefix24], i: usize) -> ([f32; 3], u64, bool) {
        let p = units[i].rel_pos;
        let (cx, cz) = (Self::cell(p[0]), Self::cell(p[2]));
        let (mut sum, mut tests) = ([0.0; 3], 0);
        for z in cz.saturating_sub(1)..=(cz + 1).min(15) {
            for x in cx.saturating_sub(1)..=(cx + 1).min(15) {
                let mut j = self.head[z * 16 + x];
                while j != u16::MAX {
                    if usize::from(j) != i {
                        if tests == SEPARATION_VISIT_CAP {
                            return (sum, tests as u64, true);
                        }
                        sum = v3_add(sum, separation(p, units[usize::from(j)].rel_pos));
                        tests += 1;
                    }
                    j = self.next[usize::from(j)];
                }
            }
        }
        (sum, tests as u64, false)
    }
}

/// Same row-major 2 m cells and descending slot order as the linked hash.
/// The two high bits record the occupied 1 m quadrant for the half-stencil.
/// Scratch is a 514-byte index and one u16 per unit, allocated before the tick.
struct SwarmPairs {
    start: [u16; 257],
    order: Vec<u16>,
}

#[derive(Debug, PartialEq, Eq)]
enum PairRefusal {
    BadInput,
    NeedGrant { pairs: usize, over_cap: usize },
}

impl SwarmPairs {
    const MAX_UNITS: usize = 2048;
    const SLOT: u16 = (1 << 11) - 1;
    const EAST: u16 = 1 << 14;
    const SOUTH: u16 = 1 << 15;

    /// Count all 3x3 candidate pairs before touching output. The ordinary
    /// grant is n*64/2. A crowded cell must be admitted as a whole or deferred,
    /// never publish the first 64 hits. The upper bound is n*(n-1)/2.
    fn separate(
        &mut self,
        units: &[SwarmInstancePrefix24],
        scratch: &mut [SwarmInstancePrefix24],
        grant: usize,
    ) -> Result<(usize, usize), PairRefusal> {
        let n = units.len();
        if n > Self::MAX_UNITS || self.order.len() < n || scratch.len() < n {
            return Err(PairRefusal::BadInput);
        }
        self.start.fill(0);
        let index = |p: [f32; 3]| {
            let (x, z) = (UnitGrid1m::cell(p[0]), UnitGrid1m::cell(p[2]));
            ((z >> 1) * 16 + (x >> 1), (x as u16 & 1) << 14 | (z as u16 & 1) << 15)
        };
        for (u, key) in units.iter().zip(&mut self.order) {
            if !u.rel_pos.iter().all(|v| v.is_finite()) {
                return Err(PairRefusal::BadInput);
            }
            let (c, quadrant) = index(u.rel_pos);
            self.start[c + 1] += 1;
            *key = quadrant | c as u16;
        }
        // A sector holds at most 2,048 units, so each partial sum fits
        // u16 even with a single occupied cell.
        let mut prefix = 0u16;
        for c in 1..=256 {
            prefix += self.start[c];
            self.start[c] = prefix;
        }
        let mut pairs = 0;
        let mut over_cap = 0;
        for c in 0usize..256 {
            let count = usize::from(self.start[c + 1] - self.start[c]);
            if count == 0 {
                continue;
            }
            let left = c - usize::from(c & 15 != 0);
            let right = c + 1 + usize::from(c & 15 != 15);
            let mut neighbours = usize::from(self.start[right] - self.start[left]) - 1;
            if c >= 16 {
                neighbours += usize::from(self.start[right - 16] - self.start[left - 16]);
            }
            if c < 240 {
                neighbours += usize::from(self.start[right + 16] - self.start[left + 16]);
            }
            pairs += count * neighbours;
            over_cap += count * usize::from(neighbours > SEPARATION_VISIT_CAP);
        }
        pairs /= 2;
        if pairs > grant {
            return Err(PairRefusal::NeedGrant { pairs, over_cap });
        }

        // The eventual draw list is private scratch until partitioning.
        // Stash the reverse scatter order in a disjoint u16 of that list,
        // so each position is converted to cell coordinates only once.
        for (i, &key) in self.order[..n].iter().enumerate() {
            let end = &mut self.start[usize::from(key & 255) + 1];
            *end -= 1;
            scratch[usize::from(*end)].tint = (key & (Self::EAST | Self::SOUTH)) | i as u16;
            scratch[i].rel_pos = [0.0; 3];
        }
        self.start.copy_within(1.., 0);
        self.start[256] = n as u16;

        // The later endpoint receives earlier contributions in canonical
        // order, then visits its own suffix. Prune only cells separated by
        // >=1 m, including clamped edge cells. No floats are reassociated.
        let mut tests = 0;
        let start = |c: usize| usize::from(self.start[c]);
        for c in 0usize..256 {
            let end = start(c + 1);
            for at in start(c)..end {
                let key = scratch[at].tint;
                let i = usize::from(key & Self::SLOT);
                let p = units[i].rel_pos;
                let mut sum = scratch[i].rel_pos;
                let mut visit = |from: usize, to: usize| {
                    tests += to - from;
                    for pos in from..to {
                        let j = usize::from(scratch[pos].tint & Self::SLOT);
                        let d = v3_sub(p, units[j].rel_pos);
                        let d2 = v3_dot(d, d);
                        if d2 < SEPARATION_RADIUS_M * SEPARATION_RADIUS_M {
                            let f = v3_scale(d, 1.0 / (d2 + 0.04));
                            sum = v3_add(sum, f);
                            scratch[j].rel_pos = v3_sub(scratch[j].rel_pos, f);
                        }
                    }
                };
                let east = usize::from(key & Self::EAST != 0 && c & 15 != 15);
                visit(at + 1, start(c + 1 + east));
                if key & Self::SOUTH != 0 && c < 240 {
                    let west = usize::from(key & Self::EAST == 0 && c & 15 != 0);
                    visit(start(c + 16 - west), start(c + 17 + east));
                }
                scratch[i].rel_pos = sum;
            }
        }
        debug_assert!(tests <= pairs);
        Ok((tests, over_cap))
    }
}

/// The collision bodies of the 16 units nearest to the player. A unit gets one inside 2.5 m and keeps
/// it until it is more than 2.85 m away or the list ends before it.
#[derive(Clone, Copy, Debug, Default)]
struct ProxyRing16 {
    /// Index in the unit list plus one, 0 for a free body. Units must keep their places in the list: a body
    /// follows the place.
    owners: [u64; 16],
    pos: [[f32; 3]; 16],
    vel: [[f32; 3]; 16],
}

impl ProxyRing16 {
    fn update(&mut self, units: &[SwarmInstancePrefix24], unit_vel: &[[f32; 3]], player: [f32; 3]) {
        let dist_sq = |i: usize| {
            let d = v3_sub(units[i].rel_pos, player);
            v3_dot(d, d)
        };
        let mut free = 0usize;
        for k in 0..16 {
            if self.owners[k] != 0 {
                let i = (self.owners[k] - 1) as usize;
                if i < units.len() && dist_sq(i) <= 2.85 * 2.85 {
                    self.pos[k] = units[i].rel_pos;
                    self.vel[k] = unit_vel[i];
                    continue;
                }
                self.owners[k] = 0;
            }
            // A free body rests, so whoever takes it starts without the last owner's speed.
            self.vel[k] = [0.0; 3];
            free += 1;
        }
        // The nearest units without a body, by distance and then by index.
        let mut nearest = [(f32::INFINITY, u64::MAX); 16];
        for i in 0..units.len() {
            let entry = (dist_sq(i), i as u64 + 1);
            if free == 0 || entry.0 > 2.5 * 2.5 || entry.0 >= nearest[free - 1].0 || self.owners.contains(&entry.1) {
                continue;
            }
            let at = nearest[..free].partition_point(|n| n.0 <= entry.0);
            nearest[at..free].rotate_right(1);
            nearest[at] = entry;
        }
        let mut candidates = nearest[..free].iter().filter(|n| n.1 != u64::MAX);
        for k in 0..16 {
            if self.owners[k] == 0 {
                let Some(&(_, id)) = candidates.next() else { return };
                self.owners[k] = id;
                self.pos[k] = units[(id - 1) as usize].rel_pos;
            }
        }
    }
}

fn build_exp_alt_lut() -> [f32; 64] {
    let mut lut = [0.0f32; 64];
    for (i, slot) in lut.iter_mut().enumerate() {
        let y = -500.0 + (i as f32) * (6500.0 / 63.0);
        *slot = det_exp_f32(-y / 8500.0);
    }
    lut
}

#[inline]
fn sample_alt_rho(lut: &[f32; 64], y: f32, vacuum: bool) -> f32 {
    if vacuum {
        return 0.0;
    }
    let y_eff = y.clamp(-500.0, 6000.0);
    let u = (y_eff + 500.0) * (63.0 / 6500.0);
    let i0 = (det_floor_i32(u) as usize).min(62);
    let f = u - (i0 as f32);
    1.225 * (lut[i0] + (lut[i0 + 1] - lut[i0]) * f)
}

/// What the rider or the creature's mind asks of the wings.
#[derive(Clone, Copy, Debug)]
struct FlightInput {
    /// Roll right, yaw left and nose up, each -1..=1.
    stick: [f32; 3],
    /// 1 for open wings, 0 for wings tucked in a dive.
    wing_open: f32,
}

const GLIDE: FlightInput = FlightInput { stick: [0.0; 3], wing_open: 1.0 };

/// The angle of attack where the wing stalls (24 degrees), and where the flow is attached again (20).
const STALL_ALPHA: f32 = 0.418_879_02;
const REATTACH_ALPHA: f32 = 0.349_065_85;
const HALF_PI: f32 = 1.570_796_4;
const FLIGHT_STALLED: u16 = 1;

/// Lift and drag coefficients, each a cubic in `alpha` up to the stall and another from there to 90
/// degrees. Lift peaks at the stall and is gone when the wing meets the air flat.
fn lift_drag_coefficients(alpha: f32) -> (f32, f32) {
    let a = det_abs_f32(alpha);
    let u = a / STALL_ALPHA;
    let (lift, drag) = if u <= 1.0 {
        (1.2 * 0.5 * u * (3.0 - u * u), 0.02 + 0.10 * u * u)
    } else {
        let t = ((a - STALL_ALPHA) / (HALF_PI - STALL_ALPHA)).min(1.0);
        let s = t * t * (3.0 - 2.0 * t);
        (1.2 * (1.0 - s), 0.12 + 1.08 * s)
    };
    (if alpha < 0.0 { -lift } else { lift }, drag)
}

/// `SimWindProfile32` sample in m/s: the shear product in `i32`, clamped to 127.99 m/s.
#[inline]
fn sheared_wind(wind_q8: [i16; 3], shear_q8: i16) -> [f32; 3] {
    wind_q8.map(|w| ((i32::from(w) * i32::from(shear_q8)) >> 8).clamp(-32_765, 32_765) as f32 / 256.0)
}

/// Semi-implicit flight step in air of density `rho`: lift across the relative wind, drag along it, and
/// torques that turn the nose into it. The aerodynamic part never adds relative speed. Returns whether
/// the state is still finite and below 220 m/s.
fn aero_flight_step(
    att: &mut FlightAttitudeState24,
    pos_y: &mut f32,
    vel: &mut [f32; 3],
    input: &FlightInput,
    rho: f32,
    wind: [f32; 3],
    in_water: bool,
    dt: f32,
) -> bool {
    const WING_AREA_PER_KG: f32 = 0.02;
    const INV_INERTIA: f32 = 0.025;
    const DAMPING: f32 = 0.45;
    const OMEGA_MAX: f32 = 12.0;
    const TRIM_ALPHA: f32 = 0.1;

    let mut q_body = Quat { x: att.quat[0], y: att.quat[1], z: att.quat[2], w: att.quat[3] };
    let v_rel = v3_sub(*vel, wind);
    let speed = v3_len(v_rel);
    let q = 0.5 * rho * v3_dot(v_rel, v_rel);
    let mut torque = [0.0f32; 3];
    if speed > 1e-3 && q > 0.0 {
        let inverse = Quat { x: -q_body.x, y: -q_body.y, z: -q_body.z, w: q_body.w };
        let v_body = inverse.rotate(v_rel);
        let alpha = det_atan2_f32(-v_body[1], v_body[0]);
        let slip = v_body[2] / speed;

        let limit = if att.stall_flags & FLIGHT_STALLED == 0 { STALL_ALPHA } else { REATTACH_ALPHA };
        let stalled = det_abs_f32(alpha) > limit;
        att.stall_flags = if stalled { FLIGHT_STALLED } else { 0 };
        // A stalled wing ignores the stick: the nose drops until the flow is attached again.
        let pitch = if stalled { if alpha > 0.0 { -1.0 } else { 1.0 } } else { 0.5 * input.stick[2] };
        torque = [
            q * (0.5 * input.stick[0] - 0.3 * slip),
            q * (0.3 * input.stick[1] - 1.8 * slip),
            q * (pitch - 1.8 * (alpha - TRIM_ALPHA)),
        ];

        let (c_lift, c_drag) = lift_drag_coefficients(alpha);
        let per_tick = q * WING_AREA_PER_KG * dt;
        let most = 0.85 * speed;
        let across = v3_cross(q_body.rotate([0.0, 0.0, 1.0]), v_rel);
        let across_len = v3_len(across);
        let mut v_new = v_rel;
        if across_len > 1e-3 * speed {
            let lift = (per_tick * c_lift * input.wing_open).clamp(-most, most);
            v_new = v3_add(v_new, v3_scale(across, lift / across_len));
        }
        // Lift only turns the velocity, so the old speed is restored. Drag takes at most 85% of it, the
        // `HI3` clamp for the entry into water 816 times as dense as air.
        let drag = (per_tick * (0.02 + (c_drag - 0.02) * input.wing_open)).min(most);
        v_new = v3_scale(v_new, (speed - drag) / v3_len(v_new));
        *vel = v3_add(v_new, wind);
    }
    vel[1] -= 9.81 * dt * if in_water { 0.1 } else { 1.0 };
    *pos_y += vel[1] * dt;

    let damping = 1.0 + dt * DAMPING * q * INV_INERTIA;
    let mut omega = [0.0f32; 3];
    for k in 0..3 {
        let w = f32::from(att.omega_q8[k]) / 256.0;
        omega[k] = ((w + dt * torque[k] * INV_INERTIA) / damping).clamp(-OMEGA_MAX, OMEGA_MAX);
        att.omega_q8[k] = det_round_rne_i32(omega[k] * 256.0) as i16;
    }
    // quat + quat * omega * dt / 2, for a turn rate about the body axes.
    let v = [q_body.x, q_body.y, q_body.z];
    let half = v3_scale(omega, 0.5 * dt);
    let turned = v3_add(v, v3_add(v3_scale(half, q_body.w), v3_cross(v, half)));
    q_body.w -= v3_dot(v, half);
    let norm = 1.0 / det_sqrt_f32(v3_dot(turned, turned) + q_body.w * q_body.w);
    att.quat = [turned[0] * norm, turned[1] * norm, turned[2] * norm, q_body.w * norm];

    vel.iter().chain(&att.quat).all(|x| x.is_finite()) && v3_len(*vel) <= 220.0
}

/// [`aero_flight_step`] with the density from the altitude table.
fn aero_flight_step_v2(
    att: &mut FlightAttitudeState24,
    pos_y: &mut f32,
    vel: &mut [f32; 3],
    input: &FlightInput,
    exp_lut: &[f32; 64],
    wind_q8: [i16; 3],
    shear_q8: i16,
    in_water: bool,
    vacuum: bool,
    dt: f32,
) -> bool {
    let rho = if in_water { 1000.0 } else { sample_alt_rho(exp_lut, *pos_y, vacuum) };
    let wind = if vacuum { [0.0; 3] } else { sheared_wind(wind_q8, shear_q8) };
    aero_flight_step(att, pos_y, vel, input, rho, wind, in_water, dt)
}

/// Bind-precomputed affine `(M^k, B_k)` Holden saddle matrices for `k = 1..=4`.
#[derive(Clone, Copy, Debug)]
struct HoldenAffineTable4 {
    m: [[[f32; 2]; 2]; 4],
    b: [[[f32; 2]; 2]; 4],
}

impl HoldenAffineTable4 {
    fn build(omega: f32, dt: f32) -> Self {
        let e = det_exp_f32(-omega * dt);
        let a = e * (1.0 + omega * dt);
        let c = e * dt;
        let m1 = [[a, c], [-omega * omega * dt * e, e * (1.0 - omega * dt)]];
        // Input map for ramp target x_t(n) = x0 + n * dt * v_t:
        // exact propagation over k steps satisfies s_k = M1^k s_0 + (T1^k - M1^k) [x0, v_t]^T,
        // where T1^k = [[1, k*dt], [0, 1]], so B_k[0][1] = k*dt - M_k[0][1] (steady-state ramp invariant!).
        let b1 = [[1.0 - m1[0][0], dt - m1[0][1]], [-m1[1][0], 1.0 - m1[1][1]]];
        let mut m = [m1; 4];
        let mut b = [b1; 4];
        for k in 1..4 {
            let mp = m[k - 1];
            let mk = [
                [
                    m1[0][0] * mp[0][0] + m1[0][1] * mp[1][0],
                    m1[0][0] * mp[0][1] + m1[0][1] * mp[1][1],
                ],
                [
                    m1[1][0] * mp[0][0] + m1[1][1] * mp[1][0],
                    m1[1][0] * mp[0][1] + m1[1][1] * mp[1][1],
                ],
            ];
            let k_dt = ((k + 1) as f32) * dt;
            let bk = [
                [1.0 - mk[0][0], k_dt - mk[0][1]],
                [-mk[1][0], 1.0 - mk[1][1]],
            ];
            m[k] = mk;
            b[k] = bk;
        }
        Self { m, b }
    }

    // k = 1 ramp invariant: b[0][0][1] = dt - m[0][0][1]
    #[inline]
    fn dt(&self) -> f32 {
        self.b[0][0][1] + self.m[0][0][1]
    }

    #[inline]
    fn step_k(&self, k: usize, s: [f32; 2], target_x: f32, target_v: f32) -> [f32; 2] {
        let (mut s, mut k, mut target_x) = (s, k, target_x);
        while k > 4 {
            s = self.step_k(4, s, target_x, target_v);
            target_x += 4.0 * self.dt() * target_v;
            k -= 4;
        }
        if k == 0 {
            return s;
        }
        let idx = k - 1;
        let mk = self.m[idx];
        let bk = self.b[idx];
        [
            mk[0][0] * s[0] + mk[0][1] * s[1] + bk[0][0] * target_x + bk[0][1] * target_v,
            mk[1][0] * s[0] + mk[1][1] * s[1] + bk[1][0] * target_x + bk[1][1] * target_v,
        ]
    }
}

/// The same critically damped spring for a time `t` in closed form, with one exponential.
fn holden_exact(omega: f32, t: f32, s: [f32; 2], target_x: f32, target_v: f32) -> [f32; 2] {
    let e = det_exp_f32(-omega * t);
    let (x, v) = (s[0] - target_x, s[1] - target_v);
    [
        target_x + t * target_v + e * ((1.0 + omega * t) * x + t * v),
        target_v + e * ((1.0 - omega * t) * v - omega * omega * t * x),
    ]
}

/// Longest rein in chords. Within it and up to 60 degrees of slope the Padé error is below 0.505 mm on
/// a 1 m chord. A longer rein is drawn at this length.
const REIN_MAX_SLACK: f32 = 1.45;

/// Let z solve sinh(z)/z = sqrt(L²-dy²)/|dx|. Then the old midpoint
/// expression simplifies to -(dy + L*tanh(z/2))/2. This avoids subtracting
/// nearly equal coshes and does not divide by a vanishing z. Keep the chord
/// and slack in f64, including the comparison for a taut rein.
#[inline]
fn eval_catenary_pade_mid(dx: f32, dy: f32, rope_len: f32) -> f32 {
    if !dx.is_finite() || !dy.is_finite() || !rope_len.is_finite() {
        return 0.0;
    }
    let (x, y) = (f64::from(dx).abs(), f64::from(dy));
    let chord = det_sqrt_f64(x * x + y * y);
    let len = f64::from(rope_len).min(f64::from(REIN_MAX_SLACK) * chord);
    if len <= chord {
        return -0.5 * dy;
    }
    if x < 1e-4 {
        // D38's deterministic vertical frame, not a horizontal parameterization.
        return (-0.5 * (y + (len - chord))) as f32;
    }
    let r = det_sqrt_f64((len - y) * (len + y)) / x;
    let half_tanh = if y * y <= 3.0 * x * x {
        // Invert the [3/2] approximation for w=z², using the cancellation-free
        // root. On this branch r <= 2.326 and 0 <= z/2 < 1.22.
        let a = 551.0 / 166_320.0 - r * (5.0 / 11_088.0);
        let b = 53.0 / 396.0 + r * (13.0 / 396.0);
        let t = (r - 1.0).max(0.0);
        let w = 2.0 * t / (b + det_sqrt_f64(b * b + 4.0 * a * t));
        let q = 0.25 * w;
        // [5/4] Padé for tanh(z/2).
        det_sqrt_f64(q) * (945.0 + q * (105.0 + q)) / (945.0 + q * (420.0 + 15.0 * q))
    } else {
        // Above 60 degrees the small-z inverse can have a negative
        // discriminant. Bracket the increasing sinhc instead. Even at
        // |dx|=1e-4 and L=f32::MAX, sinh(128)/128 exceeds r.
        let (mut lo, mut hi) = (0.0, 128.0);
        for _ in 0..48 {
            let z = (lo + hi) * 0.5;
            if det_sinh_f64(z) < z * r {
                lo = z;
            } else {
                hi = z;
            }
        }
        let e = det_exp_f64(-0.5 * (lo + hi));
        (1.0 - e) / (1.0 + e)
    };
    (-0.5 * (y + len * half_tanh)) as f32
}

/// Exact `f64` `cosh`/`sinh` Newton-Raphson catenary oracle (for baseline & parity check).
fn eval_catenary_oracle_f64(dx: f64, dy: f64, rope_len: f64) -> (f64, u64) {
    let s_l2 = det_sqrt_f64((rope_len * rope_len - dy * dy).max(1e-12));
    let r = s_l2 / dx;
    let mut z = det_sqrt_f64((6.0 * (r - 1.0)).max(1e-12));
    let mut trigs = 0u64;
    // Newton doubles its digits each step, and four or five steps are enough.
    for _ in 0..16 {
        let sh = det_sinh_f64(z);
        let ch = det_cosh_f64(z);
        trigs += 2;
        let f = sh / z - r;
        let df = (z * ch - sh) / (z * z);
        z -= f / df;
        if det_abs_f64(f / df) < 1e-12 * z {
            break;
        }
    }
    let a = dx / (2.0 * z);
    let cosh_xc = rope_len / s_l2;
    let sinh_xc = dy / s_l2;
    let y_mid = a * (cosh_xc - (det_cosh_f64(z) * cosh_xc + det_sinh_f64(z) * sinh_xc));
    (y_mid, trigs + 2)
}

#[derive(Clone, Copy, Debug)]
struct SignedAxisPerm {
    axes: [usize; 3],
    signs: [i32; 3],
}

impl SignedAxisPerm {
    #[inline]
    fn apply_vec(self, v: [i32; 3]) -> [i32; 3] {
        [
            self.signs[0] * v[self.axes[0]],
            self.signs[1] * v[self.axes[1]],
            self.signs[2] * v[self.axes[2]],
        ]
    }

    #[inline]
    fn is_proper_so3(self) -> bool {
        let c0 = self.apply_vec([1, 0, 0]);
        let c1 = self.apply_vec([0, 1, 0]);
        let c2 = self.apply_vec([0, 0, 1]);
        let det = c0[0] * (c1[1] * c2[2] - c1[2] * c2[1])
            - c0[1] * (c1[0] * c2[2] - c1[2] * c2[0])
            + c0[2] * (c1[0] * c2[1] - c1[1] * c2[0]);
        det == 1
    }
}

fn enumerate_48_signed_perms() -> [SignedAxisPerm; 48] {
    const AXES_PERMS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let mut out = [SignedAxisPerm {
        axes: [0, 1, 2],
        signs: [1, 1, 1],
    }; 48];
    let mut idx = 0usize;
    for axes in AXES_PERMS {
        for s in 0..8 {
            let signs = [
                if (s & 1) == 0 { 1 } else { -1 },
                if (s & 2) == 0 { 1 } else { -1 },
                if (s & 4) == 0 { 1 } else { -1 },
            ];
            out[idx] = SignedAxisPerm { axes, signs };
            idx += 1;
        }
    }
    out
}

/// `DeltaVat16` holds 224 vertices in 48 columns. Each chunk of 8 columns has one anchor of 224 words and
/// 7 delta columns of 112 words, and 6 chunks are 6,048 of the 6,144 words before the bone rows.
const VAT_VERTS: usize = 224;
const VAT_COLUMNS: usize = 48;
const VAT_CHUNK_WORDS: usize = VAT_VERTS + 7 * (VAT_VERTS / 2);
const CR3_BANK_WORDS: usize = 12_288;
const CR3_BONE_WORDS: usize = 6_144;
const _: () = assert!(VAT_CHUNK_WORDS == 1_008 && VAT_COLUMNS / 8 * VAT_CHUNK_WORDS <= CR3_BANK_WORDS - CR3_BONE_WORDS);

#[inline]
fn deltavat16_anchor_offset(col: usize, vert_idx: usize) -> usize {
    col / 8 * VAT_CHUNK_WORDS + vert_idx.min(VAT_VERTS - 1)
}

/// Word of a delta column (`col % 8 != 0`). Two vertices share it.
#[inline]
fn deltavat16_delta_offset(col: usize, vert_idx: usize) -> usize {
    col / 8 * VAT_CHUNK_WORDS + VAT_VERTS + (col % 8 - 1) * (VAT_VERTS / 2) + (vert_idx.min(VAT_VERTS - 1) >> 1)
}

/// Pack 48 columns of `verts` positions in 0..=1 into the first half of a bank. `at(col, vert)` is the
/// position.
fn cook_deltavat16(verts: usize, at: impl Fn(usize, usize) -> [f32; 3]) -> Result<Vec<u32>, &'static str> {
    cook_vat_moving(verts, at, &[])
}

fn cook_vat_moving(
    verts: usize, at: impl Fn(usize, usize) -> [f32; 3], held: &[bool],
) -> Result<Vec<u32>, &'static str> {
    if verts > VAT_VERTS {
        return Err("more than 224 vertices");
    }
    let mut bank = vec![0u32; CR3_BANK_WORDS];
    for col in 0..VAT_COLUMNS {
        for v in 0..verts {
            if !held.is_empty() && held[v] { continue; }
            // The opt-in cook has an immutable sample bank. Reuse its quantized anchor
            // exactly, avoiding seven repeated RNE conversions per component and chunk.
            let anchor = if !held.is_empty() && col % 8 != 0 {
                let word = bank[deltavat16_anchor_offset(col, v)];
                [word & 1023, (word >> 10) & 1023, (word >> 20) & 1023]
            } else {
                at(col / 8 * 8, v).map(|x| det_round_rne_i32(x * 1023.0).clamp(0, 1023) as u32)
            };
            if col % 8 == 0 {
                bank[deltavat16_anchor_offset(col, v)] = anchor[0] | anchor[1] << 10 | anchor[2] << 20;
                continue;
            }
            let p = at(col, v);
            let mut half = 0u32;
            for (k, (steps, shift)) in [(31.0f32, 0), (63.0, 5), (31.0, 11)].into_iter().enumerate() {
                let x = ((p[k] - anchor[k] as f32 / 1023.0) / 0.25 + 0.5) * steps;
                if x < -0.5 || x > steps + 0.5 {
                    return Err("a vertex moves too far from its anchor");
                }
                half |= (det_round_rne_i32(x).clamp(0, steps as i32) as u32) << shift;
            }
            bank[deltavat16_delta_offset(col, v)] |= half << ((v & 1) * 16);
        }
    }
    Ok(bank)
}

// Mode 3 is a whole-bank opt-in. Only a vertex identical across all 48 columns can
// borrow its own six otherwise redundant anchor words. No new offsets or runtime table.
const VAT_HOLD: u8 = 3;
const HOLD_GRID: u32 = 1;
const HOLD_FLOAT: u32 = 2;
const HOLD_BITS: u32 = 0x3fff_ffff;

fn cook_vat_hold(verts: usize, samples: &[[f32; 3]], enabled: bool) -> Result<(u8, Vec<u32>), &'static str> {
    // Half stationary is the least dense passing fixture. The isolated-vertex control
    // is slower, so preserve the legacy words below that threshold.
    cook_vat_candidate(verts, samples, enabled, verts.div_ceil(2))
}

fn cook_vat_candidate(
    verts: usize, samples: &[[f32; 3]], enabled: bool, min_held: usize,
) -> Result<(u8, Vec<u32>), &'static str> {
    if verts == 0 || verts > VAT_VERTS || samples.len() != VAT_COLUMNS * verts {
        return Err("invalid VAT shape");
    }
    let at = |col: usize, v: usize| samples[col * verts + v];
    if !enabled { return Ok((1, cook_deltavat16(verts, at)?)); }
    // Compare all lanes as unsigned words. Accept both zero signs, or positive normal
    // values through 1.0 inclusive. This also rejects nonfinite samples before quantization.
    let invalid = samples.as_flattened().iter().fold(0u32, |bad, x| {
        let bits = x.to_bits();
        bad | u32::from(bits & 0x7fff_ffff != 0 && !(f32::MIN_POSITIVE.to_bits()..=1.0f32.to_bits()).contains(&bits))
    });
    if invalid != 0 {
        return Err("VAT needs finite normalized inputs without subnormals");
    }
    let mut held = [false; VAT_VERTS];
    for v in 0..verts { held[v] = (1..VAT_COLUMNS).all(|col| at(col, v) == at(0, v)); }
    if held.iter().filter(|&&yes| yes).count() < min_held {
        return Ok((1, cook_vat_moving(verts, at, &[false; VAT_VERTS])?));
    }
    let mut bank = cook_vat_moving(verts, at, &held)?;
    for v in 0..verts {
        if !held[v] { continue; }
        let p = samples[v].map(canon_zero_f32);
        let q = p.map(|x| (x * 1024.0) as u32);
        let grid = (0..3).all(|i| q[i] < 1024 && q[i] as f32 / 1024.0 == p[i]);
        for chunk in 0..VAT_COLUMNS / 8 {
            let word = if grid {
                HOLD_GRID << 30 | q[0] | q[1] << 10 | q[2] << 20
            } else {
                // The upper two bits of each nonnegative f32 <= 1.0 are zero.
                HOLD_FLOAT << 30 | p[chunk % 3].to_bits()
            };
            bank[deltavat16_anchor_offset(chunk * 8, v)] = word;
        }
    }
    Ok((VAT_HOLD, bank))
}

fn supports_vat_mode(mode: u8, hold_enabled: bool) -> bool {
    matches!(mode, 1 | 2) || hold_enabled && mode == VAT_HOLD
}

/// Admit all used descriptors together, before exposing a single word. An old reader
/// rejects mode 3. Adjacent VAT clips must never reinterpret a held vertex as a delta.
fn admit_vat_hold(
    bank: &[u32], verts: usize, clips: &[SwarmClipDesc8], hold_enabled: bool,
) -> Result<(), &'static str> {
    if bank.len() != CR3_BANK_WORDS || verts == 0 || verts > VAT_VERTS || !(1..=16).contains(&clips.len()) {
        return Err("invalid held VAT bank");
    }
    for c in clips {
        if !supports_vat_mode(c.vert_mode, hold_enabled) || c.vert_mode != VAT_HOLD {
            return Err("unsupported or mixed VAT mode");
        }
        if c.flags & !1 != 0 || c.frame_count == 0 || c.start_col as usize + c.frame_count as usize > VAT_COLUMNS {
            return Err("invalid clip interval");
        }
        for shift in [0, 10, 20] {
            let extent = ((c.aabb_scale_pad >> shift) & 1023) << (c.aabb_scale_pad >> 30);
            if extent == 0 || extent * 100 > 799 * 1024 { return Err("invalid clip extent"); }
        }
    }
    for v in 0..verts {
        let first = bank[v];
        let tag = first >> 30;
        for chunk in 0..VAT_COLUMNS / 8 {
            let anchor = bank[deltavat16_anchor_offset(chunk * 8, v)];
            if anchor >> 30 != tag || tag == 3 { return Err("invalid or mixed hold tags"); }
            if tag == 0 { continue; }
            if tag == HOLD_GRID {
                if anchor != first { return Err("changed grid position"); }
            } else {
                let p = f32::from_bits(anchor & HOLD_BITS);
                if p > 1.0 || p.is_subnormal() || anchor != bank[deltavat16_anchor_offset(chunk % 3 * 8, v)] {
                    return Err("invalid held float position");
                }
            }
            for col in chunk * 8 + 1..chunk * 8 + 8 {
                if (bank[deltavat16_delta_offset(col, v)] >> (16 * (v & 1))) & 0xffff != 0 {
                    return Err("nonzero held delta");
                }
            }
        }
    }
    Ok(())
}

/// Decodes linear `G2 @2` `DeltaVat16` (`U5_6_5` 2 verts/u32 + `RGB10A2` anchors every 8 columns).
#[inline]
fn decode_deltavat16_vertex(
    bank: &[u32],
    clip: SwarmClipDesc8,
    phase: u16,
    vert_idx: usize,
) -> [f32; 3] {
    let t = ((phase as f32) / 65536.0) * (clip.frame_count as f32);
    let lf0 = (det_floor_i32(t) as usize).min(usize::from(clip.frame_count.saturating_sub(1)));
    let nonloop = (clip.flags & 1) != 0;
    let lf1 = if nonloop {
        (lf0 + 1).min(usize::from(clip.frame_count.saturating_sub(1)))
    } else {
        (lf0 + 1) % usize::from(clip.frame_count.max(1))
    };
    let f0 = (usize::from(clip.start_col) + lf0).min(47);
    let f1 = (usize::from(clip.start_col) + lf1).min(47);
    let frac = (t - (lf0 as f32)).clamp(0.0, 1.0);

    let vert_idx = vert_idx.min(VAT_VERTS - 1);
    let first = bank[deltavat16_anchor_offset(f0, vert_idx)];
    if first >> 30 != 0 && clip.vert_mode == VAT_HOLD {
        // Called only after admit_vat_hold. A moving vertex reuses this first anchor.
        match first >> 30 {
            HOLD_GRID => return [0, 10, 20].map(|k| ((first >> k) & 1023) as f32 / 1024.0),
            HOLD_FLOAT => {
                let lane = (f0 / 8) % 3;
                let base = (f0 / 24) * 3 * VAT_CHUNK_WORDS + vert_idx;
                return std::array::from_fn(|k| {
                    let word = if k == lane { first } else { bank[base + k * VAT_CHUNK_WORDS] };
                    f32::from_bits(word & HOLD_BITS)
                });
            }
            _ => {}
        }
    }
    let decode_col = |col: usize, anchor_word: u32| -> [f32; 3] {
        let anchor_col = (col / 8) * 8;
        let ax = ((anchor_word & 0x3FF) as f32) / 1023.0;
        let ay = (((anchor_word >> 10) & 0x3FF) as f32) / 1023.0;
        let az = (((anchor_word >> 20) & 0x3FF) as f32) / 1023.0;
        if col == anchor_col {
            return [ax, ay, az];
        }
        // DeltaVat16 packs 2 vertices per u32 word in U5_6_5 format
        let word_idx = deltavat16_delta_offset(col, vert_idx);
        let word = bank[word_idx];
        let half = (word >> ((vert_idx & 1) * 16)) & 0xFFFF;
        let dx = (((half & 0x1F) as f32) / 31.0 - 0.5) * 0.25;
        let dy = ((((half >> 5) & 0x3F) as f32) / 63.0 - 0.5) * 0.25;
        let dz = ((((half >> 11) & 0x1F) as f32) / 31.0 - 0.5) * 0.25;
        [ax + dx, ay + dy, az + dz]
    };
    let p0 = decode_col(f0, first);
    let second = if f1 / 8 == f0 / 8 { first } else { bank[deltavat16_anchor_offset(f1, vert_idx)] };
    let p1 = decode_col(f1, second);
    [
        p0[0] + (p1[0] - p0[0]) * frac,
        p0[1] + (p1[1] - p0[1]) * frac,
        p0[2] + (p1[2] - p0[2]) * frac,
    ]
}

const HOLD_CLIP: SwarmClipDesc8 = SwarmClipDesc8 {
    vert_mode: VAT_HOLD, start_col: 0, frame_count: VAT_COLUMNS as u8, flags: 0,
    aabb_scale_pad: 512 | 512 << 10 | 512 << 20 | 1 << 30, // one metre per half extent
};

fn vat_samples(kind: &str, verts: usize) -> Vec<[f32; 3]> {
    (0..VAT_COLUMNS * verts).map(|i| {
        let (col, v) = (i / verts, i % verts);
        let x = (v + 1) as f32 / 1024.0;
        match kind {
            "grid" => [x, 0.5, 0.75],
            "float" => [x, 0.37, 1.0],
            "mixed" if v % 4 == 0 => [0.5; 3],
            "mixed" if v % 4 == 2 => [x, 0.37, 1.0],
            "sparse" if v == 0 => [x, 0.37, 1.0],
            _ => [x, 0.4 + ((v + col) % 24) as f32 / 512.0, 0.6 - col as f32 / 1024.0],
        }
    }).collect()
}

/// Include both static encodings and moving neighbours in the G15 gate. The old timing/digest
/// fixture remains unchanged. Offline packing is measured separately by --vat-hold.
fn exact_vat_hold_ok() -> bool {
    let samples = vat_samples("mixed", 4);
    let (mode, bank) = cook_vat_hold(4, &samples, true).unwrap();
    if mode != VAT_HOLD { return false; }
    let old = cook_deltavat16(4, |c, v| samples[c * 4 + v]).unwrap();
    let clips = [HOLD_CLIP];
    if admit_vat_hold(&bank, 4, &clips, true).is_err() || admit_vat_hold(&bank, 4, &clips, false).is_ok() {
        return false;
    }
    let legacy = SwarmClipDesc8 { vert_mode: 1, ..HOLD_CLIP };
    let mut twitch = false;
    for phase in (0..=65535u16).step_by(257) {
        for v in 0..4 {
            let a = decode_deltavat16_vertex(&old, legacy, phase, v);
            let b = decode_deltavat16_vertex(&bank, HOLD_CLIP, phase, v);
            let want = if v % 2 == 0 { samples[v] } else { a };
            if want.map(f32::to_bits) != b.map(f32::to_bits) { return false; }
            twitch |= v == 0 && det_abs_f32(a[0] - 0.5) > 0.003;
        }
    }
    twitch
}

/// CPU model only. Compare the same 48 phases, all 224 vertices and identical output writes.
/// Charging the opt-in cook for validation makes any additional preparation visible.
pub fn vat_hold_benchmark() {
    use std::hint::black_box;
    let legacy = SwarmClipDesc8 { vert_mode: 1, ..HOLD_CLIP };
    let phases: [u16; VAT_COLUMNS] = std::array::from_fn(|i| ((i * 65536 + 32768) / VAT_COLUMNS) as u16);
    println!(r#"{{"suite":"G15-vat-hold","bank_bytes":{},"vertices":{VAT_VERTS},"phases":{VAT_COLUMNS},"cases":["#,
             CR3_BANK_WORDS * size_of::<u32>());
    for (index, name) in ["grid", "float", "mixed", "sparse", "moving"].into_iter().enumerate() {
        let samples = vat_samples(name, VAT_VERTS);
        let mut old = cook_deltavat16(VAT_VERTS, |c, v| samples[c * VAT_VERTS + v]).unwrap();
        let (mode, mut held) = cook_vat_hold(VAT_VERTS, &samples, true).unwrap();
        assert_eq!(mode == 1, matches!(name, "moving" | "sparse"));
        if mode == 1 { assert_eq!(old, held); }
        // The sparse and moving controls deliberately force the decoder the cook avoids.
        let forced = (mode == 1).then(|| cook_vat_candidate(VAT_VERTS, &samples, true, 0).unwrap().1);
        let candidate = forced.as_ref().unwrap_or(&held);
        admit_vat_hold(candidate, VAT_VERTS, &[HOLD_CLIP], true).unwrap();
        let mut a = vec![[0.0; 3]; VAT_VERTS * VAT_COLUMNS];
        let mut b = a.clone();
        let decode = |bank: &[u32], clip, out: &mut [[f32; 3]], hash| {
            if hash {
                return out.iter().flatten().fold(FNV_OFFSET, |d, &x| fnv_mix_u32(d, x.to_bits()));
            }
            for (frame, phase) in out.chunks_mut(VAT_VERTS).zip(black_box(&phases)) {
                for (v, p) in frame.iter_mut().enumerate() {
                    *p = decode_deltavat16_vertex(bank, clip, *phase, v);
                }
            }
            black_box(out);
            1
        };
        let times = crate::paired_bench_hashed(15, 8,
            |hash| decode(black_box(&old), black_box(legacy), &mut a, hash),
            |hash| decode(black_box(candidate), black_box(HOLD_CLIP), &mut b, hash));
        let moving = |v: usize| name == "moving" || name == "mixed" && v % 2 == 1 || name == "sparse" && v != 0;
        for (i, p) in b.iter().enumerate() {
            let want = if moving(i % VAT_VERTS) { a[i] } else { samples[i] };
            assert_eq!(p.map(f32::to_bits), want.map(f32::to_bits));
        }
        let bank_hash = |words: &[u32]| words.iter().fold(FNV_OFFSET, |h, &x| fnv_mix_u32(h, x));
        let prep = crate::paired_bench_hashed(15, 8,
            |hash| {
                if hash { return bank_hash(&old); }
                let positions = black_box(&samples);
                old = cook_deltavat16(VAT_VERTS, |c, v| positions[c * VAT_VERTS + v]).unwrap();
                black_box(&old);
                1
            },
            |hash| {
                if hash { return bank_hash(&held); }
                let (selected, bank) = cook_vat_hold(VAT_VERTS, black_box(&samples), true).unwrap();
                held = bank;
                if selected == VAT_HOLD { admit_vat_hold(&held, VAT_VERTS, &[HOLD_CLIP], true).unwrap(); }
                black_box(&held);
                1
            });
        if index != 0 { println!(","); }
        print!(r#"{{"name":"{name}","selected_mode":{mode},"old_us":{:.4},"hold_us":{:.4},"old_cook_us":{:.4},"hold_cook_admit_us":{:.4},"old_digest":"0x{:016x}","hold_digest":"0x{:016x}"}}"#,
               times.base_us, times.v2_us, prep.base_us, prep.v2_us, times.base_digest, times.v2_digest);
    }
    println!("]}}");
}

/// 3-range `[Pure_A | Fade_AB | Pure_B]` `O(N)` counting-sort partition (fixes 15/16 holes & ML TBDR).
fn partition_swarm_3range(
    src: &[SwarmInstancePrefix24],
    dst: &mut [SwarmInstancePrefix24],
) -> (usize, usize, usize) {
    let mut cnt_a = 0usize;
    let mut cnt_fade = 0usize;
    let mut cnt_b = 0usize;
    for inst in src {
        let fade_mode = inst.flags & 0x1F; // 16 = Pure_A, 1..=15 = Fade_AB, 0 = Pure_B
        if fade_mode >= 16 {
            cnt_a += 1;
        } else if fade_mode == 0 {
            cnt_b += 1;
        } else {
            cnt_fade += 1;
        }
    }
    let mut off_a = 0usize;
    let mut off_fade = cnt_a;
    let mut off_b = cnt_a + cnt_fade;
    for &inst in src {
        let fade_mode = inst.flags & 0x1F;
        if fade_mode >= 16 {
            dst[off_a] = inst;
            off_a += 1;
        } else if fade_mode == 0 {
            dst[off_b] = inst;
            off_b += 1;
        } else {
            dst[off_fade] = inst;
            off_fade += 1;
        }
    }
    (cnt_a, cnt_fade, cnt_b)
}

/// The wing word of the three buffered copies of an instance. After the last flap four more frames are
/// written: the first still moves from the last flapping pose, and the next three leave every copy with
/// equal current and previous poses.
#[derive(Clone, Copy, Debug)]
struct WingSettleRing {
    slices: [WingSliceWord4; 3],
    countdown: u8,
    last_u16: u16,
}

impl WingSettleRing {
    fn new() -> Self {
        Self { slices: [WingSliceWord4(0); 3], countdown: 0, last_u16: 0 }
    }

    /// Phase in the low 10 bits and amplitude in the high 6.
    #[inline]
    fn pack_u10_u6(phase01: f32, amp01: f32) -> u16 {
        let p = (det_floor_i32((phase01.clamp(0.0, 0.9999)) * 1024.0) as u16).min(1023);
        let a = (det_round_rne_i32(amp01.clamp(0.0, 1.0) * 63.0) as u16).min(63);
        p | (a << 10)
    }

    /// Returns the bytes uploaded.
    fn update_frame(&mut self, frame_idx: usize, cur_phase: f32, cur_amp: f32, flapping: bool) -> u64 {
        if flapping {
            self.countdown = 4;
        } else if self.countdown == 0 {
            return 0;
        } else {
            self.countdown -= 1;
        }
        let cur = Self::pack_u10_u6(cur_phase, cur_amp);
        self.slices[frame_idx % 3] = WingSliceWord4(u32::from(cur) | u32::from(self.last_u16) << 16);
        self.last_u16 = cur;
        4
    }
}

/// What a tick changes: the same for both arms, which start from it again in every round.
#[derive(Clone)]
struct G15State {
    unit_vel: Vec<[f32; 3]>,
    proxies: ProxyRing16,
    attitude: Vec<FlightAttitudeState24>,
    altitude: Vec<f32>,
    mount_vel: Vec<[f32; 3]>,
    /// Saddle position and speed, and the height of the rein's middle.
    saddle: Vec<[f32; 2]>,
    rein_mid: Vec<f32>,
}

impl G15State {
    /// Derived Clone::clone_from can allocate. All tick buffers are pre-sized.
    fn reset(&mut self, start: &Self) {
        self.unit_vel.copy_from_slice(&start.unit_vel);
        self.proxies = start.proxies;
        self.attitude.copy_from_slice(&start.attitude);
        self.altitude.copy_from_slice(&start.altitude);
        self.mount_vel.copy_from_slice(&start.mount_vel);
        self.saddle.copy_from_slice(&start.saddle);
        self.rein_mid.copy_from_slice(&start.rein_mid);
    }

    fn bytes(&self) -> usize {
        self.unit_vel.len() * 12 + size_of::<ProxyRing16>() + self.attitude.len() * (size_of::<FlightAttitudeState24>() + 4 + 12 + 8 + 4)
    }

    fn push_to(&self, d: &mut Digest) {
        for v in self.unit_vel.iter().chain(&self.proxies.pos).chain(&self.proxies.vel).chain(&self.mount_vel).flatten() {
            d.push_f32(*v);
        }
        for id in self.proxies.owners {
            d.push_u64(id);
        }
        for a in &self.attitude {
            for v in a.quat {
                d.push_f32(v);
            }
            for w in a.omega_q8 {
                d.push_u32(w as u16 as u32);
            }
            d.push_u32(u32::from(a.stall_flags));
        }
        for v in self.altitude.iter().chain(self.saddle.iter().flatten()).chain(&self.rein_mid) {
            d.push_f32(*v);
        }
    }

    /// The largest difference between two arms: unit speed, mount speed, saddle and rein.
    fn largest_differences(&self, other: &Self) -> [f32; 4] {
        fn most<'a>(a: impl Iterator<Item = &'a f32>, b: impl Iterator<Item = &'a f32>) -> f32 {
            a.zip(b).fold(0.0, |m, (x, y)| m.max(det_abs_f32(x - y)))
        }
        [
            most(self.unit_vel.iter().flatten(), other.unit_vel.iter().flatten()),
            most(self.mount_vel.iter().flatten(), other.mount_vel.iter().flatten()),
            most(self.saddle.iter().flatten(), other.saddle.iter().flatten()),
            most(self.rein_mid.iter(), other.rein_mid.iter()),
        ]
    }
}

fn push_instances(d: &mut Digest, instances: &[SwarmInstancePrefix24]) {
    for i in instances {
        for v in i.rel_pos {
            d.push_f32(v);
        }
        d.push_u32(i.quat_s3);
        d.push_u32(u32::from(i.scale_u16) << 16 | u32::from(i.tint));
        d.push_u32(u32::from(i.phase) << 16 | u32::from(i.clip) << 8 | u32::from(i.flags));
    }
}

fn run_g15() -> KernelResult {
    const N_BOIDS: usize = 768;
    const N_CLUSTERS: usize = 32;
    const N_MOUNTS: usize = 128;
    const WORLD_ORIGIN: [f64; 3] = [12_400.0, 3_200.0, -48_100.0];
    const PLAYER: [f32; 3] = [0.5, 0.0, -0.5];
    const WIND_Q8: [i16; 3] = [1024, 0, -512];
    const SHEAR_Q8: i16 = 280;
    const SADDLE_OMEGA: f32 = 18.0;
    const SUBSTEP: f32 = 1.0 / 240.0;

    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x15);
    let mut instances = vec![SwarmInstancePrefix24::default(); N_BOIDS];
    let mut unit_vel = vec![[0.0f32; 3]; N_BOIDS];
    for (i, inst) in instances.iter_mut().enumerate() {
        inst.rel_pos = [rng.f32_range(-14.0, 14.0), rng.f32_range(-4.0, 4.0), rng.f32_range(-14.0, 14.0)];
        unit_vel[i] = [rng.f32_range(-2.0, 2.0), 0.0, rng.f32_range(-2.0, 2.0)];
        inst.flags = if i % 20 < 3 {
            ((i % 15) + 1) as u8 // 15% crossfade
        } else if i % 20 < 14 {
            16 // Pure A
        } else {
            0 // Pure B
        };
        inst.clip = (i & 3) as u8;
        inst.phase = ((i * 257) & 0xFFFF) as u16;
    }
    let clusters: Vec<SwarmClusterProxy24> = (0..N_CLUSTERS)
        .map(|c| {
            let p = instances[c * 9].rel_pos;
            SwarmClusterProxy24::from_world([0, 1, 2].map(|k| WORLD_ORIGIN[k] + f64::from(p[k])), 0xFFFF, 1, 7)
        })
        .collect();
    let escrows = [Bs1HarvestEscrow12::default(); 16];

    let start = G15State {
        unit_vel,
        proxies: ProxyRing16::default(),
        attitude: vec![FlightAttitudeState24::default(); N_MOUNTS],
        altitude: (0..N_MOUNTS).map(|m| 1_800.0 + 11.0 * m as f32).collect(),
        mount_vel: (0..N_MOUNTS).map(|m| [44.0, (m % 16) as f32 - 12.0, (m % 9) as f32 - 4.0]).collect(),
        saddle: (0..N_MOUNTS).map(|m| [0.05 + 0.001 * m as f32, 0.2]).collect(),
        rein_mid: vec![0.0; N_MOUNTS],
    };
    let rein_dy = |m: usize| 0.35 - 0.005 * m as f32;
    let mut base_state = start.clone();
    let mut v2_state = start.clone();

    let exp_lut = build_exp_alt_lut();
    let holden_tbl = HoldenAffineTable4::build(SADDLE_OMEGA, SUBSTEP);
    let mut base_grid = UnitGrid1m { start: [0; 32 * 32 + 1], order: vec![0; N_BOIDS] };
    let mut pairs = SwarmPairs { start: [0; 257], order: vec![0; N_BOIDS] };

    // 224 vertices that sway around their place, in the v2 codec.
    let vat_at = |col: usize, v: usize| {
        let (sin, cos) = det_sin_cos_f32(col as f32 * 0.130_899_69 + v as f32 * 0.3);
        let place = |k: usize| 0.15 + 0.7 * ((v * k) % 224) as f32 / 223.0;
        [place(37) + 0.05 * sin, place(101) + 0.05 * cos, place(59) + 0.03 * sin]
    };
    let vat_bank = cook_deltavat16(VAT_VERTS, vat_at).expect("the fixture fits the codec");

    // The baseline draws a unit in a crossfade from two records, one in each list.
    let fading = instances.iter().filter(|i| (1..16).contains(&i.flags)).count();
    let a_count = instances.iter().filter(|i| i.flags > 0).count();
    let mut base_list_a = Vec::with_capacity(a_count);
    let mut base_list_b = Vec::with_capacity(N_BOIDS + fading - a_count);
    let mut v2_partitioned = vec![SwarmInstancePrefix24::default(); N_BOIDS];

    let shared_bytes = start.bytes()
        + size_of_val(&instances[..])
        + size_of_val(&clusters[..])
        + size_of_val(&escrows)
        + CR3_BONE_WORDS * 4;
    let baseline_bytes = (shared_bytes
        + (base_list_a.capacity() + base_list_b.capacity()) * size_of::<SwarmInstancePrefix24>()
        + VAT_COLUMNS * VAT_VERTS * 4
        + 2 * size_of_val(&base_grid.start) // prefix and scatter cursor
        + size_of_val(&base_grid.order[..])) as u64;
    let v2_bytes = (shared_bytes
        + size_of_val(&v2_partitioned[..])
        + (CR3_BANK_WORDS - CR3_BONE_WORDS) * 4
        + size_of_val(&pairs.start)
        + size_of_val(&pairs.order[..])
        + size_of_val(&exp_lut)
        + size_of::<HoldenAffineTable4>()) as u64;

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut capped_units = 0u64;
    let mut pair_tests = 0;
    let mut base_tests = 0;
    let mut split = (0, 0, 0);

    // Work counts both unit passes, prefix cells, preflight cells, pairs
    // tested, exponential and hyperbolic calls, one evaluation each of
    // density, saddle and rein, and instance records written.
    let run = crate::paired_bench_hashed(
        9,
        4,
        |hash| {
            let s = &mut base_state;
            if hash {
                let mut d = Digest::new();
                s.push_to(&mut d);
                push_instances(&mut d, &base_list_a);
                push_instances(&mut d, &base_list_b);
                return d.finish();
            }
            s.reset(&start);
            base_grid.fill(&instances);
            let mut work = (2 * N_BOIDS + 1024) as u64;
            for (i, v) in s.unit_vel.iter_mut().enumerate() {
                let (sep, tests) = base_grid.separation_of(&instances, i);
                *v = v3_add(*v, v3_scale(sep, 0.001));
                work += tests;
            }
            base_tests = work - (2 * N_BOIDS + 1024) as u64;
            s.proxies.update(&instances, &s.unit_vel, PLAYER);
            for m in 0..N_MOUNTS {
                let rho = 1.225 * det_exp_f32(-s.altitude[m] / 8500.0);
                let wind = sheared_wind(WIND_Q8, SHEAR_Q8);
                aero_flight_step(&mut s.attitude[m], &mut s.altitude[m], &mut s.mount_vel[m], &GLIDE, rho, wind, false, 1.0 / 60.0);
                s.saddle[m] = holden_exact(SADDLE_OMEGA, 2.0 * SUBSTEP, s.saddle[m], 0.1, 0.5);
                let (mid, calls) = eval_catenary_oracle_f64(1.0, f64::from(rein_dy(m)), f64::from(1.18f32));
                s.rein_mid[m] = mid as f32;
                work += 3 + 2 + calls;
            }
            base_list_a.clear();
            base_list_b.clear();
            for inst in &instances {
                if inst.flags > 0 {
                    base_list_a.push(*inst);
                }
                if inst.flags < 16 {
                    base_list_b.push(*inst);
                }
            }
            base_work = work + (base_list_a.len() + base_list_b.len()) as u64;
            std::hint::black_box(&*s);
            std::hint::black_box(&base_list_a);
            std::hint::black_box(&base_list_b);
            base_work
        },
        |hash| {
            let s = &mut v2_state;
            if hash {
                let mut d = Digest::new();
                s.push_to(&mut d);
                push_instances(&mut d, &v2_partitioned);
                return d.finish();
            }
            s.reset(&start);
            // Reuse the not-yet-written draw list to accumulate separation.
            let (tests, over_cap) = pairs.separate(&instances, &mut v2_partitioned, N_BOIDS * SEPARATION_VISIT_CAP / 2)
                .expect("the sparse fixture must fit the ordinary pair grant");
            capped_units = over_cap as u64;
            pair_tests = tests;
            let mut work = (2 * N_BOIDS + 256 + 256 + 256 + tests) as u64;
            for (v, f) in s.unit_vel.iter_mut().zip(&v2_partitioned) {
                *v = v3_add(*v, v3_scale(f.rel_pos, 0.001));
            }
            s.proxies.update(&instances, &s.unit_vel, PLAYER);
            for m in 0..N_MOUNTS {
                aero_flight_step_v2(
                    &mut s.attitude[m],
                    &mut s.altitude[m],
                    &mut s.mount_vel[m],
                    &GLIDE,
                    &exp_lut,
                    WIND_Q8,
                    SHEAR_Q8,
                    false,
                    false,
                    1.0 / 60.0,
                );
                s.saddle[m] = holden_tbl.step_k(2, s.saddle[m], 0.1, 0.5);
                s.rein_mid[m] = eval_catenary_pade_mid(1.0, rein_dy(m), 1.18);
                work += 3;
            }
            split = partition_swarm_3range(&instances, &mut v2_partitioned);
            v2_work = work + N_BOIDS as u64;
            std::hint::black_box(&*s);
            std::hint::black_box(&v2_partitioned);
            v2_work
        },
    );
    let (base_us, v2_us) = (run.base_us, run.v2_us);
    let [unit_diff, mount_diff, saddle_diff, rein_diff] = base_state.largest_differences(&v2_state);
    // The ranges [A, fade] and [fade, B] are the baseline's two lists.
    let same_lists = {
        // Every field is compared, including the position and tint used
        // for private pair scratch before the draw list was partitioned.
        let records = |list: &[SwarmInstancePrefix24]| {
            let mut items: Vec<_> = list.iter().map(|i| {
                (i.rel_pos.map(f32::to_bits), i.quat_s3, i.scale_u16, i.tint, i.phase, i.clip, i.flags)
            }).collect();
            items.sort_unstable();
            items
        };
        let (a, fade, b) = split;
        a + fade + b == instances.len()
            && records(&base_list_a) == records(&v2_partitioned[..a + fade])
            && records(&base_list_b) == records(&v2_partitioned[a..])
    };
    let arms_agree = unit_diff < 1e-6 && mount_diff < 1e-2 && saddle_diff < 1e-5 && rein_diff < 0.000_505 && same_lists;

    // Verify all D38/CR2-CR3 invariants outside the benchmark timer
    let cluster_ok = clusters[0].to_world_q4_i32()[0] > 100_000 && legacy_cluster_proxy16_overflows(WORLD_ORIGIN);

    // Bs1HarvestEscrow12 u32 300-unit Q8 outbreak test (76,800 > u16::MAX)
    let mut escrow = escrows[0];
    let spawn_mass = 300u32 * 256u32;
    escrow.escrowed_mass = spawn_mass;
    let killed = 185u32 * 256u32;
    escrow.committed_harvest += killed;
    escrow.escrowed_mass -= killed;
    let refunded = escrow.escrowed_mass;
    escrow.escrowed_mass = 0;
    let escrow_ok = spawn_mass == escrow.committed_harvest + refunded && spawn_mass > u32::from(u16::MAX);

    // AeroFlight 150 m/s dive + 816x water plunge stability
    // Nose straight down.
    let mut dive_att = FlightAttitudeState24 { quat: [0.0, 0.0, -0.707_106_77, 0.707_106_77], ..Default::default() };
    let mut dive_y = 500.0f32;
    let mut dive_v = [0.0f32, -150.0, 0.0];
    let mut dive_ok = true;
    for step in 0..64 {
        let in_water = step >= 32;
        if !aero_flight_step_v2(
            &mut dive_att,
            &mut dive_y,
            &mut dive_v,
            &FlightInput { wing_open: 0.0, ..GLIDE },
            &exp_lut,
            [2048, -512, 1024],
            300,
            in_water,
            false,
            1.0 / 60.0,
        ) {
            dive_ok = false;
        }
    }

    // Pade catenary < 0.505 mm vs f64 oracle
    let pade_m = eval_catenary_pade_mid(1.0, 0.35, 1.18);
    let (oracle_m, _) = eval_catenary_oracle_f64(1.0, f64::from(0.35f32), f64::from(1.18f32));
    let pade_err_mm = det_abs_f64((pade_m as f64) - oracle_m) * 1000.0;

    // SO(3) 24 proper accept / 24 improper reject check
    let perms48 = enumerate_48_signed_perms();
    let mut proper_cnt = 0u32;
    let mut improper_cnt = 0u32;
    for p in perms48 {
        if p.is_proper_so3() {
            proper_cnt += 1;
        } else {
            improper_cnt += 1;
        }
    }
    let so3_ok = proper_cnt == 24 && improper_cnt == 24;

    // DeltaVat16 cross-clip bleed guard & 3-frame wing settle
    let clip0 = SwarmClipDesc8 {
        start_col: 0,
        frame_count: 16,
        flags: 0,
        vert_mode: 1,
        aabb_scale_pad: 0,
    };
    // Every stored frame of every vertex comes back within half a step of each axis.
    let mut vat_err = [0.0f32; 3];
    let mut vat_digest = Digest::new();
    for col in 0..VAT_COLUMNS {
        let clip = SwarmClipDesc8 { start_col: col as u8, frame_count: 1, ..clip0 };
        for v in 0..VAT_VERTS {
            let p = decode_deltavat16_vertex(&vat_bank, clip, 0, v);
            for k in 0..3 {
                vat_err[k] = vat_err[k].max(det_abs_f32(p[k] - vat_at(col, v)[k]));
                vat_digest.push_f32(p[k]);
            }
        }
    }
    for v in 0..VAT_VERTS {
        // Halfway into the last frame, which blends back into the first.
        for x in decode_deltavat16_vertex(&vat_bank, clip0, 63_488, v) {
            vat_digest.push_f32(x);
        }
    }
    let vat_ok = vat_err[0] < 0.125 / 31.0 + 1e-5 && vat_err[1] < 0.125 / 63.0 + 1e-5 && vat_err[2] < 0.125 / 31.0 + 1e-5;
    let mut wr = WingSettleRing::new();
    wr.update_frame(0, 0.5, 0.9, true);
    wr.update_frame(1, 0.5, 0.0, false);
    wr.update_frame(2, 0.5, 0.0, false);
    wr.update_frame(3, 0.5, 0.0, false);
    wr.update_frame(4, 0.5, 0.0, false);
    let wing_settled_ok = wr.slices.iter().all(|w| (w.0 & 0xFFFF) == (w.0 >> 16));

    let hold_ok = exact_vat_hold_ok();
    let invariant_ok = cluster_ok
        && hold_ok
        && escrow_ok
        && dive_ok
        && pade_err_mm < 0.505
        && so3_ok
        && vat_ok
        && wing_settled_ok
        && arms_agree
        && capped_units == 0
        && v2_state.proxies.owners == base_state.proxies.owners
        && v2_state.proxies.owners[0] != 0;

    let mut dig = Digest::new();
    v2_state.push_to(&mut dig);
    push_instances(&mut dig, &v2_partitioned);
    dig.push_u64(vat_digest.finish());
    for c in &clusters {
        for q in c.to_world_q4_i32() {
            dig.push_u32(q as u32);
        }
    }
    for v in dive_v.iter().chain(&dive_att.quat).chain([&dive_y]) {
        dig.push_f32(*v);
    }
    for w in wr.slices {
        dig.push_u32(w.0);
    }
    dig.push_u32(refunded);
    dig.push_u32(proper_cnt);

    KernelResult {
        id: "G15",
        name: "cr2_cr3_swarm_aero_vat_v2",
        subsystem: "D38/CR2-3",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: pct_reduction(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: dig.finish(),
        invariant_ok,
        notes: format!(
            "{N_BOIDS} units, 16 bodies in both arms, pairs={base_tests}->{pair_tests}, units_over_cap={capped_units}, arms_agree={arms_agree}, escrow_u32={spawn_mass}, dive150+816x_ok={dive_ok}, pade_err={pade_err_mm:.4}mm, so3={proper_cnt}/{improper_cnt}, wing_settle={wing_settled_ok}, vat_hold={hold_ok}"
        ),
    }
}

// ============================================================================
// 5. G16 · HI1/HI4 GI1 v4 Toroidal Scroll & RF1 v2.1 Atlas / Octahedral Bank
// ============================================================================

/// G16 RGB9E5, with the same input policy as the scalar world codec. Unsigned
/// order discards negatives and both signs of NaN. Positive infinity saturates.
#[inline(always)]
fn pack_probe_rgb9e5(rgb: [f32; 3]) -> u32 {
    let [r, g, b] = rgb.map(|c| {
        let bits = c.to_bits();
        if bits <= f32::INFINITY.to_bits() { bits.min(65408.0f32.to_bits()) } else { 0 }
    });
    // A peak at 511.5 steps rounds to 512. Adding 2^14 to its binary32
    // code carries into the exponent at this exact threshold. The 65408
    // cap prevents a carry beyond 31.
    let e = ((r.max(g).max(b) + (1 << 14)) >> 23).saturating_sub(127 - 16);
    // At 2^(e-1) the binary32 spacing is 2^(e-24), exactly one mantissa
    // step. One addition rounds each original channel to nearest, ties to even.
    let bias = f32::from_bits((126 + e) << 23);
    let code = |bits| (f32::from_bits(bits) + bias).to_bits() & 511;
    (e << 27) | (code(b) << 18) | (code(g) << 9) | code(r)
}

#[inline]
fn rgb9e5_red_diff(a: u32, b: u32) -> f32 {
    unpack_rgb9e5(a)[0] - unpack_rgb9e5(b)[0]
}

#[inline]
fn eval_gi_probe_rad(wx: i32, wy: i32, wz: i32, tick: u32) -> f32 {
    ((wx.wrapping_mul(37) ^ wy.wrapping_mul(17) ^ wz.wrapping_mul(53) ^ (tick as i32)) & 255) as f32 * 0.25 + 1.0
}

/// GI1 v4: two cascades of 16 x 8 x 16 probes in rings that scroll with the camera. The CPU keeps each
/// probe's L0 word only, and uploads boxes of texels into one 16 x 8 x 32 texture for each plane, with the texel
/// of probe (x, y, z) of cascade c at (x, y, 16c + z).
type Gi1V4State = Gi1State<false>;

/// The v3 layout under the same schedule, for the baseline: the CPU keeps both words of a probe, the
/// textures are linear with a 256 B row for every 16 probes, and each probe is two one-texel copies.
#[cfg(test)]
type Gi1LinearState = Gi1State<true>;

#[derive(Clone)]
#[cfg_attr(test, derive(PartialEq))]
struct Gi1State<const LINEAR: bool> {
    l0_mirror: Vec<u32>,
    /// `LINEAR` only.
    l1_mirror: Vec<u32>,
    dirty_l1: [u64; 64],
    /// One bit for each word of `dirty_l1` that is not zero.
    dirty_l0: u64,
    /// Probes whose L1 may differ from the uploaded one, because a neighbour or the box changed.
    stale: [u64; 64],
    staging: Vec<u32>,
    /// The L0 plane and then the L1 plane.
    native_tex: Vec<u32>,
    /// Mean and deviation of the neighbours' radiance, for the Desktop profiles.
    cheb_moments: Vec<u32>,
    origins: [[i32; 3]; 2],
    last_spacing: [[i32; 3]; 2],
    last_rows: usize,
    cursor: usize,
    pending_count: usize,
    flight_mode_latch: bool,
}

const GI_MAX_COPIES: usize = 32;
const GI_STAGING_ROWS: usize = 24;
/// Words in a 256 B staging row.
const GI_ROW_WORDS: usize = 64;

impl<const LINEAR: bool> Gi1State<LINEAR> {
    fn new() -> Self {
        Self {
            l0_mirror: vec![0; 4096],
            l1_mirror: vec![0; if LINEAR { 4096 } else { 0 }],
            dirty_l1: [u64::MAX; 64],
            dirty_l0: u64::MAX,
            stale: [u64::MAX; 64],
            staging: vec![0; if LINEAR { 2 * 192 } else { GI_STAGING_ROWS * GI_ROW_WORDS }],
            native_tex: vec![0; if LINEAR { 2 * 256 * GI_ROW_WORDS } else { 2 * 4096 }],
            cheb_moments: vec![0; 4096],
            origins: [[-7, -3, -7], [-7, -3, -7]],
            last_spacing: [[4, 4, 4], [16, 16, 16]],
            last_rows: 0,
            cursor: 0,
            pending_count: 4096,
            flight_mode_latch: false,
        }
    }

    fn bytes(&self) -> usize {
        4 * (self.l0_mirror.len() + self.l1_mirror.len() + self.staging.len() + self.native_tex.len() + self.cheb_moments.len())
            + size_of_val(&self.dirty_l1)
            + size_of_val(&self.dirty_l0)
            + if LINEAR { 0 } else { size_of_val(&self.stale) }
    }

    #[inline]
    fn slot_idx(c: usize, x: usize, y: usize, z: usize) -> usize {
        ((c * 16 + z) * 16 + x) * 8 + y
    }

    /// `(cascade, x, y, z)` in the ring.
    #[inline]
    fn slot_ring(slot: usize) -> (usize, usize, usize, usize) {
        (slot >> 11, (slot >> 3) & 15, slot & 7, (slot >> 7) & 15)
    }

    #[inline]
    fn native_texel_idx(plane: usize, c: usize, x: usize, y: usize, z: usize) -> usize {
        let row = (c * 16 + z) * 8 + y;
        if LINEAR { (plane * 256 + row) * GI_ROW_WORDS + x } else { (plane * 256 + row) * 16 + x }
    }

    #[inline]
    fn mark_dirty(&mut self, slot: usize) {
        let g = slot >> 6;
        let b = slot & 63;
        if ((self.dirty_l1[g] >> b) & 1) == 0 {
            self.dirty_l1[g] |= 1u64 << b;
            self.dirty_l0 |= 1u64 << g;
            self.pending_count += 1;
        }
    }

    /// Mark a whole group of 64 clean or partly clean probes.
    fn mark_group_dirty(&mut self, g: usize) {
        self.pending_count += self.dirty_l1[g].count_zeros() as usize;
        self.dirty_l1[g] = u64::MAX;
        self.dirty_l0 |= 1u64 << g;
    }

    /// World cell of a slot: the cell of the cascade's box that wraps onto it.
    #[inline]
    fn world_cell(&self, slot: usize) -> [i32; 3] {
        let (c, x, y, z) = Self::slot_ring(slot);
        let o = self.origins[c];
        [
            o[0] + (x as i32 - o[0]).rem_euclid(16),
            o[1] + (y as i32 - o[1]).rem_euclid(8),
            o[2] + (z as i32 - o[2]).rem_euclid(16),
        ]
    }

    /// The slots at +x, -x, +y, -y, +z and -z. A neighbour outside the cascade is the probe itself, so
    /// the difference there is one-sided.
    #[inline]
    fn neighbours(&self, slot: usize) -> [usize; 6] {
        let (c, x, y, z) = Self::slot_ring(slot);
        let (w, o) = (self.world_cell(slot), self.origins[c]);
        let inside = |axis: usize, step: i32, dim: i32| (0..dim).contains(&(w[axis] - o[axis] + step));
        [
            if inside(0, 1, 16) { Self::slot_idx(c, (x + 1) & 15, y, z) } else { slot },
            if inside(0, -1, 16) { Self::slot_idx(c, (x + 15) & 15, y, z) } else { slot },
            if inside(1, 1, 8) { Self::slot_idx(c, x, (y + 1) & 7, z) } else { slot },
            if inside(1, -1, 8) { Self::slot_idx(c, x, (y + 7) & 7, z) } else { slot },
            if inside(2, 1, 16) { Self::slot_idx(c, x, y, (z + 1) & 15) } else { slot },
            if inside(2, -1, 16) { Self::slot_idx(c, x, y, (z + 15) & 15) } else { slot },
        ]
    }

    /// The L0 word, the L1 word and the moments of a probe in this tick's light, from the neighbours in
    /// the mirror.
    fn relight(&self, slot: usize, tick: u32) -> (u32, u32, u32) {
        self.relight_from::<false>(self.world_cell(slot), tick, self.neighbours(slot))
    }

    #[inline]
    fn relight_from<const DIRECT: bool>(&self, w: [i32; 3], tick: u32, neighbours: [usize; 6]) -> (u32, u32, u32) {
        let rad = eval_gi_probe_rad(w[0], w[1], w[2], tick);
        let v = neighbours.map(|s| unpack_rgb9e5(self.l0_mirror[s])[0]);
        let mean = v.iter().sum::<f32>() / 6.0;
        let variance = v.iter().map(|q| (q - mean) * (q - mean)).sum::<f32>() / 6.0;
        let deviation = det_sqrt_f32(variance.max(1e-6));
        let moments = ((mean.min(65_535.0) as u32) << 16) | ((deviation * 16.0).min(65_535.0) as u32);
        let dipole = [v[0] - v[1], v[2] - v[3], v[4] - v[5]];
        let (l0, l1) = Self::pack_probe_pair::<DIRECT>(rad, rad * 0.9, rad * 0.8, dipole, 0.92);
        (l0, l1, moments)
    }

    /// Probes without a pending update whose stored words are not those of their world cell in this
    /// tick's light.
    fn wrong_probes(&self, tick: u32) -> usize {
        (0..4096)
            .filter(|&s| self.dirty_l1[s >> 6] >> (s & 63) & 1 == 0)
            .filter(|&s| {
                let (c, x, y, z) = Self::slot_ring(s);
                let (l0, l1, moments) = self.relight(s, tick);
                self.l0_mirror[s] != l0
                    || self.cheb_moments[s] != moments
                    || self.native_tex[Self::native_texel_idx(0, c, x, y, z)] != l0
                    || self.native_tex[Self::native_texel_idx(1, c, x, y, z)] != l1
            })
            .count()
    }

    #[inline]
    fn pack_probe_pair<const DIRECT: bool>(r: f32, g: f32, b: f32, d: [f32; 3], vis: f32) -> (u32, u32) {
        // Clamp L0_eff <= 8,192.0 (8,192 * 3.41 < 64,512 -> 0 R11/f16 +Inf)
        let rgb = [r, g, b].map(|v| (v * vis).clamp(0.0, 8192.0));
        let l0 = if DIRECT { pack_probe_rgb9e5(rgb) } else { pack_rgb9e5(rgb[0], rgb[1], rgb[2]) };
        // Mandatory inward (round-toward-zero / trunc) Snorm8 packing so |d| <= 1.0000
        let dn = v3_norm(d);
        let qx = (dn[0] * 127.0) as i32;
        let qy = (dn[1] * 127.0) as i32;
        let qz = (dn[2] * 127.0) as i32;
        let qa = (vis.clamp(0.0, 1.0) * 127.0) as i32;
        let l1 = ((qx as u8) as u32)
            | (((qy as u8) as u32) << 8)
            | (((qz as u8) as u32) << 16)
            | (((qa as u8) as u32) << 24);
        (l0, l1)
    }

    /// Recover the world cell and both neighbours from the same offset
    /// along each ring. Wrapping changes only that axis's bits in the slot.
    #[inline(always)]
    fn probe_stencil(&self, slot: usize) -> ([i32; 3], [usize; 6]) {
        #[inline(always)]
        fn axis<const STRIDE: usize, const SIZE: usize>(slot: usize, origin: i32) -> (i32, usize, usize) {
            let mask = STRIDE * (SIZE - 1);
            let coord = (slot & mask) / STRIDE;
            let offset = (coord as i32 - origin).rem_euclid(SIZE as i32);
            let next = if offset == SIZE as i32 - 1 { slot } else { (slot & !mask) | ((slot + STRIDE) & mask) };
            let prev = if offset == 0 { slot } else { (slot & !mask) | ((slot + mask) & mask) };
            (origin + offset, next, prev)
        }
        let o = self.origins[slot >> 11];
        let (x, xp, xm) = axis::<8, 16>(slot, o[0]);
        let (y, yp, ym) = axis::<1, 8>(slot, o[1]);
        let (z, zp, zm) = axis::<128, 16>(slot, o[2]);
        ([x, y, z], [xp, xm, yp, ym, zp, zm])
    }

    /// A group holds eight adjacent X columns of eight Y bits. A new X
    /// slab sets one byte in each layer, a Y slab one bit in every byte,
    /// and a Z slab two complete groups. Only newly set bits add backlog.
    fn mark_slab(&mut self, c: usize, axis: usize, fixed: usize) {
        let (first, groups, stride, mask) = match axis {
            0 => (c * 32 + (fixed >> 3), 16, 2, 0xffu64 << (8 * (fixed & 7))),
            1 => (c * 32, 32, 1, 0x0101_0101_0101_0101u64 << fixed),
            _ => (c * 32 + 2 * fixed, 2, 1, u64::MAX),
        };
        for i in 0..groups {
            let g = first + i * stride;
            self.pending_count += (mask & !self.dirty_l1[g]).count_ones() as usize;
            self.dirty_l1[g] |= mask;
            self.dirty_l0 |= 1u64 << g;
        }
    }

    /// Scatter all six stale neighbours of the changed L0 bits a layer
    /// at a time. Each byte in a layer is one X column of eight Y bits.
    /// Ring indices wrap. At a physical boundary a step out marks self.
    fn mark_stale_neighbours(&mut self, changed: &[u64; 64]) {
        const Y0: u128 = u128::from_le_bytes([1; 16]);
        const Y7: u128 = Y0 << 7;
        for (c, [ox, oy, oz]) in self.origins.into_iter().enumerate() {
            let xmin = 0xffu128 << (8 * (ox & 15));
            let xmax = xmin.rotate_right(8);
            let ymin = Y0 << (oy & 7);
            let ymax = ymin.rotate_right(1);
            let zmin = (oz & 15) as usize;
            let zmax = (zmin + 15) & 15;
            let mut mark = |z: usize, bits: u128| {
                self.stale[c * 32 + 2 * z] |= bits as u64;
                self.stale[c * 32 + 2 * z + 1] |= (bits >> 64) as u64;
            };
            for z in 0..16 {
                let i = c * 32 + 2 * z;
                let bits = u128::from(changed[i]) | (u128::from(changed[i + 1]) << 64);
                if bits == 0 {
                    continue;
                }
                let up = ((bits << 1) & !Y0) | ((bits >> 7) & Y0);
                let down = ((bits >> 1) & !Y7) | ((bits << 7) & Y7);
                let along_x = (bits & !xmax).rotate_left(8) | (bits & !xmin).rotate_right(8);
                let along_y = (up & !ymin) | (down & !ymax);
                let edge = bits & (xmin | xmax | ymin | ymax);
                mark(z, along_x | along_y | edge);
                mark(if z == zmax { z } else { (z + 1) & 15 }, bits);
                mark(if z == zmin { z } else { (z + 15) & 15 }, bits);
            }
        }
    }

    /// The sorted slots are the prefix of the dirty bits accepted by the copy
    /// planner. Retain those bits until the upload, so a slot's rank gives its
    /// L1 word directly even if the planner drops some unchanged slots.
    fn update_boxes(&mut self, slots: &[u16], tick: u32, plan: &mut GiCopyPlan) {
        let Some(&last) = slots.last() else {
            self.last_rows = 0;
            return;
        };
        let end = usize::from(last) >> 6;
        let through = u64::MAX >> (63 - (last & 63));
        // The old (slot, L0, L1, moments) records took 3,072 B. Keeping
        // the slots in their input list leaves room for the L0 change masks
        // and the first index of each represented group (2,304 + 512 + 64 B).
        let mut updates = [(0u32, 0u32, 0u32); 192];
        let mut changed_l0 = [0u64; 64];
        // Every probe reads the old L0 and stale flags.
        let mut changed = [0u16; 192];
        let mut n_changed = 0;
        for (update, &slot) in updates.iter_mut().zip(slots) {
            let s = usize::from(slot);
            let (w, neighbours) = self.probe_stencil(s);
            *update = self.relight_from::<true>(w, tick, neighbours);
            let new_l0 = update.0 != self.l0_mirror[s];
            if new_l0 || self.stale[s >> 6] >> (s & 63) & 1 != 0 {
                changed[n_changed] = slot;
                n_changed += 1;
            }
            if new_l0 {
                changed_l0[s >> 6] |= 1u64 << (s & 63);
            }
        }
        let mut first = [0u8; 64];
        let mut count = 0u8;
        for g in 0..=end {
            first[g] = count;
            let bits = self.dirty_l1[g] & if g == end { through } else { u64::MAX };
            count += bits.count_ones() as u8;
            self.stale[g] &= !bits;
        }
        self.mark_stale_neighbours(&changed_l0);
        for (&slot, &(l0, _, moments)) in slots.iter().zip(&updates) {
            self.l0_mirror[usize::from(slot)] = l0;
            self.cheb_moments[usize::from(slot)] = moments;
        }
        if n_changed < slots.len() {
            let less = plan_gi_copies(&changed[..n_changed]);
            if less.fits() {
                *plan = less;
            }
        }
        for copy in &plan.copies[..plan.len] {
            for r in 0..copy.h * copy.d {
                let (y, layer) = if copy.d == 1 { (copy.y + r, copy.z) } else { (copy.y, copy.z + r) };
                let (c, z) = (layer >> 4, layer & 15);
                let at = (copy.row + r) * GI_ROW_WORDS + copy.word;
                let to = Self::native_texel_idx(copy.plane, c, copy.x, y, z);
                for i in 0..copy.w {
                    let s = Self::slot_idx(c, copy.x + i, y, z);
                    self.staging[at + i] = if copy.plane == 0 {
                        self.l0_mirror[s]
                    } else {
                        let g = s >> 6;
                        let before = self.dirty_l1[g] & ((1u64 << (s & 63)) - 1);
                        let rank = usize::from(first[g]) + before.count_ones() as usize;
                        updates[rank].1
                    };
                    self.native_tex[to + i] = self.staging[at + i];
                }
            }
        }
        // Retire only the accepted prefix, including a possibly partial group.
        self.dirty_l1[..end].fill(0);
        self.dirty_l1[end] &= !through;
        self.dirty_l0 &= u64::MAX << end;
        if self.dirty_l1[end] == 0 {
            self.dirty_l0 &= !(1u64 << end);
        }
        self.pending_count -= slots.len();
        self.last_rows = plan.rows;
    }

    /// One frame of the camera at `cam`. Returns the probes updated, the copy commands over both planes,
    /// the probes still pending and the probes marked or updated.
    fn step_flight(
        &mut self,
        cam: [f32; 3],
        vel: [f32; 3],
        tick: u32,
    ) -> (usize, usize, usize, u64) {
        self.step_flight_with::<true>(cam, vel, tick)
    }

    /// The linear arm and the scalar differential control keep their original
    /// per-word searches. Only the native box uploader uses dirty-bit ranks.
    fn step_flight_with<const RANKED: bool>(
        &mut self,
        cam: [f32; 3],
        vel: [f32; 3],
        tick: u32,
    ) -> (usize, usize, usize, u64) {
        // The latch alone selects the spacing. A second trigger per axis has no hysteresis, so every
        // crossing of its limit would change the spacing and invalidate both cascades.
        // 4 m spacing needs at most 180 probes per frame at 55 m/s and passes 192 at 58.8 m/s.
        let speed = det_sqrt_f32(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);
        if speed > 55.0 {
            self.flight_mode_latch = true;
        } else if speed < 45.0 {
            self.flight_mode_latch = false;
        }
        let s = if self.flight_mode_latch { 12 } else { 4 };
        let spacings = [(s, s, s), (s * 4, s * 4, s * 4)];
        // The offsets make frames in which both cascades cross a slab rarer. They do not remove them.
        let staggers: [[f32; 3]; 2] = [
            [0.0, 0.35 * (spacings[0].1 as f32), 0.50 * (spacings[0].2 as f32)],
            [0.25 * (spacings[1].0 as f32), 0.70 * (spacings[1].1 as f32), 0.15 * (spacings[1].2 as f32)],
        ];

        let mut new_origins = [[0i32; 3]; 2];
        for c in 0..2 {
            new_origins[c] = [
                det_floor_i32((cam[0] + staggers[c][0]) / (spacings[c].0 as f32)) - 7,
                det_floor_i32((cam[1] + staggers[c][1]) / (spacings[c].1 as f32)) - 3,
                det_floor_i32((cam[2] + staggers[c][2]) / (spacings[c].2 as f32)) - 7,
            ];
        }

        let mut checks = 0u64;
        let mut cands = [(0i32, 0usize, 0usize, 0i32); 6];
        let mut cand_len = 0usize;
        for c in 0..2 {
            let dx = new_origins[c][0] - self.origins[c][0];
            let dy = new_origins[c][1] - self.origins[c][1];
            let dz = new_origins[c][2] - self.origins[c][2];
            let sp = [spacings[c].0, spacings[c].1, spacings[c].2];
            let respaced = self.last_spacing[c] != sp;
            self.last_spacing[c] = sp;
            if respaced || dx.abs() >= 16 || dy.abs() >= 8 || dz.abs() >= 16 {
                for g in c * 32..(c + 1) * 32 {
                    self.mark_group_dirty(g);
                    self.stale[g] = u64::MAX;
                }
                self.origins[c] = new_origins[c];
            } else {
                for (ax, &d) in [dx, dy, dz].iter().enumerate() {
                    if d != 0 {
                        let prio = d.abs() * 2 + if ax == 1 { 1 } else { 0 };
                        cands[cand_len] = (prio, c, ax, d);
                        cand_len += 1;
                    }
                }
            }
        }
        // The slab step with the largest lag goes first. In fast flight a deferred axis can still lag by 2.
        for i in 1..cand_len {
            let key = cands[i];
            let mut j = i;
            while j > 0 && cands[j - 1].0 < key.0 {
                cands[j] = cands[j - 1];
                j -= 1;
            }
            cands[j] = key;
        }
        let dims = [16usize, 8, 16];
        for i in 0..cand_len {
            let (_, c, ax, d) = cands[i];
            let cost = if ax == 1 { 256 } else { 128 };
            if i == 0 || self.pending_count + cost <= 256 {
                self.origins[c][ax] = new_origins[c][ax];
                self.stale[c * 32..(c + 1) * 32].fill(u64::MAX);
                let lim = dims[ax] as i32;
                let span = if d > 0 { (lim - d)..lim } else { 0..(-d) };
                for s in span {
                    let fixed = (new_origins[c][ax] + s).rem_euclid(lim) as usize;
                    if !LINEAR && RANKED {
                        self.mark_slab(c, ax, fixed);
                        // Bill every probe in this slab, including those already pending.
                        checks += cost as u64;
                        continue;
                    }
                    let (rx_r, ry_r, rz_r) = match ax {
                        0 => (fixed..fixed + 1, 0..8, 0..16),
                        1 => (0..16, fixed..fixed + 1, 0..16),
                        _ => (0..16, 0..8, fixed..fixed + 1),
                    };
                    for z in rz_r {
                        for x in rx_r.clone() {
                            for y in ry_r.clone() {
                                let slot = Self::slot_idx(c, x, y, z);
                                self.mark_dirty(slot);
                                checks += 1;
                            }
                        }
                    }
                }
            }
        }

        // Spare budget: re-light the clean probes group by group, so that a change of light reaches every probe.
        // A group with some dirty probes gets the rest marked too. Passing over it would leave them for the
        // next round, and a steady flight can be in step with the rounds.
        let mut room = 192usize.saturating_sub(self.pending_count);
        for _ in 0..64 {
            let g = self.cursor & 63;
            let clean = self.dirty_l1[g].count_zeros() as usize;
            if clean > room {
                break;
            }
            self.cursor = (self.cursor + 1) & 63;
            self.mark_group_dirty(g);
            room -= clean;
        }

        // Longest prefix of the dirty list (at most 192) whose copies fit 32 commands and 24 rows of 256 B.
        let mut list = [0u16; 192];
        let mut m = 0usize;
        for g in 0..64usize {
            let mut w = self.dirty_l1[g];
            while w != 0 && m < 192 {
                list[m] = ((g as u16) << 6) | w.trailing_zeros() as u16;
                w &= w - 1;
                m += 1;
            }
        }
        let mut plan = GiCopyPlan::default();
        if !LINEAR {
            plan = plan_gi_copies(&list[..m]);
            while !plan.fits() {
                m -= 8.min(m - 1);
                plan = plan_gi_copies(&list[..m]);
            }
            if RANKED {
                self.update_boxes(&list[..m], tick, &mut plan);
                return (m, plan.len, self.pending_count, checks + m as u64);
            }
        }

        // Compute every new word before any is written: a probe reads its neighbours' last light.
        let mut updates = [(0u16, 0u32, 0u32, 0u32); 192];
        let mut changed = [0u16; 192];
        let mut n_changed = 0usize;
        for (update, &slot) in updates.iter_mut().zip(&list[..m]) {
            let s = usize::from(slot);
            let (l0, l1, moments) = self.relight(s, tick);
            *update = (slot, l0, l1, moments);
            let same_l1 = if LINEAR { self.l1_mirror[s] == l1 } else { self.stale[s >> 6] >> (s & 63) & 1 == 0 };
            if self.l0_mirror[s] != l0 || !same_l1 {
                changed[n_changed] = slot;
                n_changed += 1;
            }
            self.stale[s >> 6] &= !(1u64 << (s & 63));
            self.dirty_l1[s >> 6] &= !(1u64 << (s & 63));
            if self.dirty_l1[s >> 6] == 0 {
                self.dirty_l0 &= !(1u64 << (s >> 6));
            }
        }
        self.pending_count -= m;
        checks += m as u64;
        for &(slot, l0, l1, moments) in &updates[..m] {
            let s = usize::from(slot);
            if self.l0_mirror[s] != l0 {
                self.l0_mirror[s] = l0;
                for n in self.neighbours(s) {
                    self.stale[n >> 6] |= 1u64 << (n & 63);
                }
            }
            self.cheb_moments[s] = moments;
            if LINEAR {
                self.l1_mirror[s] = l1;
            }
        }

        // A probe whose two words are the uploaded ones needs no copy. Without them the rest may fall
        // into more boxes than the limits allow, and then all are copied.
        if m > n_changed && !LINEAR {
            let less = plan_gi_copies(&changed[..n_changed]);
            if less.fits() {
                plan = less;
            }
        }
        let word_of = |slot: usize, plane: usize| {
            let at = updates[..m].binary_search_by_key(&slot, |u| usize::from(u.0)).expect("a copied probe was updated");
            if plane == 0 { updates[at].1 } else { updates[at].2 }
        };
        if LINEAR {
            for (k, &slot) in changed[..n_changed].iter().enumerate() {
                let (c, x, y, z) = Self::slot_ring(usize::from(slot));
                for plane in 0..2 {
                    self.staging[2 * k + plane] = word_of(usize::from(slot), plane);
                    self.native_tex[Self::native_texel_idx(plane, c, x, y, z)] = self.staging[2 * k + plane];
                }
            }
            return (m, 2 * n_changed, self.pending_count, checks);
        }
        for copy in &plan.copies[..plan.len] {
            for r in 0..copy.h * copy.d {
                let (y, layer) = if copy.d == 1 { (copy.y + r, copy.z) } else { (copy.y, copy.z + r) };
                for i in 0..copy.w {
                    let (c, x, z) = (layer >> 4, copy.x + i, layer & 15);
                    let staged = (copy.row + r) * GI_ROW_WORDS + copy.word + i;
                    self.staging[staged] = word_of(Self::slot_idx(c, x, y, z), copy.plane);
                    self.native_tex[Self::native_texel_idx(copy.plane, c, x, y, z)] = self.staging[staged];
                }
            }
        }
        self.last_rows = plan.rows;
        (m, plan.len, self.pending_count, checks)
    }
}

/// One copy from staging into the 16 x 8 x 32 texture of a plane: the box at texel (x, y, z), where z is
/// 16 * cascade + the ring's z, from the staging rows at `row`, `word` words in. `h` or `d` is 1.
#[derive(Clone, Copy, Debug, Default)]
struct GiCopy {
    plane: usize,
    x: usize,
    y: usize,
    z: usize,
    w: usize,
    h: usize,
    d: usize,
    row: usize,
    word: usize,
}

/// The copies of a frame and the 256 B staging rows they use. `len` and `rows` keep counting past the
/// limits, and `copies` does not.
#[derive(Clone, Copy, Debug, Default)]
struct GiCopyPlan {
    copies: [GiCopy; GI_MAX_COPIES],
    len: usize,
    rows: usize,
}

impl GiCopyPlan {
    fn fits(&self) -> bool {
        self.len <= GI_MAX_COPIES && self.rows <= GI_STAGING_ROWS
    }
}

/// Copy commands and 256 B staging rows for these slots over both planes.
fn plan_gi_copies(slots: &[u16]) -> GiCopyPlan {
    // set[y][z] bit x, in texels of the 16 x 8 x 32 texture. A box stays inside one cascade.
    let mut set = [[0u16; 32]; 8];
    for &s in slots {
        let (c, x, y, z) = Gi1V4State::slot_ring(usize::from(s));
        set[y][(c << 4) | z] |= 1 << x;
    }
    let mut plan = GiCopyPlan::default();
    let mut shelves = [(0usize, 0usize, 0usize); 64]; // (first row, rows, words used)
    let mut n_sh = 0usize;
    for z in 0..32 {
        for y in 0..8 {
            while set[y][z] != 0 {
                let x = set[y][z].trailing_zeros();
                let w = (set[y][z] >> x).trailing_ones();
                let mask = (((1u32 << w) - 1) << x) as u16;
                let mut h = 1;
                while y + h < 8 && set[y + h][z] & mask == mask {
                    h += 1;
                }
                let mut d = 1;
                while (z & 15) + d < 16 && (y..y + h).all(|k| set[k][z + d] & mask == mask) {
                    d += 1;
                }
                for k in y..y + h {
                    for l in z..z + d {
                        set[k][l] &= !mask;
                    }
                }
                // h <= d: one command per y (w, 1, d), d rows; otherwise one per z (w, h, 1), h rows.
                let (n, rows) = if h <= d { (h, d) } else { (d, h) };
                let w = w as usize;
                for k in 0..2 * n {
                    let shelf = match shelves[..n_sh].iter_mut().find(|q| q.1 >= rows && q.2 + w <= GI_ROW_WORDS) {
                        Some(q) => q,
                        None => {
                            let at = n_sh.min(63);
                            shelves[at] = (plan.rows, rows, 0);
                            n_sh = at + 1;
                            plan.rows += rows;
                            &mut shelves[at]
                        }
                    };
                    if plan.len < GI_MAX_COPIES {
                        let step = k % n;
                        plan.copies[plan.len] = GiCopy {
                            plane: k / n,
                            x: x as usize,
                            y: if h <= d { y + step } else { y },
                            z: if h <= d { z } else { z + step },
                            w,
                            h: if h <= d { 1 } else { h },
                            d: if h <= d { d } else { 1 },
                            row: shelf.0,
                            word: shelf.2,
                        };
                    }
                    shelf.2 += w;
                    plan.len += 1;
                }
            }
        }
    }
    plan
}

/// Where the 6 mips of a 32² cube face lie in its 48 x 32 atlas layer: `(x, y, size)`.
const RF1_ATLAS_MIPS: [(usize, usize, usize); 6] = [(0, 0, 32), (32, 0, 16), (32, 16, 8), (40, 16, 4), (44, 16, 2), (46, 16, 1)];

/// The RF1 v2.1 atlas for a number of cube probes: one 48 x 32 layer for each face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rf1Atlas {
    layers: usize,
    /// Copies out of the target and into the atlas, one each a layer.
    copy_pairs: usize,
    bytes: usize,
    /// The mips of a layer lie inside it and apart.
    disjoint: bool,
}

fn plan_rf1_atlas(probes: usize) -> Rf1Atlas {
    let mut used = [false; 48 * 32];
    let mut disjoint = true;
    for (ox, oy, size) in RF1_ATLAS_MIPS {
        for (x, y) in (oy..oy + size).flat_map(|y| (ox..ox + size).map(move |x| (x, y))) {
            disjoint &= x < 48 && y < 32 && !std::mem::replace(&mut used[(y * 48 + x) % (48 * 32)], true);
        }
    }
    let layers = 6 * probes;
    Rf1Atlas { layers, copy_pairs: layers, bytes: layers * 48 * 32 * 4, disjoint }
}

/// Roughness levels of a reflection probe.
const RF1_LODS: usize = 5;
/// First texel of each octahedral mip of 64, 32, 16, 8 and 4 texels a side, and the texels of a probe.
const OCT_MIPS: [usize; RF1_LODS + 1] = [0, 4_096, 5_120, 5_376, 5_440, 5_456];
/// First texel of each mip of a cube face of 32 texels a side, and the texels of a face.
const CUBE_MIPS: [usize; 7] = [0, 1_024, 1_280, 1_344, 1_360, 1_364, 1_365];

/// Direction of a texel of octahedral mip `m`. The outer ring repeats the texels that lie next to it on
/// the sphere, so filtering near the border is seamless.
fn oct_texel_dir(m: usize, x: usize, y: usize) -> [f32; 3] {
    let inner = (64 >> m) - 2i32;
    let (mut i, mut j) = (x as i32 - 1, y as i32 - 1);
    if !(0..inner).contains(&i) {
        (i, j) = (if i < 0 { 0 } else { inner - 1 }, inner - 1 - j);
    }
    if !(0..inner).contains(&j) {
        (i, j) = (inner - 1 - i, if j < 0 { 0 } else { inner - 1 });
    }
    oct_decode([(i as f32 + 0.5) / inner as f32, (j as f32 + 0.5) / inner as f32])
}

/// Mix the two mips around `lod`, each sampled on its own.
fn mix_lods(lod: f32, sample: impl Fn(usize) -> [f32; 3]) -> [f32; 3] {
    let low = (det_floor_i32(lod).max(0) as usize).min(RF1_LODS - 1);
    let (a, b) = (sample(low), sample((low + 1).min(RF1_LODS - 1)));
    let t = (lod - low as f32).clamp(0.0, 1.0);
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

/// First texel of each mip of the 128 x 128 texture that holds four octahedral probes, and its texels.
const RF1_OCT_ATLAS_MIPS: [usize; RF1_LODS + 1] = [0, 16_384, 20_480, 21_504, 21_760, 21_824];
/// The 5 mips take 87,296 B, and the texture 6 pages of 16 KiB.
const RF1_OCT_ATLAS_BYTES: usize = 98_304;
const _: () = assert!(4 * RF1_OCT_ATLAS_MIPS[RF1_LODS] <= RF1_OCT_ATLAS_BYTES);
/// Six 32 x 32 `Rgba16Float` faces, which stay until the pack.
const RF1_CAPTURE_BYTES: usize = 6 * 32 * 32 * 8;
/// The `R32Uint` pack target.
const RF1_PACK_W: usize = 512;
const RF1_PACK_H: usize = 8;
/// Words of the 4 KiB staging buffer, in rows of 64.
const RF1_STAGING_WORDS: usize = 1_024;

/// The quadrant of a probe in the texture.
fn oct_quadrant(probe: usize) -> [usize; 2] {
    [probe & 1, probe >> 1]
}

/// One mip of a probe out of the texture. `uv` lies in the probe's own map, and `(quadrant + uv) / 2` in the texture.
fn sample_oct_quadrant(atlas: &[u32], probe: usize, m: usize, uv: [f32; 2]) -> [f32; 3] {
    let q = oct_quadrant(probe);
    let size = 128 >> m;
    let level = &atlas[RF1_OCT_ATLAS_MIPS[m]..RF1_OCT_ATLAS_MIPS[m + 1]];
    sample_bilinear_2d(level, size, size, (q[0] as f32 + uv[0]) / 2.0, (q[1] as f32 + uv[1]) / 2.0)
}

/// Read an octahedral probe. The border is a larger share of each smaller mip, so every mip has its own
/// texture coordinate. The border also keeps the filter inside the quadrant.
fn sample_oct_probe(atlas: &[u32], probe: usize, dir: [f32; 3], lod: f32) -> [f32; 3] {
    let oct = oct_encode(dir);
    mix_lods(lod, |m| {
        let size = 64usize >> m;
        sample_oct_quadrant(atlas, probe, m, oct.map(|c| (1.0 + c * (size - 2) as f32) / size as f32))
    })
}

/// A strip of a probe's mip in the pack target: `w` x `h` texels at `(x, 0)`, from row `y` of the mip.
#[derive(Clone, Copy, Debug)]
struct OctStrip {
    mip: usize,
    y: usize,
    w: usize,
    h: usize,
    x: usize,
}

/// The strips of the two pack passes: mip 0 first, and the other mips once its copies are done.
fn oct_pack_passes() -> [Vec<OctStrip>; 2] {
    let strips = |mips: std::ops::Range<usize>| {
        let mut x = 0;
        let mut out = Vec::new();
        for mip in mips {
            let size = 64usize >> mip;
            for y in (0..size).step_by(RF1_PACK_H) {
                out.push(OctStrip { mip, y, w: size, h: size.min(RF1_PACK_H), x });
                x += size;
            }
        }
        out
    };
    [strips(0..1), strips(1..RF1_LODS)]
}

/// Pack one probe of linear radiance through the target and the staging rows into its quadrant. Returns the strips
/// copied.
fn pack_oct_probe(light: &[[f32; 3]], passes: &[Vec<OctStrip>; 2], target: &mut [u32], staging: &mut [u32], atlas: &mut [u32], probe: usize) -> u64 {
    let q = oct_quadrant(probe);
    for pass in passes {
        for s in pass {
            for row in 0..s.h {
                let from = &light[OCT_MIPS[s.mip] + (s.y + row) * s.w..][..s.w];
                for (word, rgb) in target[row * RF1_PACK_W + s.x..][..s.w].iter_mut().zip(from) {
                    *word = pack_probe_rgb9e5(*rgb);
                }
            }
        }
        for s in pass {
            for row in 0..s.h {
                staging[row * GI_ROW_WORDS..][..s.w].copy_from_slice(&target[row * RF1_PACK_W + s.x..][..s.w]);
            }
            for row in 0..s.h {
                let to = RF1_OCT_ATLAS_MIPS[s.mip] + (q[1] * s.w + s.y + row) * 2 * s.w + q[0] * s.w;
                atlas[to..][..s.w].copy_from_slice(&staging[row * GI_ROW_WORDS..][..s.w]);
            }
        }
    }
    passes.iter().map(|p| p.len() as u64).sum()
}

#[inline]
fn oct_encode(n: [f32; 3]) -> [f32; 2] {
    let denom = det_abs_f32(n[0]) + det_abs_f32(n[1]) + det_abs_f32(n[2]);
    let inv = 1.0 / denom.max(1e-12);
    let mut x = n[0] * inv;
    let mut z = n[2] * inv;
    if n[1] < 0.0 {
        let ox = (1.0 - det_abs_f32(z)) * if x >= 0.0 { 1.0 } else { -1.0 };
        let oz = (1.0 - det_abs_f32(x)) * if z >= 0.0 { 1.0 } else { -1.0 };
        x = ox;
        z = oz;
    }
    [x * 0.5 + 0.5, z * 0.5 + 0.5]
}

#[inline]
fn oct_decode(uv: [f32; 2]) -> [f32; 3] {
    let ex = uv[0] * 2.0 - 1.0;
    let ez = uv[1] * 2.0 - 1.0;
    let y = 1.0 - det_abs_f32(ex) - det_abs_f32(ez);
    let mut x = ex;
    let mut z = ez;
    if y < 0.0 {
        let ox = (1.0 - det_abs_f32(z)) * if ex >= 0.0 { 1.0 } else { -1.0 };
        let oz = (1.0 - det_abs_f32(ex)) * if ez >= 0.0 { 1.0 } else { -1.0 };
        x = ox;
        z = oz;
    }
    v3_norm([x, y, z])
}

/// A smooth HDR sky with a sun lobe, as a GGX filter would leave it at roughness level `m`.
fn rough_sky(dir: [f32; 3], m: usize) -> [f32; 3] {
    let keep = [1.0f32, 0.92, 0.8, 0.62, 0.4][m];
    let up = dir[1].clamp(-1.0, 1.0) * keep;
    let sun_dot = v3_dot(dir, v3_norm([0.45, 0.75, 0.48])).clamp(0.0, 1.0);
    let sky = 0.25 + 0.35 * (up * 0.5 + 0.5);
    // The mean of the lobe over the sphere is 1/6.
    let sun = 0.45 * (keep * sun_dot * sun_dot + (1.0 - keep) / 6.0);
    [sky * 0.7 + sun, sky * 0.85 + sun * 0.92, sky + sun * 0.75]
}

#[inline]
fn sample_bilinear_2d(tex: &[u32], w: usize, h: usize, u: f32, v: f32) -> [f32; 3] {
    let fx = (u * (w as f32) - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (v * (h as f32) - 0.5).clamp(0.0, (h - 1) as f32);
    let x0 = det_floor_i32(fx) as usize;
    let y0 = det_floor_i32(fy) as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - (x0 as f32);
    let ty = fy - (y0 as f32);
    let c00 = unpack_rgb9e5(tex[y0 * w + x0]);
    let c10 = unpack_rgb9e5(tex[y0 * w + x1]);
    let c01 = unpack_rgb9e5(tex[y1 * w + x0]);
    let c11 = unpack_rgb9e5(tex[y1 * w + x1]);
    let mut out = [0.0f32; 3];
    for ch in 0..3 {
        let top = c00[ch] + (c10[ch] - c00[ch]) * tx;
        let bot = c01[ch] + (c11[ch] - c01[ch]) * tx;
        out[ch] = top + (bot - top) * ty;
    }
    out
}

#[inline]
fn eval_obb_record(
    rec: &ObbProbeRecord96,
    idx: usize,
    pos: [f32; 3],
    refl: [f32; 3],
    best_w: &mut f32,
    best_idx: &mut i32,
    best_dir: &mut [f32; 3],
) {
    let rel = [
        pos[0] - rec.center_and_flags[0],
        pos[1] - rec.center_and_flags[1],
        pos[2] - rec.center_and_flags[2],
    ];
    let lx = rel[0] * rec.inv_row0[0] + rel[1] * rec.inv_row0[1] + rel[2] * rec.inv_row0[2];
    let ly = rel[0] * rec.inv_row1[0] + rel[1] * rec.inv_row1[1] + rel[2] * rec.inv_row1[2];
    let lz = rel[0] * rec.inv_row2[0] + rel[1] * rec.inv_row2[1] + rel[2] * rec.inv_row2[2];
    let hx = rec.half_extents_fade[0].max(1e-3);
    let hy = rec.half_extents_fade[1].max(1e-3);
    let hz = rec.half_extents_fade[2].max(1e-3);
    let fade = rec.half_extents_fade[3].max(1e-3);
    let dx = (hx - det_abs_f32(lx)) / fade;
    let dy = (hy - det_abs_f32(ly)) / fade;
    let dz = (hz - det_abs_f32(lz)) / fade;
    let w = dx.min(dy).min(dz).clamp(0.0, 1.0);
    if w > *best_w {
        *best_w = w;
        *best_idx = idx as i32;
        let dlx = refl[0] * rec.inv_row0[0] + refl[1] * rec.inv_row0[1] + refl[2] * rec.inv_row0[2];
        let dly = refl[0] * rec.inv_row1[0] + refl[1] * rec.inv_row1[1] + refl[2] * rec.inv_row1[2];
        let dlz = refl[0] * rec.inv_row2[0] + refl[1] * rec.inv_row2[1] + refl[2] * rec.inv_row2[2];
        let mut t_max = f32::MAX;
        let pairs = [(lx, dlx, hx), (ly, dly, hy), (lz, dlz, hz)];
        for &(o, d, h) in &pairs {
            if det_abs_f32(d) > 1e-5 {
                let t1 = (h - o) / d;
                let t2 = (-h - o) / d;
                let tf = t1.max(t2);
                if tf > 0.0 && tf < t_max {
                    t_max = tf;
                }
            }
        }
        if t_max.is_finite() && t_max < 1e6 {
            let hit_w = v3_add(pos, v3_scale(refl, t_max));
            let cap_o = [
                rec.capture_origin_layer[0],
                rec.capture_origin_layer[1],
                rec.capture_origin_layer[2],
            ];
            *best_dir = v3_norm(v3_sub(hit_w, cap_o));
        }
    }
}

/// 32 B X-sector acceleration bitmask for bit-exact O(1..2) culling over 12 OBB parallax probes.
#[inline]
fn build_obb_zone_masks(ubo: &ObbProbeUbo2048) -> [u16; 16] {
    let mut masks = [0u16; 16];
    let count = (ubo.header[0] as usize).min(12);
    for i in 0..count {
        let rec = &ubo.records[i];
        let cx = rec.center_and_flags[0];
        let rx = rec.half_extents_fade[0].max(0.0)
            + rec.half_extents_fade[1].max(0.0)
            + rec.half_extents_fade[2].max(0.0);
        let b0 = det_floor_i32((cx - rx + 128.0) / 16.0).clamp(0, 15) as usize;
        let b1 = det_floor_i32((cx + rx + 128.0) / 16.0).clamp(0, 15) as usize;
        for mask in &mut masks[b0..=b1] {
            *mask |= 1u16 << i;
        }
    }
    masks
}

/// Direction of a texel of a cube face of `size` texels a side.
fn cube_texel_dir(face: usize, size: usize, x: usize, y: usize) -> [f32; 3] {
    let [u, v] = [x, y].map(|t| (t as f32 + 0.5) / size as f32 * 2.0 - 1.0);
    v3_norm(match face {
        0 => [1.0, -v, -u],
        1 => [-1.0, -v, u],
        2 => [u, 1.0, v],
        3 => [u, -1.0, -v],
        4 => [u, -v, 1.0],
        _ => [-u, -v, -1.0],
    })
}

/// Read a cube probe at a roughness level.
fn sample_cube_probe(probe: &[u32], dir: [f32; 3], lod: f32) -> [f32; 3] {
    let [ax, ay, az] = dir.map(det_abs_f32);
    let (face, major, u, v) = if ax >= ay && ax >= az {
        if dir[0] >= 0.0 { (0, ax, -dir[2], -dir[1]) } else { (1, ax, dir[2], -dir[1]) }
    } else if ay >= az {
        if dir[1] >= 0.0 { (2, ay, dir[0], dir[2]) } else { (3, ay, dir[0], -dir[2]) }
    } else if dir[2] >= 0.0 {
        (4, az, dir[0], -dir[1])
    } else {
        (5, az, -dir[0], -dir[1])
    };
    let [u, v] = [u, v].map(|c| (c / major.max(1e-6) * 0.5 + 0.5).clamp(0.0, 1.0));
    let face = &probe[face * CUBE_MIPS[6]..];
    mix_lods(lod, |m| sample_bilinear_2d(&face[CUBE_MIPS[m]..CUBE_MIPS[m + 1]], 32 >> m, 32 >> m, u, v))
}

#[inline]
fn select_obb_probe_parallax_fast_counted(
    ubo: &ObbProbeUbo2048,
    zone_masks: &[u16; 16],
    pos: [f32; 3],
    refl: [f32; 3],
) -> (i32, [f32; 3], u64) {
    let bucket = det_floor_i32((pos[0] + 128.0) / 16.0).clamp(0, 15) as usize;
    let mut mask = zone_masks[bucket];
    let mut best_idx = -1i32;
    let mut best_w = 0.0f32;
    let mut best_dir = refl;
    let mut evals = 0u64;
    while mask != 0 {
        let i = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        evals += 1;
        eval_obb_record(&ubo.records[i], i, pos, refl, &mut best_w, &mut best_idx, &mut best_dir);
    }
    (best_idx, best_dir, evals)
}

#[cfg(test)]
#[inline]
fn select_obb_probe_parallax_fast(
    ubo: &ObbProbeUbo2048,
    zone_masks: &[u16; 16],
    pos: [f32; 3],
    refl: [f32; 3],
) -> (i32, [f32; 3]) {
    let (idx, dir, _) = select_obb_probe_parallax_fast_counted(ubo, zone_masks, pos, refl);
    (idx, dir)
}

/// 12-OBB parallax reflection selector matching max weight, lowest stable ID tie-break.
#[inline]
fn select_obb_probe_parallax(ubo: &ObbProbeUbo2048, pos: [f32; 3], refl: [f32; 3]) -> (i32, [f32; 3]) {
    let count = (ubo.header[0] as usize).min(12);
    let mut best_idx = -1i32;
    let mut best_w = 0.0f32;
    let mut best_dir = refl;
    for i in 0..count {
        eval_obb_record(&ubo.records[i], i, pos, refl, &mut best_w, &mut best_idx, &mut best_dir);
    }
    (best_idx, best_dir)
}

/// Pack one cube probe of linear radiance into its bank through a staging buffer of whole 256 B rows. Returns the
/// parts copied.
fn upload_probe(source: &[[f32; 3]], staging: &mut [u32], bank: &mut [u32]) -> u64 {
    let parts = source.len().div_ceil(staging.len()) as u64;
    for (from, to) in source.chunks(staging.len()).zip(bank.chunks_mut(staging.len())) {
        for (s, rgb) in staging.iter_mut().zip(from) {
            *s = pack_rgb9e5(rgb[0], rgb[1], rgb[2]);
        }
        to[..from.len()].copy_from_slice(&staging[..from.len()]);
    }
    parts
}

/// Root mean square difference over all channels.
fn rgb_rmse(a: &[[f32; 3]], b: &[[f32; 3]]) -> f64 {
    let sum: f64 = a.iter().flatten().zip(b.iter().flatten()).map(|(x, y)| f64::from(x - y) * f64::from(x - y)).sum();
    det_sqrt_f64(sum / (3 * a.len()) as f64)
}

fn run_g16() -> KernelResult {
    const N_QUERIES: usize = 1024;
    const FRAMES: u32 = 60;
    // 150 m/s along X, Z and Y, on two diagonals, and along (100, 133, 100), a steep climb that needs
    // more probes. That heading passes 192 probes a frame above 180 m/s.
    const HEADINGS: [[f32; 3]; 6] = [
        [150.0, 0.0, 0.0],
        [0.0, 0.0, 150.0],
        [0.0, 150.0, 0.0],
        [106.07, 0.0, 106.07],
        [86.6, 86.6, 86.6],
        [77.24, 102.73, 77.24],
    ];

    /// Fill the probes in flight at the first heading's speed, so the bench starts from a steady state.
    fn warmed<const LINEAR: bool>() -> Gi1State<LINEAR> {
        let mut gi = Gi1State::new();
        for fr in 0..24 {
            gi.step_flight([0.0; 3], HEADINGS[0], fr);
        }
        gi
    }
    /// Fly all headings. Returns the work and the peaks of pending probes, copies and staging rows.
    fn fly<const LINEAR: bool>(gi: &mut Gi1State<LINEAR>) -> (u64, [usize; 3]) {
        let mut cam = [0.0f32; 3];
        let mut work = 0;
        let mut peak = [0; 3];
        for fr in 0..FRAMES {
            let vel = HEADINGS[fr as usize * HEADINGS.len() / FRAMES as usize];
            cam = v3_add(cam, v3_scale(vel, 1.0 / 30.0));
            let (_, copies, pending, checks) = gi.step_flight(cam, vel, fr + 24);
            work += checks + copies as u64;
            for (p, now) in peak.iter_mut().zip([pending, copies, gi.last_rows]) {
                *p = (*p).max(now);
            }
        }
        (work, peak)
    }
    let gi_base_start = warmed::<true>();
    let gi_v2_start = warmed::<false>();
    let mut gi_base = gi_base_start.clone();
    let mut gi_v2 = gi_v2_start.clone();

    // RF1: 4 probes. The filtered light comes from the GPU in each arm's own layout and is not billed.
    // The baseline is 4 cubes of 32² (8 pages) with 20 KiB for capture, pack and staging. v2 is one 128²
    // texture of 4 octahedral maps (6 pages) with 68 KiB: all six captured faces, the pack target and staging.
    const PROBES: usize = 4;
    let mut cube_bank = vec![0u32; 32_768];
    let mut cube_staging = vec![0u32; 5_120];
    let mut oct_bank = vec![0u32; RF1_OCT_ATLAS_BYTES / 4];
    let mut oct_target = vec![0u32; RF1_PACK_W * RF1_PACK_H];
    let mut oct_staging = vec![0u32; RF1_STAGING_WORDS];
    let oct_passes = oct_pack_passes();
    let cube_stride = cube_bank.len() / PROBES;
    let mut cube_light = Vec::with_capacity(6 * CUBE_MIPS[6]);
    for face in 0..6 {
        for m in 0..6 {
            let size = 32usize >> m;
            cube_light.extend((0..size * size).map(|t| rough_sky(cube_texel_dir(face, size, t % size, t / size), m.min(RF1_LODS - 1))));
        }
    }
    let mut oct_light = Vec::with_capacity(OCT_MIPS[RF1_LODS]);
    for m in 0..RF1_LODS {
        let size = 64usize >> m;
        oct_light.extend((0..size * size).map(|t| rough_sky(oct_texel_dir(m, t % size, t / size), m)));
    }

    let mut obb_ubo = ObbProbeUbo2048::default();
    obb_ubo.header[0] = 12;
    for i in 0..12 {
        let cx = (i as f32) * 18.0 - 90.0;
        obb_ubo.records[i] = ObbProbeRecord96 {
            inv_row0: [1.0, 0.0, 0.0, 0.0],
            inv_row1: [0.0, 1.0, 0.0, 0.0],
            inv_row2: [0.0, 0.0, 1.0, 0.0],
            half_extents_fade: [12.0, 8.0, 12.0, 2.0],
            capture_origin_layer: [cx, 2.0, 0.0, i as f32],
            center_and_flags: [cx, 2.0, 0.0, 1.0],
        };
    }
    let obb_zone_masks = build_obb_zone_masks(&obb_ubo);

    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x16);
    let mut query_dirs = [[0.0f32; 3]; N_QUERIES];
    let mut query_pos = [[0.0f32; 3]; N_QUERIES];
    let mut query_lod = [0.0f32; N_QUERIES];
    for i in 0..N_QUERIES {
        query_dirs[i] = v3_norm([rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.0)]);
        query_pos[i] = [rng.f32_range(-100.0, 100.0), 2.0, rng.f32_range(-10.0, 10.0)];
        query_lod[i] = rng.f32_range(0.0, 4.0);
    }

    let shared_bytes = size_of::<Gi1ViewUbo256>() * 2 + size_of::<ObbProbeUbo2048>();
    let baseline_bytes = (shared_bytes + gi_base.bytes() + 4 * (cube_bank.len() + cube_staging.len())) as u64;
    let v2_bytes = (shared_bytes + gi_v2.bytes() + 4 * (oct_bank.len() + oct_target.len() + oct_staging.len()) + RF1_CAPTURE_BYTES + size_of_val(&obb_zone_masks)) as u64;

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut v2_peak = [0usize; 3];
    let mut base_rgb = vec![[0.0f32; 3]; N_QUERIES];
    let mut v2_rgb = vec![[0.0f32; 3]; N_QUERIES];
    let mut base_pids = [0i32; N_QUERIES];
    let mut v2_pids = [0i32; N_QUERIES];

    fn digest_of<const LINEAR: bool>(gi: &Gi1State<LINEAR>, pids: &[i32], rgb: &[[f32; 3]]) -> Digest {
        let mut d = Digest::new();
        for w in gi.l0_mirror.iter().chain(&gi.native_tex).chain(&gi.cheb_moments) {
            d.push_u32(*w);
        }
        for (p, c) in pids.iter().zip(rgb) {
            d.push_u32(*p as u32);
            for v in c {
                d.push_f32(*v);
            }
        }
        d
    }

    // Work counts probes marked and updated, copy commands, texels packed, boxes tested and mips read.
    let (base_us, v2_us) = paired_bench(
        7,
        2,
        || {
            gi_base.clone_from(&gi_base_start);
            let (mut work, _) = fly(&mut gi_base);
            for probe in cube_bank.chunks_mut(cube_stride) {
                let parts = upload_probe(&cube_light, &mut cube_staging, probe);
                work += cube_light.len() as u64 + parts;
            }
            for q in 0..N_QUERIES {
                let (pid, dir) = select_obb_probe_parallax(&obb_ubo, query_pos[q], query_dirs[q]);
                let probe = pid.max(0) as usize % PROBES;
                base_pids[q] = pid;
                base_rgb[q] = sample_cube_probe(&cube_bank[probe * cube_stride..], dir, query_lod[q]);
                work += 12 + 2;
            }
            base_work = work;
            digest_of(&gi_base, &base_pids, &base_rgb).finish()
        },
        || {
            gi_v2.clone_from(&gi_v2_start);
            let (mut work, peak) = fly(&mut gi_v2);
            v2_peak = peak;
            for probe in 0..PROBES {
                let strips = pack_oct_probe(&oct_light, &oct_passes, &mut oct_target, &mut oct_staging, &mut oct_bank, probe);
                work += oct_light.len() as u64 + strips;
            }
            for q in 0..N_QUERIES {
                let (pid, dir, tested) = select_obb_probe_parallax_fast_counted(&obb_ubo, &obb_zone_masks, query_pos[q], query_dirs[q]);
                let probe = pid.max(0) as usize % PROBES;
                v2_pids[q] = pid;
                v2_rgb[q] = sample_oct_probe(&oct_bank, probe, dir, query_lod[q]);
                work += tested + 2;
            }
            v2_work = work;
            digest_of(&gi_v2, &v2_pids, &v2_rgb).finish()
        },
    );
    let mut dig = digest_of(&gi_v2, &v2_pids, &v2_rgb);

    // After a teleport and two passes over all probes in one light, every probe of both arms holds the
    // words of its own world cell.
    fn settle<const LINEAR: bool>(gi: &mut Gi1State<LINEAR>) -> usize {
        for frame in 0..44 {
            gi.step_flight([2000.0, 800.0, -1500.0], [0.0; 3], 100);
            if frame == 21 && gi.pending_count != 0 {
                return usize::MAX;
            }
        }
        gi.wrong_probes(100)
    }
    let gi_wrong = settle(&mut gi_base).max(settle(&mut gi_v2));
    let gi_same = gi_base.l0_mirror == gi_v2.l0_mirror && gi_base.cheb_moments == gi_v2.cheb_moments;

    // The smallest mip has four texels inside its border, all on the horizon, so it cannot tell up from
    // down and is much coarser than the rest.
    // Each stored mip and one level between two of them against the light they were made from.
    let mut mip_rmse = [0.0f64; RF1_LODS + 1];
    for (k, rmse) in mip_rmse.iter_mut().enumerate() {
        let lod = if k < RF1_LODS { k as f32 } else { 2.5 };
        let got: Vec<_> = query_dirs.iter().map(|d| sample_oct_probe(&oct_bank, k % PROBES, *d, lod)).collect();
        let want: Vec<_> = query_dirs.iter().map(|d| mix_lods(lod, |m| rough_sky(*d, m))).collect();
        *rmse = rgb_rmse(&got, &want);
        dig.push_f64(*rmse);
    }
    let mips_ok = mip_rmse.iter().zip([0.002, 0.003, 0.007, 0.02, 0.075, 0.014]).all(|(got, most)| *got < most);
    let arms_rmse = rgb_rmse(&base_rgb, &v2_rgb);

    let atlases = [6, 12].map(plan_rf1_atlas);
    let atlas_ok = atlases.iter().all(|a| a.disjoint) && atlases[0].bytes == 221_184 && atlases[1].bytes == 442_368;
    let gi_no_inf = gi_v2
        .l0_mirror
        .iter()
        .all(|&w| unpack_rgb9e5(w).iter().all(|c| c.is_finite() && *c * 3.41 < 64_512.0));
    let dipole_sign_ok = rgb9e5_red_diff(pack_rgb9e5(4.0, 4.0, 4.0), pack_rgb9e5(0.99, 0.99, 0.99)) > 2.5;

    let invariant_ok = atlas_ok
        && mips_ok
        && base_pids == v2_pids
        && arms_rmse < 0.025
        && dipole_sign_ok
        && gi_wrong == 0
        && gi_same
        && v2_peak[0] <= 256
        && v2_peak[1] <= GI_MAX_COPIES
        && v2_peak[2] <= GI_STAGING_ROWS
        && gi_no_inf;

    KernelResult {
        id: "G16",
        name: "hi1_hi4_gi_scroll_rf1_pack_v2",
        subsystem: "D39/HI1-4",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: pct_reduction(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: dig.finish(),
        invariant_ok,
        notes: format!(
            "pending={}<=256, copies={}<=32, rows={}<=24, wrong_probes={gi_wrong}, atlas_pairs={}/{}, oct_rmse={:.5}..{:.5}, arms_rmse={arms_rmse:.5}, L0_only=16KiB",
            v2_peak[0], v2_peak[1], v2_peak[2], atlases[0].copy_pairs, atlases[1].copy_pairs, mip_rmse[0], mip_rmse[4]
        ),
    }
}

// ============================================================================
// 6. G17 · HI3/HI5 SwimHydro, Hermite64, WetLens, LeGall 5/3 Rice & Flight CCD
// ============================================================================

/// 8-band Gerstner wave height + orbital velocity evaluated in `f64` at `±50 km`.
fn sample_gerstner_8band_f64(pos: [f64; 3], t_sec: f64) -> (f64, [f32; 3], u64) {
    const BANDS: [(f64, f64, f64, f64, f64); 8] = [
        (0.45, 0.14, 0.08, 1.15, 0.90),
        (0.30, 0.18, -0.10, 1.45, 0.65),
        (0.18, -0.22, 0.15, 1.80, 0.45),
        (0.12, 0.30, 0.25, 2.25, 0.30),
        (0.08, -0.42, -0.35, 2.80, 0.20),
        (0.05, 0.55, -0.48, 3.40, 0.15),
        (0.03, -0.75, 0.62, 4.10, 0.10),
        (0.02, 0.95, 0.85, 5.00, 0.08),
    ];
    let mut y = 0.0f64;
    let mut vx = 0.0f64;
    let mut vy = 0.0f64;
    let mut vz = 0.0f64;
    for &(amp, kx, kz, w, q) in &BANDS {
        let phase = kx * pos[0] + kz * pos[2] - w * t_sec;
        let (s, c) = det_sin_cos_f64(phase);
        y += amp * c;
        vx += amp * w * kx * q * c;
        vy += -amp * w * s;
        vz += amp * w * kz * q * c;
    }
    (y, [vx as f32, vy as f32, vz as f32], 8)
}

/// Swim step with drag taken implicitly: the speed relative to the water never grows from the drag,
/// `|v_rel_next| <= |v_rel + a_ext * dt|`. A current or a wave still carries the body along, so its own
/// energy can rise. Returns the energy over the wave surface and the wave bands evaluated.
fn swim_hydro_step_v2(
    pos: &mut [f64; 3],
    vel: &mut [f32; 3],
    buoyancy_ratio: f32,
    t_sec: f64,
    dt: f32,
    thrust: [f32; 3],
) -> (f64, u64) {
    let (y_surf, v_orb, trig_ops) = sample_gerstner_8band_f64(*pos, t_sec);
    (swim_hydro_step_cached_v2(pos, vel, y_surf, v_orb, buoyancy_ratio, dt, thrust), trig_ops)
}

/// The river's current, over which the waves run.
const RIVER_CURRENT: [f32; 3] = [0.65, 0.0, -0.25];

/// Pull of buoyancy, weight and thrust on a swimmer.
fn swim_external_accel(y: f64, y_surf: f64, buoyancy_ratio: f32, thrust: [f32; 3]) -> [f32; 3] {
    let sub_frac = (((y_surf + 0.9 - y) as f32) / 1.8).clamp(0.0, 1.0);
    [thrust[0], thrust[1] + 9.81 * (sub_frac * buoyancy_ratio - 1.0), thrust[2]]
}

/// [`swim_hydro_step_v2`] with a wave sample that the swimmers of a pod share.
#[inline]
fn swim_hydro_step_cached_v2(
    pos: &mut [f64; 3],
    vel: &mut [f32; 3],
    y_surf: f64,
    v_orb: [f32; 3],
    buoyancy_ratio: f32,
    dt: f32,
    thrust: [f32; 3],
) -> f64 {
    let v_water = v3_add(v_orb, RIVER_CURRENT);
    let v_rel = v3_sub(*vel, v_water);
    let a_ext = swim_external_accel(pos[1], y_surf, buoyancy_ratio, thrust);
    let denom = 1.0 + dt * (0.45 + 0.85 * v3_len(v_rel));
    let v_rel_next = [0, 1, 2].map(|k| (v_rel[k] + a_ext[k] * dt) / denom);
    *vel = v3_add(v_water, v_rel_next);
    for k in 0..3 {
        pos[k] += f64::from(vel[k]) * f64::from(dt);
    }
    let ke = 0.5 * f64::from(v3_dot(*vel, *vel));
    let pe = 9.81 * det_abs_f64(pos[1] - y_surf);
    ke + pe
}

/// Negative control: an explicit forward Euler swim step (`pos += v_old * dt`, gains energy on bobbing turns).
#[cfg(test)]
fn swim_hydro_step_baseline(
    pos: &mut [f32; 3],
    vel: &mut [f32; 3],
    buoyancy_ratio: f32,
    t_sec: f64,
    dt: f32,
) -> (f64, u64) {
    let (y_surf, v_orb, trig_ops) =
        sample_gerstner_8band_f64([pos[0] as f64, pos[1] as f64, pos[2] as f64], t_sec);
    let v_old = *vel;
    let v_rel = v3_sub(v_old, v_orb);
    let sub_frac = ((((y_surf as f32) + 0.9 - pos[1]) / 1.8)).clamp(0.0, 1.0);
    let a_buoy = 9.81 * (sub_frac * buoyancy_ratio - 1.0);
    let v_rel_norm = v3_len(v_rel);
    vel[0] += (-0.85 * v_rel_norm * v_rel[0]) * dt;
    vel[1] += (a_buoy - 0.85 * v_rel_norm * v_rel[1]) * dt;
    vel[2] += (-0.85 * v_rel_norm * v_rel[2]) * dt;
    pos[0] += v_old[0] * dt;
    pos[1] += v_old[1] * dt;
    pos[2] += v_old[2] * dt;
    let ke = 0.5 * v3_dot(*vel, *vel) as f64;
    let pe = 9.81 * ((pos[1] as f64) - y_surf).abs();
    (ke + pe, trig_ops)
}

/// Fits a 4-pt Cubic-Hermite curve across the `17.8 cm` near-plane waterline in 64 B.
fn fit_near_plane_hermite64(cam_x: f64, cam_z: f64, t_sec: f64) -> (NearPlaneHermite64, u64) {
    const HALF_W: f64 = 0.089; // 17.8 cm / 2 at z_near = 0.05 m
    let (h0, _, t0) = sample_gerstner_8band_f64([cam_x - HALF_W, 0.0, cam_z], t_sec);
    let (h1, _, t1) = sample_gerstner_8band_f64([cam_x + HALF_W, 0.0, cam_z], t_sec);
    let (h0_p, _, t2) = sample_gerstner_8band_f64([cam_x - HALF_W + 0.001, 0.0, cam_z], t_sec);
    let (h1_m, _, t3) = sample_gerstner_8band_f64([cam_x + HALF_W - 0.001, 0.0, cam_z], t_sec);
    let m0 = (h0_p - h0) * (2.0 * HALF_W / 0.001);
    let m1 = (h1 - h1_m) * (2.0 * HALF_W / 0.001);
    let ubo = NearPlaneHermite64 {
        h_coeffs: [h0 as f32, h1 as f32, m0 as f32, m1 as f32],
        meta_params: [HALF_W as f32, 0.05, 0.0, 1.0],
        wave_state: [t_sec as f32, 0.0, 0.0, 0.0],
        flags_and_pad: [1, 0, 0, 0],
    };
    (ubo, t0 + t1 + t2 + t3)
}

#[inline]
fn eval_near_plane_hermite(ubo: &NearPlaneHermite64, s: f32) -> f32 {
    let s2 = s * s;
    let s3 = s2 * s;
    let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
    let h10 = s3 - 2.0 * s2 + s;
    let h01 = -2.0 * s3 + 3.0 * s2;
    let h11 = s3 - s2;
    h00 * ubo.h_coeffs[0] + h10 * ubo.h_coeffs[2] + h01 * ubo.h_coeffs[1] + h11 * ubo.h_coeffs[3]
}

#[derive(Clone, Copy, Debug)]
struct WetLensSpan {
    a: f64,
    b: f64,
    lo_a: f64,
    hi_a: f64,
    lo_b: f64,
    hi_b: f64,
}

/// What the wet lens solver found in a span of ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WetLensResult {
    evals: usize,
    skips: usize,
    /// Times the lens passed the surface.
    crossings: usize,
    /// The tick in which it last left the water.
    exit_tick: Option<i64>,
    /// Part of the span could not be decided: it became too short, the stack was full, or the samples
    /// ran out. The caller keeps the lens as it was.
    unresolved: bool,
}

/// 16-slot fixed-stack interval `WetLens` solver (0 recursion, 0 heap allocs). `sample_fn` gives the
/// height over the water and the largest error of that value. The bounds are per tick and per tick².
fn wet_lens_interval_solve<F>(
    t_start: f64,
    t_end: f64,
    speed_bound: f64,
    accel_bound: f64,
    mut sample_fn: F,
) -> WetLensResult
where
    F: FnMut(f64) -> (f64, f64),
{
    let mut stack = [WetLensSpan {
        a: 0.0,
        b: 0.0,
        lo_a: 0.0,
        hi_a: 0.0,
        lo_b: 0.0,
        hi_b: 0.0,
    }; 16];
    let (va, ea) = sample_fn(t_start);
    let (vb, eb) = sample_fn(t_end);
    let mut evals = 2usize;
    let mut skips = 0usize;
    let mut crossings = 0usize;
    let mut exit_tick = None;
    let mut unresolved = false;

    stack[0] = WetLensSpan {
        a: t_start,
        b: t_end,
        lo_a: va - ea,
        hi_a: va + ea,
        lo_b: vb - eb,
        hi_b: vb + eb,
    };
    let mut sp = 1usize;
    while sp > 0 && evals < 65 {
        sp -= 1;
        let span = stack[sp];
        let dt = span.b - span.a;
        let wet_a = span.hi_a < 0.0;
        let wet_b = span.hi_b < 0.0;
        if wet_a == wet_b {
            let (u, v) = if wet_a {
                (-span.hi_a, -span.hi_b)
            } else {
                (span.lo_a, span.lo_b)
            };
            let min_uv = u.min(v);
            if min_uv > 0.0 && (u + v > speed_bound * dt || min_uv > accel_bound * dt * dt * 0.125)
            {
                skips += 1;
                continue;
            }
        }
        let sep = (span.lo_a - span.hi_b).max(span.lo_b - span.hi_a);
        if sep > accel_bound * dt * dt * 0.5 {
            if wet_a == wet_b {
                continue;
            }
            if dt <= 1.0 {
                crossings += 1;
                exit_tick = if wet_b {
                    None
                } else {
                    Some(det_ceil_i64(span.b))
                };
                continue;
            }
        }
        if dt <= (1.0 / 4096.0) || sp + 2 >= 16 {
            unresolved = true;
            continue;
        }
        let mid = if dt > 1.0 {
            let ia = det_floor_i64(span.a);
            let ib = det_floor_i64(span.b);
            ((ia + ib) / 2) as f64
        } else {
            0.5 * (span.a + span.b)
        };
        let (vm, em) = sample_fn(mid);
        evals += 1;
        let lo_m = vm - em;
        let hi_m = vm + em;
        // Push right first so left is popped first (chronological order)
        stack[sp] = WetLensSpan {
            a: mid,
            b: span.b,
            lo_a: lo_m,
            hi_a: hi_m,
            lo_b: span.lo_b,
            hi_b: span.hi_b,
        };
        stack[sp + 1] = WetLensSpan {
            a: span.a,
            b: mid,
            lo_a: span.lo_a,
            hi_a: span.hi_a,
            lo_b: lo_m,
            hi_b: hi_m,
        };
        sp += 2;
    }
    unresolved |= sp > 0;
    WetLensResult { evals, skips, crossings, exit_tick, unresolved }
}

/// 1D reversible integer 5/3 LeGall lifting transform (arbitrary length `n`, symmetric edge).
fn legall53_fwd_1d(src: &[i32], dst: &mut [i32]) {
    let n = src.len();
    let nl = (n + 1) / 2;
    let nh = n / 2;
    for i in 0..nh {
        let left = src[2 * i];
        let right = if 2 * i + 2 < n { src[2 * i + 2] } else { left };
        dst[nl + i] = src[2 * i + 1] - ((left + right) >> 1);
    }
    for i in 0..nl {
        let d_prev = if i > 0 { dst[nl + i - 1] } else { dst[nl] };
        let d_curr = if i < nh { dst[nl + i] } else { dst[nl + nh - 1] };
        dst[i] = src[2 * i] + ((d_prev + d_curr + 2) >> 2);
    }
}

/// Inverse of [`legall53_fwd_1d`]. It wraps on overflow, which only a damaged cell can cause.
fn legall53_inv_1d(src: &[i32], dst: &mut [i32]) {
    let n = src.len();
    let nl = (n + 1) / 2;
    let nh = n / 2;
    for i in 0..nl {
        let d_prev = if i > 0 { src[nl + i - 1] } else { src[nl] };
        let d_curr = if i < nh { src[nl + i] } else { src[nl + nh - 1] };
        dst[2 * i] = src[i].wrapping_sub(d_prev.wrapping_add(d_curr).wrapping_add(2) >> 2);
    }
    for i in 0..nh {
        let left = dst[2 * i];
        let right = if 2 * i + 2 < n { dst[2 * i + 2] } else { left };
        dst[2 * i + 1] = src[nl + i].wrapping_add(left.wrapping_add(right) >> 1);
    }
}

/// 3-level 2D separable reversible `i32` 5/3 LeGall transform on `129×129` cells, in place.
fn legall53_fwd_2d_3level(buf: &mut [i32; 16_641]) {
    const STRIDE: usize = 129;
    let mut size = 129usize;
    let mut row_in = [0i32; 129];
    let mut row_out = [0i32; 129];
    for _lvl in 0..3 {
        for y in 0..size {
            let base = y * STRIDE;
            row_in[..size].copy_from_slice(&buf[base..(base + size)]);
            legall53_fwd_1d(&row_in[..size], &mut row_out[..size]);
            buf[base..(base + size)].copy_from_slice(&row_out[..size]);
        }
        for x in 0..size {
            for y in 0..size {
                row_in[y] = buf[y * STRIDE + x];
            }
            legall53_fwd_1d(&row_in[..size], &mut row_out[..size]);
            for y in 0..size {
                buf[y * STRIDE + x] = row_out[y];
            }
        }
        size = (size + 1) / 2;
    }
}

/// Inverse of [`legall53_fwd_2d_3level`], in place.
fn legall53_inv_2d_3level(buf: &mut [i32; 16_641]) {
    const STRIDE: usize = 129;
    const SIZES: [usize; 3] = [33, 65, 129];
    let mut row_in = [0i32; 129];
    let mut row_out = [0i32; 129];
    for &size in &SIZES {
        for x in 0..size {
            for y in 0..size {
                row_in[y] = buf[y * STRIDE + x];
            }
            legall53_inv_1d(&row_in[..size], &mut row_out[..size]);
            for y in 0..size {
                buf[y * STRIDE + x] = row_out[y];
            }
        }
        for y in 0..size {
            let base = y * STRIDE;
            row_in[..size].copy_from_slice(&buf[base..(base + size)]);
            legall53_inv_1d(&row_in[..size], &mut row_out[..size]);
            buf[base..(base + size)].copy_from_slice(&row_out[..size]);
        }
    }
}

struct BitWriter<'a> {
    buf: &'a mut Vec<u8>,
    acc: u64,
    bits: u32,
}

impl<'a> BitWriter<'a> {
    #[inline]
    fn write_bits(&mut self, val: u32, nbits: u32) {
        if nbits == 0 {
            return;
        }
        let mask = if nbits == 32 { u64::MAX >> 32 } else { (1u64 << nbits) - 1 };
        self.acc |= (u64::from(val) & mask) << self.bits;
        self.bits += nbits;
        while self.bits >= 8 {
            self.buf.push((self.acc & 0xFF) as u8);
            self.acc >>= 8;
            self.bits -= 8;
        }
    }

    fn flush(self) {
        if self.bits > 0 {
            self.buf.push((self.acc & 0xFF) as u8);
        }
    }
}

struct BitReader<'a> {
    buf: &'a [u8],
    pos: usize,
    acc: u64,
    bits: u32,
    /// More bits were asked for than the buffer holds.
    overrun: bool,
}

impl<'a> BitReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            acc: 0,
            bits: 0,
            overrun: false,
        }
    }

    /// Every byte was read, and the bits left of the last one are zero.
    fn at_end(&self) -> bool {
        !self.overrun && self.pos == self.buf.len() && self.bits < 8 && self.acc == 0
    }

    #[inline]
    fn read_bits(&mut self, nbits: u32) -> u32 {
        while self.bits < nbits && self.pos < self.buf.len() {
            self.acc |= u64::from(self.buf[self.pos]) << self.bits;
            self.pos += 1;
            self.bits += 8;
        }
        self.overrun |= self.bits < nbits;
        let mask = if nbits == 32 { u64::MAX >> 32 } else { (1u64 << nbits) - 1 };
        let v = (self.acc & mask) as u32;
        self.acc >>= nbits;
        self.bits = self.bits.saturating_sub(nbits);
        v
    }
}

#[inline]
fn zigzag_enc(v: i32) -> u32 {
    ((v as u32) << 1) ^ ((v >> 31) as u32)
}

#[inline]
fn zigzag_dec(u: u32) -> i32 {
    ((u >> 1) as i32) ^ (-((u & 1) as i32))
}

/// Why a stored terrain cell cannot be used. The caller keeps the last level of detail and asks for the
/// cell again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CellDecodeError {
    TooShort,
    BadChecksum,
    BadFlag,
    BadLength,
    /// A mask, a Rice parameter or a coefficient that the encoder does not write.
    BadBlock,
    Truncated,
    TrailingData,
    /// A height outside 24 bits.
    BadHeight,
}

/// Bytes before the payload of a stored cell: a flag and the checksum.
const CELL_HEADER_BYTES: usize = 5;

/// A cell stored raw. A coded cell is shorter.
const RAW_CELL_BYTES: usize = CELL_HEADER_BYTES + 16_641 * 3 + 2048;

/// The longest cell of the baseline codec: every coefficient escaped, 15 + 32 bits.
const BASELINE_CELL_MAX_BYTES: usize = CELL_HEADER_BYTES + 2048 + (16_641usize * 47).div_ceil(8);

fn is_height24(h: &i32) -> bool {
    (-0x80_0000..0x80_0000).contains(h)
}

/// 32-bit FNV-1a over the flag and the payload. Any change within one byte changes it.
fn cell_checksum(stream: &[u8]) -> u32 {
    let byte = |h: u32, b: &u8| (h ^ u32::from(*b)).wrapping_mul(0x0100_0193);
    stream[CELL_HEADER_BYTES..].iter().fold(byte(0x811c_9dc5, &stream[0]), byte)
}

/// Write the checksum into the header of a finished cell.
fn seal_cell(stream: &mut [u8]) {
    let sum = cell_checksum(stream);
    stream[1..CELL_HEADER_BYTES].copy_from_slice(&sum.to_le_bytes());
}

/// The flag and the payload of a cell of at most `max_bytes` whose checksum is right.
fn open_cell(stream: &[u8], max_bytes: usize) -> Result<(u8, &[u8]), CellDecodeError> {
    if stream.len() < CELL_HEADER_BYTES {
        return Err(CellDecodeError::TooShort);
    }
    if stream.len() > max_bytes {
        return Err(CellDecodeError::BadLength);
    }
    if stream[1..CELL_HEADER_BYTES] != cell_checksum(stream).to_le_bytes() {
        return Err(CellDecodeError::BadChecksum);
    }
    Ok((stream[0], &stream[CELL_HEADER_BYTES..]))
}

/// Synthesize or analyze a row of 2m+1 samples. Mirrored details at the edges
/// make the interior two ordinary loops. Keep the decoder's wrapping operations
/// for arbitrary damaged input. On encode, each axis at most doubles the
/// absolute bound, from 2^23 to 2^29 after six passes, so no sum overflows.
#[inline]
fn lift_row<const N: usize, const INVERSE: bool>(src: &[i32], dst: &mut [i32]) {
    let m = N / 2;
    let src = &src[..N];
    let dst = &mut dst[..N];
    let detail = |a: i32, b: i32| a.wrapping_add(b) >> 1;
    let update = |a: i32, b: i32| a.wrapping_add(b).wrapping_add(2) >> 2;
    if INVERSE {
        let (low, high) = src.split_at(m + 1);
        dst[0] = low[0].wrapping_sub(update(high[0], high[0]));
        for i in 1..m {
            dst[2 * i] = low[i].wrapping_sub(update(high[i - 1], high[i]));
        }
        dst[2 * m] = low[m].wrapping_sub(update(high[m - 1], high[m - 1]));
        for i in 0..m {
            dst[2 * i + 1] = high[i].wrapping_add(detail(dst[2 * i], dst[2 * i + 2]));
        }
    } else {
        let (low, high) = dst.split_at_mut(m + 1);
        for i in 0..m {
            high[i] = src[2 * i + 1].wrapping_sub(detail(src[2 * i], src[2 * i + 2]));
        }
        low[0] = src[0].wrapping_add(update(high[0], high[0]));
        for i in 1..m {
            low[i] = src[2 * i].wrapping_add(update(high[i - 1], high[i]));
        }
        low[m] = src[2 * m].wrapping_add(update(high[m - 1], high[m - 1]));
    }
}

/// Permute whole rows while transforming X. In analysis, output row y reads
/// row 2y mod N (evens then odds). In synthesis the multiplier is its inverse
/// (N+1)/2. Walk disjoint cycles with one saved row, touching only the active
/// square. This already puts both bands in contiguous rows for the Y lifts.
fn lift_rows<const N: usize, const INVERSE: bool>(buf: &mut [i32; 16_641]) {
    let stride = if INVERSE { (N + 1) / 2 } else { 2 };
    let mut saved = [0; N];
    let mut done = [false; N];
    for first in 0..N {
        if done[first] {
            continue;
        }
        let mut y = first;
        saved.copy_from_slice(&buf[y * 129..][..N]);
        loop {
            done[y] = true;
            let next = y * stride % N;
            if next == first {
                lift_row::<N, INVERSE>(&saved, &mut buf[y * 129..]);
                break;
            }
            let (src, dst) = if y < next {
                let (a, b) = buf.split_at_mut(next * 129);
                (&b[..N], &mut a[y * 129..])
            } else {
                let (a, b) = buf.split_at_mut(y * 129);
                (&a[next * 129..], b)
            };
            lift_row::<N, INVERSE>(src, dst);
            y = next;
        }
    }
}

/// Y prediction and update run across contiguous row spans. The two bands
/// never alias, and the first and last update reuse their one adjacent detail.
fn lift_band<const N: usize, const UPDATE: bool, const SUBTRACT: bool>(
    src: &[i32],
    dst: &mut [i32],
) {
    let m = N / 2;
    for (i, row) in dst.chunks_exact_mut(129).enumerate() {
        let (a, b) = if UPDATE { (i.saturating_sub(1), i.min(m - 1)) } else { (i, i + 1) };
        let left = &src[a * 129..][..N];
        let right = &src[b * 129..][..N];
        for x in 0..N {
            let pair = left[x].wrapping_add(right[x]);
            let delta = if UPDATE { pair.wrapping_add(2) >> 2 } else { pair >> 1 };
            row[x] = if SUBTRACT { row[x].wrapping_sub(delta) } else { row[x].wrapping_add(delta) };
        }
    }
}

fn lift_square<const N: usize, const INVERSE: bool>(buf: &mut [i32; 16_641]) {
    if !INVERSE {
        lift_rows::<N, false>(buf);
    }
    let (low, high) = buf[..N * 129].split_at_mut((N / 2 + 1) * 129);
    if INVERSE {
        lift_band::<N, true, true>(high, low);
        lift_band::<N, false, false>(low, high);
        lift_rows::<N, true>(buf);
    } else {
        lift_band::<N, false, true>(low, high);
        lift_band::<N, true, false>(high, low);
    }
}

/// Wavelet coefficients of a cell, in place. The 17x17 LL subband is differenced along its rows and its first
/// column against the corner, so flat plateaus and vertical cliffs become sparse zeros.
fn cell_coefficients(buf: &mut [i32; 16_641]) {
    lift_square::<129, false>(buf);
    lift_square::<65, false>(buf);
    lift_square::<33, false>(buf);
    for y in 0..17usize {
        let row = y * 129;
        for x in (1..17usize).rev() {
            buf[row + x] -= buf[row + x - 1];
        }
        if y > 0 {
            buf[row] -= buf[0];
        }
    }
}

/// Inverse of [`cell_coefficients`]. It wraps on overflow, which only a damaged cell can cause.
fn cell_heights(buf: &mut [i32; 16_641]) {
    for y in 0..17usize {
        let row = y * 129;
        if y > 0 {
            buf[row] = buf[row].wrapping_add(buf[0]);
        }
        for x in 1..17usize {
            buf[row + x] = buf[row + x].wrapping_add(buf[row + x - 1]);
        }
    }
    lift_square::<33, true>(buf);
    lift_square::<65, true>(buf);
    lift_square::<129, true>(buf);
}

/// Rice parameter for `n` codes with this sum. The decoder derives it again and refuses any other.
fn rice_k(sum_u: u64, n: u64) -> u32 {
    let avg_u = (sum_u / n.max(1)).max(1) as u32;
    (31 - avg_u.leading_zeros()).min(20)
}

/// Row mask, column masks and Rice parameter of the block at (`bx`, `by`).
fn cell_block(coef: &[i32; 16_641], bx: usize, by: usize) -> (u8, [u8; 8], u32) {
    let (mut row_mask, mut col_masks) = (0u8, [0u8; 8]);
    let (mut sum_u, mut nz_cnt) = (0u64, 0u64);
    for yy in 0..(129 - by).min(8) {
        for xx in 0..(129 - bx).min(8) {
            let u = zigzag_enc(coef[(by + yy) * 129 + (bx + xx)]);
            if u != 0 {
                col_masks[yy] |= 1u8 << xx;
                sum_u += u64::from(u);
                nz_cnt += 1;
            }
        }
        if col_masks[yy] != 0 {
            row_mask |= 1u8 << yy;
        }
    }
    (row_mask, col_masks, rice_k(sum_u, nz_cnt))
}

/// Bytes of the coded form of a cell, header included.
fn coded_cell_bytes(coef: &[i32; 16_641], holes_zero: bool) -> usize {
    let mut bits = 0usize;
    for by in (0..129usize).step_by(8) {
        for bx in (0..129usize).step_by(8) {
            let (row_mask, col_masks, k) = cell_block(coef, bx, by);
            bits += 1;
            if row_mask == 0 {
                continue;
            }
            bits += 8 + 5;
            for (yy, &cm) in col_masks.iter().enumerate().filter(|(_, cm)| **cm != 0) {
                bits += 8;
                for xx in (0..8).filter(|xx| (cm >> xx) & 1 != 0) {
                    let q = zigzag_enc(coef[(by + yy) * 129 + (bx + xx)]) >> k;
                    bits += if q < 15 { (q + 1 + k) as usize } else { 15 + 32 };
                }
            }
        }
    }
    CELL_HEADER_BYTES + 1 + if holes_zero { 0 } else { 2048 } + bits.div_ceil(8)
}

/// Encodes `129×129` 24-bit dyadic cell + `2,048 B` holes via 5/3 LeGall + `8×8` block-adaptive zero-run Golomb-Rice.
/// Guarantees incompressible white-noise fallback (`flag_raw = 1`, `<= 1.001×` raw cap). Refuses a height
/// outside 24 bits, 8,192 m either way in steps of 1/1,024 m.
fn encode_terrain_cell_v2(
    heights: &[i32; 16_641],
    holes: &[u8; 2048],
    out: &mut Vec<u8>,
    work_buf: &mut [i32; 16_641],
) -> Result<u64, &'static str> {
    if !heights.iter().all(is_height24) {
        return Err("a height needs more than 24 bits");
    }
    out.clear();
    *work_buf = *heights;
    cell_coefficients(work_buf);

    let mut entropy_ops = 0u64;
    out.extend_from_slice(&[0; CELL_HEADER_BYTES]); // flag_raw = 0
    let holes_zero = holes.iter().all(|&b| b == 0);
    out.push(if holes_zero { 0 } else { 1 });
    if !holes_zero {
        out.extend_from_slice(holes);
    }

    let mut bw = BitWriter {
        buf: out,
        acc: 0,
        bits: 0,
    };
    for by in (0..129usize).step_by(8) {
        for bx in (0..129usize).step_by(8) {
            let (row_mask, col_masks, k) = cell_block(work_buf, bx, by);
            if row_mask == 0 {
                bw.write_bits(0, 1); // 1-bit all-zero block skip!
                entropy_ops += 1;
                continue;
            }
            bw.write_bits(1, 1);
            bw.write_bits(u32::from(row_mask), 8);
            bw.write_bits(k, 5);
            let mut rm = row_mask;
            while rm != 0 {
                let yy = rm.trailing_zeros() as usize;
                rm &= rm - 1;
                let mut cm = col_masks[yy];
                bw.write_bits(u32::from(cm), 8);
                while cm != 0 {
                    let xx = cm.trailing_zeros() as usize;
                    cm &= cm - 1;
                    let u = zigzag_enc(work_buf[(by + yy) * 129 + (bx + xx)]);
                    let q = u >> k;
                    let r = u & ((1u32 << k) - 1);
                    if q < 15 {
                        for _ in 0..q {
                            bw.write_bits(1, 1);
                        }
                        bw.write_bits(0, 1);
                        bw.write_bits(r, k);
                    } else {
                        bw.write_bits(0x7FFF, 15);
                        bw.write_bits(u, 32);
                    }
                    entropy_ops += 1;
                }
            }
        }
    }
    bw.flush();

    if out.len() >= RAW_CELL_BYTES {
        out.clear();
        out.extend_from_slice(&[1, 0, 0, 0, 0]); // flag_raw = 1
        for &h in heights {
            let b = h.to_le_bytes();
            out.extend_from_slice(&b[..3]);
        }
        out.extend_from_slice(holes);
    }
    seal_cell(out);
    Ok(entropy_ops)
}

/// One Rice code, or a value of 32 bits after 15 ones. The escape is for the values that need it only.
#[inline]
fn read_rice(br: &mut BitReader, k: u32) -> Result<u32, CellDecodeError> {
    let mut q = 0u32;
    while q < 15 && br.read_bits(1) == 1 {
        q += 1;
    }
    let u = if q == 15 { br.read_bits(32) } else { (q << k) | br.read_bits(k) };
    if br.overrun {
        return Err(CellDecodeError::Truncated);
    }
    if q == 15 && u >> k < 15 {
        return Err(CellDecodeError::BadBlock);
    }
    Ok(u)
}

/// Each block code fits a single unaligned 64-bit window, even a 47-bit
/// escape starting at bit seven. Peek without advancing, then consume exactly
/// the selected bits. Tail padding is local and cannot make missing bits valid.
struct CellCursor<'a> {
    buf: &'a [u8],
    bit: usize,
}

impl CellCursor<'_> {
    #[inline]
    fn peek(&self) -> u64 {
        let rest = &self.buf[self.bit / 8..];
        let word = if let Some(bytes) = rest.first_chunk::<8>() {
            u64::from_le_bytes(*bytes)
        } else {
            let mut bytes = [0; 8];
            bytes[..rest.len()].copy_from_slice(rest);
            u64::from_le_bytes(bytes)
        };
        word >> (self.bit & 7)
    }

    #[inline]
    fn advance(&mut self, bits: u32) -> Result<(), CellDecodeError> {
        let end = self.bit + bits as usize;
        if end > self.buf.len() * 8 {
            return Err(CellDecodeError::Truncated);
        }
        self.bit = end;
        Ok(())
    }

    #[inline]
    fn read(&mut self, bits: u32) -> Result<u32, CellDecodeError> {
        let v = self.peek() as u32 & ((1 << bits) - 1);
        self.advance(bits)?;
        Ok(v)
    }

    #[inline]
    fn rice(&mut self, k: u32) -> Result<u32, CellDecodeError> {
        let word = self.peek();
        let q = word.trailing_ones();
        if q >= 15 {
            self.advance(47)?;
            let u = (word >> 15) as u32;
            if u >> k < 15 {
                return Err(CellDecodeError::BadBlock);
            }
            return Ok(u);
        }
        self.advance(q + 1 + k)?;
        Ok((q << k) | ((word >> (q + 1)) as u32 & ((1 << k) - 1)))
    }

    fn at_end(&self) -> bool {
        self.buf.len() * 8 - self.bit < 8 && self.peek() == 0
    }
}

/// Inverse of [`encode_terrain_cell_v2`]. Checks the checksum first and then the structure, so a damaged
/// cell is reported and never read as other heights. A cell has one form: what decodes here, the encoder
/// writes again byte for byte. The cell is built in `tmp_buf`, so an error leaves the outputs as they were.
fn decode_terrain_cell_v2(
    stream: &[u8],
    out_heights: &mut [i32; 16_641],
    out_holes: &mut [u8; 2048],
    tmp_buf: &mut [i32; 16_641],
) -> Result<u64, CellDecodeError> {
    let (flag, payload) = open_cell(stream, RAW_CELL_BYTES)?;
    let mut ops = 0u64;
    match flag {
        // A coded cell of this length would have been stored raw.
        0 if stream.len() == RAW_CELL_BYTES => return Err(CellDecodeError::BadLength),
        0 => {}
        1 => {
            if stream.len() != RAW_CELL_BYTES {
                return Err(CellDecodeError::BadLength);
            }
            let (heights, holes) = payload.split_at(16_641 * 3);
            let raw_height = |b: &[u8]| i32::from(b[0]) | (i32::from(b[1]) << 8) | (i32::from(b[2] as i8) << 16);
            for (h, b) in tmp_buf.iter_mut().zip(heights.chunks_exact(3)) {
                *h = raw_height(b);
            }
            // Raw is for the cells that do not get shorter. This check costs one forward transform and one pass
            // over the coefficients. `ops` counts the samples only.
            cell_coefficients(tmp_buf);
            if coded_cell_bytes(tmp_buf, holes.iter().all(|&b| b == 0)) < RAW_CELL_BYTES {
                return Err(CellDecodeError::BadFlag);
            }
            for (h, b) in out_heights.iter_mut().zip(heights.chunks_exact(3)) {
                *h = raw_height(b);
                ops += 1;
            }
            out_holes.copy_from_slice(holes);
            return Ok(ops);
        }
        _ => return Err(CellDecodeError::BadFlag),
    }
    let (holes, blocks) = match payload.first() {
        None => return Err(CellDecodeError::Truncated),
        Some(0) => (None, &payload[1..]),
        Some(1) => {
            let holes = payload.get(1..2049).ok_or(CellDecodeError::Truncated)?;
            if holes.iter().all(|&b| b == 0) {
                return Err(CellDecodeError::BadFlag);
            }
            (Some(holes), &payload[2049..])
        }
        Some(_) => return Err(CellDecodeError::BadFlag),
    };
    tmp_buf.fill(0);
    let mut br = CellCursor { buf: blocks, bit: 0 };
    for by in (0..129usize).step_by(8) {
        // The last blocks are one sample high or wide.
        let row_limit = if by == 128 { 1 } else { 0xFF };
        for bx in (0..129usize).step_by(8) {
            let col_limit = if bx == 128 { 1 } else { 0xFF };
            if br.read(1)? == 0 {
                ops += 1;
                continue;
            }
            let mut rm = br.read(8)? as u8;
            let k = br.read(5)?;
            if rm == 0 || rm & !row_limit != 0 || k > 20 {
                return Err(CellDecodeError::BadBlock);
            }
            let (mut sum_u, mut nz_cnt) = (0u64, 0u64);
            while rm != 0 {
                let yy = rm.trailing_zeros() as usize;
                rm &= rm - 1;
                let mut cm = br.read(8)? as u8;
                if cm == 0 || cm & !col_limit != 0 {
                    return Err(CellDecodeError::BadBlock);
                }
                let row = (by + yy) * 129 + bx;
                while cm != 0 {
                    let xx = cm.trailing_zeros() as usize;
                    cm &= cm - 1;
                    let u = br.rice(k)?;
                    if u == 0 {
                        return Err(CellDecodeError::BadBlock);
                    }
                    sum_u += u64::from(u);
                    nz_cnt += 1;
                    tmp_buf[row + xx] = zigzag_dec(u);
                    ops += 1;
                }
            }
            if k != rice_k(sum_u, nz_cnt) {
                return Err(CellDecodeError::BadBlock);
            }
        }
    }
    if !br.at_end() {
        return Err(CellDecodeError::TrailingData);
    }
    cell_heights(tmp_buf);
    // Offset binary puts each valid sample in 0..2^24. OR keeps every out-of-range bit.
    if tmp_buf.iter().fold(0u32, |mask, &h| mask | (h as u32).wrapping_add(0x80_0000)) >= 0x100_0000 {
        return Err(CellDecodeError::BadHeight);
    }
    *out_heights = *tmp_buf;
    match holes {
        Some(holes) => out_holes.copy_from_slice(holes),
        None => out_holes.fill(0),
    }
    Ok(ops)
}

/// The baseline codec: the same transform and checksum, then plain Golomb-Rice codes of every
/// coefficient with one parameter for the cell. The heights have 24 bits, as in v2.
fn encode_terrain_cell_unblocked_baseline(
    heights: &[i32; 16_641],
    holes: &[u8; 2048],
    out: &mut Vec<u8>,
    work_buf: &mut [i32; 16_641],
) {
    *work_buf = *heights;
    legall53_fwd_2d_3level(work_buf);
    let k = rice_k(work_buf.iter().map(|v| u64::from(zigzag_enc(*v))).sum(), 16_641);
    out.clear();
    out.extend_from_slice(&[k as u8, 0, 0, 0, 0]);
    out.extend_from_slice(holes);
    let mut bw = BitWriter {
        buf: out,
        acc: 0,
        bits: 0,
    };
    for &v in work_buf.iter() {
        let u = zigzag_enc(v);
        let q = u >> k;
        if q < 15 {
            for _ in 0..q {
                bw.write_bits(1, 1);
            }
            bw.write_bits(0, 1);
            bw.write_bits(u & ((1u32 << k) - 1), k);
        } else {
            bw.write_bits(0x7FFF, 15);
            bw.write_bits(u, 32);
        }
    }
    bw.flush();
    seal_cell(out);
}

/// Makes the same checks as [`decode_terrain_cell_v2`].
fn decode_terrain_cell_unblocked_baseline(
    stream: &[u8],
    out_heights: &mut [i32; 16_641],
    out_holes: &mut [u8; 2048],
    tmp_buf: &mut [i32; 16_641],
) -> Result<u64, CellDecodeError> {
    let (k, payload) = open_cell(stream, BASELINE_CELL_MAX_BYTES)?;
    let k = u32::from(k);
    if k > 20 {
        return Err(CellDecodeError::BadFlag);
    }
    let holes = payload.get(..2048).ok_or(CellDecodeError::Truncated)?;
    let mut br = BitReader::new(&payload[2048..]);
    let mut sum_u = 0u64;
    for h in tmp_buf.iter_mut() {
        let u = read_rice(&mut br, k)?;
        sum_u += u64::from(u);
        *h = zigzag_dec(u);
    }
    if !br.at_end() {
        return Err(CellDecodeError::TrailingData);
    }
    if k != rice_k(sum_u, 16_641) {
        return Err(CellDecodeError::BadFlag);
    }
    legall53_inv_2d_3level(tmp_buf);
    if !tmp_buf.iter().all(is_height24) {
        return Err(CellDecodeError::BadHeight);
    }
    *out_heights = *tmp_buf;
    out_holes.copy_from_slice(holes);
    Ok(16_641)
}

/// The baseline corridor: every 128 m block within the lookahead of a flyer, in all directions.
fn disk_blocks(anchors: &[([f64; 3], [f32; 3], f32)], out: &mut Vec<(i32, i32)>) {
    out.clear();
    for (pos, vel, _) in anchors {
        let home = [pos[0], pos[2]].map(|x| det_floor_i64(x / 128.0) as i32);
        let reach = (v3_len(*vel) * 2.5 + 15.0).max(225.0) / 128.0;
        for (dx, dz) in (-3i32..=3).flat_map(|dz| (-3i32..=3).map(move |dx| (dx, dz))) {
            let block = (home[0] + dx, home[1] + dz);
            if ((dx * dx + dz * dz) as f32) <= reach * reach && !out.contains(&block) {
                out.push(block);
            }
        }
    }
}

/// Turn-rate-adaptive multi-anchor `M2b+` `128 m` flight corridor scheduler (`1–4` co-op <= 16 blocks).
/// Blocks are admitted in six passes over all players; inside a pass players take turns, one new block each.
fn schedule_corridor_blocks(
    anchors: &[([f64; 3], [f32; 3], f32)], // (pos, vel, yaw_rate_rad_s); pos[1] is height above ground
    player_grounded: &[bool],
    active_out: &mut [(i32, i32)],
) -> (usize, bool) {
    const MAX_ML_PERS_PHYS: usize = 16;
    const COS_CORE: f32 = 0.819_152; // cos 35 deg
    const NONE: (u8, i32, i32, i32, i32) = (u8::MAX, 0, 0, 0, 0);
    let mut prop_elision_forbidden = false;
    // (pass, dist_sq, -heading_q10, dz, dx), sorted; 7 x 7 blocks around each of at most 4 players.
    let mut cand = [[NONE; 49]; 4];
    let mut home = [(0i32, 0i32); 4];
    let players = anchors.len().min(4);

    for p in 0..players {
        let (pos, vel, yaw_rate) = anchors[p];
        let block = |x: f64| det_floor_i64(x / 128.0) as i32;
        home[p] = (block(pos[0]), block(pos[2]));
        if player_grounded[p] || pos[1] < 45.0 {
            prop_elision_forbidden = true;
        }
        let lookahead = (v3_len(vel) * 2.5 + 15.0).max(225.0);
        let cone_half_deg = 35.0 + (det_abs_f32(yaw_rate) * 1.5 * 57.295_78).clamp(0.0, 90.0);
        let (_, cos_wide) = det_sin_cos_f32(cone_half_deg * 0.017_453_292);
        let v_h = det_sqrt_f32(vel[0] * vel[0] + vel[2] * vel[2]);
        let moving = v_h > 1.0;
        let fwd = if moving { [vel[0] / v_h, vel[2] / v_h] } else { [0.0, 0.0] };
        // Where an unpowered fall lands, and halfway there.
        let mut descent = [(0i32, 0i32); 2];
        if moving && !player_grounded[p] {
            let h = (pos[1] as f32).max(0.0);
            let t = (vel[1] + det_sqrt_f32(vel[1] * vel[1] + 2.0 * 9.81 * h)) * (1.0 / 9.81);
            let land = (v_h * t).min(lookahead);
            for (k, d) in [land, land * 0.5].into_iter().enumerate() {
                descent[k] = (
                    block(pos[0] + f64::from(fwd[0] * d)) - home[p].0,
                    block(pos[2] + f64::from(fwd[1] * d)) - home[p].1,
                );
            }
        }
        let mut m = 0usize;
        for dz in -3i32..=3 {
            for dx in -3i32..=3 {
                let d2 = dx * dx + dz * dz;
                let d = det_sqrt_f32(d2 as f32);
                let ahead = if d2 > 0 { ((dx as f32) * fwd[0] + (dz as f32) * fwd[1]) / d } else { 1.0 };
                let in_reach = moving && d * 128.0 <= lookahead;
                let pass = if d2 == 0 {
                    0
                } else if descent.contains(&(dx, dz)) {
                    1
                } else if d2 == 1 {
                    2
                } else if in_reach && ahead >= COS_CORE {
                    3
                } else if dx.abs() <= 1 && dz.abs() <= 1 {
                    4
                } else if in_reach && ahead >= cos_wide {
                    5
                } else {
                    continue;
                };
                cand[p][m] = (pass, d2, -det_round_rne_i32(ahead * 1024.0), dz, dx);
                m += 1;
            }
        }
        cand[p].sort_unstable();
    }

    let mut n = 0usize;
    let mut next = [0usize; 4];
    for pass in 0u8..6 {
        let mut more = true;
        while more && n < MAX_ML_PERS_PHYS {
            more = false;
            for p in 0..players {
                while next[p] < 49 && cand[p][next[p]].0 == pass {
                    let (_, _, _, dz, dx) = cand[p][next[p]];
                    next[p] += 1;
                    let b = (home[p].0 + dx, home[p].1 + dz);
                    if !active_out[..n].contains(&b) {
                        active_out[n] = b;
                        n += 1;
                        more = true;
                        break;
                    }
                }
                if n >= MAX_ML_PERS_PHYS {
                    break;
                }
            }
        }
    }
    (n, !prop_elision_forbidden)
}

/// Iterative TOI swept-capsule CCD against thin `0.25 m` / `0.50 m` roofs (`<= 4` sweeps). A capsule that
/// starts apart from the roof stays out, and one that touches it or starts up to 2 cm inside, measured
/// straight to the face it came through, goes no deeper. One that starts deeper must be pushed out along the
/// shortest way before the sweep.
fn toi_swept_capsule_ccd(
    mut p: [f32; 3],
    mut disp: [f32; 3],
    r_cap: f32,
    roof_min: [f32; 3],
    roof_max: [f32; 3],
) -> ([f32; 3], bool, u64) {
    let min_e = [roof_min[0] - r_cap, roof_min[1] - r_cap, roof_min[2] - r_cap];
    let max_e = [roof_max[0] + r_cap, roof_max[1] + r_cap, roof_max[2] + r_cap];
    let mut hit_any = false;
    let mut sweeps = 0u64;
    let mut t_rem = 1.0f32;
    for _bounce in 0..4 {
        sweeps += 1;
        let mut t_min = f32::NEG_INFINITY;
        let mut t_max = t_rem;
        let mut hit_axis = 3usize;
        let mut hit_sign = 0.0f32;
        // The entry face with the least depth in front of it, for a start inside. Depths are negative.
        let mut shallowest = (f32::NEG_INFINITY, 3usize, 0.0f32);
        let mut possible = true;
        for ax in 0..3 {
            if det_abs_f32(disp[ax]) < 1e-7 {
                if p[ax] < min_e[ax] || p[ax] > max_e[ax] {
                    possible = false;
                    break;
                }
            } else {
                let inv = 1.0 / disp[ax];
                let mut t0 = (min_e[ax] - p[ax]) * inv;
                let mut t1 = (max_e[ax] - p[ax]) * inv;
                let mut sgn = -1.0f32;
                if t0 > t1 {
                    core::mem::swap(&mut t0, &mut t1);
                    sgn = 1.0;
                }
                if t0 > t_min {
                    t_min = t0;
                    hit_axis = ax;
                    hit_sign = sgn;
                }
                let depth = t0 * det_abs_f32(disp[ax]);
                if depth > shallowest.0 {
                    shallowest = (depth, ax, sgn);
                }
                if t1 < t_max {
                    t_max = t1;
                }
                if t_min > t_max {
                    possible = false;
                    break;
                }
            }
        }
        let len = v3_len(disp).max(1e-6);
        // Along a shallow path the way back to the face is long although the depth is small.
        if t_min < 0.0 {
            (_, hit_axis, hit_sign) = shallowest;
        }
        if possible && t_max >= 0.0 && hit_axis < 3 && (t_min >= 0.0 || shallowest.0 >= -0.02) {
            hit_any = true;
            let t_safe = (t_min - 2e-3 / len).max(0.0);
            p = v3_add(p, v3_scale(disp, t_safe));
            t_rem -= t_safe;
            // Slide along contact normal
            disp[hit_axis] = hit_sign * 1e-3;
        } else {
            p = v3_add(p, v3_scale(disp, t_rem));
            break;
        }
    }
    (p, hit_any, sweeps)
}

/// Move in `n` equal steps and test for overlap after each. Returns the last free position and the step
/// that hit. A step longer than the roof and the capsule together can pass through.
fn discrete_substeps(
    mut p: [f32; 3],
    disp: [f32; 3],
    r_cap: f32,
    roof_min: [f32; 3],
    roof_max: [f32; 3],
    n: usize,
) -> ([f32; 3], Option<usize>) {
    let step = v3_scale(disp, 1.0 / n as f32);
    for k in 0..n {
        let next = v3_add(p, step);
        if (0..3).all(|ax| next[ax] >= roof_min[ax] - r_cap && next[ax] <= roof_max[ax] + r_cap) {
            return (p, Some(k));
        }
        p = next;
    }
    (p, None)
}

/// Knots of the baseline's waterline strip, joined by straight lines. They keep the same 0.005 mm.
const WATERLINE_KNOTS: usize = 17;

/// Everything G17 computes in a round.
#[derive(Clone)]
struct G17Outputs {
    pos: Vec<[f64; 3]>,
    vel: Vec<[f32; 3]>,
    heights: Vec<[i32; 16_641]>,
    holes: Vec<[u8; 2048]>,
    blocks: Vec<(i32, i32)>,
    crossings: usize,
    ccd_end: [f32; 3],
}

impl G17Outputs {
    fn digest(&self) -> Digest {
        let mut d = Digest::new();
        for x in self.pos.iter().flatten() {
            d.push_f64(*x);
        }
        for x in self.vel.iter().flatten().chain(&self.ccd_end) {
            d.push_f32(*x);
        }
        for h in self.heights.iter().flatten() {
            d.push_u32(*h as u32);
        }
        for b in self.holes.iter().flatten() {
            d.push_u32(u32::from(*b));
        }
        for (x, z) in &self.blocks {
            d.push_u32(*x as u32);
            d.push_u32(*z as u32);
        }
        d.push_u64(self.crossings as u64);
        d
    }
}

fn run_g17() -> KernelResult {
    const N_ACTORS: usize = 256;
    const N_CELLS: usize = 16;
    /// The cells that the flyer enters: an 800 m cliff and white noise.
    const FRONTIER: [usize; 2] = [3, 15];
    const DT: f32 = 1.0 / 60.0;
    const ROOF: ([f32; 3], [f32; 3]) = ([-10.0, 3.0, -10.0], [10.0, 3.25, 10.0]);
    const FALL: ([f32; 3], [f32; 3], f32) = ([0.0, 4.05, 0.0], [0.0, -2.50, 0.0], 0.12);

    // Build 16 diverse 129×129 terrain cells (24-bit dyadic 1/1024 m units)
    let mut raw_cells = vec![[0i32; 16_641]; N_CELLS];
    let mut cliff_m = vec![0.0f64; 16_641];
    let mut raw_holes = vec![[0u8; 2048]; N_CELLS];
    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x17);
    for c_idx in 0..N_CELLS {
        for y in 0..129 {
            for x in 0..129 {
                let idx = y * 129 + x;
                let h_m: f64 = if c_idx == 15 {
                    ((rng.next_u32() & 0xFFFF) as f64) * 0.05 // 1 adversarial white-noise cell
                } else {
                    match c_idx % 4 {
                        0 => 0.0, // Flat sea / salt flat
                        1 => 18.0 * det_sin_cos_f64((x as f64) * 0.04).0 * det_sin_cos_f64((y as f64) * 0.04).1, // Rolling hills
                        2 => if x < 64 { 0.0 } else { 450.0 }, // 450 m vertical cliff
                        _ => if x < 64 { -50.0 } else { 750.0 + 0.03 * f64::from(y as u32) }, // 800 m vertical cliff
                    }
                };
                raw_cells[c_idx][idx] = det_round_rne_i64(h_m * 1024.0) as i32;
                if c_idx == FRONTIER[0] {
                    cliff_m[idx] = h_m;
                }
            }
        }
        if c_idx == 2 {
            raw_holes[c_idx][10] = 0x5A;
        }
    }

    let mut enc_streams = vec![Vec::<u8>::with_capacity(4096); N_CELLS];
    let mut base_streams = vec![Vec::<u8>::with_capacity(36_000); N_CELLS];
    let mut work_buf = [0i32; 16_641];
    let mut base_tmp_buf = [0i32; 16_641];
    let mut v2_tmp_buf = [0i32; 16_641];
    for c_idx in 0..N_CELLS {
        encode_terrain_cell_v2(
            &raw_cells[c_idx],
            &raw_holes[c_idx],
            &mut enc_streams[c_idx],
            &mut work_buf,
        )
        .expect("the fixture is within 24 bits");
        encode_terrain_cell_unblocked_baseline(
            &raw_cells[c_idx],
            &raw_holes[c_idx],
            &mut base_streams[c_idx],
            &mut work_buf,
        );
    }

    // 256 swimmers in 16 pods of 16 at x = +49,950 m, which both arms start from in every round.
    let start = G17Outputs {
        pos: (0..N_ACTORS)
            .map(|i| {
                let (pod, sub) = (i >> 4, i & 15);
                let ox = (pod as f64) * 6.0 + ((sub & 3) as f64) * 0.12;
                [49_950.0 + ox, 0.2, 120.0 + ((sub >> 2) as f64) * 0.12]
            })
            .collect(),
        vel: vec![[0.2, -0.5, 0.0]; N_ACTORS],
        heights: vec![[0; 16_641]; FRONTIER.len()],
        holes: vec![[0; 2048]; FRONTIER.len()],
        blocks: Vec::with_capacity(58),
        crossings: 0,
        ccd_end: [0.0; 3],
    };
    let mut base_out = start.clone();
    let mut v2_out = start.clone();
    let mut base_strip = [0.0f32; WATERLINE_KNOTS];
    let mut v2_blocks = [(0i32, 0i32); 16]; // <= 16 ML PersPhys blocks
    let mut pod_waves = [(0.0f64, [0.0f32; 3]); 16];
    let anchors = [
        ([1000.0, 120.0, 200.0], [150.0, 0.0, 0.0], 0.0),
        ([1050.0, 10.0, 210.0], [0.0, 0.0, 0.0], 0.0),
    ];
    // A lens 50 m over the sea at 150 m/s for 64 ticks of 1/480 s. The bounds are the sums over the wave
    // bands of amplitude times phase rate a tick, once and squared.
    let lens_height = |t: f64| 50.0 - sample_gerstner_8band_f64([49_950.0 + t * 2.5, 50.0, 120.0], t / 480.0).0;
    const LENS_SPEED: f64 = 0.75;
    const LENS_ACCEL: f64 = 0.65;

    // Both arms hold the swimmers, two decoded cells and a transform buffer.
    let shared_bytes = N_ACTORS * (size_of::<[f64; 3]>() + size_of::<[f32; 3]>())
        + size_of_val(&start.heights[..])
        + size_of_val(&start.holes[..])
        + size_of::<[i32; 16_641]>();
    let base_cells_bytes: usize = base_streams.iter().map(|v| v.len()).sum();
    let v2_cells_bytes: usize = enc_streams.iter().map(|v| v.len()).sum();
    let baseline_bytes = (shared_bytes + base_cells_bytes + size_of_val(&base_strip) + 58 * size_of::<(i32, i32)>()) as u64;
    let v2_bytes = (shared_bytes
        + v2_cells_bytes
        + size_of::<NearPlaneHermite64>()
        + size_of::<[WetLensSpan; 16]>()
        + size_of_val(&pod_waves)
        + size_of_val(&v2_blocks)) as u64;

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut v2_ccd_sweeps = 0u64;

    let mut first_outputs = None;

    // Work counts wave bands, coefficients decoded, blocks admitted and overlap or sweep tests.
    let (base_us, v2_us) = paired_bench(
        7,
        2,
        || {
            let out = &mut base_out;
            out.pos.copy_from_slice(&start.pos);
            out.vel.copy_from_slice(&start.vel);
            let mut d = Digest::new();
            let mut work = 0u64;
            // Every swimmer samples the waves.
            for (p, v) in out.pos.iter_mut().zip(&mut out.vel) {
                let (e, bands) = swim_hydro_step_v2(p, v, 1.2, 0.5, DT, [0.0; 3]);
                work += bands;
                d.push_f64(e);
            }
            for (s, h) in base_strip.iter_mut().enumerate() {
                let x = 49_950.0 - 0.089 + (s as f64) * (0.178 / (WATERLINE_KNOTS - 1) as f64);
                let (y, _, bands) = sample_gerstner_8band_f64([x, 0.0, 120.0], 0.5);
                *h = y as f32;
                work += bands;
            }
            d.push_f32(base_strip[WATERLINE_KNOTS / 2]);
            // The lens is tested at every tick.
            let mut wet = lens_height(0.0) < 0.0;
            out.crossings = 0;
            for t in 1..=64 {
                let now = lens_height(f64::from(t)) < 0.0;
                out.crossings += usize::from(now != wet);
                wet = now;
            }
            work += 65 * 8;
            for (k, &c) in FRONTIER.iter().enumerate() {
                work += decode_terrain_cell_unblocked_baseline(&base_streams[c], &mut out.heights[k], &mut out.holes[k], &mut base_tmp_buf)
                    .expect("an undamaged cell");
                d.push_u32(out.heights[k][1024] as u32);
            }
            disk_blocks(&anchors, &mut out.blocks);
            work += out.blocks.len() as u64;
            // Eight steps of 0.31 m cannot pass the 0.49 m of roof and capsule.
            let (end, hit) = discrete_substeps(FALL.0, FALL.1, FALL.2, ROOF.0, ROOF.1, 8);
            out.ccd_end = end;
            work += hit.map_or(8, |k| k as u64 + 1);
            d.push_f32(end[1]);
            base_work = work;
            d.finish()
        },
        || {
            let out = &mut v2_out;
            out.pos.copy_from_slice(&start.pos);
            out.vel.copy_from_slice(&start.vel);
            let mut d = Digest::new();
            let mut work = 0u64;
            // A pod shares one wave sample.
            for (pod, wave) in pod_waves.iter_mut().enumerate() {
                let (y_s, v_o, bands) = sample_gerstner_8band_f64(out.pos[pod << 4], 0.5);
                *wave = (y_s, v_o);
                work += bands;
            }
            for (i, (p, v)) in out.pos.iter_mut().zip(&mut out.vel).enumerate() {
                let (y_s, v_o) = pod_waves[i >> 4];
                d.push_f64(swim_hydro_step_cached_v2(p, v, y_s, v_o, 1.2, DT, [0.0; 3]));
            }
            let (herm, bands) = fit_near_plane_hermite64(49_950.0, 120.0, 0.5);
            work += bands;
            d.push_f32(eval_near_plane_hermite(&herm, 0.5));

            let lens = wet_lens_interval_solve(0.0, 64.0, LENS_SPEED, LENS_ACCEL, |t| (lens_height(t), 1e-6));
            work += (lens.evals as u64) * 8;
            out.crossings = if lens.unresolved { usize::MAX } else { lens.crossings };

            for (k, &c) in FRONTIER.iter().enumerate() {
                work += decode_terrain_cell_v2(&enc_streams[c], &mut out.heights[k], &mut out.holes[k], &mut v2_tmp_buf)
                    .expect("an undamaged cell");
                d.push_u32(out.heights[k][1024] as u32);
            }
            let (n, _) = schedule_corridor_blocks(&anchors, &[false, true], &mut v2_blocks);
            out.blocks.clear();
            out.blocks.extend_from_slice(&v2_blocks[..n]);
            work += n as u64;
            let (end, _, sweeps) = toi_swept_capsule_ccd(FALL.0, FALL.1, FALL.2, ROOF.0, ROOF.1);
            out.ccd_end = end;
            v2_ccd_sweeps = sweeps;
            work += sweeps;
            d.push_f32(end[1]);
            v2_work = work;
            // The warm-up round pays for this.
            first_outputs.get_or_insert_with(|| out.digest().finish());
            d.finish()
        },
    );
    let mut dig = v2_out.digest();
    // Sharing a wave sample moves a swimmer by less than this in one step.
    let pod_err_mm = base_out
        .pos
        .iter()
        .flatten()
        .zip(v2_out.pos.iter().flatten())
        .fold(0.0f64, |m, (a, b)| m.max(det_abs_f64(a - b) * 1000.0));
    let outputs_ok = first_outputs == Some(dig.finish())
        && pod_err_mm < 5.0
        && base_out.heights == v2_out.heights
        && base_out.holes == v2_out.holes
        && base_out.crossings == v2_out.crossings
        && base_out.ccd_end[1] >= 3.37
        && v2_out.ccd_end[1] >= 3.37 - 1e-3;

    // Rigorous invariant checks outside benchmark timer
    // 1) Swimmers of every buoyancy settle and stay finite.
    let mut hydro_settles = true;
    for &br in &[0.5f32, 1.0, 2.0, 4.0] {
        let mut p = [49_950.0f64, -0.5, 120.0];
        let mut v = [0.0f32, 1.2, 0.0];
        let mut prev_ke = 1e9f64;
        for step in 0..400 {
            let (e_tot, _) = swim_hydro_step_v2(&mut p, &mut v, br, 0.0, 1.0 / 60.0, [0.0; 3]);
            if !e_tot.is_finite() {
                hydro_settles = false;
            }
            if step > 200 {
                let ke = 0.5 * v3_dot(v, v) as f64;
                if ke > prev_ke + 0.05 && br == 1.0 {
                    // Passive neutrally-buoyant energy should settle smoothly
                    hydro_settles = false;
                }
                prev_ke = ke;
            }
        }
        if v3_len(v) > 25.0 {
            hydro_settles = false;
        }
    }

    // 2) Hermite64 waterline error < 0.005 mm across 17.8 cm near plane
    let (herm, _) = fit_near_plane_hermite64(49_950.0, 120.0, 0.5);
    let mut herm_max_err_mm = 0.0f64;
    let mut strip_max_err_mm = 0.0f64;
    for k in 0..=64 {
        let s = (k as f32) / 64.0;
        let x = 49_950.0 - 0.089 + (s as f64) * 0.178;
        let (h_exact, _, _) = sample_gerstner_8band_f64([x, 0.0, 120.0], 0.5);
        let h_herm = eval_near_plane_hermite(&herm, s) as f64;
        herm_max_err_mm = herm_max_err_mm.max(det_abs_f64(h_exact - h_herm) * 1000.0);
        let at = s * (WATERLINE_KNOTS - 1) as f32;
        let i = (det_floor_i32(at) as usize).min(WATERLINE_KNOTS - 2);
        let h_strip = base_strip[i] + (base_strip[i + 1] - base_strip[i]) * (at - i as f32);
        strip_max_err_mm = strip_max_err_mm.max(det_abs_f64(h_exact - f64::from(h_strip)) * 1000.0);
    }

    // 3) WetLens hidden crest detection inside 1 tick
    let crest = wet_lens_interval_solve(0.0, 1.0, 4.0, 8.0, |t| {
        let d = 2.0 * t - 1.0;
        (0.25 - (1.0 - d * d), 0.0)
    });
    let wetlens_ok = crest.crossings == 2 && crest.exit_tick == Some(1) && crest.evals <= 10 && !crest.unresolved;

    // 4) Lossless LeGall 5/3 reconstruction across all 16 cells, and the error of the cliff in mm.
    let mut lossless_ok = true;
    let (mut heights, mut holes) = ([0i32; 16_641], [0u8; 2048]);
    for c in 0..N_CELLS {
        let ops = decode_terrain_cell_v2(&enc_streams[c], &mut heights, &mut holes, &mut v2_tmp_buf);
        lossless_ok &= ops.is_ok() && heights == raw_cells[c] && holes == raw_holes[c];
    }
    let cliff_err_mm = v2_out.heights[0]
        .iter()
        .zip(&cliff_m)
        .fold(0.0f64, |m, (h, want)| m.max(det_abs_f64(f64::from(*h) / 1024.0 - want) * 1000.0));

    // 5) TOI swept-capsule CCD at 150 m/s catches 0.25 m roof (while 4-substep discrete tunnels!)
    let (_, hit_ccd, _) = toi_swept_capsule_ccd(FALL.0, FALL.1, FALL.2, ROOF.0, ROOF.1);
    let discrete_tunneled = discrete_substeps(FALL.0, FALL.1, FALL.2, ROOF.0, ROOF.1, 4).1.is_none();

    let invariant_ok = hydro_settles
        && outputs_ok
        && herm_max_err_mm < 0.005
        && strip_max_err_mm < 0.005
        && wetlens_ok
        && lossless_ok
        && (0.4..=0.49).contains(&cliff_err_mm)
        && hit_ccd
        && discrete_tunneled
        && v2_ccd_sweeps <= 4;

    dig.push_f64(herm_max_err_mm);
    dig.push_f64(cliff_err_mm);
    dig.push_u64(v2_cells_bytes as u64);

    KernelResult {
        id: "G17",
        name: "hi3_hi5_swim_wavelet_flight_v2",
        subsystem: "D39/HI3-5",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: pct_reduction(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: dig.finish(),
        invariant_ok,
        notes: format!(
            "herm_err={herm_max_err_mm:.5}mm, strip_err={strip_max_err_mm:.5}mm, pod_err={pod_err_mm:.2}mm, crest_evals={}, lossless_53={lossless_ok}(cliff={cliff_err_mm:.2}mm), streams={base_cells_bytes}->{v2_cells_bytes}, both arms decode 2 of {N_CELLS} cells, ccd_hit={hit_ccd}(4sub_tunnel={discrete_tunneled})",
            crest.evals
        ),
    }
}

// ============================================================================
// 7. G18 · HI7/HI9 SpellImpulse64V2 SoA-8, ML Decal/Light Bitmasks & Split RC
// ============================================================================

/// Side of the cells in which impulses and bodies hold their positions, in metres.
const IMPULSE_CELL_M: f64 = 64.0;

/// Where an impulse sits as seen from the cell of a body. None when it must not be applied: it was made before
/// the last rebase, so its cell names another place, or one of its numbers is not finite, which `clamp` would
/// pass on to the velocity of a body.
#[inline]
fn impulse_origin_in(imp: &SpellImpulse64V2, body_cell: [i16; 2], epoch: u16) -> Option<[f32; 3]> {
    let numbers = [imp.radius_m, imp.radial_impulse_ns, imp.swirl_impulse_ns];
    let finite = imp.origin_rel_xyz.iter().chain(&imp.dir_or_axis).chain(&numbers).all(|v| v.is_finite());
    if imp.rebase_epoch != epoch || !finite
        || (imp.dir_or_axis != [0.0; 3] || imp.swirl_impulse_ns != 0.0)
            && (v3_dot(imp.dir_or_axis, imp.dir_or_axis) - 1.0).abs() > 1e-5
    {
        return None;
    }
    let shift = [0, 1].map(|k| f64::from(i32::from(imp.cell_xz[k]) - i32::from(body_cell[k])) * IMPULSE_CELL_M);
    Some([
        (f64::from(imp.origin_rel_xyz[0]) + shift[0]) as f32,
        imp.origin_rel_xyz[1],
        (f64::from(imp.origin_rel_xyz[2]) + shift[1]) as f32,
    ])
}

/// Change of velocity that one impulse gives a body. `origin` comes from [`impulse_origin_in`].
#[inline]
fn eval_spell_impulse_delta(imp: &SpellImpulse64V2, origin: [f32; 3], body_rel: [f32; 3], inv_mass: f32) -> [f32; 3] {
    if !inv_mass.is_finite() || inv_mass <= 0.0 { return [0.0; 3]; }
    let diff = v3_sub(body_rel, origin);
    let r2 = v3_dot(diff, diff);
    let rad = imp.radius_m.clamp(0.05, 500.0);
    let in_range = r2 < rad * rad; // false for NaN
    if !in_range {
        return [0.0, 0.0, 0.0];
    }
    let r = det_sqrt_f32(r2.max(1e-12));
    let r_hat = if r < 1e-4 {
        [0.0, 0.0, 0.0]
    } else {
        v3_scale(diff, 1.0 / r)
    };
    let u = (r / rad).clamp(0.0, 1.0);
    let f = match imp.falloff_mode {
        0 => 1.0 - u,
        1 => 1.0 / (1.0 + 4.0 * u * u),
        _ => {
            let t = 1.0 - u;
            t * t * (3.0 - 2.0 * t)
        }
    };
    let swirl = v3_cross(imp.dir_or_axis, r_hat);
    let j = [
        f * (imp.radial_impulse_ns * r_hat[0] + imp.swirl_impulse_ns * swirl[0]),
        f * (imp.radial_impulse_ns * r_hat[1] + imp.swirl_impulse_ns * swirl[1]),
        f * (imp.radial_impulse_ns * r_hat[2] + imp.swirl_impulse_ns * swirl[2]),
    ];
    [
        (j[0] * inv_mass).clamp(-80.0, 80.0),
        (j[1] * inv_mass).clamp(-80.0, 80.0),
        (j[2] * inv_mass).clamp(-80.0, 80.0),
    ]
}

/// [`eval_spell_impulse_delta`] for eight bodies of one cell, with the same bits.
#[inline]
fn eval_spell_impulse_soa8(
    imp: &SpellImpulse64V2,
    origin: [f32; 3],
    bx: &[f32; 8],
    by: &[f32; 8],
    bz: &[f32; 8],
    inv_mass: f32,
    out_dvx: &mut [f32; 8],
    out_dvy: &mut [f32; 8],
    out_dvz: &mut [f32; 8],
) {
    if !inv_mass.is_finite() || inv_mass <= 0.0 { return; }
    let rad = imp.radius_m.clamp(0.05, 500.0);
    let rad2 = rad * rad;
    for k in 0..8 {
        let dx = bx[k] - origin[0];
        let dy = by[k] - origin[1];
        let dz = bz[k] - origin[2];
        let r2 = dx * dx + dy * dy + dz * dz;
        if r2 < rad2 {
            let r = det_sqrt_f32(r2.max(1e-12));
            let inv_r = if r < 1e-4 { 0.0 } else { 1.0 / r };
            let rx = dx * inv_r;
            let ry = dy * inv_r;
            let rz = dz * inv_r;
            let u = (r / rad).clamp(0.0, 1.0);
            let f = match imp.falloff_mode {
                0 => 1.0 - u,
                1 => 1.0 / (1.0 + 4.0 * u * u),
                _ => {
                    let t = 1.0 - u;
                    t * t * (3.0 - 2.0 * t)
                }
            };
            let sx = imp.dir_or_axis[1] * rz - imp.dir_or_axis[2] * ry;
            let sy = imp.dir_or_axis[2] * rx - imp.dir_or_axis[0] * rz;
            let sz = imp.dir_or_axis[0] * ry - imp.dir_or_axis[1] * rx;
            let jx = f * (imp.radial_impulse_ns * rx + imp.swirl_impulse_ns * sx);
            let jy = f * (imp.radial_impulse_ns * ry + imp.swirl_impulse_ns * sy);
            let jz = f * (imp.radial_impulse_ns * rz + imp.swirl_impulse_ns * sz);
            out_dvx[k] += (jx * inv_mass).clamp(-80.0, 80.0);
            out_dvy[k] += (jy * inv_mass).clamp(-80.0, 80.0);
            out_dvz[k] += (jz * inv_mass).clamp(-80.0, 80.0);
        }
    }
}

/// Inclusive projected rectangle. At x = 5 both tiles 4 and 5 meet the
/// edge. Saturation handles off-screen extents beyond i32, including -MAX.
#[inline]
fn ml_span(xy: [f32; 4]) -> Option<(u16, std::ops::RangeInclusive<usize>)> {
    if !xy.iter().all(|v| v.is_finite()) || xy[0] > xy[2] || xy[1] > xy[3] {
        return None;
    }
    let x0 = det_ceil_i32(xy[0]).saturating_sub(1).max(0);
    let x1 = det_floor_i32(xy[2]).min(15);
    let y0 = det_ceil_i32(xy[1]).saturating_sub(1).max(0);
    let y1 = det_floor_i32(xy[3]).min(7);
    if x0 > x1 || y0 > y1 {
        return None;
    }
    Some(((((1u32 << (x1 - x0 + 1)) - 1) << x0) as u16, y0 as usize..=y1 as usize))
}

/// Packs 64 decals & 8 lights into std140-legal `MlDecalUboVec4` (`1,024 B`) & `MlLightUboVec4` (`128 B`)
/// by walking the tiles under each rectangle. Depth is reverse-Z: larger is nearer and an empty tile holds
/// 0. Returns the tiles that show something and the depth tests made.
fn pack_ml_decal_light_ubos(
    decal_bounds: &[([f32; 4], [f32; 2]); 64], // ([x0, y0, x1, y1] in [0..16, 0..8], [z_min, z_max])
    light_bounds: &[([f32; 4], [f32; 2]); 8],
    tile_z_bounds: &[[f32; 2]; 128], // smallest and largest reverse-Z depth; sky when the largest is <= 0
    decal_ubo: &mut MlDecalUboVec4,
    light_ubo: &mut MlLightUboVec4,
) -> (u64, u64) {
    decal_ubo.tiles.fill([0; 4]);
    light_ubo.masks.fill([0; 4]);
    let mut tile_active = [0u16; 8];
    let mut active_tiles = 0u64;
    for ty in 0..8usize {
        let mut row_m = 0u16;
        for tx in 0..16usize {
            let tid = ty * 16 + tx;
            if tile_z_bounds[tid][1] > 0.0 {
                row_m |= 1u16 << tx;
                active_tiles += 1;
            }
        }
        tile_active[ty] = row_m;
    }

    let mut obb_tests = 0u64;
    for (d_idx, &(xy, zr)) in decal_bounds.iter().enumerate() {
        let Some((span_mask, rows)) = ml_span(xy) else { continue };
        let word_half = d_idx >> 5;
        let d_bit = 1u32 << (d_idx & 31);
        for ty in rows {
            let mut row = tile_active[ty] & span_mask;
            while row != 0 {
                let tx = row.trailing_zeros() as usize;
                row &= row - 1;
                let tid = ty * 16 + tx;
                obb_tests += 1;
                if tile_z_bounds[tid][1] >= zr[0] && tile_z_bounds[tid][0] <= zr[1] {
                    let v4 = tid >> 1;
                    let half = (tid & 1) * 2;
                    decal_ubo.tiles[v4][half + word_half] |= d_bit;
                }
            }
        }
    }

    for (l_idx, &(xy, zr)) in light_bounds.iter().enumerate() {
        let Some((span_mask, rows)) = ml_span(xy) else { continue };
        let l_bit = 1u32 << l_idx;
        for ty in rows {
            let mut row = tile_active[ty] & span_mask;
            while row != 0 {
                let tx = row.trailing_zeros() as usize;
                row &= row - 1;
                let tid = ty * 16 + tx;
                obb_tests += 1;
                if tile_z_bounds[tid][1] >= zr[0] && tile_z_bounds[tid][0] <= zr[1] {
                    let lv4 = tid >> 4;
                    let lword = (tid >> 2) & 3;
                    let lshift = (tid & 3) * 8;
                    light_ubo.masks[lv4][lword] |= l_bit << lshift;
                }
            }
        }
    }

    (active_tiles, obb_tests)
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct BlasBvhNode64 {
    aabb_min: [f32; 4],
    aabb_max: [f32; 4],
    prim_center_r: [f32; 4],
    meta: [u32; 4],
}

#[inline]
fn eval_rc_sky_radiance(ray_dir: [f32; 3], vis: f32) -> [f32; 3] {
    let sky = rough_sky(ray_dir, 0);
    [sky[0] * vis + 0.04, sky[1] * vis + 0.035, sky[2] * vis + 0.03]
}

/// A moving object that blocks light, with the slot of its 16³ distance field in the pool.
#[derive(Clone, Copy)]
struct DynamicOccluder {
    pos: [f32; 3],
    prev_pos: [f32; 3],
    radius: f32,
    mdf_slot: u16,
}

impl DynamicOccluder {
    fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        ([0, 1, 2].map(|k| self.pos[k] - self.radius), [0, 1, 2].map(|k| self.pos[k] + self.radius))
    }

    /// Texel of the distance pool at `q`, if `q` lies in the bounds.
    #[inline]
    fn texel(&self, q: [f32; 3]) -> Option<usize> {
        let (lo, hi) = self.bounds();
        if !(0..3).all(|k| q[k] >= lo[k] && q[k] <= hi[k]) {
            return None;
        }
        let v = [0, 1, 2].map(|k| det_floor_i32(q[k] - self.pos[k] + 8.0).clamp(0, 15) as usize);
        Some(usize::from(self.mdf_slot) * 4096 + (v[2] * 16 + v[1]) * 16 + v[0])
    }
}

/// One bit per occluder in a cell of the coarse grid.
const MAX_OCCLUDERS: usize = 32;

/// Rebuild the 8 KiB index from the complete current set. Erasing only
/// old centres with the *new* radius leaves stale bits on removal, slot
/// reuse or shrink. Check the full input before invalidating any old entry.
fn update_coarse_mdf_hash_v2(grid: &mut [u32; 2048], occluders: &[DynamicOccluder]) -> Result<u64, &'static str> {
    if occluders.len() > MAX_OCCLUDERS {
        return Err("a cell has room for 32 occluders");
    }
    if occluders
        .iter()
        .any(|o| !o.radius.is_finite() || o.radius < 0.0 || o.pos.iter().any(|p| !p.is_finite()) || o.mdf_slot >= 256)
    {
        return Err("bad bounds or distance slot");
    }
    grid.fill(0);
    let mut stamps = grid.len() as u64;
    for (idx, occ) in occluders.iter().enumerate() {
        let bit = 1u32 << idx;
        let cell = |k: usize, side: f32, last: i32| {
            det_floor_i32((occ.pos[k] + side * occ.radius) / 8.0).clamp(0, last) as usize
        };
        for z in cell(2, -1.0, 15)..=cell(2, 1.0, 15) {
            for y in cell(1, -1.0, 7)..=cell(1, 1.0, 7) {
                for x in cell(0, -1.0, 15)..=cell(0, 1.0, 15) {
                    grid[(z * 8 + y) * 16 + x] |= bit;
                    stamps += 1;
                }
            }
        }
    }
    Ok(stamps)
}

/// The baseline's bounding volume hierarchy, with one occluder a leaf. A parent comes before its children.
fn build_occluder_bvh(occluders: &[DynamicOccluder]) -> Vec<BlasBvhNode64> {
    fn add(nodes: &mut Vec<BlasBvhNode64>, occluders: &[DynamicOccluder], ids: &mut [usize]) -> u32 {
        let at = nodes.len();
        nodes.push(BlasBvhNode64::default());
        if let [only] = ids {
            nodes[at].meta = [0, 0, *only as u32, 1];
            return at as u32;
        }
        let extent = |k: usize| {
            let of = |s: f32| ids.iter().fold(-1e30f32, |m, &i| m.max(s * occluders[i].pos[k]));
            of(1.0) + of(-1.0)
        };
        let axis = (1..3).fold(0, |a, k| if extent(k) > extent(a) { k } else { a });
        ids.sort_by(|&a, &b| occluders[a].pos[axis].total_cmp(&occluders[b].pos[axis]).then(a.cmp(&b)));
        let (left, right) = ids.split_at_mut(ids.len() / 2);
        let children = [add(nodes, occluders, left), add(nodes, occluders, right)];
        nodes[at].meta = [children[0], children[1], 0, 0];
        at as u32
    }
    let mut nodes = Vec::with_capacity(occluders.len() * 2 - 1);
    add(&mut nodes, occluders, &mut (0..occluders.len()).collect::<Vec<_>>());
    refit_occluder_bvh(&mut nodes, occluders);
    nodes
}

/// Compute the boxes again after the occluders moved. Returns the nodes written.
fn refit_occluder_bvh(nodes: &mut [BlasBvhNode64], occluders: &[DynamicOccluder]) -> u64 {
    for i in (0..nodes.len()).rev() {
        let [left, right, id, leaf] = nodes[i].meta;
        if leaf == 1 {
            let occ = &occluders[id as usize];
            let (lo, hi) = occ.bounds();
            nodes[i].aabb_min[..3].copy_from_slice(&lo);
            nodes[i].aabb_max[..3].copy_from_slice(&hi);
            nodes[i].prim_center_r = [occ.pos[0], occ.pos[1], occ.pos[2], occ.radius];
        } else {
            let (a, b) = (nodes[left as usize], nodes[right as usize]);
            for k in 0..3 {
                nodes[i].aabb_min[k] = a.aabb_min[k].min(b.aabb_min[k]);
                nodes[i].aabb_max[k] = a.aabb_max[k].max(b.aabb_max[k]);
            }
        }
    }
    nodes.len() as u64
}

const RC_TILES_W: usize = 320;
const RC_TILES_H: usize = 180;
const RC_TILES: usize = RC_TILES_W * RC_TILES_H;
const RC_DIRS: usize = 8;
const RC_STEPS: usize = 4;
/// Every second tile of every second row is traced.
const RC_TRACED: usize = RC_TILES / 4;

/// The four points at which a ray from a tile reads the distance fields.
#[inline]
fn rc_ray_points(tile: usize, depth: f32, dir: usize) -> ([f32; 3], [[f32; 3]; RC_STEPS]) {
    const AROUND: [[f32; 2]; RC_DIRS] =
        [[1.0, 0.0], [0.7, 0.7], [0.0, 1.0], [-0.7, 0.7], [-1.0, 0.0], [-0.7, -0.7], [0.0, -1.0], [0.7, -0.7]];
    let (tx, ty) = (tile % RC_TILES_W, tile / RC_TILES_W);
    let p = [(tx as f32) * 0.4, ((RC_TILES_H - 1 - ty) as f32) * 0.35, 16.0 + (1.0 - depth) * 48.0];
    let ray = v3_norm([AROUND[dir][0], 0.6, AROUND[dir][1]]);
    let points = [0, 1, 2, 3].map(|step| {
        let t = (step as f32) * 2.0 + 0.5;
        [(p[0] + ray[0] * t).clamp(0.0, 127.9), (p[1] + ray[1] * t).clamp(0.0, 63.9), (p[2] + ray[2] * t).clamp(0.0, 127.9)]
    });
    (ray, points)
}

/// Radiance along one ray: distances are looked up through the coarse grid in the 8-bit pool. Also
/// returns the cells and bounds read.
#[inline]
fn rc_trace_hash(
    tile: usize,
    depth: f32,
    dir: usize,
    grid: &[u32; 2048],
    occluders: &[DynamicOccluder],
    pool: &[i8],
) -> ([f32; 3], u64) {
    let (ray, points) = rc_ray_points(tile, depth, dir);
    let mut min_sdf = 8.0f32;
    let mut work = 0;
    for q in points {
        let c = q.map(|x| det_floor_i32(x / 8.0) as usize);
        let mut inside = grid[(c[2] * 8 + c[1]) * 16 + c[0]];
        work += 1 + u64::from(inside.count_ones());
        while inside != 0 {
            let occ = &occluders[inside.trailing_zeros() as usize];
            inside &= inside - 1;
            if let Some(i) = occ.texel(q) {
                min_sdf = min_sdf.min((f32::from(pool[i]) * (8.0 / 127.0)).abs());
            }
        }
    }
    (eval_rc_sky_radiance(ray, (min_sdf * 0.25).clamp(0.1, 1.0)), work)
}

/// [`rc_trace_hash`] for the baseline: the hierarchy and the 16-bit pool.
#[inline]
fn rc_trace_bvh(
    tile: usize,
    depth: f32,
    dir: usize,
    nodes: &[BlasBvhNode64],
    occluders: &[DynamicOccluder],
    pool: &[u16],
) -> ([f32; 3], f32, u64) {
    let (ray, points) = rc_ray_points(tile, depth, dir);
    let mut min_sdf = 8.0f32;
    let mut work = 0;
    for q in points {
        let mut stack = [0u32; 8];
        let mut sp = 1;
        while sp > 0 {
            sp -= 1;
            let node = &nodes[stack[sp] as usize];
            work += 1;
            if !(0..3).all(|k| q[k] >= node.aabb_min[k] && q[k] <= node.aabb_max[k]) {
                continue;
            }
            if node.meta[3] == 1 {
                if let Some(i) = occluders[node.meta[2] as usize].texel(q) {
                    min_sdf = min_sdf.min(f16_bits_to_f32(pool[i]).abs());
                }
            } else {
                stack[sp] = node.meta[1];
                stack[sp + 1] = node.meta[0];
                sp += 2;
            }
        }
    }
    let vis = (min_sdf * 0.25).clamp(0.1, 1.0);
    (eval_rc_sky_radiance(ray, vis), vis, work)
}

/// Coarse axes have one bit per occluder. Each occluder has a second
/// set with one bit per ray sample. AND across X/Y/Z to preserve identity.
#[derive(Clone, Copy)]
struct RcAxes {
    x: [u32; 128],
    y: [u32; 64],
    z: [u32; 128],
}

impl RcAxes {
    const EMPTY: Self = Self { x: [0; 128], y: [0; 64], z: [0; 128] };

    #[inline]
    fn candidates(&self, p: [f32; 3]) -> u32 {
        self.x[p[0] as usize] & self.y[p[1] as usize] & self.z[p[2] as usize]
    }

    /// Invert the sample operation q = clamp(round_f32(p+delta),0,edge).
    /// One outward ulp before subtracting delta in f64 covers every input
    /// rounding to either bound. At a clamp keep the entire outer interval.
    /// Toggle each bit twice and take a prefix XOR to fill the closed span.
    fn build(packet: &RcPacket, occluders: &[DynamicOccluder], samples: &mut [Self], work: &mut u64) -> Self {
        assert!(occluders.len() <= MAX_OCCLUDERS && samples.len() >= occluders.len());
        let mut axes = Self::EMPTY;
        *work += 320;
        for (i, occ) in occluders.iter().enumerate() {
            let (lo, hi) = occ.bounds();
            let mut stamp = |k: usize, row: &mut [u32], union: &mut [u32], edge: f32| {
                row.fill(0);
                *work += row.len() as u64;
                if lo[k] > edge || hi[k] < 0.0 {
                    return;
                }
                let low = f64::from(lo[k].next_down());
                let high = f64::from(hi[k].next_up());
                for (s, delta) in packet.offsets.iter().flatten().enumerate() {
                    let shift = f64::from(delta[k]);
                    let a = if lo[k] <= 0.0 { 0 } else { (low - shift) as usize };
                    let b = if hi[k] >= edge { row.len() } else { ((high - shift) as usize).saturating_add(1) };
                    if a < row.len() {
                        row[a] ^= 1 << s;
                    }
                    if b < row.len() {
                        row[b] ^= 1 << s;
                    }
                    *work += 2;
                }
                let mut mask = 0;
                for (v, full) in row.iter_mut().zip(union) {
                    mask ^= *v;
                    *v = mask;
                    if mask != 0 {
                        *full |= 1 << i;
                    }
                }
                *work += row.len() as u64;
            };
            stamp(0, &mut samples[i].x, &mut axes.x, 127.9);
            stamp(1, &mut samples[i].y, &mut axes.y, 63.9);
            stamp(2, &mut samples[i].z, &mut axes.z, 127.9);
        }
        axes
    }
}

/// Standard comparison: traverse a refitted BVH once for the whole tile,
/// using the same conservative extents as the axis masks. Both arms then
/// test just the returned leaves and reuse the unoccluded sky at visibility 1.
fn rc_bvh_candidates(nodes: &[BlasBvhNode64], p: [f32; 3], work: &mut u64) -> u32 {
    let lo = [p[0] - 6.0, p[1], p[2] - 6.0];
    let hi = [p[0] + 6.0, p[1] + 4.0, p[2] + 6.0];
    let mut bits = 0;
    let mut stack = [0u32; 8];
    let mut sp = 1;
    while sp > 0 {
        sp -= 1;
        let node = &nodes[stack[sp] as usize];
        *work += 1;
        if (0..3).any(|k| lo[k] > node.aabb_max[k] || hi[k] < node.aabb_min[k]) {
            continue;
        }
        if node.meta[3] == 1 {
            bits |= 1 << node.meta[2];
        } else {
            stack[sp] = node.meta[1];
            stack[sp + 1] = node.meta[0];
            sp += 2;
        }
    }
    bits
}

/// Keep the scalar ray and hierarchy paths above as independent controls.
#[inline]
fn rc_center(tile: usize, depth: f32) -> [f32; 3] {
    let x = (tile % RC_TILES_W) as f32 * 0.4;
    let y = (RC_TILES_H - 1 - tile / RC_TILES_W) as f32 * 0.35;
    [x, y, (16.0 + (1.0 - depth) * 48.0).clamp(0.0, 127.9)]
}

struct RcPacket {
    directions: [[f32; 3]; RC_DIRS],
    offsets: [[[f32; 3]; RC_STEPS]; RC_DIRS],
}

impl RcPacket {
    fn new() -> Self {
        let directions = core::array::from_fn(|d| rc_ray_points(0, 0.0, d).0);
        let offsets = directions.map(|r| [0, 1, 2, 3].map(|i| v3_scale(r, i as f32 * 2.0 + 0.5)));
        Self { directions, offsets }
    }

    #[inline]
    fn visibility(
        &self,
        p: [f32; 3],
        dir: usize,
        candidates: u32,
        occluders: &[DynamicOccluder],
        load: impl Fn(usize) -> f32,
        work: &mut u64,
    ) -> f32 {
        let mut nearest = 8.0f32;
        for delta in self.offsets[dir] {
            let [x, y, z] = v3_add(p, delta);
            let q = [x.clamp(0.0, 127.9), y.clamp(0.0, 63.9), z.clamp(0.0, 127.9)];
            let mut m = candidates;
            while m != 0 {
                let occ = &occluders[m.trailing_zeros() as usize];
                m &= m - 1;
                *work += 1;
                if let Some(i) = occ.texel(q) {
                    nearest = nearest.min(load(i).abs());
                    if nearest <= 0.4 {
                        return 0.1;
                    }
                }
            }
        }
        (nearest * 0.25).clamp(0.1, 1.0)
    }
}

#[inline]
fn rc_half_word(rgb: [f32; 3], vis: f32) -> u64 {
    [rgb[0], rgb[1], rgb[2], vis].iter().enumerate().fold(0, |w, (k, x)| w | u64::from(f32_to_f16_bits(*x)) << (16 * k))
}

#[inline]
fn rc_byte_tile(
    tile: usize,
    depth: f32,
    packet: &RcPacket,
    colors: &[[u32; RC_DIRS]; 65],
    axes: &RcAxes,
    samples: &[RcAxes],
    grid: &[u32; 2048],
    occluders: &[DynamicOccluder],
    pool: &[i8],
    work: &mut u64,
) -> ([u32; RC_DIRS], bool) {
    let p = rc_center(tile, depth);
    let m = axes.candidates(p);
    *work += 3;
    // A clamped origin would change the sample points for out-of-domain
    // depths. Dense overlapping intervals are better served by the 8 m grid.
    if !(0.0..=1.0).contains(&depth) || m.count_ones() > 2 {
        return (
            core::array::from_fn(|dir| {
                let ([r, g, b], tests) = rc_trace_hash(tile, depth, dir, grid, occluders, pool);
                *work += tests + 1;
                pack_rgb9e5(r, g, b)
            }),
            false,
        );
    }
    if m == 0 {
        return (colors[64], true);
    }
    let mut nearest = [64u8; RC_DIRS];
    let mut remaining = m;
    while remaining != 0 {
        let i = remaining.trailing_zeros() as usize;
        remaining &= remaining - 1;
        let mut points = samples[i].candidates(p);
        *work += 3;
        while points != 0 {
            let s = points.trailing_zeros() as usize;
            points &= points - 1;
            let dir = s / RC_STEPS;
            let [x, y, z] = v3_add(p, packet.offsets[dir][s % RC_STEPS]);
            let q = [x.clamp(0.0, 127.9), y.clamp(0.0, 63.9), z.clamp(0.0, 127.9)];
            *work += 1;
            if let Some(j) = occluders[i].texel(q) {
                nearest[dir] = nearest[dir].min(pool[j].unsigned_abs());
            }
        }
    }
    *work += RC_DIRS as u64;
    (core::array::from_fn(|d| colors[usize::from(nearest[d])][d]), false)
}

/// Absolute snorm codes >=64 all reach visibility 1. Rebuild the exact
/// direction-by-code palette on each tick, including code 0 and the sky.
fn rc_palette(packet: &RcPacket) -> [[u32; RC_DIRS]; 65] {
    core::array::from_fn(|code| {
        let vis = ((code as f32 * (8.0 / 127.0)) * 0.25).clamp(0.1, 1.0);
        packet.directions.map(|ray| {
            let [r, g, b] = eval_rc_sky_radiance(ray, vis);
            pack_rgb9e5(r, g, b)
        })
    })
}

/// What a quarter of the tiles costs in quality. A tile that was not traced takes the mean of the traced
/// tiles around it, and is compared with its own trace. Returns the tiles with something in them, the
/// traced ones, the RMSE and the largest error over the tiles that were not traced.
fn rc_checkerboard_error(
    depth: &[f32],
    grid: &[u32; 2048],
    occluders: &[DynamicOccluder],
    pool: &[i8],
    packed: &[u32],
) -> (usize, usize, f64, f64, bool) {
    let mut exact = true;
    let full: Vec<[[f32; 3]; RC_DIRS]> = (0..RC_TILES)
        .map(|t| {
            if depth[t] > 0.0 {
                [0, 1, 2, 3, 4, 5, 6, 7].map(|dir| rc_trace_hash(t, depth[t], dir, grid, occluders, pool).0)
            } else {
                [[0.0; 3]; RC_DIRS]
            }
        })
        .collect();
    let (mut active, mut traced, mut sum, mut worst, mut n) = (0, 0, 0.0f64, 0.0f64, 0u32);
    for t in (0..RC_TILES).filter(|&t| depth[t] > 0.0) {
        active += 1;
        let (tx, ty) = (t % RC_TILES_W, t / RC_TILES_W);
        if tx & 1 == 0 && ty & 1 == 0 {
            let first = ((ty >> 1) * (RC_TILES_W >> 1) + (tx >> 1)) * RC_DIRS;
            for (d, &[r,g,b]) in full[t].iter().enumerate() {
                exact &= packed[first + d] == pack_rgb9e5(r,g,b);
            }
            traced += 1;
            continue;
        }
        let near: Vec<usize> = [ty & !1, (ty + 1) & !1]
            .into_iter()
            .flat_map(|y| [tx & !1, (tx + 1) & !1].map(|x| (x, y)))
            .filter(|&(x, y)| x < RC_TILES_W && y < RC_TILES_H && depth[y * RC_TILES_W + x] > 0.0)
            .map(|(x, y)| y * RC_TILES_W + x)
            .collect();
        for dir in 0..RC_DIRS {
            for ch in 0..3 {
                let mean = near.iter().map(|&s| full[s][dir][ch]).sum::<f32>() / near.len().max(1) as f32;
                let e = det_abs_f64(f64::from(mean - full[t][dir][ch]));
                sum += e * e;
                worst = worst.max(e);
                n += 1;
            }
        }
    }
    (active, traced, det_sqrt_f64(sum / f64::from(n.max(1))), worst, exact)
}

/// Cells of the 16×8×16 grid of 4 m that a sphere touches.
fn impulse_cells(origin: [f32; 3], radius: f32) -> impl Iterator<Item = usize> {
    let rad = radius.clamp(0.05, 500.0);
    let cell = |k: usize, side: f32, last: i32| det_floor_i32((origin[k] + side * rad) / 4.0).clamp(0, last) as usize;
    let (x, y, z) = (
        cell(0, -1.0, 15)..=cell(0, 1.0, 15),
        cell(1, -1.0, 7)..=cell(1, 1.0, 7),
        cell(2, -1.0, 15)..=cell(2, 1.0, 15),
    );
    z.flat_map(move |z| {
        let x = x.clone();
        y.clone().flat_map(move |y| x.clone().map(move |x| (z * 8 + y) * 16 + x))
    })
}

fn impulse_cell_of(p: [f32; 3]) -> usize {
    let c = [0, 1, 2].map(|k| det_floor_i32(p[k] / 4.0).clamp(0, [15, 7, 15][k]) as usize);
    (c[2] * 8 + c[1]) * 16 + c[0]
}

/// The swept volume has two words for 128 slots. Use SoA-8 only if every
/// body sees the same candidate set. Otherwise walk the individual masks,
/// including the final partial group. Accumulate strictly by slot in both.
fn apply_swept_impulses(
    grid: &[[u64; 2]; 2048],
    impulses: &[SpellImpulse64V2; 128],
    origins: &[[f32; 3]; 128],
    positions: &[[f32; 3]],
    inv_mass: f32,
    output: &mut [[f32; 3]],
) -> (usize, usize) {
    assert_eq!(positions.len(), output.len());
    let (mut tests, mut batches) = (0, 0);
    for (group, out) in positions.chunks(8).zip(output.chunks_mut(8)) {
        let mut masks = [[0u64; 2]; 8];
        for (m, &p) in masks.iter_mut().zip(group) {
            *m = grid[impulse_cell_of(p)];
        }
        if group.len() == 8 && masks[0] != [0; 2] && masks[1..].iter().all(|m| *m == masks[0]) {
            batches += 1;
            let axis = |k: usize| [0, 1, 2, 3, 4, 5, 6, 7].map(|b| group[b][k]);
            let (bx, by, bz) = (axis(0), axis(1), axis(2));
            let mut dv = [[0.0f32; 8]; 3];
            let [dvx, dvy, dvz] = &mut dv;
            for (word, mut m) in masks[0].into_iter().enumerate() {
                while m != 0 {
                    let i = word * 64 + m.trailing_zeros() as usize;
                    m &= m - 1;
                    eval_spell_impulse_soa8(&impulses[i], origins[i], &bx, &by, &bz, inv_mass, dvx, dvy, dvz);
                    tests += 8;
                }
            }
            for (k, o) in out.iter_mut().enumerate() {
                *o = [dv[0][k], dv[1][k], dv[2][k]].map(canon_zero_f32);
            }
        } else {
            for ((&p, o), mask) in group.iter().zip(out).zip(masks) {
                let mut dv = [0.0; 3];
                for (word, mut m) in mask.into_iter().enumerate() {
                    while m != 0 {
                        let i = word * 64 + m.trailing_zeros() as usize;
                        m &= m - 1;
                        dv = v3_add(dv, eval_spell_impulse_delta(&impulses[i], origins[i], p, inv_mass));
                        tests += 1;
                    }
                }
                *o = dv.map(canon_zero_f32);
            }
        }
    }
    (tests, batches)
}

/// Hash of everything that v2 computes in a round of G18.
fn g18_output_digest(
    dv: &[[f32; 3]],
    decals: &MlDecalUboVec4,
    lights: &MlLightUboVec4,
    hash: &[u32; 2048],
    active: &[u64],
    radiance: &[u32],
) -> Digest {
    let mut d = Digest::new();
    for x in dv.iter().flatten() {
        d.push_f32(*x);
    }
    for w in decals.tiles.iter().chain(&lights.masks).flatten().chain(hash).chain(radiance) {
        d.push_u32(*w);
    }
    for w in active {
        d.push_u64(*w);
    }
    d
}

fn run_g18() -> KernelResult {
    const N_IMP: usize = 128;
    const N_BODIES: usize = 1024;
    const STALE: usize = 4;
    const BODY_CELL: [i16; 2] = [781, -781]; // 781 * 64 = 49,984 m
    const EPOCH: u16 = 12;

    let mut rng = SplitMix64::new(MASTER_SEED ^ 0x18);
    let mut impulses = [SpellImpulse64V2::default(); N_IMP];
    for (i, imp) in impulses.iter_mut().enumerate() {
        *imp = SpellImpulse64V2 {
            origin_rel_xyz: [
                rng.f32_range(2.0, 62.0),
                rng.f32_range(1.0, 30.0),
                rng.f32_range(2.0, 62.0),
            ],
            radius_m: rng.f32_range(2.5, 6.0),
            dir_or_axis: v3_norm([
                rng.f32_range(-1.0, 1.0),
                rng.f32_range(0.2, 1.0),
                rng.f32_range(-1.0, 1.0),
            ]),
            radial_impulse_ns: rng.f32_range(8.0, 45.0),
            swirl_impulse_ns: rng.f32_range(-12.0, 12.0),
            falloff_mode: (i % 3) as u8,
            flags: 0,
            ttl_ticks: (60 + i * 3) as u16,
            realm_id: 1,
            epoch_gen: 4,
            owner_id: (i as u32) + 100,
            cell_xz: BODY_CELL,
            rebase_epoch: EPOCH,
            reserved_u16: 0,
            cell_y_and_meta: 0,
            pad_u32: 0,
        };
        // Every fourth impulse was made in the cell to the west, at the same place in the world.
        if i % 4 == 1 {
            imp.cell_xz[0] -= 1;
            imp.origin_rel_xyz[0] += IMPULSE_CELL_M as f32;
        }
        // These are left from before the last rebase.
        if i >= N_IMP - STALE {
            imp.rebase_epoch = EPOCH - 1;
        }
    }

    // Group 1,024 bodies across 128 8-body SoA batches inside the 64×32×64 local arena
    let mut bodies_rel = [[0.0f32; 3]; N_BODIES];
    for (b_idx, pos) in bodies_rel.iter_mut().enumerate() {
        let cx = ((b_idx >> 3) & 15) as f32 * 4.0 + 2.0;
        let cy = (((b_idx >> 7) & 7) as f32) * 4.0 + 2.0;
        let cz = ((b_idx & 7) as f32) * 8.0 + 2.0;
        *pos = [
            cx + rng.f32_range(-1.5, 1.5),
            cy.clamp(0.5, 31.5),
            cz.clamp(0.5, 63.5),
        ];
    }

    // The impulses that touch each cell, as bits.
    let mut swept_grid = Box::new([[0u64; 2]; 2048]);

    // Decals (64) & Lights (8) across 16×8 ML tiles (3 of 8 rows are open sky, 37.5%)
    let mut decal_bounds = [([0.0f32; 4], [0.0f32; 2]); 64];
    for (i, slot) in decal_bounds.iter_mut().enumerate() {
        let tx = (i % 16) as f32;
        let ty = ((i / 16) % 4) as f32;
        *slot = ([tx, ty, tx + 1.2, ty + 1.2], [0.15, 0.9]);
    }
    let mut light_bounds = [([0.0f32; 4], [0.0f32; 2]); 8];
    for (i, slot) in light_bounds.iter_mut().enumerate() {
        let tx = (i * 2) as f32;
        *slot = ([tx, 1.0, tx + 3.0, 5.0], [0.1, 0.95]);
    }
    // Smallest and largest reverse-Z depth of each tile.
    let mut tile_z_bounds = [[0.2f32, 0.8]; 128];
    for ty in 0..3 {
        for tx in 0..16 {
            tile_z_bounds[ty * 16 + tx] = [0.0, 0.0]; // Open sky top rows
        }
    }
    let mut ml_decal_ubo = MlDecalUboVec4::default();
    let mut ml_light_ubo = MlLightUboVec4::default();

    // One radiance cascade level of 320×180 tiles and 8 directions, and a pool of 256 distance fields.
    let mdf_pool_slots: usize = 256;

    let mut occluders = [DynamicOccluder {
        pos: [24.0, 8.0, 24.0],
        prev_pos: [8.0, 8.0, 8.0],
        radius: 3.5,
        mdf_slot: 0,
    }; 8];
    for (i, occ) in occluders.iter_mut().enumerate() {
        let ox = 12.0 + (i as f32) * 14.0;
        let oy = 6.0 + ((i & 1) as f32) * 4.0;
        let oz = 16.0 + ((i * 11) % 48) as f32;
        *occ = DynamicOccluder {
            pos: [ox, oy, oz],
            prev_pos: [ox, oy, oz],
            radius: 3.5,
            mdf_slot: i as u16,
        };
    }
    // Move occluder 0 so ghost-free dirty eviction check verifies old cell [1,1,1] cleared
    occluders[0].prev_pos = [8.0, 8.0, 8.0];
    occluders[0].pos = [24.0, 8.0, 24.0];

    // The same distance fields as R16F (baseline) and R8Snorm (v2).
    let mut base_mdf_r16f = vec![0u16; mdf_pool_slots * 4096]; // 2,097,152 B (2.00 MiB)
    let mut v2_mdf_pool = vec![0i8; mdf_pool_slots * 4096]; // 1,048,576 B (1.00 MiB)
    for slot in 0..mdf_pool_slots {
        let r = occluders[slot & 7].radius;
        for z in 0..16usize {
            let dz = (z as f32) - 7.5;
            for y in 0..16usize {
                let dy = (y as f32) - 7.5;
                for x in 0..16usize {
                    let dx = (x as f32) - 7.5;
                    let d = (det_sqrt_f32(dx * dx + dy * dy + dz * dz) - r).clamp(-8.0, 8.0);
                    let idx = slot * 4096 + (z * 16 + y) * 16 + x;
                    base_mdf_r16f[idx] = f32_to_f16_bits(d);
                    v2_mdf_pool[idx] = det_round_rne_i32(d * (127.0 / 8.0)).clamp(-127, 127) as i8;
                }
            }
        }
    }

    // Both arms start from the occluders' last positions.
    let before = occluders.map(|o| DynamicOccluder { pos: o.prev_pos, ..o });
    let start_bvh = build_occluder_bvh(&before);
    let mut start_hash = [0u32; 2048];
    update_coarse_mdf_hash_v2(&mut start_hash, &before).expect("8 occluders");
    let mut base_bvh = start_bvh.clone();
    let mut v2_coarse_mdf_hash = start_hash;

    // Reverse-Z depth of the 320×180 tiles: 99 of 180 rows are sky, below lies ground with boxes on it.
    // Of the 25,920 tiles with something in them 6,400 are in an even row and column.
    let mut scene_tile_depth = vec![0.0f32; RC_TILES];
    for (tid, depth) in scene_tile_depth.iter_mut().enumerate() {
        let (tx, ty) = (tid % RC_TILES_W, tid / RC_TILES_W);
        if ty >= 99 {
            let raised = if (tx / 20 + ty / 20) & 3 == 0 { 0.15 } else { 0.0 };
            *depth = 0.2 + 0.55 * ((ty - 99) as f32 / 81.0) + raised;
        }
    }
    let mut hiz_active_tiles = vec![0u64; RC_TILES / 64]; // 900 u64s

    // Both arms trace the same quarter of the tiles: 14,400 × 8 texels of RGBA16F or RGB9E5.
    let mut base_rc_rgba16f = vec![0u64; RC_TRACED * RC_DIRS];
    let mut v2_rc_radiance = vec![0u32; RC_TRACED * RC_DIRS];
    let v2_rc_bytes = size_of_val(&v2_rc_radiance[..]);
    let traced_slot = |tid: usize| (tid / RC_TILES_W >> 1) * (RC_TILES_W >> 1) + (tid % RC_TILES_W >> 1);

    let mut base_light_masks = [[0u32; 4]; 32]; // one word a tile, 512 B
    let mut body_heads = vec![0u16; 2049];
    let mut body_ids = vec![0u16; N_BODIES];
    let mut base_dv = [[0.0f32; 3]; N_BODIES];
    let mut v2_dv = [[0.0f32; 3]; N_BODIES];

    // Depth, impulses, bodies, occluders and results are the same in both arms.
    let shared_bytes = size_of_val(&scene_tile_depth[..])
        + size_of_val(&impulses)
        + size_of_val(&bodies_rel)
        + size_of_val(&occluders)
        + size_of_val(&base_dv)
        + size_of::<MlDecalUboVec4>()
        + size_of_val(&decal_bounds) + size_of_val(&light_bounds) + size_of_val(&tile_z_bounds)
        + size_of::<RcPacket>();
    let baseline_bytes = (shared_bytes
        + size_of_val(&base_bvh[..])
        + size_of_val(&base_rc_rgba16f[..])
        + size_of_val(&base_mdf_r16f[..])
        + size_of_val(&base_light_masks)
        + size_of_val(&body_heads[..])
        + size_of_val(&body_ids[..]) + 8 * 4 + RC_DIRS * 8) as u64;
    let v2_bytes = (shared_bytes
        + size_of_val(&v2_mdf_pool[..])
        + v2_rc_bytes
        + size_of_val(&hiz_active_tiles[..])
        + size_of_val(&v2_coarse_mdf_hash)
        + size_of::<MlLightUboVec4>()
        + size_of_val(&swept_grid[..])
        + (1 + occluders.len()) * size_of::<RcAxes>() + 65 * RC_DIRS * 4
        // Origins, eight two-word masks, SoA positions and outputs, ML rows,
        // current packet words and nearest sample codes.
        + N_IMP * 12 + 8 * 16 + 2 * 8 * 12 + 8 * 2 + RC_DIRS * 5) as u64;

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut ref_decal_ubo = MlDecalUboVec4::default();
    let mut samples = [RcAxes::EMPTY; 8];
    let mut empty_tiles = 0;
    let mut impulse_tests = 0;
    let mut packed_batches = 0;

    // Logical work counts grid clear/build/visits, impulse evaluations,
    // tile and depth tests, axis clear/toggles/prefix, bounds, BVH nodes,
    // packed colors built and indexed colors on nonempty packets. Timings
    // include rebuilding all tables. Storage and work exclude oracle passes.
    let run = crate::paired_bench_hashed(
        9,
        4,
        |hash| {
            if hash {
                let mut d = Digest::new();
                for x in base_dv.iter().flatten() { d.push_f32(*x); }
                for w in ref_decal_ubo.tiles.iter().chain(&base_light_masks).flatten() { d.push_u32(*w); }
                for &w in &base_rc_rgba16f { d.push_u64(w); }
                for node in &base_bvh {
                    for &x in node.aabb_min.iter().chain(&node.aabb_max).chain(&node.prim_center_r) { d.push_f32(x); }
                    for &x in &node.meta { d.push_u32(x); }
                }
                return d.finish();
            }
            let mut work = 0u64;
            // Sort the bodies into the cells, then let each impulse visit the cells that it touches.
            body_heads.fill(0);
            for p in &bodies_rel {
                body_heads[impulse_cell_of(*p) + 1] += 1;
            }
            for c in 0..2048 {
                body_heads[c + 1] += body_heads[c];
            }
            for (b, p) in bodies_rel.iter().enumerate().rev() {
                let c = impulse_cell_of(*p);
                body_heads[c + 1] -= 1;
                body_ids[usize::from(body_heads[c + 1])] = b as u16;
            }
            work += (body_heads.len() + 2048 + 2 * N_BODIES) as u64;
            base_dv.fill([0.0; 3]);
            for imp in &impulses {
                let Some(origin) = impulse_origin_in(imp, BODY_CELL, EPOCH) else {
                    continue;
                };
                for c in impulse_cells(origin, imp.radius_m) {
                    // The fill above left the start of cell c in entry c + 1.
                    let from = usize::from(body_heads[c + 1]);
                    let to = if c + 2 <= 2048 { usize::from(body_heads[c + 2]) } else { N_BODIES };
                    work += 1 + (to - from) as u64;
                    for &b in &body_ids[from..to] {
                        let b = usize::from(b);
                        base_dv[b] = v3_add(base_dv[b], eval_spell_impulse_delta(imp, origin, bodies_rel[b], 0.25));
                    }
                }
            }

            // Test every decal and light at each tile that is not sky.
            ref_decal_ubo.tiles.fill([0; 4]);
            base_light_masks.fill([0; 4]);
            for tid in 0..128 {
                work += 1;
                let [tz_min, tz_max] = tile_z_bounds[tid];
                if tz_max <= 0.0 {
                    continue;
                }
                let (tx, ty) = ((tid & 15) as f32, (tid >> 4) as f32);
                let hits = |&(xy, zr): &([f32; 4], [f32; 2])| {
                    tx + 1.0 >= xy[0] && tx <= xy[2] && ty + 1.0 >= xy[1] && ty <= xy[3] && tz_max >= zr[0] && tz_min <= zr[1]
                };
                let mask = |bounds: &[([f32; 4], [f32; 2])]| {
                    bounds.iter().enumerate().fold(0u64, |m, (i, b)| m | u64::from(hits(b)) << i)
                };
                let decals = mask(&decal_bounds);
                let half = (tid & 1) * 2;
                ref_decal_ubo.tiles[tid >> 1][half] = decals as u32;
                ref_decal_ubo.tiles[tid >> 1][half + 1] = (decals >> 32) as u32;
                base_light_masks[tid >> 2][tid & 3] = mask(&light_bounds) as u32;
                work += 72;
            }
            // Refit the hierarchy and trace.
            base_bvh.copy_from_slice(&start_bvh);
            work += refit_occluder_bvh(&mut base_bvh, &occluders);
            let packet = RcPacket::new();
            work += RC_DIRS as u64;
            let clear = packet.directions.map(|ray| rc_half_word(eval_rc_sky_radiance(ray, 1.0), 1.0));
            for ty in (0..RC_TILES_H).step_by(2) {
                for tx in (0..RC_TILES_W).step_by(2) {
                    let tid = ty * RC_TILES_W + tx;
                    work += 1;
                    let first = traced_slot(tid) * RC_DIRS;
                    let out = &mut base_rc_rgba16f[first..first + RC_DIRS];
                    if scene_tile_depth[tid] <= 0.0 { out.fill(0); continue; }
                    let p = rc_center(tid, scene_tile_depth[tid]);
                    let m = rc_bvh_candidates(&base_bvh, p, &mut work);
                    out.copy_from_slice(&clear);
                    if m == 0 { continue; }
                    for (dir, word) in out.iter_mut().enumerate() {
                        let vis = packet.visibility(p, dir, m, &occluders, |i| f16_bits_to_f32(base_mdf_r16f[i]), &mut work);
                        if vis < 1.0 {
                            work += 1;
                            *word = rc_half_word(eval_rc_sky_radiance(packet.directions[dir], vis), vis);
                        }
                    }
                }
            }
            std::hint::black_box((&base_rc_rgba16f, &base_dv, &ref_decal_ubo, &base_light_masks));
            base_work = work;
            work
        },
        |hash| {
            if hash {
                return g18_output_digest(&v2_dv, &ml_decal_ubo, &ml_light_ubo, &v2_coarse_mdf_hash, &hiz_active_tiles, &v2_rc_radiance).finish();
            }
            let mut work = 0u64;
            // Enter the impulses into the cells, then evaluate those of eight bodies' cells together.
            swept_grid.fill([0; 2]);
            work += swept_grid.len() as u64;
            let mut origins = [[0.0f32; 3]; N_IMP];
            for (i, imp) in impulses.iter().enumerate() {
                let Some(origin) = impulse_origin_in(imp, BODY_CELL, EPOCH) else {
                    continue;
                };
                origins[i] = origin;
                for c in impulse_cells(origin, imp.radius_m) {
                    swept_grid[c][i >> 6] |= 1u64 << (i & 63);
                    work += 1;
                }
            }
            (impulse_tests, packed_batches) = apply_swept_impulses(
                &swept_grid, &impulses, &origins, &bodies_rel, 0.25, &mut v2_dv,
            );
            work += (N_BODIES + impulse_tests) as u64;

            let (_, obb_tests) =
                pack_ml_decal_light_ubos(&decal_bounds, &light_bounds, &tile_z_bounds, &mut ml_decal_ubo, &mut ml_light_ubo);
            work += 128 + obb_tests;

            work += update_coarse_mdf_hash_v2(&mut v2_coarse_mdf_hash, &occluders).expect("8 occluders");
            let packet = RcPacket::new();
            let colors = rc_palette(&packet);
            work += 65 * RC_DIRS as u64;
            let axes = RcAxes::build(&packet, &occluders, &mut samples, &mut work);
            empty_tiles = 0;
            hiz_active_tiles.fill(0);
            work += hiz_active_tiles.len() as u64;
            for ty in (0..RC_TILES_H).step_by(2) {
                for tx in (0..RC_TILES_W).step_by(2) {
                    let tid = ty * RC_TILES_W + tx;
                    work += 1;
                    let first = traced_slot(tid) * RC_DIRS;
                    let out = &mut v2_rc_radiance[first..first + RC_DIRS];
                    if scene_tile_depth[tid] <= 0.0 { out.fill(0); continue; }
                    hiz_active_tiles[tid >> 6] |= 1u64 << (tid & 63);
                    let (words, empty) = rc_byte_tile(
                        tid, scene_tile_depth[tid], &packet, &colors, &axes, &samples, &v2_coarse_mdf_hash, &occluders, &v2_mdf_pool, &mut work,
                    );
                    out.copy_from_slice(&words);
                    empty_tiles += usize::from(empty);
                }
            }
            std::hint::black_box((&v2_rc_radiance, &v2_dv, &ml_decal_ubo, &ml_light_ubo, &hiz_active_tiles));
            v2_work = work;
            work
        },
    );
    let (base_us, v2_us) = (run.base_us, run.v2_us);
    let mut dig =
        g18_output_digest(&v2_dv, &ml_decal_ubo, &ml_light_ubo, &v2_coarse_mdf_hash, &hiz_active_tiles, &v2_rc_radiance);
    let payload = dig.finish();
    let outputs_ok = run.v2_digest == payload;
    let mut bvh_exact = true;
    for tid in (0..RC_TILES).step_by(2).filter(|&t| (t / RC_TILES_W) & 1 == 0 && scene_tile_depth[t] > 0.0) {
        for dir in 0..RC_DIRS {
            let (rgb, vis, _) = rc_trace_bvh(tid, scene_tile_depth[tid], dir, &base_bvh, &occluders, &base_mdf_r16f);
            bvh_exact &= base_rc_rgba16f[traced_slot(tid) * RC_DIRS + dir] == rc_half_word(rgb, vis);
        }
    }

    let impulse_0ulp_parity = v2_dv
        .iter()
        .flatten()
        .zip(base_dv.iter().flatten())
        .all(|(a, b)| canon_zero_f32(*a).to_bits() == canon_zero_f32(*b).to_bits())
        && v2_dv.iter().filter(|dv| v3_len(**dv) > 0.0).count() >= 200;
    // A body at the centre and a radius of 0 give no NaN.
    let mut deg_imp = impulses[0];
    deg_imp.radius_m = 0.0;
    let deg_dv = eval_spell_impulse_delta(&deg_imp, deg_imp.origin_rel_xyz, deg_imp.origin_rel_xyz, 0.25);
    let deg_safe_ok = deg_dv.iter().all(|v| v.is_finite() && *v == 0.0);

    // The occluder that moved left cell [1, 1, 1] and is in cell [3, 1, 3].
    let old_cell = (8 + 1) * 16 + 1;
    let new_cell = (3 * 8 + 1) * 16 + 3;
    let ghost_free_ok = start_hash[old_cell] & 1 == 1
        && v2_coarse_mdf_hash[old_cell] & 1 == 0
        && v2_coarse_mdf_hash[new_cell] & 1 == 1;

    let ubo_parity_ok = ml_decal_ubo.tiles == ref_decal_ubo.tiles
        && (0..128).all(|t| {
            let packed = (ml_light_ubo.masks[t >> 4][(t >> 2) & 3] >> ((t & 3) * 8)) & 0xFF;
            packed == base_light_masks[t >> 2][t & 3]
        });
    // The arms trace the same rays, so they differ only by their formats.
    let mut rc_se_sum = 0.0f64;
    let mut rc_cnt = 0usize;
    for (b_w, v_w) in base_rc_rgba16f.iter().zip(&v2_rc_radiance) {
        let v_rgb = unpack_rgb9e5(*v_w);
        for (ch, v) in v_rgb.iter().enumerate() {
            let e = f64::from(f16_bits_to_f32((b_w >> (16 * ch)) as u16) - v);
            rc_se_sum += e * e;
        }
        rc_cnt += 3 * usize::from(*v_w != 0);
    }
    let rc_rmse = det_sqrt_f64(rc_se_sum / (rc_cnt.max(1) as f64));
    let (rc_active, rc_traced, cb_rmse, cb_max, grid_exact) =
        rc_checkerboard_error(&scene_tile_depth, &v2_coarse_mdf_hash, &occluders, &v2_mdf_pool, &v2_rc_radiance);

    let invariant_ok = impulse_0ulp_parity
        && bvh_exact && grid_exact
        && outputs_ok
        && deg_safe_ok
        && ghost_free_ok
        && ubo_parity_ok
        && rc_rmse < 0.04
        && rc_cnt == rc_traced * RC_DIRS * 3
        && (rc_active, rc_traced) == (25_920, 6_400);

    dig.push_u64(v2_work);
    dig.push_u64(v2_bytes);
    dig.push_f64(rc_rmse);
    dig.push_f64(cb_rmse);

    KernelResult {
        id: "G18",
        name: "hi7_hi9_impulse_decal_rc_v2",
        subsystem: "D39/HI7-9",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: pct_reduction(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: pct_reduction_u64(base_work, v2_work),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: pct_reduction_u64(baseline_bytes, v2_bytes),
        digest: dig.finish(),
        invariant_ok,
        notes: format!(
            "imp64_0ulp={impulse_0ulp_parity}, impulse_tests={impulse_tests}, soa8={packed_batches}, light_ubo=512->128B, rc={:.2}MiB, mdf_pool={:.2}MiB, rc_format_rmse={rc_rmse:.4}, 0_ghosts={ghost_free_ok}, payload=0x{payload:016x}, empty_packets={empty_tiles}, full_parity={bvh_exact}/{grid_exact}, both arms resolve {rc_traced} of {rc_active} tiles at an error of rmse {cb_rmse:.4} max {cb_max:.3}",
            (v2_rc_bytes as f64) / (1024.0 * 1024.0),
            (v2_mdf_pool.len() as f64) / (1024.0 * 1024.0)
        ),
    }
}

// ============================================================================
// 8. Public Module Entry Points & >= 24 Unit + Negative-Control Tests
// ============================================================================

pub fn run_all() -> Vec<KernelResult> {
    vec![run_g14(), run_g15(), run_g16(), run_g17(), run_g18()]
}

pub fn run_by_id(id: &str) -> Option<KernelResult> {
    if id.eq_ignore_ascii_case("G14") {
        Some(run_g14())
    } else if id.eq_ignore_ascii_case("G15") {
        Some(run_g15())
    } else if id.eq_ignore_ascii_case("G16") {
        Some(run_g16())
    } else if id.eq_ignore_ascii_case("G17") {
        Some(run_g17())
    } else if id.eq_ignore_ascii_case("G18") {
        Some(run_g18())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_kernel_passes(r: &KernelResult) {
        assert!(crate::correct_ok(r), "{} is not correct: {}", r.id, r.notes);
    }

    // ---- G14 Tests (6) ----

    #[test]
    fn g14_ik_coxa_digitigrade_cfold_accuracy_and_collinear_guard() {
        let coxa = LimbIkSpec {
            l0: 0.35,
            l1: 0.95,
            l2: 1.05,
            kind: 0,
            u_coxa: [0.0, 1.0, 0.0],
            bind_dir: [1.0, 0.0, 0.0],
            last_valid_dir: [0.0, 0.0, 1.0],
        };
        let digi = LimbIkSpec {
            l0: 0.65,
            l1: 0.70,
            l2: 0.55,
            kind: 1,
            ..coxa
        };
        let wing = LimbIkSpec {
            l0: 0.65,
            l1: 0.70,
            l2: 0.55,
            kind: 2,
            ..coxa
        };
        let batch = [coxa, coxa, coxa, coxa];
        let targets = [
            [1.40, -0.30, 0.25],
            [1.10, 0.15, -0.60],
            [0.95, -0.45, 0.80],
            [1.35, 0.10, 0.10],
        ];
        let (b_out, _) = solve_coxa_planar3_batch4(&batch, &targets);
        for k in 0..4 {
            let s_out = solve_limb_scalar(&batch[k], targets[k]);
            let err_mm = v3_len(v3_sub(b_out[k].end, s_out.end)) * 1000.0;
            assert!(err_mm < 0.0059, "coxa err {err_mm} mm");
            let reach_mm = v3_len(v3_sub(s_out.end, targets[k])) * 1000.0;
            assert!(reach_mm < 0.0059, "reach err {reach_mm} mm");
        }
        for spec in [digi, wing] {
            let o = solve_limb_scalar(&spec, [1.2, -0.35, 0.4]);
            let r_err = v3_len(v3_sub(o.end, [1.2, -0.35, 0.4])) * 1000.0;
            assert!(r_err < 0.0059, "digitigrade/wing reach err {r_err} mm");
        }
        // Negative control: target strictly parallel to u_coxa (t_proj == 0) must not emit NaN!
        let col = solve_coxa_planar3_scalar(&coxa, [0.0, 2.0, 0.0]);
        assert!(col.end.iter().all(|v| v.is_finite()));
        assert!(col.q0.w.is_finite());
    }

    #[test]
    fn g14_wang_rmf_f64_drift_and_4seg_checkpoint_parity() {
        let (pts, tangents) = build_helix_spine(0.4);
        let mut rmf_full = SpineRmfState64::new();
        let (_, drift) = rmf_full.eval_from_checkpoint(&pts, &tangents, 0, [1.0, 0.0, 0.0]);
        assert!(drift < 1e-13, "f64 RMF drift too large: {drift:e}");

        let mut rmf_cp = rmf_full;
        let _ = rmf_cp.eval_from_checkpoint(&pts, &tangents, 36, [1.0, 0.0, 0.0]);
        for i in 36..=48 {
            for k in 0..3 {
                assert_eq!(rmf_cp.frames[i].r[k].to_bits(), rmf_full.frames[i].r[k].to_bits());
            }
        }
        let mut mats = [[0.0f32; 16]; 49];
        let (_trigs, flips) = eval_frenet_trig_baseline(&pts, &mut mats);
        assert!(flips > 0, "expected baseline Frenet gimbal flip on diving helix");
    }

    #[test]
    fn g14_ak17_u128_gait_cursor_exact_parity_and_overflow_guard() {
        let tracks: [(u8, i64, &[(u16, bool)]); 4] = [
            (0, 0, &[(0, true), (8, false)]),
            (1, 4, &[(0, true), (8, false)]),
            (2, 20, &[(2, true), (10, false)]),
            (3, -3, &[(5, true), (13, false)]),
        ];
        let mut gait = Ak17PeriodicGaitSoA::compile(16, &tracks).unwrap();
        let mut v2_evs = Vec::new();
        for s in -2..34i64 {
            let mut buf = [Ak17Event {
                tick: 0,
                limb: 0,
                loaded: false,
                marker: 0,
                loop_idx: 0,
            }; 12];
            let (cnt, _) = gait.advance_span(s, s + 1, &mut buf).unwrap();
            v2_evs.extend_from_slice(&buf[..cnt]);
        }
        let (oracle, _, _) = ak17_scalar_oracle(16, &tracks, -2, 34);
        assert_eq!(v2_evs, oracle);

        // Checked i128 owner-time mapping at Q40_24 scale (would overflow i64)
        let (sample, num, den) = Ak17PeriodicGaitSoA::map_owner_time_i128(
            1_000_005,
            1_000_000,
            2_000_000,
            1 << 23,
            1 << 24,
            1 << 24,
        )
        .unwrap();
        assert!(sample >= 400 && num > 0 && den > 0);
        // Extreme inputs report an overflow. They used to panic or return the truncated sample -400.
        let map = Ak17PeriodicGaitSoA::map_owner_time_i128;
        assert_eq!(map(0, i64::MIN, i64::MAX, 0, 1, 1).map(|r| r.0), Ok(400));
        assert_eq!(map(1, 0, 1, i64::MIN, i64::MAX, i64::MAX).map(|r| r.0), Ok(800));
        assert_eq!(map(1, 0, 1, 0, i64::MAX, 1).unwrap_err(), "owner sample overflow");
        assert_eq!(map(i64::MAX, i64::MIN, i64::MAX, 0, i64::MAX, 1).unwrap_err(), "owner time overflow");
        // Negative control: reversed span rejected
        let mut dummy = [Ak17Event {
            tick: 0,
            limb: 0,
            loaded: false,
            marker: 0,
            loop_idx: 0,
        }; 12];
        assert!(gait.advance_span(10, 5, &mut dummy).is_err());
    }

    /// Run the spans through a cursor and compare with the scalar oracle on each.
    fn check_gait(gait: &mut Ak17PeriodicGaitSoA, period: u16, tracks: &[(u8, i64, &[(u16, bool)])], spans: &[(i64, i64)]) {
        for &(start, end) in spans {
            let mut buf = [Ak17Event { tick: 0, limb: 0, loaded: false, marker: 0, loop_idx: 0 }; 64];
            let (count, _) = gait.advance_span(start, end, &mut buf).unwrap();
            assert_eq!(buf[..count], ak17_scalar_oracle(period, tracks, start, end).0, "span {start}..{end}");
        }
    }

    #[test]
    fn g14_gait_cursor_follows_a_jump_and_reports_a_full_buffer() {
        let tracks: [(u8, i64, &[(u16, bool)]); 2] = [(0, 0, &[(0, true), (8, false)]), (1, 4, &[(0, true), (8, false)])];
        let mut gait = Ak17PeriodicGaitSoA::compile(16, &tracks).unwrap();
        // An empty span at tick 1,000 moves the cursor there.
        check_gait(&mut gait, 16, &tracks, &[(0, 3), (1_000, 1_000), (1_000, 1_016), (1_016, 1_016), (1_016, 1_050)]);

        let mut two = [Ak17Event { tick: 0, limb: 0, loaded: false, marker: 0, loop_idx: 0 }; 2];
        assert_eq!(gait.advance_span(0, 64, &mut two), Err("gait event overflow"));
        check_gait(&mut gait, 16, &tracks, &[(0, 64)]);
    }

    #[test]
    fn g14_gait_holds_twelve_limbs_with_their_own_phases() {
        let markers: [(u16, bool); 2] = [(0, true), (60, false)];
        let tracks: Vec<(u8, i64, &[(u16, bool)])> = (0..12).map(|i| (i as u8, i * 7, &markers[..])).collect();
        let mut gait = Ak17PeriodicGaitSoA::compile(128, &tracks).unwrap();
        assert_eq!(gait.phase_mask.count_ones(), 24);
        check_gait(&mut gait, 128, &tracks, &[(0, 1), (1, 130), (130, 200), (-300, -10)]);

        let third: [(u16, bool); 3] = [(0, true), (60, false), (66, true)];
        let crowded: Vec<(u8, i64, &[(u16, bool)])> = (0..12).map(|i| (i as u8, i * 7, if i == 0 { &third[..] } else { &markers[..] })).collect();
        assert_eq!(Ak17PeriodicGaitSoA::compile(128, &crowded).unwrap_err(), "too many residue rows");
        let both: [(u8, i64, &[(u16, bool)]); 2] = [(0, 0, &[(3, true), (3, false)]), (1, 0, &[(0, true)])];
        assert_eq!(Ak17PeriodicGaitSoA::compile(16, &both).unwrap_err(), "limb loads and unloads at one phase");
    }

    #[test]
    fn g14_two_bone_baseline_matches_the_batch_solver() {
        let mut rng = SplitMix64::new(0x14_0032);
        for _ in 0..2_000 {
            let (s, c) = det_sin_cos_f32(rng.f32_range(-3.1, 3.1));
            let spec = LimbIkSpec {
                l0: 0.35,
                l1: 0.95,
                l2: 1.05,
                kind: 0,
                u_coxa: [0.0, 1.0, 0.0],
                bind_dir: [c, 0.0, s],
                last_valid_dir: [c, 0.0, s],
            };
            let reach = rng.f32_range(1.0, 1.9);
            let (s, c) = det_sin_cos_f32(rng.f32_range(-3.1, 3.1));
            let target = [c * reach, rng.f32_range(-0.8, 0.5), s * reach];
            let (m6, v2) = (solve_two_bone_baseline(&spec, target), solve_coxa_planar3_scalar(&spec, target));
            for (a, b) in [(m6.p1, v2.p1), (m6.p2, v2.p2), (m6.end, v2.end), (m6.end, target)] {
                assert!(v3_len(v3_sub(a, b)) < 2e-5, "{target:?}: {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn g14_partial_spine_pass_reports_the_frames_it_fills() {
        let old = build_bent_spine(0.25, 49);
        for joint in [0usize, 1, 2, 5, 8, 9, 37, 48] {
            let new = build_bent_spine(0.25, joint);
            let dirty = first_dirty_segment(&old, &new);
            assert_eq!(dirty, joint.saturating_sub(1));
            let (mut part, mut full) = (SpineRmfState64::new(), SpineRmfState64::new());
            part.eval_from_checkpoint(&old.0, &old.1, 0, [1.0, 0.0, 0.0]);
            let (start, _) = part.eval_from_checkpoint(&new.0, &new.1, dirty, [1.0, 0.0, 0.0]);
            full.eval_from_checkpoint(&new.0, &new.1, 0, [1.0, 0.0, 0.0]);
            assert_eq!(start, dirty / 4 * 4);
            // The part before `start` did not move, so the old frames there are right for this spine too.
            for i in 0..=48 {
                assert_eq!((part.frames[i].r, part.frames[i].t), (full.frames[i].r, full.frames[i].t), "joint {joint}, frame {i}");
            }
        }
        // In a scratch shared with another spine they are not.
        let other = build_bent_spine(1.0, 49);
        let mut shared = SpineRmfState64::new();
        shared.eval_from_checkpoint(&old.0, &old.1, 0, [1.0, 0.0, 0.0]);
        let kept = shared.checkpoints;
        shared.eval_from_checkpoint(&other.0, &other.1, 0, [1.0, 0.0, 0.0]);
        shared.checkpoints = kept;
        let (start, _) = shared.eval_from_checkpoint(&old.0, &old.1, 36, [1.0, 0.0, 0.0]);
        assert_eq!(start, 36);
        assert_ne!(shared.frames[35].t, old.1[35]);
        assert_eq!(shared.frames[36].t, v3_norm_f64(old.1[36]));
    }

    #[test]
    fn g14_slime_pushed_into_a_wall_never_freezes_or_passes_it() {
        let (rest, l_rest, v_rest) = slime_rest_icosahedron(0.75);
        for wall in [0.3f32, 0.9] {
            for push in [20.0f32, 60.0, 200.0] {
                for uniform in [false, true] {
                    let mut s = SlimeState256V2 { pos_local: rest.map(|p| [p[0] - 0.6, p[1] + 0.8, p[2]]), v_rest, ..Default::default() };
                    let (mut run, mut longest, mut recovered) = (0, 0, 0);
                    for step in 0..1_200 {
                        let (v, _, restored) = slime_step_v2(&mut s, &rest, l_rest, 180.0, 1.0 / 240.0, 0.0, wall, uniform, [push, -9.81, 0.0]);
                        run = if restored { run + 1 } else { 0 };
                        longest = longest.max(run);
                        recovered += usize::from(restored);
                        let at = format!("wall {wall}, push {push}, uniform {uniform}, step {step}");
                        assert!(v >= 0.1 * v_rest && v == slime_signed_volume(&s.pos_local), "{at}: volume {v} of {v_rest}");
                        assert!(s.pos_local.iter().all(|p| p[0] <= wall && p[1] >= 0.0), "{at}");
                        assert_eq!(s.flags & SLIME_COLLAPSED != 0, restored && run % 2 == 1, "{at}");
                    }
                    assert!(longest <= 2, "wall {wall}, push {push}, uniform {uniform}: {longest} restores in a row of {recovered}");
                }
            }
        }
    }

    #[test]
    fn g14_slime_30_edge_8quad_0ulp_and_kahan_cbrt_accuracy() {
        let (rest_pos, l_rest, v_rest) = slime_rest_icosahedron(0.75);
        assert!(v_rest > 1.0);
        // Deform slime slightly to test non-trivial force scatter
        let mut pos = rest_pos;
        pos[0][1] *= 0.85;
        pos[4][0] *= 1.15;
        let scalar_f = slime_forces_scalar30(&pos, l_rest, 200.0);
        let mut st = SlimeState256V2 {
            pos_local: pos,
            v_rest,
            ..SlimeState256V2::default()
        };
        let (_v, sq_b, rst) = slime_step_v2(&mut st, &rest_pos, l_rest, 200.0, 1.0 / 240.0, -5.0, 5.0, true, [0.0; 3]);
        assert!(!rst);
        assert_eq!(sq_b, 32); // 8 quads of 4 lanes, of which 30 are edges, vs 60 directed edges
        // Verify 0-ULP scalar30 vs 8-quad force parity directly
        let mut q_f = [[0.0f32; 3]; 12];
        for (q_idx, quad) in SLIME_EDGE_QUADS_8.iter().enumerate() {
            let mut d2 = [0.0f32; 4];
            let mut d = [[0.0f32; 3]; 4];
            for k in 0..4 {
                let (a, b) = quad[k];
                d[k] = v3_sub(pos[usize::from(b)], pos[usize::from(a)]);
                d2[k] = v3_dot(d[k], d[k]).max(1e-12);
            }
            let l4 = det_sqrt_f32x4(d2);
            let cap = if q_idx == 7 { 2 } else { 4 };
            for k in 0..cap {
                let (a, b) = quad[k];
                let c = 200.0 * (l4[k] - l_rest) / l4[k];
                for ax in 0..3 {
                    q_f[usize::from(a)][ax] += c * d[k][ax];
                    q_f[usize::from(b)][ax] -= c * d[k][ax];
                }
            }
        }
        for i in 0..12 {
            for k in 0..3 {
                assert_eq!(canon_zero_f32(q_f[i][k]).to_bits(), canon_zero_f32(scalar_f[i][k]).to_bits());
            }
        }
        // Kahan bit-seeded cbrt < 1e-6 rel error across [1e-4, 1e4], vs sqrt-seeded failure at 0.001
        for &a in &[1e-4f32, 0.001, 0.5, 1.0, 64.0, 1e4] {
            let kahan = det_cbrt_f32(a);
            let rel_err = det_abs_f32(kahan * kahan * kahan - a) / a;
            assert!(rel_err < 2e-6, "kahan cbrt err at {a}: {rel_err}");
        }
        let legacy_bad = legacy_sqrt_seeded_cbrt(0.001);
        let legacy_vol_err = det_abs_f32(legacy_bad * legacy_bad * legacy_bad - 0.001) / 0.001;
        assert!(legacy_vol_err > 0.04, "expected legacy sqrt-seeded cbrt >4% err, got {legacy_vol_err}");
    }

    #[test]
    fn g14_slime_floor_first_xz_and_f16_precision_vs_i16_freeze() {
        let (rest_pos, l_rest, v_rest) = slime_rest_icosahedron(0.75);
        let mut pos = rest_pos;
        for p in &mut pos {
            p[1] += 0.45; // compress into floor_y = 0.0
        }
        let mut st = SlimeState256V2 {
            pos_local: pos,
            v_rest,
            ..SlimeState256V2::default()
        };
        let (v_after, _, _) = slime_step_v2(&mut st, &rest_pos, l_rest, 180.0, 1.0 / 240.0, 0.0, 3.0, false, [0.0, -25.0, 0.0]);
        assert!(st.pos_local.iter().all(|p| p[1] >= 0.0));
        assert!(det_abs_f32(v_after - v_rest) / v_rest < 0.002);

        // Micro-acceleration (0.15 m/s^2 at 240 Hz -> dv = 0.000625 m/s):
        // i16 at ±64 m/s freezes to 0 while f16 preserves motion cleanly!
        let mut v_i16 = [[0i16; 3]; 12];
        let mut p_base = pos;
        slime_step_baseline_60(&mut p_base, &mut v_i16, l_rest, 0.0, 0.0, 1.0 / 240.0, -5.0, [0.15, 0.0, 0.0]);
        assert_eq!(v_i16[0][0], 0, "expected i16 quantization freeze at 0.15 m/s^2");
        let f16_bits = f32_to_f16_bits(0.000_625);
        assert!(f16_bits_to_f32(f16_bits) > 0.0005);

        // Negative control: collapsed cage (V <= 0.1*V_rest) restores last committed state cleanly
        let mut collapse = st;
        let saved_y0 = collapse.pos_local[0][1];
        // Apply crushing inward velocity toward centroid so post-integration V <= 0.1 * V_rest
        let mut mean_c = [0.0f32; 3];
        for p in &collapse.pos_local {
            mean_c = v3_add(mean_c, *p);
        }
        mean_c = v3_scale(mean_c, 1.0 / 12.0);
        for i in 0..12 {
            let inward = v3_scale(v3_sub(mean_c, collapse.pos_local[i]), 240.0);
            collapse.vel_f16[i] = [
                f32_to_f16_bits(inward[0]),
                f32_to_f16_bits(inward[1]),
                f32_to_f16_bits(inward[2]),
            ];
        }
        let (_, _, restored) = slime_step_v2(&mut collapse, &rest_pos, l_rest, 180.0, 1.0 / 240.0, -5.0, 3.0, false, [0.0; 3]);
        assert!(restored);
        assert_eq!(collapse.pos_local[0][1], saved_y0);
    }

    #[test]
    fn g14_kernel_gates_and_determinism() {
        let a = run_g14();
        let b = run_g14();
        assert_eq!(a.digest, b.digest);
        assert_kernel_passes(&a);
    }

    // ---- G15 Tests (6) ----

    #[test]
    fn g15_swarm_cluster_proxy24_50km_rebase_and_bs1_u32_escrow() {
        let sky_world = [49_950.25, 4_500.5, -49_820.75];
        assert!(legacy_cluster_proxy16_overflows(sky_world));
        let cl = SwarmClusterProxy24::from_world(sky_world, 0xFFFF, 3, 12);
        let q4 = cl.to_world_q4_i32();
        let rx = (q4[0] as f64) / 16.0;
        let ry = (q4[1] as f64) / 16.0;
        let rz = (q4[2] as f64) / 16.0;
        assert!(det_abs_f64(rx - sky_world[0]) < 0.07);
        assert!(det_abs_f64(ry - sky_world[1]) < 0.07);
        assert!(det_abs_f64(rz - sky_world[2]) < 0.07);
        assert_eq!(cl.realm_id, 3);

        // 300-unit Q8 outbreak (76,800 > u16::MAX)
        let escrow = Bs1HarvestEscrow12 {
            escrowed_mass: 300 * 256,
            committed_harvest: 0,
            habitat_id: 1,
            species_id: 2,
        };
        assert!(escrow.escrowed_mass == 76_800 && escrow.escrowed_mass > u32::from(u16::MAX));
    }

    fn units_at(places: &[[f32; 3]]) -> Vec<SwarmInstancePrefix24> {
        places.iter().map(|p| SwarmInstancePrefix24 { rel_pos: *p, ..Default::default() }).collect()
    }

    #[test]
    fn g15_hysteresis_proxy_ring_zero_teleport_guard() {
        let fast = [[1.0f32, 0.0, 0.0]; 2];
        let mut ring = ProxyRing16::default();
        // Unit 1 enters at 2.4 m, moves with its unit from the next tick on, and stays at 2.8 m.
        ring.update(&units_at(&[[2.4, 0.0, 0.0], [-2.6, 0.0, 0.0]]), &fast, [0.0; 3]);
        assert_eq!((ring.owners[0], ring.owners[1], ring.vel[0]), (1, 0, [0.0; 3]));
        ring.update(&units_at(&[[2.8, 0.0, 0.0], [-2.6, 0.0, 0.0]]), &fast, [0.0; 3]);
        assert_eq!((ring.owners[0], ring.owners[1], ring.vel[0]), (1, 0, [1.0, 0.0, 0.0]));
        // It leaves past 2.85 m as unit 2 enters on the other side. The body jumps there at rest.
        ring.update(&units_at(&[[2.9, 0.0, 0.0], [-2.4, 0.0, 0.0]]), &fast, [0.0; 3]);
        assert_eq!((ring.owners[0], ring.pos[0], ring.vel[0]), (2, [-2.4, 0.0, 0.0], [0.0; 3]));
        // Negative control: the speed that would have carried it there in one tick.
        assert!(v3_len(v3_scale([-2.4 - 2.4, 0.0, 0.0], 60.0)) > 280.0);
    }

    #[test]
    fn g15_proxy_ring_frees_the_bodies_of_units_that_are_gone() {
        let fast = [[1.0f32, 0.0, 0.0]; 4];
        let places = [[1.0f32, 0.0, 0.0], [1.1, 0.0, 0.0], [1.2, 0.0, 0.0], [1.3, 0.0, 0.0]];
        let mut ring = ProxyRing16::default();
        ring.update(&units_at(&places), &fast, [0.0; 3]);
        assert_eq!(ring.owners[..5], [1, 2, 3, 4, 0]);
        ring.update(&units_at(&places[..2]), &fast[..2], [0.0; 3]);
        assert_eq!((&ring.owners[..5], ring.vel[2]), (&[1, 2, 0, 0, 0][..], [0.0; 3]));
        ring.update(&[], &[], [0.0; 3]);
        assert_eq!(ring.owners, [0; 16]);
    }

    #[test]
    fn g15_proxy_ring_takes_the_nearest_units() {
        let mut rng = SplitMix64::new(0x15_0074);
        let mut ring = ProxyRing16::default();
        for round in 0..200 {
            let places: Vec<[f32; 3]> = (0..600).map(|_| [0, 1, 2].map(|_| rng.f32_range(-1.6, 1.6))).collect();
            let units = units_at(&places);
            if round % 4 == 0 {
                ring = ProxyRing16::default();
            }
            let kept: Vec<u64> = ring.owners.iter().copied().filter(|&id| id != 0 && v3_len(places[id as usize - 1]) <= 2.85).collect();
            ring.update(&units, &places, [0.0; 3]);
            let mut order: Vec<(f32, u64)> = (1..=600).map(|id| (v3_dot(places[id as usize - 1], places[id as usize - 1]), id)).collect();
            order.retain(|o| !kept.contains(&o.1));
            order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let mut want: Vec<u64> = kept.iter().copied().chain(order[..16 - kept.len()].iter().map(|o| o.1)).collect();
            let mut got = ring.owners;
            want.sort_unstable();
            got.sort_unstable();
            assert_eq!(got[..], want[..], "round {round}");
        }
        // Units at one distance go by index.
        let mut ring = ProxyRing16::default();
        ring.update(&units_at(&[[1.0, 0.0, 0.0]; 40]), &[[0.0; 3]; 40], [0.0; 3]);
        assert_eq!(ring.owners[..], (1..=16).collect::<Vec<u64>>()[..]);
    }

    #[test]
    fn g15_swarm_hash_separates_like_the_grid_and_like_all_pairs() {
        let mut rng = SplitMix64::new(0x15_0018);
        let places: Vec<[f32; 3]> = (0..768).map(|_| [rng.f32_range(-14.0, 14.0), rng.f32_range(-4.0, 4.0), rng.f32_range(-14.0, 14.0)]).collect();
        let units = units_at(&places);
        let mut grid = UnitGrid1m { start: [0; 1025], order: Vec::new() };
        let mut hash = SwarmHash2m { head: [0; 256], next: Vec::new() };
        grid.fill(&units);
        hash.fill(&units);
        let mut pushed = 0;
        for i in 0..768 {
            let all = (0..768).filter(|&j| j != i).fold([0.0; 3], |s, j| v3_add(s, separation(places[i], places[j])));
            let (a, _) = grid.separation_of(&units, i);
            let (b, _, capped) = hash.separation_of(&units, i);
            assert!(!capped);
            assert!(v3_len(v3_sub(a, all)) < 1e-4 && v3_len(v3_sub(b, all)) < 1e-4, "unit {i}: {all:?} {a:?} {b:?}");
            pushed += usize::from(v3_len(all) > 0.0);
        }
        assert!(pushed > 250, "{pushed}");
        // Units outside the 32 m share the edge cells and still separate.
        let units = units_at(&[[40.0, 0.0, 0.0], [40.5, 0.0, 0.0]]);
        hash.fill(&units);
        assert!(hash.separation_of(&units, 0).0[0] < -1.0);
        // A crowd over the cap is reported.
        let units = units_at(&[[0.1, 0.0, 0.1]; 66]);
        hash.fill(&units);
        assert!(hash.separation_of(&units, 0).2 && !{ hash.fill(&units[..65]); hash.separation_of(&units[..65], 0).2 });
    }

    /// Exhaust every pair in canonical 2 m order. Use neither the quadrant
    /// filter nor the grid nor the separation helper.
    fn ordered_separation(places: &[[f32; 3]]) -> Vec<[f32; 3]> {
        let cell = |x: f32| det_floor_i64(f64::from(x) / 2.0).clamp(-8, 7);
        let mut order: Vec<_> = (0..places.len()).collect();
        order.sort_by_key(|&i| (cell(places[i][2]), cell(places[i][0]), std::cmp::Reverse(i)));
        places
            .iter()
            .map(|a| {
                let mut sum = [0.0; 3];
                for &i in &order {
                    let [x, y, z] = [0, 1, 2].map(|k| a[k] - places[i][k]);
                    let r2 = x * x + y * y + z * z;
                    if r2 < 1.0 {
                        let f = 1.0 / (r2 + 0.04);
                        sum[0] += x * f;
                        sum[1] += y * f;
                        sum[2] += z * f;
                    }
                }
                sum
            })
            .collect()
    }

    #[test]
    fn g15_every_ordered_force_matches_including_grid_rounding_and_ties() {
        let mut rng = SplitMix64::new(0x15_0019);
        let mut pairs = SwarmPairs { start: [0; 257], order: vec![0; 768] };
        for round in 0..32 {
            let span = if round % 2 == 0 { 32.0 } else { 2.1 };
            let mut p: Vec<_> = (0..250)
                .map(|_| [rng.f32_range(-span, span), rng.f32_range(-0.6, 0.6), rng.f32_range(-span, span)])
                .collect();
            p.extend([[0.0; 3], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
            for x in -17..=17 {
                let x = x as f32;
                p.extend([[x.next_down(), 0.0, x], [x, 0.0, x], [x.next_up(), 0.0, x]]);
            }
            let units = units_at(&p);
            let mut out = units.clone();
            let (tested, _) = pairs.separate(&units, &mut out, p.len() * (p.len() - 1) / 2).unwrap();
            assert!(tested <= p.len() * (p.len() - 1) / 2);
            for (got, want) in out.iter().zip(ordered_separation(&p)) {
                assert_eq!(got.rel_pos.map(f32::to_bits), want.map(f32::to_bits));
            }
        }
        // In the old 1 m grid both ends rounded across a cell boundary.
        let p = [1.0_f32.next_down(), 2.0_f32.next_down()];
        assert!(p[1] - p[0] < 1.0);
        assert_eq!(p.map(UnitGrid1m::cell), [16, 17]);
    }

    #[test]
    fn g15_crowded_grant_refuses_before_writes_then_includes_the_last_neighbour() {
        let mut p = [[0.0; 3]; 66];
        p[1][0] = 0.5; // last in reverse index order, only nonzero contribution to #0
        let units = units_at(&p);
        let mut old = SwarmHash2m { head: [0; 256], next: Vec::new() };
        old.fill(&units);
        assert_eq!(old.separation_of(&units, 0), ([0.0; 3], 64, true));
        let mut pairs = SwarmPairs { start: [0; 257], order: vec![0; 66] };
        let mut out = units_at(&[[99.0; 3]; 66]);
        for u in &mut out { u.tint = 0xace0; }
        assert_eq!(pairs.separate(&units, &mut out, 2144), Err(PairRefusal::NeedGrant { pairs: 2145, over_cap: 66 }));
        assert!(out.iter().all(|u| u.rel_pos == [99.0; 3] && u.tint == 0xace0));
        assert_eq!(pairs.separate(&units, &mut out, 2145), Ok((2145, 66)));
        assert!(out[0].rel_pos[0] < -1.7);
        for (got, want) in out.iter().zip(ordered_separation(&p)) {
            assert_eq!(got.rel_pos, want);
        }
        assert_eq!(pairs.separate(&units[..65], &mut out, 2080), Ok((2080, 0)));
        assert_eq!(pairs.separate(&[], &mut out, 0), Ok((0, 0)));
    }

    #[test]
    fn g15_maximal_swarm_and_malformed_input_never_wrap_slots_or_overwrite_output() {
        let mut pairs = SwarmPairs { start: [0; 257], order: vec![0; 2049] };
        let mut units = units_at(&[[0.0; 3]; 2049]);
        let mut out = units_at(&[[1.0; 3]; 2049]);
        assert_eq!(pairs.separate(&units, &mut out, usize::MAX), Err(PairRefusal::BadInput));
        assert_eq!(
            pairs.separate(&units[..2048], &mut out, 65536),
            Err(PairRefusal::NeedGrant { pairs: 2_096_128, over_cap: 2048 })
        );
        assert_eq!(pairs.separate(&units[..2], &mut out[..1], 1), Err(PairRefusal::BadInput));
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            units[0].rel_pos[1] = v;
            assert_eq!(pairs.separate(&units[..2], &mut out, 1), Err(PairRefusal::BadInput));
        }
        assert!(out.iter().all(|u| u.rel_pos == [1.0; 3]));
        units[0].rel_pos = [0.0; 3];
        units[2047].rel_pos[1] = 0.5;
        assert_eq!(pairs.separate(&units[..2048], &mut out, 2_096_128), Ok((2_096_128, 2048)));
        assert_eq!(out[0].rel_pos, out[2046].rel_pos);
        assert!(out[2047].rel_pos[1] > 3500.0);
    }

    /// Independent inversion by positive Maclaurin series in z², then
    /// cosh²(z)-sinh²(z)=1. No exponentials or Padé coefficients.
    fn rein_series(dx: f32, dy: f32, len: f32) -> f64 {
        let (x, y) = (f64::from(dx).abs(), f64::from(dy));
        let chord = det_sqrt_f64(x * x + y * y);
        let l = f64::from(len).min(chord * f64::from(REIN_MAX_SLACK));
        if l <= chord {
            return -0.5 * y;
        }
        let r = det_sqrt_f64(l * l - y * y) / x;
        let (mut lo, mut hi) = (0.0, 1024.0);
        for _ in 0..64 {
            let w = (lo + hi) * 0.5;
            let (mut term, mut sum) = (1.0, 1.0);
            for i in 1..=64 {
                term *= w / f64::from(2 * i * (2 * i + 1));
                sum += term;
                if term <= 1e-17 * sum {
                    break;
                }
            }
            if sum < r {
                lo = w;
            } else {
                hi = w;
            }
        }
        let sh = det_sqrt_f64((lo + hi) * 0.5) * r;
        -0.5 * (y + l * sh / (1.0 + det_sqrt_f64(1.0 + sh * sh)))
    }

    #[test]
    fn g15_catenary_near_taut_and_steep_bracket_match_independent_series() {
        let mut worst = [0.0f64; 2];
        for degree in -89i32..=89 {
            let (s, c) = det_sin_cos_f32(degree as f32 * 0.017_453_292);
            for chord in [0.001, 0.5, 1.0, 2.0, 100.0] {
                let (x, y) = (c * chord, s * chord);
                if x < 1e-4 {
                    continue;
                }
                for scale in [0.5, 1.0, 1.000_000_1, 1.000_001, 1.000_1, 1.000_2, 1.001, 1.05, 1.16, 1.3, 1.45, 2.0] {
                    let l = scale * chord;
                    let got = eval_catenary_pade_mid(x, y, l);
                    assert_eq!(got, eval_catenary_pade_mid(-x, y, l));
                    let mm = (f64::from(got) - rein_series(x, y, l)).abs() * 1000.0 / f64::from(chord);
                    let bin = usize::from(degree.abs() > 60);
                    worst[bin] = worst[bin].max(mm);
                    assert!(mm < [0.021, 0.001][bin], "{degree} deg {chord}m scale {scale}, {mm} mm/m");
                }
            }
        }
        for y in [1.0, -1.0] {
            assert!(eval_catenary_pade_mid(0.0, y, 1.2).is_finite());
            assert_eq!(eval_catenary_pade_mid(0.0, y, 0.2), -0.5 * y);
        }
        assert_eq!(eval_catenary_pade_mid(0.0, 0.0, 0.0), 0.0);
        assert_eq!(eval_catenary_pade_mid(1.0, f32::NAN, 0.5), 0.0);
        assert!(eval_catenary_pade_mid(1e-3, 1e20, 1.4e20).is_finite());
        eprintln!("G15 worst mm/m {worst:?}");
    }

    /// Fly for `seconds` and return the last state, with `check` called after every tick.
    fn fly(
        att: FlightAttitudeState24,
        vel: [f32; 3],
        input: FlightInput,
        seconds: f32,
        mut check: impl FnMut(&FlightAttitudeState24, [f32; 3]),
    ) -> (FlightAttitudeState24, f32, [f32; 3]) {
        let lut = build_exp_alt_lut();
        let (mut att, mut y, mut v) = (att, 1_000.0, vel);
        for _ in 0..det_round_rne_i32(seconds * 60.0) {
            assert!(aero_flight_step_v2(&mut att, &mut y, &mut v, &input, &lut, [0; 3], 0, false, false, 1.0 / 60.0));
            let norm = att.quat.iter().map(|q| q * q).sum::<f32>();
            assert!((norm - 1.0).abs() < 1e-5, "attitude is no rotation: {:?}", att.quat);
            check(&att, v);
        }
        (att, y, v)
    }

    #[test]
    fn g15_a_flyer_at_rest_falls() {
        let lut = build_exp_alt_lut();
        // At rest in vacuum, and drifting exactly with the wind, a second of falling is 4.91 m.
        for (vacuum, wind_q8) in [(true, [0i16; 3]), (false, [2_560, 0, 0])] {
            let (mut att, mut y) = (FlightAttitudeState24::default(), 100.0f32);
            let mut v = if vacuum { [0.0f32; 3] } else { [10.0, 0.0, 0.0] };
            for _ in 0..60 {
                assert!(aero_flight_step_v2(&mut att, &mut y, &mut v, &GLIDE, &lut, wind_q8, 256, false, vacuum, 1.0 / 60.0));
            }
            if vacuum {
                assert!((y - 95.01).abs() < 0.01 && (v[1] + 9.81).abs() < 1e-3, "{y} {v:?}");
            } else {
                assert!(y < 95.6 && v[1] < -7.0, "{y} {v:?}");
            }
        }
    }

    #[test]
    fn g15_lift_and_drag_curves_are_smooth_and_peak_at_the_stall() {
        let mut last = lift_drag_coefficients(0.0);
        assert_eq!(last, (0.0, 0.02));
        for i in 1..=3_200 {
            let alpha = i as f32 * 0.001;
            let (lift, drag) = lift_drag_coefficients(alpha);
            assert!((lift - last.0).abs() < 0.0045 && (drag - last.1).abs() < 0.0045, "jump at {alpha}");
            if alpha < STALL_ALPHA {
                assert!(lift > last.0, "lift falls before the stall, at {alpha}");
            } else if (STALL_ALPHA + 0.002..HALF_PI).contains(&alpha) {
                assert!(lift < last.0, "lift grows after the stall, at {alpha}");
            }
            assert!(drag >= last.1 && (0.0..=1.2).contains(&lift));
            assert_eq!(lift_drag_coefficients(-alpha), (-lift, drag));
            last = (lift, drag);
        }
        assert!((lift_drag_coefficients(STALL_ALPHA).0 - 1.2).abs() < 1e-6);
        assert_eq!(last, (0.0, 1.2));
    }

    #[test]
    fn g15_open_wings_glide_and_tucked_wings_dive() {
        let level = FlightAttitudeState24::default();
        let (_, y, v) = fly(level, [43.0, 0.0, 0.0], GLIDE, 20.0, |a, _| assert_eq!(a.stall_flags, 0));
        // Without lift it would be 1,962 m lower.
        assert!(y > 880.0 && (30.0..60.0).contains(&v3_len(v)), "{y} {v:?}");
        let (_, low, v) = fly(level, [43.0, 0.0, 0.0], FlightInput { wing_open: 0.0, ..GLIDE }, 10.0, |_, _| ());
        assert!(low < 600.0 && v3_len(v) > 85.0, "{low} {v:?}");
        // One tick of lift is across the relative wind and leaves the speed to drag and gravity.
        let lut = build_exp_alt_lut();
        let (mut att, mut y, mut v) = (level, 0.0, [40.0f32, -4.0, 3.0]);
        let before = v;
        assert!(aero_flight_step_v2(&mut att, &mut y, &mut v, &GLIDE, &lut, [0; 3], 0, false, false, 1.0 / 60.0));
        v[1] += 9.81 / 60.0;
        assert!(v[1] > before[1] && v3_len(v) < v3_len(before) && v3_len(v) > v3_len(before) - 0.05);
    }

    #[test]
    fn g15_a_banked_flyer_turns_and_its_nose_follows() {
        for side in [1.0f32, -1.0] {
            let (s, c) = det_sin_cos_f32(0.25 * side);
            let banked = FlightAttitudeState24 { quat: [s, 0.0, 0.0, c], ..Default::default() };
            let (att, _, v) = fly(banked, [43.0, 0.0, 0.0], GLIDE, 4.0, |_, _| ());
            assert!(v[2] * side > 8.0, "bank {side}: {v:?}");
            let nose = Quat { x: att.quat[0], y: att.quat[1], z: att.quat[2], w: att.quat[3] }.rotate([1.0, 0.0, 0.0]);
            assert!(v3_dot(nose, v3_norm(v)) > 0.97, "nose {nose:?} against {v:?}");
        }
        let (att, _, _) = fly(FlightAttitudeState24::default(), [43.0, 0.0, 0.0], FlightInput { stick: [1.0, 0.0, 0.0], ..GLIDE }, 0.5, |_, _| ());
        assert!(att.quat[0] > 0.1, "the stick rolls right: {:?}", att.quat);
    }

    #[test]
    fn g15_a_stalled_flyer_drops_its_nose_and_recovers() {
        // Nose up 45 degrees in level flight, with the stick held back.
        let (s, c) = det_sin_cos_f32(0.392_699_1);
        let up = FlightAttitudeState24 { quat: [0.0, 0.0, s, c], ..Default::default() };
        let mut stalled = 0;
        let mut first = None;
        let (att, _, v) = fly(up, [35.0, 0.0, 0.0], FlightInput { stick: [0.0, 0.0, 1.0], ..GLIDE }, 5.0, |a, _| {
            first.get_or_insert(*a);
            stalled += usize::from(a.stall_flags & FLIGHT_STALLED != 0);
        });
        let first = first.unwrap();
        assert!(first.stall_flags == FLIGHT_STALLED && first.omega_q8[2] < 0, "the nose must drop: {first:?}");
        assert!((1..150).contains(&stalled), "stalled for {stalled} ticks");
        assert_eq!(att.stall_flags, 0);
        assert!(v3_len(v) > 15.0);
    }

    #[test]
    fn g15_flight_never_gains_relative_speed_from_the_air() {
        let mut rng = SplitMix64::new(0x15_0022);
        for _ in 0..20_000 {
            let mut q = [0; 4].map(|_| rng.f32_range(-1.0, 1.0));
            let norm = det_sqrt_f32(q.iter().map(|x| x * x).sum::<f32>()).max(1e-3);
            q = q.map(|x| x / norm);
            let mut att = FlightAttitudeState24 { quat: q, omega_q8: [0; 3].map(|_| rng.f32_range(-3_000.0, 3_000.0) as i16), stall_flags: 0 };
            let mut v = [0; 3].map(|_| rng.f32_range(-90.0, 90.0));
            let wind = [0; 3].map(|_| rng.f32_range(-30.0, 30.0));
            let water = rng.f32_range(0.0, 1.0) < 0.3;
            let input = FlightInput { stick: [0; 3].map(|_| rng.f32_range(-1.0, 1.0)), wing_open: rng.f32_range(0.0, 1.0) };
            let before = v3_len(v3_sub(v, wind));
            let mut y = 0.0;
            aero_flight_step(&mut att, &mut y, &mut v, &input, if water { 1_000.0 } else { 1.225 }, wind, water, 1.0 / 60.0);
            v[1] += 9.81 / 60.0 * if water { 0.1 } else { 1.0 };
            let after = v3_len(v3_sub(v, wind));
            assert!(after <= before * 1.000_01 + 1e-4 && after >= 0.149 * before, "{before} -> {after}");
        }
    }

    #[test]
    fn g15_aero_flight_150mps_and_816x_water_entry_stability() {
        let lut = build_exp_alt_lut();
        let mut att = FlightAttitudeState24::default();
        let mut y = 2500.0f32;
        let mut v = [30.0f32, -150.0, 10.0];
        for tick in 0..80 {
            let in_water = tick >= 40;
            assert!(aero_flight_step_v2(&mut att, &mut y, &mut v, &GLIDE, &lut, [2048, 0, -1024], 320, in_water, false, 1.0 / 60.0));
        }
        // VacuumSpace cleanly sets rho = 0 with zero divide-by-zero
        assert_eq!(sample_alt_rho(&lut, 4500.0, true), 0.0);
        assert!(aero_flight_step_v2(&mut att, &mut y, &mut v, &GLIDE, &lut, [0; 3], 0, false, true, 1.0 / 60.0));

        // Negative control: explicit Euler torque at 150 m/s (q=13,781 Pa) explodes!
        let q = 0.5 * 1.225 * 150.0 * 150.0;
        let explicit_factor = (1.0 / 60.0) * 0.45 * q * 0.025;
        assert!(explicit_factor > 2.0, "expected explicit Euler instability factor > 2, got {explicit_factor}");
    }

    #[test]
    fn g15_holden_affine_pade_catenary_and_so3_portal_24_vs_24() {
        let tbl = HoldenAffineTable4::build(18.0, 1.0 / 240.0);
        let dt = 1.0f32 / 240.0;
        let mut s_single = [0.1f32, 0.3];
        for _ in 0..4 {
            s_single = tbl.step_k(1, s_single, 0.0, 0.0);
        }
        let s_batch = tbl.step_k(4, [0.1f32, 0.3], 0.0, 0.0);
        assert!((s_single[0] - s_batch[0]).abs() < 1e-5); // < 0.01 mm

        // Steady-state moving-target ramp tracking: [0, 1] following tgt_x=0, tgt_v=1 -> [dt, 1]
        let s_ramp1 = tbl.step_k(1, [0.0, 1.0], 0.0, 1.0);
        assert!((s_ramp1[0] - dt).abs() < 1e-6 && (s_ramp1[1] - 1.0).abs() < 1e-6);
        let mut s_ramp4_seq = [0.1f32, 0.3];
        for step in 0..4 {
            s_ramp4_seq = tbl.step_k(1, s_ramp4_seq, 0.2 + (step as f32) * dt * 1.5, 1.5);
        }
        let s_ramp4_batch = tbl.step_k(4, [0.1f32, 0.3], 0.2, 1.5);
        assert!((s_ramp4_seq[0] - s_ramp4_batch[0]).abs() < 1e-5);
        assert!((s_ramp4_seq[1] - s_ramp4_batch[1]).abs() < 1e-5);

        for &(dx, dy, len) in &[(1.0f32, 0.35, 1.18), (0.8, -0.2, 0.85), (1.2, 0.0, 1.45)] {
            let p_mid = eval_catenary_pade_mid(dx, dy, len) as f64;
            let (o_mid, _) = eval_catenary_oracle_f64(dx as f64, dy as f64, len as f64);
            assert!(det_abs_f64(p_mid - o_mid) * 1000.0 < 0.505);
        }
        // No step, more steps than the table holds, and the closed form.
        assert_eq!(tbl.step_k(0, [0.1, 0.3], 0.2, 1.5), [0.1, 0.3]);
        for k in 1..=13usize {
            let mut one_by_one = [0.1f32, 0.3];
            for step in 0..k {
                one_by_one = tbl.step_k(1, one_by_one, 0.2 + step as f32 * dt * 1.5, 1.5);
            }
            let exact = holden_exact(18.0, k as f32 * dt, [0.1, 0.3], 0.2, 1.5);
            for got in [tbl.step_k(k, [0.1, 0.3], 0.2, 1.5), exact] {
                assert!((got[0] - one_by_one[0]).abs() < 1e-5 && (got[1] - one_by_one[1]).abs() < 1e-4, "{k} steps");
            }
        }
        // Over the stated range of the rein, slack or nearly taut, the error is below 0.505 mm a metre.
        for degrees in (-60..=60).step_by(5) {
            let (sin, cos) = det_sin_cos_f32(degrees as f32 * 0.017_453_292);
            for chord in [0.5f32, 1.0, 2.0] {
                for slack in [1.000_01f32, 1.000_05, 1.000_15, 1.000_25, 1.001, 1.01, 1.05, 1.1, 1.2, 1.3, 1.4, 1.45] {
                    let (dx, dy, rope) = (chord * cos, chord * sin, chord * slack);
                    let pade = f64::from(eval_catenary_pade_mid(dx, dy, rope));
                    let oracle = eval_catenary_oracle_f64(f64::from(dx), f64::from(dy), f64::from(rope)).0;
                    let mm = det_abs_f64(pade - oracle) * 1000.0;
                    assert!(mm < 0.505 * f64::from(chord.max(1.0)), "{degrees} degrees, chord {chord}, slack {slack}: {mm} mm");
                }
            }
        }
        assert_eq!(eval_catenary_pade_mid(1.0, 0.0, 3.0), eval_catenary_pade_mid(1.0, 0.0, 1.45));
        // Taut and vertical chord degenerate guards
        assert!(eval_catenary_pade_mid(0.0, 1.0, 1.2).is_finite());
        assert!(eval_catenary_pade_mid(1.0, 0.0, 1.0).is_finite());

        // SO(3) 24 proper accept & 24 improper reject + test_m7_mounted_portal.py witness
        let perms = enumerate_48_signed_perms();
        let mut prop = 0;
        let mut impr = 0;
        let r_arm = [2i32, 0, 0];
        let omega = [0i32, 0, 3];
        let v_lin = [12i32, 0, 0];
        for p in perms {
            if p.is_proper_so3() {
                prop += 1;
                let rp = p.apply_vec(r_arm);
                let wp = p.apply_vec(omega);
                let lhs = [
                    wp[1] * rp[2] - wp[2] * rp[1],
                    wp[2] * rp[0] - wp[0] * rp[2],
                    wp[0] * rp[1] - wp[1] * rp[0],
                ];
                let rhs = p.apply_vec([
                    omega[1] * r_arm[2] - omega[2] * r_arm[1],
                    omega[2] * r_arm[0] - omega[0] * r_arm[2],
                    omega[0] * r_arm[1] - omega[1] * r_arm[0],
                ]);
                assert_eq!(lhs, rhs);
            } else {
                impr += 1;
            }
        }
        assert_eq!((prop, impr), (24, 24));
        let quarter_z = SignedAxisPerm {
            axes: [1, 0, 2],
            signs: [-1, 1, 1],
        };
        assert!(quarter_z.is_proper_so3());
        let vp = quarter_z.apply_vec(v_lin);
        let wp = quarter_z.apply_vec(omega);
        let rp = quarter_z.apply_vec(r_arm);
        let launch = [
            vp[0] + wp[1] * rp[2] - wp[2] * rp[1],
            vp[1] + wp[2] * rp[0] - wp[0] * rp[2],
            vp[2] + wp[0] * rp[1] - wp[1] * rp[0],
        ];
        assert_eq!(launch, [-6, 12, 0]);
    }

    #[test]
    fn g15_deltavat16_clip_wrap_3range_partition_and_wing_settle() {
        let mut bank = vec![0u32; CR3_BANK_WORDS];
        // Anchor col 0: distinct vertices 72 vs 200 (never aliased via vert_idx & 127!)
        bank[deltavat16_anchor_offset(0, 72)] = 100 | (200 << 10) | (300 << 20);
        bank[deltavat16_anchor_offset(0, 200)] = 900 | (800 << 10) | (700 << 20);
        // Anchor col 8: distinct vertices 72 vs 200
        bank[deltavat16_anchor_offset(8, 72)] = 150 | (250 << 10) | (350 << 20);
        bank[deltavat16_anchor_offset(8, 200)] = 850 | (750 << 10) | (650 << 20);
        // Delta col 15 (end of clip A) and col 16 (next clip anchor)
        bank[deltavat16_delta_offset(15, 1)] = 0x1111_2222;
        bank[deltavat16_anchor_offset(16, 1)] = 0xFFFF_FFFF; // Next clip starts at col 16!
        let clip_a = SwarmClipDesc8 {
            start_col: 0,
            frame_count: 16,
            flags: 0,
            vert_mode: 1,
            aabb_scale_pad: 0,
        };
        // At phase = 65535 (end of clip A), lf0 = 15, wrapping lf1 = 0 -> never touches col 16!
        let p = decode_deltavat16_vertex(&bank, clip_a, 65_535, 1);
        assert!(p[0] < 0.5 && p[1] < 0.5);

        // Verify distinct decoding of vertices 72 and 200 on BOTH anchor (phase=0) and delta frames!
        for &phase in &[0u16, 4096u16, 32768u16, 36864u16] {
            let p72 = decode_deltavat16_vertex(&bank, clip_a, phase, 72);
            let p200 = decode_deltavat16_vertex(&bank, clip_a, phase, 200);
            assert!(p72[0] < 0.25 && p200[0] > 0.70, "256-vert aliasing at phase={phase}: {p72:?} vs {p200:?}");
        }

        let src = vec![
            SwarmInstancePrefix24 { flags: 0, ..Default::default() },
            SwarmInstancePrefix24 { flags: 8, ..Default::default() },
            SwarmInstancePrefix24 { flags: 16, ..Default::default() },
        ];
        let mut dst = vec![SwarmInstancePrefix24::default(); 3];
        let (na, nf, nb) = partition_swarm_3range(&src, &mut dst);
        assert_eq!((na, nf, nb), (1, 1, 1));
        assert_eq!((dst[0].flags, dst[1].flags, dst[2].flags), (16, 8, 0));

        let mut wr = WingSettleRing::new();
        wr.update_frame(0, 0.4, 1.0, true);
        assert_eq!(wr.countdown, 4);
        let flapping = WingSettleRing::pack_u10_u6(0.4, 1.0);
        let still = WingSettleRing::pack_u10_u6(0.4, 0.0);
        // The first still frame moves from the last flapping pose.
        assert_eq!(wr.update_frame(1, 0.4, 0.0, false), 4);
        assert_eq!(wr.slices[1].0, u32::from(still) | u32::from(flapping) << 16);
        for frame in 2..5 {
            assert_eq!(wr.update_frame(frame, 0.4, 0.0, false), 4);
        }
        assert_eq!(wr.countdown, 0);
        assert_eq!(wr.update_frame(5, 0.4, 0.0, false), 0);
        assert!(wr.slices.iter().all(|w| (w.0 & 0xFFFF) == (w.0 >> 16)));
    }

    #[test]
    fn g15_wing_word_holds_ten_bits_of_phase_and_six_of_amplitude() {
        let pack = |phase: u16, amp: u16| WingSettleRing::pack_u10_u6(f32::from(phase) / 1024.0, f32::from(amp) / 63.0);
        for phase in 0..1024u16 {
            let amp = 63 - phase % 64;
            assert_eq!(pack(phase, amp), phase | amp << 10);
        }
        // The vector of `test_m7_cook_compat.py`.
        let mut ring = WingSettleRing::new();
        ring.update_frame(0, 0x156 as f32 / 1024.0, 8.0 / 63.0, true);
        ring.update_frame(1, 0x312 as f32 / 1024.0, 52.0 / 63.0, true);
        assert_eq!(ring.slices[1].0, 0x2156_d312);
    }

    #[test]
    fn g15_deltavat16_words_are_distinct_and_the_cook_refuses_225_vertices() {
        let mut seen = vec![0u8; CR3_BANK_WORDS];
        for col in 0..VAT_COLUMNS {
            for v in 0..VAT_VERTS {
                if col % 8 == 0 {
                    seen[deltavat16_anchor_offset(col, v)] += 2;
                } else {
                    seen[deltavat16_delta_offset(col, v)] += 1;
                }
            }
        }
        // 6,048 words in one run, each an anchor or two deltas, and none of the bone rows.
        assert!(seen[..6_048].iter().all(|n| *n == 2) && seen[6_048..].iter().all(|n| *n == 0));
        // The vertices past the last one repeat it.
        assert_eq!(deltavat16_anchor_offset(40, 255), deltavat16_anchor_offset(40, 223));
        assert_eq!(deltavat16_delta_offset(47, 255), 6_047);

        assert!(cook_deltavat16(224, |_, _| [0.5; 3]).is_ok());
        assert_eq!(cook_deltavat16(225, |_, _| [0.5; 3]).unwrap_err(), "more than 224 vertices");
        assert!(cook_deltavat16(1, |col, _| [0.1 * col as f32, 0.0, 0.0]).is_err());
    }

    #[test]
    fn g15_hold_all_phases_are_exact_and_moving_neighbours_keep_their_bits() {
        let mut samples = vat_samples("mixed", 4);
        for frame in samples.chunks_mut(4) { frame[2] = [1.0, 0.37, -0.0]; }
        let (mode, held) = cook_vat_hold(4, &samples, true).unwrap();
        assert_eq!(mode, VAT_HOLD);
        let old = cook_deltavat16(4, |c, v| samples[c * 4 + v]).unwrap();
        let clips = [
            HOLD_CLIP,
            SwarmClipDesc8 { start_col: 7, frame_count: 19, ..HOLD_CLIP },
            SwarmClipDesc8 { start_col: 39, frame_count: 9, flags: 1, ..HOLD_CLIP },
            SwarmClipDesc8 { start_col: 47, frame_count: 1, ..HOLD_CLIP },
        ];
        admit_vat_hold(&held, 4, &clips, true).unwrap();
        assert_eq!(held[0] >> 30, HOLD_GRID);
        assert_eq!(held[2] >> 30, HOLD_FLOAT);
        for clip in clips {
            let legacy = SwarmClipDesc8 { vert_mode: 1, ..clip };
            for phase in 0..=u16::MAX {
                for v in 0..4 {
                    let actual = decode_deltavat16_vertex(&held, clip, phase, v);
                    let want = match v {
                        0 => [0.5; 3],
                        2 => [1.0, 0.37, 0.0],
                        _ => decode_deltavat16_vertex(&old, legacy, phase, v),
                    };
                    assert_eq!(actual.map(f32::to_bits), want.map(f32::to_bits), "v={v} phase={phase}");
                }
            }
        }
        // One metre half-extent. Independent control: the legacy 5/6/5 steps cannot encode zero.
        let at = |col| decode_deltavat16_vertex(&old, SwarmClipDesc8 {
            vert_mode: 1, start_col: col, frame_count: 1, ..HOLD_CLIP
        }, 0, 0);
        let before = at(7);
        let after = at(8);
        for k in 0..3 {
            let jump_mm = det_abs_f32(after[k] - before[k]) * 2000.0;
            assert!(det_abs_f32(jump_mm - 250.0 / [31.0, 63.0, 31.0][k]) < 0.0001);
        }
    }

    #[test]
    fn g15_hold_keeps_shared_delta_halves_and_bmt_addresses_disjoint() {
        let mut samples = vat_samples("moving", VAT_VERTS);
        for frame in samples.chunks_mut(VAT_VERTS) {
            for v in [0, 3, 72, 200, 223] { frame[v] = [0.37, v as f32 / 224.0, 0.75]; }
        }
        let (_, mut bank) = cook_vat_candidate(VAT_VERTS, &samples, true, 0).unwrap();
        let old = cook_deltavat16(VAT_VERTS, |c, v| samples[c * VAT_VERTS + v]).unwrap();
        for col in 0..VAT_COLUMNS {
            for v in 0..VAT_VERTS {
                let is_static = [0, 3, 72, 200, 223].contains(&v);
                if col % 8 == 0 {
                    let i = col / 8 * 1008 + v;
                    if is_static { assert_eq!(bank[i] >> 30, HOLD_FLOAT); }
                    else { assert_eq!(bank[i], old[i]); }
                } else {
                    let i = col / 8 * 1008 + 224 + (col % 8 - 1) * 112 + v / 2;
                    let half = |x: u32| (x >> (v % 2 * 16)) & 65535;
                    assert_eq!(half(bank[i]), if is_static { 0 } else { half(old[i]) });
                }
            }
        }
        assert_eq!(bank.len() * 4, 49_152);
        assert!(bank[6048..].iter().all(|&x| x == 0));
        bank[6144..].fill(0xdead_beef);
        admit_vat_hold(&bank, VAT_VERTS, &[HOLD_CLIP], true).unwrap();
        let p = decode_deltavat16_vertex(&bank, HOLD_CLIP, 65535, 223);
        assert_eq!(p, samples[223]);
    }

    #[test]
    fn g15_hold_rejects_bad_sources_descriptors_and_payloads_before_install() {
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.001, 1.01, f32::from_bits(1)] {
            let mut samples = vat_samples("grid", 1);
            samples[19][0] = invalid;
            assert!(cook_vat_hold(1, &samples, true).is_err());
        }
        let mut samples = vat_samples("grid", 1);
        samples[3][1] = 1.0;
        assert!(cook_vat_hold(1, &samples, true).is_err(), "old delta admission remains active");
        assert!(cook_vat_hold(0, &[], true).is_err());
        assert!(cook_vat_hold(225, &[], true).is_err());
        let (_, bank) = cook_vat_hold(1, &vat_samples("float", 1), true).unwrap();
        assert!(admit_vat_hold(&bank, 1, &[HOLD_CLIP], false).is_err());
        assert!(admit_vat_hold(&bank[1..], 1, &[HOLD_CLIP], true).is_err());
        assert!(admit_vat_hold(&bank, 1, &[], true).is_err());
        assert!(admit_vat_hold(&bank, 1, &[HOLD_CLIP; 17], true).is_err());
        for bad in [
            SwarmClipDesc8 { vert_mode: 1, ..HOLD_CLIP },
            SwarmClipDesc8 { vert_mode: 2, ..HOLD_CLIP },
            SwarmClipDesc8 { flags: 2, ..HOLD_CLIP },
            SwarmClipDesc8 { start_col: 1, ..HOLD_CLIP },
            SwarmClipDesc8 { frame_count: 0, ..HOLD_CLIP },
            SwarmClipDesc8 { aabb_scale_pad: 0, ..HOLD_CLIP },
            SwarmClipDesc8 { aabb_scale_pad: u32::MAX, ..HOLD_CLIP },
        ] {
            assert!(admit_vat_hold(&bank, 1, &[HOLD_CLIP, bad], true).is_err());
        }
        for (idx, bits) in [(0, 1 << 30), (1008, 1), (224, 1)] {
            let mut damaged = bank.clone();
            damaged[idx] ^= bits;
            assert!(admit_vat_hold(&damaged, 1, &[HOLD_CLIP], true).is_err());
        }
        for bits in [1, 1.25f32.to_bits()] {
            let mut damaged = bank.clone();
            for i in [0, 3024] { damaged[i] = HOLD_FLOAT << 30 | bits; }
            assert!(admit_vat_hold(&damaged, 1, &[HOLD_CLIP], true).is_err());
        }
    }

    #[test]
    fn g15_hold_preserves_legacy_modes_and_falls_back_on_motion() {
        for mode in 0..=255u8 {
            assert_eq!(supports_vat_mode(mode, false), matches!(mode, 1 | 2));
            assert_eq!(supports_vat_mode(mode, true), matches!(mode, 1 | 2 | 3));
        }
        for name in ["moving", "sparse", "mixed", "float"] {
            let samples = vat_samples(name, VAT_VERTS);
            let old = cook_deltavat16(VAT_VERTS, |c, v| samples[c * VAT_VERTS + v]).unwrap();
            assert_eq!(cook_vat_hold(VAT_VERTS, &samples, false).unwrap(), (1, old.clone()));
            if matches!(name, "moving" | "sparse") {
                assert_eq!(cook_vat_hold(VAT_VERTS, &samples, true).unwrap(), (1, old));
            }
        }
        let mut samples = vat_samples("grid", 1);
        samples[47][0] += 1.0 / 4096.0;
        assert_eq!(cook_vat_hold(1, &samples, true).unwrap().0, 1, "a single changed sample disables the hold");
    }

    #[test]
    fn g15_kernel_gates_and_determinism() {
        let a = run_g15();
        let b = run_g15();
        assert_eq!(a.digest, b.digest);
        assert_kernel_passes(&a);
    }

    // ---- G16 Tests ----

    #[test]
    fn g16_gi1_v4_dual_axis_adaptive_no_starvation_and_no_inf() {
        let mut gi = Gi1V4State::new();
        for fr in 0..23 {
            gi.step_flight([0.0; 3], [150.0, 0.0, 0.0], fr);
        }
        let mut cam = [0.0f32; 3];
        let mut max_pending = 0usize;
        for fr in 0..288u32 {
            let vel = match fr / 48 {
                0 => [150.0, 0.0, 0.0],
                1 => [0.0, 0.0, 150.0],
                2 => [0.0, 150.0, 0.0],
                3 => [106.07, 0.0, 106.07],
                4 => [86.6, 86.6, 86.6],
                _ => [77.24, 102.73, 77.24],
            };
            cam[0] += vel[0] / 30.0;
            cam[1] += vel[1] / 30.0;
            cam[2] += vel[2] / 30.0;
            let (upd, copies, pending, _) = gi.step_flight(cam, vel, fr + 22);
            max_pending = max_pending.max(pending);
            assert!((1..=192).contains(&upd) && copies <= 32 && gi.last_rows <= 24);
        }
        assert!(max_pending <= 256, "adaptive dual-axis pending starved: {max_pending}");
        // Negative control: fixed 4 m spacing on 16×8×16 at 150 m/s XZ exposes 276 > 192 probes/fr!
        let fixed_xz_flux = 8.0 * (256.0 - (16.0 - 3.536 / 4.0) * (16.0 - 3.536 / 4.0))
            + 8.0 * (256.0 - (16.0 - 3.536 / 16.0) * (16.0 - 3.536 / 16.0));
        assert!(fixed_xz_flux > 192.0);
        // Verify inward Snorm8 trunc guarantees |d| <= 1.0000 and 0 +Inf
        let (_l0, l1) = Gi1V4State::pack_probe_pair::<false>(9000.0, 9000.0, 9000.0, [-0.577, 0.577, 0.577], 1.0);
        let qx = ((l1 & 0xFF) as u8 as i8) as f32 / 127.0;
        let qy = (((l1 >> 8) & 0xFF) as u8 as i8) as f32 / 127.0;
        let qz = (((l1 >> 16) & 0xFF) as u8 as i8) as f32 / 127.0;
        assert!(qx * qx + qy * qy + qz * qz <= 1.0001);
    }

    /// 81 headings on a grid of two angles, then `extra` random ones, each with a start position.
    fn gi_flights(extra: usize, seed: u64) -> Vec<([f32; 3], [f32; 3])> {
        let turn = 1.570_796_4 / 8.0;
        let mut out = Vec::new();
        for i in 0..9 {
            for j in 0..9 {
                let ((up, flat), (side, ahead)) = (det_sin_cos_f32(i as f32 * turn), det_sin_cos_f32(j as f32 * turn));
                out.push(([flat * ahead, up, flat * side], [i as f32 * 1.7, j as f32 * 2.3, 0.9]));
            }
        }
        let mut rng = SplitMix64::new(seed);
        while out.len() < 81 + extra {
            let h = [0; 3].map(|_| rng.f32_range(-1.0, 1.0));
            if (0.01..=1.0).contains(&v3_len(h)) {
                out.push((v3_norm(h), [0; 3].map(|_| rng.f32_range(-50.0, 50.0))));
            }
        }
        out
    }

    /// Pending probes after a step, the updates, the copies and the staging rows stay in their limits at
    /// every speed. With 4 m spacing near the latch, two frames of updates may wait. The headings here are a sample:
    /// among 8,000 random others the worst was 249 at 50 m/s and 312 at 54 m/s.
    #[test]
    fn g16_gi1_v4_latch_keeps_the_backlog_bounded_at_every_speed() {
        for speed in [20.0f32, 30.0, 40.0, 45.0, 50.0, 54.0, 54.9, 55.0, 55.1, 60.0, 75.0, 89.9, 90.1, 150.0] {
            let near_latch = (54.0..=55.1).contains(&speed);
            let limit = if near_latch && speed <= 55.0 { 384 } else { 256 };
            for (heading, start) in gi_flights(if near_latch || speed == 150.0 { 120 } else { 0 }, 0x16_0312) {
                let (vel, mut cam) = (v3_scale(heading, speed), start);
                let mut gi = Gi1V4State::new();
                for fr in 0..23 {
                    gi.step_flight(cam, vel, fr);
                }
                for fr in 0..600u32 {
                    cam = v3_add(cam, v3_scale(vel, 1.0 / 30.0));
                    let (upd, copies, pending, _) = gi.step_flight(cam, vel, fr + 23);
                    assert!(
                        upd <= 192 && copies <= 32 && pending <= limit && gi.last_rows <= 24,
                        "{vel:?}: {upd} {copies} {pending} {}",
                        gi.last_rows
                    );
                }
            }
        }
        // Vertical speed on both sides of 40 m/s, total speed below the latch: no spacing change.
        let mut gi = Gi1V4State::new();
        let mut cam = [0.0f32; 3];
        for fr in 0..23 {
            gi.step_flight(cam, [20.0, 38.0, 10.0], fr);
        }
        for fr in 0..600u32 {
            let vel = [20.0, if (fr / 30) % 2 == 0 { 38.0 } else { 42.0 }, 10.0];
            cam = v3_add(cam, v3_scale(vel, 1.0 / 30.0));
            assert!(gi.step_flight(cam, vel, fr + 23).2 <= 256);
        }
    }

    /// Frames until at most 256 probes are pending, from the frame that marks all 4,096 on.
    fn refill_frames(gi: &mut Gi1V4State, mut cam: [f32; 3], vel: [f32; 3]) -> u32 {
        for frame in 1..=600 {
            let pending = gi.step_flight(cam, vel, 1).2;
            if frame == 1 {
                assert!(pending >= 4096 - 192, "{vel:?}: only {pending} probes were marked");
            }
            if pending <= 256 {
                return frame;
            }
            cam = v3_add(cam, v3_scale(vel, 1.0 / 30.0));
        }
        panic!("{vel:?}: the refill does not end");
    }

    #[test]
    fn g16_gi1_v4_refills_after_a_teleport_or_a_new_spacing() {
        let still = [0.0f32; 3];
        let settled = |vel: [f32; 3], cam: &mut [f32; 3]| {
            let mut gi = Gi1V4State::new();
            for _ in 0..60 {
                gi.step_flight(*cam, vel, 1);
                *cam = v3_add(*cam, v3_scale(vel, 1.0 / 30.0));
            }
            gi
        };
        // Standing still: 20 frames of 192 leave 256, and 22 frames leave none.
        let mut cam = still;
        let mut gi = settled(still, &mut cam);
        cam = [2_000.0, 800.0, -1_500.0];
        assert_eq!(refill_frames(&mut gi, cam, still), 20);
        gi.step_flight(cam, still, 1);
        assert_eq!(gi.step_flight(cam, still, 1).2, 0);

        for speed in [54.9f32, 150.0] {
            for (heading, start) in gi_flights(120, 0x16_0096) {
                let vel = v3_scale(heading, speed);
                // A teleport in flight.
                let mut cam = start;
                let mut gi = settled(vel, &mut cam);
                cam = v3_add(cam, [2_000.0, 800.0, -1_500.0]);
                let frames = refill_frames(&mut gi, cam, vel);
                assert!(frames <= 96, "teleport at {vel:?}: {frames} frames");
                // From 4 m to 12 m spacing.
                if speed > 55.0 {
                    let mut cam = start;
                    let mut gi = settled(still, &mut cam);
                    let frames = refill_frames(&mut gi, cam, vel);
                    assert_eq!(gi.last_spacing, [[12; 3], [48; 3]]);
                    assert!(frames <= 96, "new spacing at {vel:?}: {frames} frames");
                }
            }
        }
        // Back from 12 m to 4 m spacing while slowing down through 45 m/s.
        for (heading, mut cam) in gi_flights(120, 0x16_0045) {
            let mut gi = settled(v3_scale(heading, 60.0), &mut cam);
            let frames = refill_frames(&mut gi, cam, v3_scale(heading, 44.9));
            assert_eq!(gi.last_spacing, [[4; 3], [16; 3]]);
            assert!(frames <= 96, "slowing down along {heading:?}: {frames} frames");
        }
    }

    #[test]
    fn g16_gi1_v4_keeps_its_limits_on_67_headings_at_150mps() {
        let mut rng = SplitMix64::new(3);
        let mut headings = vec![
            [1.0f32, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [100.0, 133.0, 100.0],
            [-1.0, -1.0, 1.0],
        ];
        headings.extend((0..60).map(|_| [0; 3].map(|_| rng.f32_range(-1.0, 1.0))));
        for heading in headings {
            let vel = v3_scale(v3_norm(heading), 150.0);
            let mut gi = Gi1V4State::new();
            let mut cam = [rng.f32_range(-50.0, 50.0), 2000.0, rng.f32_range(-50.0, 50.0)];
            for tick in 0..40 {
                gi.step_flight(cam, vel, tick);
            }
            let mut backlog = 0;
            for tick in 0..1_800 {
                cam = v3_add(cam, v3_scale(vel, 1.0 / 30.0));
                let (updated, copies, pending, _) = gi.step_flight(cam, vel, tick);
                backlog = if pending > 0 { backlog + 1 } else { 0 };
                assert!(updated <= 192 && pending <= 256 && copies <= 32 && gi.last_rows <= 24, "{heading:?}, frame {tick}");
                assert!(backlog <= 10, "{heading:?}: probes wait for more than 10 frames, at frame {tick}");
            }
        }
    }

    #[test]
    fn g16_gi1_v4_probes_hold_the_light_of_their_own_cell() {
        // In one light, every probe that is not pending is right after each frame.
        let still = [0.0f32; 3];
        let mut gi = Gi1V4State::new();
        let mut base = Gi1LinearState::new();
        let mut cam = still;
        let wrong_l0 = |gi: &Gi1V4State| {
            (0..4096)
                .filter(|&s| gi.dirty_l1[s >> 6] >> (s & 63) & 1 == 0)
                .filter(|&s| {
                    let (c, x, y, z) = Gi1V4State::slot_ring(s);
                    let w = gi.world_cell(s);
                    let rad = eval_gi_probe_rad(w[0], w[1], w[2], 7);
                    let want = Gi1V4State::pack_probe_pair::<false>(rad, rad * 0.9, rad * 0.8, still, 0.92).0;
                    gi.l0_mirror[s] != want || gi.native_tex[Gi1V4State::native_texel_idx(0, c, x, y, z)] != want
                })
                .count()
        };
        let settle = |gi: &mut Gi1V4State, base: &mut Gi1LinearState, cam: [f32; 3]| {
            for _ in 0..44 {
                gi.step_flight(cam, still, 7);
                base.step_flight(cam, still, 7);
                assert_eq!(wrong_l0(gi), 0);
            }
            assert_eq!((gi.pending_count, gi.wrong_probes(7), base.wrong_probes(7)), (0, 0, 0));
            assert_eq!(gi.l0_mirror, base.l0_mirror);
        };
        settle(&mut gi, &mut base, cam);
        // A 30 m walk along each axis, both ways.
        for dir in [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]] {
            for _ in 0..150 {
                cam = v3_add(cam, v3_scale(dir, 0.2));
                gi.step_flight(cam, v3_scale(dir, 6.0), 7);
                base.step_flight(cam, v3_scale(dir, 6.0), 7);
                assert_eq!(wrong_l0(&gi), 0, "walk along {dir:?}");
            }
            settle(&mut gi, &mut base, cam);
        }
        // A teleport.
        cam = [2_000.0, 800.0, -1_500.0];
        settle(&mut gi, &mut base, cam);
        // Into flight and back, where the spacing changes twice.
        gi.step_flight(cam, [150.0, 0.0, 0.0], 7);
        base.step_flight(cam, [150.0, 0.0, 0.0], 7);
        assert_eq!((gi.last_spacing, gi.pending_count), ([[12; 3], [48; 3]], 4096 - 192));
        for _ in 0..44 {
            gi.step_flight(cam, [150.0, 0.0, 0.0], 7);
            assert_eq!(wrong_l0(&gi), 0);
        }
        assert_eq!(gi.wrong_probes(7), 0);
        settle(&mut gi, &mut base, cam);
        // Nothing changes any more, so nothing is copied, although 192 probes a frame are looked at.
        let (updated, copies, _, _) = gi.step_flight(cam, still, 7);
        assert_eq!((updated, copies), (192, 0));
    }

    /// Frames until no probe holds the old light, when the light changes after `warm` frames at `vel`.
    fn relight_frames(vel: [f32; 3], mut cam: [f32; 3], warm: u32) -> u32 {
        let mut gi = Gi1V4State::new();
        for _ in 0..warm {
            cam = v3_add(cam, v3_scale(vel, 1.0 / 30.0));
            gi.step_flight(cam, vel, 1);
        }
        let mut done = 0;
        for frame in 1..=600 {
            cam = v3_add(cam, v3_scale(vel, 1.0 / 30.0));
            gi.step_flight(cam, vel, 2);
            let old = |s: usize| {
                let w = gi.world_cell(s);
                let light = |tick| {
                    let rad = eval_gi_probe_rad(w[0], w[1], w[2], tick);
                    Gi1V4State::pack_probe_pair::<false>(rad, rad * 0.9, rad * 0.8, [0.0; 3], 0.92).0
                };
                light(1) != light(2) && gi.l0_mirror[s] == light(1)
            };
            // A probe that is right stays right, so the scan goes on where it stopped.
            while done < 4096 && !old(done) {
                done += 1;
            }
            if done == 4096 {
                assert!(!(0..4096).any(old));
                return frame;
            }
        }
        panic!("{vel:?}: probe {done} keeps the old light");
    }

    #[test]
    fn g16_gi1_v4_a_change_of_light_reaches_every_probe() {
        // A still camera has the whole budget. New cells take most of it just below the latch and at 150 m/s.
        // A scan of 20 speeds with 1,499 headings each needed 131 frames at most.
        assert_eq!(relight_frames([0.0; 3], [0.0; 3], 60), 22);
        let mut rng = SplitMix64::new(0x16_0067);
        let mut headings: Vec<[f32; 3]> = (0..27).filter(|i| *i != 13).map(|i| [i / 9 - 1, i / 3 % 3 - 1, i % 3 - 1].map(|v| v as f32)).collect();
        headings.extend([[100.0, 133.0, 100.0], [0.555, -0.498, 0.666], [-0.655, 0.492, 0.573]]);
        headings.extend((0..60).map(|_| [0; 3].map(|_| rng.f32_range(-1.0, 1.0))));
        for (speed, limit) in [(20.0f32, 58), (54.9, 140), (55.1, 58), (100.0, 58), (150.0, 140)] {
            for heading in &headings {
                let cam = [0; 3].map(|_| rng.f32_range(-50.0, 50.0));
                let frames = relight_frames(v3_scale(v3_norm(*heading), speed), cam, 60 + rng.next_u32() % 64);
                assert!(frames <= limit, "{heading:?} at {speed} m/s: {frames} frames");
            }
        }
        // Straight up just above the latch, the slabs once came in step with the refresh: 207 frames.
        for warm in 60..124 {
            assert!(relight_frames([0.0, 55.1, 0.0], [0.0; 3], warm) <= 58);
        }
    }

    #[test]
    fn g16_gi1_v4_copy_boxes_cover_each_probe_once() {
        let mut rng = SplitMix64::new(0x16_0069);
        let mut planned = 0;
        for round in 0..400 {
            // Whole slabs, parts of slabs, and scattered probes.
            let mut slots: Vec<u16> = Vec::new();
            for _ in 0..1 + round % 3 {
                let (axis, at, c) = (rng.next_u64() % 3, rng.next_u64() as usize % 8, rng.next_u64() as usize % 2);
                let scatter = round % 4 == 3;
                slots.extend((0..2_048usize).map(|s| s + c * 2_048).filter(|&s| {
                    let (_, x, y, z) = Gi1V4State::slot_ring(s);
                    [x, y, z][axis as usize] == at && (!scatter || rng.next_u64() % 24 == 0)
                }).map(|s| s as u16));
            }
            slots.sort_unstable();
            slots.dedup();
            slots.truncate(192);
            let plan = plan_gi_copies(&slots);
            if !plan.fits() {
                continue;
            }
            planned += 1;
            let mut seen = [[0u8; 4096]; 2];
            let mut staged = [0u8; GI_STAGING_ROWS * GI_ROW_WORDS];
            for b in &plan.copies[..plan.len] {
                assert!(b.h == 1 || b.d == 1);
                assert!(b.x + b.w <= 16 && b.y + b.h <= 8 && b.z + b.d <= 32, "{b:?} leaves the texture");
                for (i, r) in (0..b.w).flat_map(|i| (0..b.h * b.d).map(move |r| (i, r))) {
                    let (y, z) = if b.d == 1 { (b.y + r, b.z) } else { (b.y, b.z + r) };
                    // The probe that the shader reads at texel (x, y, z).
                    let slot = (0..4096)
                        .step_by(8)
                        .map(|s| s + y)
                        .find(|&s| {
                            let (c, x, y, ring_z) = Gi1V4State::slot_ring(s);
                            Gi1V4State::native_texel_idx(0, c, x, y, ring_z) == (z * 8 + y) * 16 + b.x + i
                        })
                        .expect("a probe at every texel");
                    seen[b.plane][slot] += 1;
                    staged[(b.row + r) * GI_ROW_WORDS + b.word + i] += 1;
                }
            }
            assert!(staged.iter().all(|n| *n <= 1), "two copies share staging");
            for plane in seen {
                for (s, n) in plane.iter().enumerate() {
                    assert_eq!(*n, u8::from(slots.binary_search(&(s as u16)).is_ok()), "slot {s}");
                }
            }
        }
        assert!(planned > 200, "{planned}");
    }

    /// Trilinear filter of a 16 x 8 x 32 texture: X repeats, Z clamps, and Y repeats or clamps.
    fn trilinear(texel: &dyn Fn(usize, usize, usize) -> f32, at: [f32; 3], repeat_y: bool) -> f32 {
        let base = at.map(|v| det_floor_i32(v - 0.5));
        let part = [0, 1, 2].map(|k| at[k] - 0.5 - base[k] as f32);
        let mut sum = 0.0;
        for corner in 0..8 {
            let step = [corner & 1, corner >> 1 & 1, corner >> 2];
            let [x, y, z] = [0, 1, 2].map(|k| base[k] + step[k]);
            let weight: f32 = (0..3).map(|k| if step[k] == 1 { part[k] } else { 1.0 - part[k] }).product();
            let y = if repeat_y { y.rem_euclid(8) } else { y.clamp(0, 7) };
            sum += weight * texel(x.rem_euclid(16) as usize, y as usize, z.clamp(0, 31) as usize);
        }
        sum
    }

    #[test]
    fn g16_gi1_v4_hardware_reads_equal_eight_mapped_loads() {
        let mut gi = Gi1V4State::new();
        let cam = [37.0f32, -21.0, 90.0];
        for _ in 0..44 {
            gi.step_flight(cam, [0.0; 3], 7);
        }
        assert_eq!(gi.wrong_probes(7), 0);
        let texel = |x: usize, y: usize, z: usize| unpack_rgb9e5(gi.native_tex[(z * 8 + y) * 16 + x])[0];
        let mut rng = SplitMix64::new(0x16_0832);
        let (mut two_reads, mut worst, mut worst_clamped) = (0, 0.0f32, 0.0f32);
        for k in 0..20_000usize {
            let c = k & 1;
            let o = gi.origins[c];
            // A point between eight probes of the cascade, in cells.
            let p = [16, 8, 16].map(|dim| rng.f32_range(0.0, dim as f32 - 1.001));
            let cell = [0, 1, 2].map(|k| o[k] + det_floor_i32(p[k]));
            let part = [0, 1, 2].map(|k| p[k] - det_floor_i32(p[k]) as f32);
            let mut want = 0.0;
            for corner in 0..8 {
                let step = [corner & 1, corner >> 1 & 1, corner >> 2];
                let ring = [0, 1, 2].map(|k| (cell[k] + step[k]).rem_euclid([16, 8, 16][k]) as usize);
                let weight: f32 = (0..3).map(|k| if step[k] == 1 { part[k] } else { 1.0 - part[k] }).product();
                want += weight * unpack_rgb9e5(gi.l0_mirror[Gi1V4State::slot_idx(c, ring[0], ring[1], ring[2])])[0];
            }
            // The shader: one read, or two at texel centres where the cascade wraps in Z.
            let xy = [0, 1].map(|k| cell[k].rem_euclid([16, 8][k]) as f32 + part[k] + 0.5);
            let z = cell[2].rem_euclid(16) as usize;
            let read = |layer: f32, repeat_y: bool| trilinear(&texel, [xy[0], xy[1], layer], repeat_y);
            let value = |repeat_y: bool| {
                let low = (16 * c + z) as f32 + 0.5;
                if z == 15 {
                    let high = (16 * c) as f32 + 0.5;
                    read(low, repeat_y) * (1.0 - part[2]) + read(high, repeat_y) * part[2]
                } else {
                    read(low + part[2], repeat_y)
                }
            };
            two_reads += usize::from(z == 15);
            worst = worst.max((value(true) - want).abs());
            worst_clamped = worst_clamped.max((value(false) - want).abs());
        }
        assert!(two_reads > 500, "{two_reads}");
        assert!(worst < 1e-2, "{worst}");
        // Control: a sampler that clamps Y takes the wrong probe where the ring wraps at y = 7.
        assert!(worst_clamped > 10.0, "{worst_clamped}");
    }

    #[test]
    fn g16_gi1_v4_moments_use_all_six_neighbours() {
        let mut gi = Gi1V4State::new();
        let slot = Gi1V4State::slot_idx(0, 2, 2, 2);
        gi.origins[0] = [0, 0, 0];
        for (n, l) in gi.neighbours(slot).into_iter().zip([0.0f32, 4.0, 4.0, 0.0, 4.0, 0.0]) {
            gi.l0_mirror[n] = pack_rgb9e5(l, l, l);
        }
        let (_, l1, moments) = gi.relight(slot, 1);
        assert_eq!((moments >> 16, moments & 0xFFFF), (2, 32), "mean 2, deviation 2 in 1/16");
        let signs = [0, 8, 16].map(|shift| ((l1 >> shift) as u8 as i8).signum());
        assert_eq!(signs, [-1, 1, 1]);
    }

    #[test]
    fn g16_gi1_v4_2level_dirty_bitset_and_256b_pitch_coalescing() {
        let mut gi = Gi1V4State::new();
        gi.dirty_l0 = 0;
        gi.dirty_l1 = [0; 64];
        gi.pending_count = 0;
        for z in 0..4 {
            for x in 0..16 {
                gi.mark_dirty(Gi1V4State::slot_idx(0, x, 0, z));
            }
        }
        assert_eq!(gi.pending_count, 64);
        let (_upd, copies, rem, _) = gi.step_flight([0.0; 3], [0.0; 3], 1);
        assert_eq!(rem, 0);
        assert!(copies <= 32);
    }

    #[test]
    fn g16_rf1_atlas_has_a_layer_for_every_face() {
        let six = plan_rf1_atlas(6);
        assert_eq!(six, Rf1Atlas { layers: 36, copy_pairs: 36, bytes: 221_184, disjoint: true });
        let twelve = plan_rf1_atlas(12);
        assert_eq!((twelve.layers, twelve.copy_pairs, twelve.bytes, twelve.disjoint), (72, 72, 442_368, true));
        assert!(48 * 4 <= 256); // 192 B <= 256 B pitch
    }

    #[test]
    fn g16_rf1_oct_mips_match_the_light_and_the_cube() {
        let mut light = Vec::new();
        for m in 0..RF1_LODS {
            let size = 64usize >> m;
            light.extend((0..size * size).map(|t| rough_sky(oct_texel_dir(m, t % size, t / size), m)));
        }
        let mut oct = vec![0u32; RF1_OCT_ATLAS_MIPS[RF1_LODS]];
        assert_eq!(4 * oct.len(), 87_296);
        let (mut target, mut staging) = (vec![0; RF1_PACK_W * RF1_PACK_H], vec![0; RF1_STAGING_WORDS]);
        for probe in 0..4 {
            assert_eq!(pack_oct_probe(&light, &oct_pack_passes(), &mut target, &mut staging, &mut oct, probe), 16);
        }
        let mut cube = Vec::new();
        for face in 0..6 {
            for m in 0..6 {
                let size = 32usize >> m;
                cube.extend((0..size * size).map(|t| {
                    let rgb = rough_sky(cube_texel_dir(face, size, t % size, t / size), m.min(4));
                    pack_rgb9e5(rgb[0], rgb[1], rgb[2])
                }));
            }
        }
        let dirs: Vec<_> = (0..1024).map(|k| v3_norm([(k as f32) * 0.03 - 15.0, ((k * 7) % 19) as f32 - 9.0, ((k * 5) % 23) as f32 - 11.0])).collect();
        for (lod, most) in [(0.0f32, 0.002), (1.0, 0.003), (2.0, 0.007), (3.0, 0.02), (4.0, 0.075), (2.5, 0.014), (0.25, 0.002)] {
            let got: Vec<_> = dirs.iter().enumerate().map(|(k, d)| sample_oct_probe(&oct, k % 4, *d, lod)).collect();
            let light: Vec<_> = dirs.iter().map(|d| mix_lods(lod, |m| rough_sky(*d, m))).collect();
            let as_cube: Vec<_> = dirs.iter().map(|d| sample_cube_probe(&cube, *d, lod)).collect();
            assert!(rgb_rmse(&got, &light) < most, "lod {lod}: {}", rgb_rmse(&got, &light));
            assert!(rgb_rmse(&got, &as_cube) < 1.5 * most, "lod {lod}: {}", rgb_rmse(&got, &as_cube));
        }
        // Negative control: the texture coordinate of mip 0 used for mip 3.
        let wrong: Vec<_> = dirs
            .iter()
            .map(|d| {
                let uv = oct_encode(*d).map(|c| (1.0 + c * 62.0) / 64.0);
                sample_oct_quadrant(&oct, 0, 3, uv)
            })
            .collect();
        let light: Vec<_> = dirs.iter().map(|d| rough_sky(*d, 3)).collect();
        assert!(rgb_rmse(&wrong, &light) > 0.02, "{}", rgb_rmse(&wrong, &light));
    }

    #[test]
    fn g16_rf1_pack_strips_fit_the_target_and_the_staging() {
        let passes = oct_pack_passes();
        assert_eq!(passes.each_ref().map(|p| p.iter().map(|s| (s.w, s.h)).collect::<Vec<_>>()), [
            vec![(64, 8); 8],
            vec![(32, 8), (32, 8), (32, 8), (32, 8), (16, 8), (16, 8), (8, 8), (4, 4)],
        ]);
        let mut texels = vec![0u8; OCT_MIPS[RF1_LODS]];
        for pass in &passes {
            let mut end = 0;
            for s in pass {
                assert!(s.x == end && s.h <= RF1_PACK_H && s.w <= GI_ROW_WORDS && s.h * GI_ROW_WORDS <= RF1_STAGING_WORDS);
                end += s.w;
                texels[OCT_MIPS[s.mip] + s.y * s.w..][..s.w * s.h].iter_mut().for_each(|n| *n += 1);
            }
            assert!(end <= RF1_PACK_W, "{end}");
        }
        assert!(texels.iter().all(|n| *n == 1), "every texel of a probe is packed once");
        // Capture 49,152 B, target 16,384 B and staging 4,096 B.
        assert_eq!(RF1_CAPTURE_BYTES + 4 * RF1_PACK_W * RF1_PACK_H + 4 * RF1_STAGING_WORDS, 69_632);
    }

    #[test]
    fn g16_rf1_no_filter_leaves_the_quadrant_of_its_probe() {
        // Each probe holds one colour, so a tap in another quadrant shows.
        let mut atlas = vec![0u32; RF1_OCT_ATLAS_MIPS[RF1_LODS]];
        let (mut target, mut staging) = (vec![0; RF1_PACK_W * RF1_PACK_H], vec![0; RF1_STAGING_WORDS]);
        let colour = |probe: usize| [1.0f32, 2.0, 4.0].map(|v| v * [1.0, 4.0, 16.0, 64.0][probe]);
        for probe in 0..4 {
            let light = vec![colour(probe); OCT_MIPS[RF1_LODS]];
            pack_oct_probe(&light, &oct_pack_passes(), &mut target, &mut staging, &mut atlas, probe);
        }
        let mut leaks = 0;
        for probe in 0..4 {
            for k in 0..=64 * 64 {
                let oct = [(k % 65) as f32 / 64.0, (k / 65) as f32 / 64.0];
                for m in 0..RF1_LODS {
                    let size = 64usize >> m;
                    let inset = oct.map(|c| (1.0 + c * (size - 2) as f32) / size as f32);
                    assert_eq!(sample_oct_quadrant(&atlas, probe, m, inset), colour(probe), "probe {probe}, mip {m}, {oct:?}");
                    // Control: without the inset the filter mixes two probes at an inner edge.
                    leaks += usize::from(sample_oct_quadrant(&atlas, probe, m, oct) != colour(probe));
                }
            }
        }
        assert!(leaks > 1_000, "{leaks}");
    }

    #[test]
    fn g16_rf1_12obb_parallax_selection() {
        let mut ubo = ObbProbeUbo2048::default();
        ubo.header[0] = 2;
        ubo.records[0] = ObbProbeRecord96 {
            inv_row0: [1.0, 0.0, 0.0, 0.0],
            inv_row1: [0.0, 1.0, 0.0, 0.0],
            inv_row2: [0.0, 0.0, 1.0, 0.0],
            half_extents_fade: [10.0, 10.0, 10.0, 2.0],
            capture_origin_layer: [0.0; 4],
            center_and_flags: [0.0; 4],
        };
        ubo.records[1] = ubo.records[0];
        // Equal box weights -> lowest stable ID (0) wins tie! Also verify O(1..2) fast parity!
        let zones = build_obb_zone_masks(&ubo);
        let (idx, dir) = select_obb_probe_parallax(&ubo, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        let (f_idx, f_dir) = select_obb_probe_parallax_fast(&ubo, &zones, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert_eq!((idx, dir), (f_idx, f_dir));
        assert_eq!(idx, 0);
        assert!(dir[0].is_finite());
        // Outside all OBBs -> -1 (analytic sky)
        let (sky_idx, _) = select_obb_probe_parallax(&ubo, [500.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert_eq!(sky_idx, -1);
    }

    #[test]
    fn g16_rgb9e5_dipole_subtraction_and_gi_rf1_parity() {
        let w_bright = pack_rgb9e5(4.0, 4.0, 4.0);
        let w_dim = pack_rgb9e5(0.99, 0.99, 0.99);
        let diff = rgb9e5_red_diff(w_bright, w_dim);
        assert!(diff > 2.5 && (diff - 3.01).abs() < 0.05, "RGB9E5 dipole diff wrong: {diff}");

        // Verify Gi1V4State L1 dipole reconstruction preserves +X gradient when xp=4.0, xm=0.99
        let mut gi = Gi1V4State::new();
        gi.dirty_l0 = 0;
        gi.dirty_l1 = [0; 64];
        gi.pending_count = 0;
        let xp = Gi1V4State::slot_idx(0, 2, 0, 0);
        let xm = Gi1V4State::slot_idx(0, 0, 0, 0);
        let target = Gi1V4State::slot_idx(0, 1, 0, 0);
        gi.l0_mirror[xp] = w_bright;
        gi.l0_mirror[xm] = w_dim;
        gi.mark_dirty(target);
        let (upd, _, _, _) = gi.step_flight([0.0; 3], [0.0; 3], 1);
        assert!(upd >= 1);
        let l1_w = gi.native_tex[Gi1V4State::native_texel_idx(1, 0, 1, 0, 0)];
        let qx = (l1_w & 0xFF) as u8 as i8;
        assert!(qx > 0, "expected +X dipole direction for bright(4.0)-dim(0.99), got qx={qx}");
    }

    #[test]
    fn g16_direct_rgb9e5_matches_scalar_at_every_tie_and_in_every_strip() {
        let check = |rgb: [f32; 3]| {
            let [r, g, b] = rgb;
            assert_eq!(pack_probe_rgb9e5(rgb), pack_rgb9e5(r, g, b), "{rgb:?}");
        };
        // Every mantissa half-step, its two binary32 neighbours and the 512
        // carry, rotating the peak through all channels. Also exercise the cap.
        for e in 0..32 {
            let step = f32::from_bits((103 + e) << 23);
            for n in 0..512 {
                let tie = ((n as f32 + 0.5) * step).to_bits();
                for bits in tie - 1..=tie + 1 {
                    let (x, y, z) = (f32::from_bits(bits), 256.0 * step, 37.5 * step);
                    check([x, y, z]);
                    check([y, z, x]);
                    check([z, x, y]);
                }
            }
        }
        for x in [0.0, -0.0, f32::from_bits(1), f32::MIN_POSITIVE, -1.0, 65408.0, f32::MAX,
                  f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::from_bits(0xff80_0001)] {
            check([x; 3]);
            check([x, 1.0, 0.125]);
            check([17.0, x, f32::INFINITY]);
            let d = [-0.5, 0.5, 0.75];
            assert_eq!(
                Gi1V4State::pack_probe_pair::<true>(x, 9000.0, 0.0, d, 0.92),
                Gi1V4State::pack_probe_pair::<false>(x, 9000.0, 0.0, d, 0.92),
            );
        }

        let mut rng = SplitMix64::new(0x16_95);
        let mut atlas = vec![0u32; RF1_OCT_ATLAS_BYTES / 4];
        let mut target = vec![0u32; RF1_PACK_W * RF1_PACK_H];
        let mut staging = vec![0u32; RF1_STAGING_WORDS];
        for probe in 0..4 {
            let light: Vec<_> = (0..OCT_MIPS[RF1_LODS])
                .map(|_| [0; 3].map(|_| f32::from_bits(rng.next_u64() as u32))).collect();
            assert_eq!(pack_oct_probe(&light, &oct_pack_passes(), &mut target, &mut staging, &mut atlas, probe), 16);
            for m in 0..RF1_LODS {
                let w = 64 >> m;
                for t in 0..w * w {
                    let [r, g, b] = light[OCT_MIPS[m] + t];
                    let x = (probe % 2) * w + t % w;
                    let y = (probe / 2) * w + t / w;
                    assert_eq!(atlas[RF1_OCT_ATLAS_MIPS[m] + y * 2 * w + x], pack_rgb9e5(r, g, b));
                }
            }
        }
    }

    #[test]
    fn g16_slab_and_stale_masks_match_each_slot_at_every_ring_offset() {
        let mut gi = Gi1V4State::new();
        // Every entering slab, including overlap with a previous mark.
        for c in 0..2 {
            for (axis, dim) in [16, 8, 16].into_iter().enumerate() {
                for fixed in 0..dim {
                    gi.dirty_l1.fill(0);
                    gi.dirty_l0 = 0;
                    gi.pending_count = 0;
                    for s in (0..4096).step_by(7) {
                        gi.mark_dirty(s);
                    }
                    let mut scalar = gi.clone();
                    for s in c * 2048..(c + 1) * 2048 {
                        let (_, x, y, z) = Gi1V4State::slot_ring(s);
                        if [x, y, z][axis] == fixed {
                            scalar.mark_dirty(s);
                        }
                    }
                    gi.mark_slab(c, axis, fixed);
                    assert!(gi == scalar, "cascade={c}, axis={axis}, fixed={fixed}");
                }
            }
        }
        let mut changed = [0u64; 64];
        for k in -8..8 {
            gi.origins = [[k, -k, 3 * k], [k - 1, k + 2, -k]];
            for s in 0..4096 {
                gi.stale.fill(0);
                assert_eq!(gi.probe_stencil(s), (gi.world_cell(s), gi.neighbours(s)));
                changed[s >> 6] = 1u64 << (s & 63);
                gi.mark_stale_neighbours(&changed);
                changed[s >> 6] = 0;
                let mut expected = [0u64; 64];
                for n in gi.neighbours(s) {
                    expected[n >> 6] |= 1u64 << (n & 63);
                }
                assert_eq!(gi.stale, expected, "offset={k}, slot={s}");
            }
        }
    }

    #[test]
    fn g16_ranked_upload_matches_scalar_every_word_and_pending_bit() {
        let mut gi = Gi1V4State::new();
        let step = |gi: &mut Gi1V4State, cam, vel, tick| {
            let mut scalar = gi.clone();
            let expected = scalar.step_flight_with::<false>(cam, vel, tick);
            let result = gi.step_flight(cam, vel, tick);
            assert_eq!(result, expected);
            // Includes both native planes, moments, untouched staging words,
            // cursors and all dirty and stale masks for the following frame.
            assert!(*gi == scalar, "cam={cam:?}, vel={vel:?}, tick={tick}");
            result
        };
        let still = [0.0; 3];
        for _ in 0..48 {
            step(&mut gi, still, still, 7);
        }
        assert_eq!(step(&mut gi, still, still, 7).1, 0);
        // Same L0, one stale probe beyond an unchanged group. Then force
        // enough holes that the smaller upload would exceed the command cap.
        gi.cursor = 0;
        gi.stale[1] = 1 << 63;
        assert_eq!(step(&mut gi, still, still, 7).1, 2);
        gi.cursor = 0;
        gi.stale.fill(0x55aa_55aa_55aa_55aa);
        let full = plan_gi_copies(&(0..192u16).collect::<Vec<_>>());
        assert_eq!(step(&mut gi, still, still, 7).1, full.len);

        // Sparse and clipped prefixes, arbitrary previous light and dirty
        // groups right up to the last bit of the last cascade.
        let mut rng = SplitMix64::new(0x16_614);
        for run in 0..32 {
            gi.dirty_l0 = 0;
            gi.dirty_l1.fill(0);
            gi.pending_count = 0;
            for s in 3911..4096 {
                gi.mark_dirty(if run == 0 { s } else { (rng.next_u64() & 4095) as usize });
            }
            for w in &mut gi.l0_mirror {
                *w = rng.next_u64() as u32;
            }
            step(&mut gi, still, still, run);
        }
        let mut cam = still;
        for i in 0..384 {
            let vel = if i % 96 < 48 { [77.0, 103.0, -77.0] } else { [-24.0, 18.0, 9.0] };
            cam = v3_add(cam, v3_scale(vel, 1.0 / 30.0));
            if i % 127 == 0 {
                cam = cam.map(|x| -x - 2048.0);
            }
            step(&mut gi, cam, vel, if i < 192 { 7 } else { i });
        }
    }

    #[test]
    fn g16_kernel_gates_and_determinism() {
        let a = run_g16();
        let b = run_g16();
        assert_eq!(a.digest, b.digest);
        assert_kernel_passes(&a);
    }

    // ---- G17 Tests (6) ----

    #[test]
    fn g17_swim_hydro_energy_monotonic_at_50km() {
        for &br in &[0.5f32, 1.0, 2.5, 4.0] {
            let mut p = [49_950.0f64, 0.2, -49_800.0];
            let mut v = [8.0f32, -4.0, 2.0];
            let mut e_prev = swim_hydro_step_v2(&mut p, &mut v, br, 0.0, 1.0 / 60.0, [0.0; 3]).0;
            for _ in 0..120 {
                let (e_cur, _) = swim_hydro_step_v2(&mut p, &mut v, br, 0.0, 1.0 / 60.0, [0.0; 3]);
                assert!(e_cur.is_finite());
                if br == 1.0 {
                    assert!(e_cur <= e_prev + 0.35, "excess energy gain {e_cur} > {e_prev}");
                }
                e_prev = e_cur;
            }
        }
        // Whatever the buoyancy, the thrust and the waves, drag never adds speed relative to the water.
        let mut rng = SplitMix64::new(0x17_0017);
        for _ in 0..20_000 {
            let mut p = [49_950.0 + f64::from(rng.f32_range(-50.0, 50.0)), f64::from(rng.f32_range(-3.0, 3.0)), 0.0];
            let mut v = [0; 3].map(|_| rng.f32_range(-20.0, 20.0));
            let thrust = [0; 3].map(|_| rng.f32_range(-8.0, 8.0));
            let (t, ratio, dt) = (f64::from(rng.f32_range(0.0, 60.0)), rng.f32_range(0.0, 4.0), rng.f32_range(0.001, 0.25));
            let (y_surf, v_orb, _) = sample_gerstner_8band_f64(p, t);
            let v_water = v3_add(v_orb, RIVER_CURRENT);
            let pushed = v3_add(v3_sub(v, v_water), v3_scale(swim_external_accel(p[1], y_surf, ratio, thrust), dt));
            swim_hydro_step_v2(&mut p, &mut v, ratio, t, dt, thrust);
            assert!(v3_len(v3_sub(v, v_water)) <= v3_len(pushed) * 1.000_01 + 1e-5);
        }
        // A swimmer at rest is carried off by the river, so its own energy does rise.
        let mut p = [49_950.0, -0.5, 0.0];
        let mut v = [0.0f32; 3];
        for _ in 0..240 {
            swim_hydro_step_v2(&mut p, &mut v, 1.6, 0.0, 1.0 / 60.0, [0.0; 3]);
        }
        assert!(v[0] > 0.2, "{v:?}");
        // Negative control: explicit forward Euler diverges when started near wave equilibrium at dt = 0.24
        let y0 = sample_gerstner_8band_f64([49_950.0, 0.0, 0.0], 0.0).0 as f32;
        let mut pe = [49_950.0f32, y0 + 0.18, 0.0];
        let mut ve = [0.0f32, -0.6, 0.0];
        let e0 = swim_hydro_step_baseline(&mut pe, &mut ve, 2.5, 0.0, 0.24).0;
        let mut e_max = e0;
        for step in 1..40 {
            let e = swim_hydro_step_baseline(&mut pe, &mut ve, 2.5, (step as f64) * 0.24, 0.24).0;
            e_max = e_max.max(e);
        }
        assert!(e_max > e0 * 1.2, "expected explicit Euler energy gain > 1.2x: {e_max} vs {e0}");
    }

    #[test]
    fn g17_hermite64_waterline_and_wetlens_hidden_crest() {
        let (herm, trigs) = fit_near_plane_hermite64(49_950.0, 120.0, 0.5);
        assert_eq!(trigs, 32); // 4 × 8 vs 256 × 8 = 2,048 (-98.4%)
        for k in 0..=16 {
            let s = (k as f32) / 16.0;
            let x = 49_950.0 - 0.089 + (s as f64) * 0.178;
            let (h_ref, _, _) = sample_gerstner_8band_f64([x, 0.0, 120.0], 0.5);
            let h_fit = eval_near_plane_hermite(&herm, s) as f64;
            assert!(det_abs_f64(h_ref - h_fit) * 1000.0 < 0.005);
        }
        let crest = |error: f64| {
            wet_lens_interval_solve(0.0, 1.0, 4.0, 8.0, |t| {
                let d = 2.0 * t - 1.0;
                (0.25 - (1.0 - d * d), error)
            })
        };
        assert_eq!(crest(0.0), WetLensResult { evals: 5, skips: 2, crossings: 2, exit_tick: Some(1), unresolved: false });
        // Samples too coarse to tell wet from dry are reported and not taken for a dry lens.
        assert!(crest(1.2).unresolved);
    }

    #[test]
    fn g17_wet_lens_reports_what_it_cannot_decide() {
        // A lens that dips under water once in 64 ticks, with an error larger than the dip.
        for depth in [1.0f64, 2.0, 5.0] {
            let height = |t: f64| 3.0 - (3.0 + depth) * det_exp_f64((-(t - 30.0) * (t - 30.0) / 50.0).max(-60.0));
            let coarse = wet_lens_interval_solve(0.0, 64.0, 1.0, 0.4, |t| (height(t), 1.2));
            assert!(coarse.unresolved, "{depth}: {coarse:?}");
        }
        // Waves up to 0.5 rad a tick with exact samples: decided, and right.
        let mut rng = SplitMix64::new(0x17_0073);
        let (mut crossed, mut undecided) = (0, 0);
        for case in 0..1_000 {
            let (level, amp) = (f64::from(rng.f32_range(-1.5, 1.5)), f64::from(rng.f32_range(0.2, 1.2)));
            let (rate, phase) = (f64::from(rng.f32_range(0.01, 0.5)), f64::from(rng.f32_range(0.0, 6.2)));
            let height = |t: f64| level + amp * det_sin_cos_f64(rate * t + phase).0;
            let got = wet_lens_interval_solve(0.0, 8.0, amp * rate, amp * rate * rate, |t| (height(t), 1e-6));
            let mut wet = height(0.0) < 0.0;
            let mut want = 0;
            for k in 1..=4_000 {
                let now = height(f64::from(k) / 500.0) < 0.0;
                want += usize::from(now != wet);
                wet = now;
            }
            assert!(got.unresolved || got.crossings == want, "case {case}: {got:?}, {want} crossings");
            crossed += usize::from(!got.unresolved && want > 0);
            undecided += usize::from(got.unresolved);
        }
        assert!(crossed > 200 && undecided < 20, "{crossed} crossed, {undecided} undecided");
    }

    #[test]
    fn g17_hi5_legall53_i32_rice_lossless_and_800m_cliff_precision() {
        let mut cliff = [0i32; 16_641];
        for y in 0..129 {
            for x in 0..129 {
                let h_m = if x < 64 { -50.0 } else { 750.0 + 0.03 * (y as f64) };
                cliff[y * 129 + x] = det_round_rne_i64(h_m * 1024.0) as i32;
            }
        }
        let holes = [0u8; 2048];
        let mut stream = Vec::new();
        let mut work = [0i32; 16_641];
        let mut tmp = [0i32; 16_641];
        encode_terrain_cell_v2(&cliff, &holes, &mut stream, &mut work).unwrap();
        assert!(stream.len() < 3500, "expected high compression on 800 m cliff, got {}", stream.len());

        let mut dec = [0i32; 16_641];
        let mut dec_holes = [0u8; 2048];
        decode_terrain_cell_v2(&stream, &mut dec, &mut dec_holes, &mut tmp).unwrap();
        assert_eq!(dec, cliff);
        assert_eq!(dec_holes, holes);

        // Max quantization error at 1/1024 m <= 0.49 mm (vs u16 800/65535/2 = 6.10 mm FAIL!)
        assert!(0.5 / 1024.0 * 1000.0 <= 0.49);
        assert!(800.0 / 65535.0 * 0.5 * 1000.0 > 1.5);

        // Adversarial white-noise fallback guard
        let mut rng = SplitMix64::new(999);
        let mut noise = [0i32; 16_641];
        for h in &mut noise {
            *h = ((rng.next_u32() & 0xFF_FFFF) as i32) - 0x80_0000;
        }
        encode_terrain_cell_v2(&noise, &holes, &mut stream, &mut work).unwrap();
        assert_eq!(stream[0], 1, "expected incompressible noise fallback flag_raw = 1");
        decode_terrain_cell_v2(&stream, &mut dec, &mut dec_holes, &mut tmp).unwrap();
        assert_eq!(dec, noise);

        // Extreme 2D corner cliff strictly inside [-500 m .. +3,500 m] at 1/2048 m ticks (Rice escape >= 28..32 bits!)
        let mut corner_cliff = [0i32; 16_641];
        for y in 0..129 {
            for x in 0..129 {
                let h_m = if x < 64 && y < 64 { -500.0 } else { 3500.0 };
                corner_cliff[y * 129 + x] = det_round_rne_i64(h_m * 2048.0) as i32;
            }
        }
        encode_terrain_cell_v2(&corner_cliff, &holes, &mut stream, &mut work).unwrap();
        assert_eq!(stream[0], 0, "expected compressed stream for 2D corner cliff");
        decode_terrain_cell_v2(&stream, &mut dec, &mut dec_holes, &mut tmp).unwrap();
        assert_eq!(dec, corner_cliff, "2D corner cliff Rice escape truncated bits!");
    }

    #[test]
    fn g17_row_cycles_match_scalar_lifts_including_damaged_inverse() {
        let mut rng = SplitMix64::new(0x17_53);
        for case in 0..24 {
            let mut source = [0i32; 16_641];
            for (i, h) in source.iter_mut().enumerate() {
                let (x, y) = (i % 129, i / 129);
                *h = match case {
                    0 => if i & 1 == 0 { -0x80_0000 } else { 0x7f_ffff },
                    1 => if x == 0 || x == 128 || y == 0 || y == 128 { -0x80_0000 } else { 0 },
                    2 => if x == y || x + y == 128 { 0x7f_ffff } else { -1 },
                    _ => (rng.next_u32() as i32) >> 8,
                };
            }
            let mut reference = source;
            legall53_fwd_2d_3level(&mut reference);
            let mut actual = source;
            lift_square::<129, false>(&mut actual);
            lift_square::<65, false>(&mut actual);
            lift_square::<33, false>(&mut actual);
            assert!(actual == reference, "coefficient mismatch at case {case}");
            if case >= 12 {
                for v in &mut reference {
                    *v = rng.next_u32() as i32;
                }
                actual = reference;
            }
            legall53_inv_2d_3level(&mut reference);
            lift_square::<33, true>(&mut actual);
            lift_square::<65, true>(&mut actual);
            lift_square::<129, true>(&mut actual);
            assert!(actual == reference, "inverse mismatch at case {case}");
            if case < 12 {
                assert!(actual == source);
            }
        }
    }

    #[test]
    fn g17_rice_windows_match_scalar_every_offset_prefix_and_short_tail() {
        for k in 0..=20 {
            for skip in 0..8 {
                for q in 0..=16 {
                    let mut buf = Vec::new();
                    let mut bw = BitWriter { buf: &mut buf, acc: 0, bits: 0 };
                    bw.write_bits(0x55, skip);
                    if q < 15 {
                        bw.write_bits((1 << q) - 1, q + 1);
                        bw.write_bits(u32::MAX, k);
                    } else {
                        bw.write_bits(0x7fff, 15);
                        // Both canonical and unnecessary escapes.
                        bw.write_bits(if q == 15 { u32::MAX } else { (15 << k) - 1 }, 32);
                    }
                    bw.flush();
                    let end = buf.len();
                    buf.extend_from_slice(&[0; 8]);
                    for n in 0..=buf.len() {
                        let bytes = &buf[..n];
                        let mut scalar = BitReader::new(bytes);
                        scalar.read_bits(skip);
                        let want = read_rice(&mut scalar, k);
                        let mut cursor = CellCursor { buf: bytes, bit: 0 };
                        let got = cursor.read(skip).and_then(|_| cursor.rice(k));
                        assert_eq!(got, want, "k={k} offset={skip} q={q} length={n}");
                        if got.is_ok() {
                            assert_eq!(cursor.at_end(), scalar.at_end());
                            assert_eq!(cursor.at_end(), n == end);
                            assert_eq!(cursor.bit, scalar.pos * 8 - scalar.bits as usize);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn g17_terrain_cell_refuses_heights_past_24_bits() {
        let holes = [0u8; 2048];
        let (mut stream, mut work) = (Vec::new(), [0i32; 16_641]);
        for (edge, fits) in [(8_388_607, true), (8_388_608, false), (-8_388_608, true), (-8_388_609, false)] {
            let mut heights = [0i32; 16_641];
            heights[9_000] = edge;
            assert_eq!(encode_terrain_cell_v2(&heights, &holes, &mut stream, &mut work).is_ok(), fits, "{edge}");
        }
    }

    #[test]
    fn g17_terrain_cell_reports_damage() {
        let mut heights = [0i32; 16_641];
        for (i, h) in heights.iter_mut().enumerate() {
            let (x, y) = ((i % 129) as f64, (i / 129) as f64);
            *h = det_round_rne_i64(18.0 * det_sin_cos_f64(x * 0.04).0 * det_sin_cos_f64(y * 0.04).1 * 1024.0) as i32;
        }
        let mut holes = [0u8; 2048];
        holes[77] = 3;
        let (mut stream, mut work, mut tmp) = (Vec::new(), [0i32; 16_641], [0i32; 16_641]);
        let (mut dec, mut dec_holes) = ([0i32; 16_641], [0u8; 2048]);
        encode_terrain_cell_v2(&heights, &holes, &mut stream, &mut work).unwrap();
        assert_eq!(stream[0], 0);
        decode_terrain_cell_v2(&stream, &mut dec, &mut dec_holes, &mut tmp).unwrap();
        assert!(dec == heights && dec_holes == holes);
        // Cut at every byte: the checksum reports it. With a new checksum the structure does.
        for len in 0..stream.len() {
            assert!(decode_terrain_cell_v2(&stream[..len], &mut dec, &mut dec_holes, &mut tmp).is_err(), "cut at {len}");
            if len >= CELL_HEADER_BYTES {
                let mut cut = stream[..len].to_vec();
                seal_cell(&mut cut);
                assert!(decode_terrain_cell_v2(&cut, &mut dec, &mut dec_holes, &mut tmp).is_err(), "cut and sealed at {len}");
            }
        }
        // One flipped bit is always reported. If it was there before the seal, it must not panic.
        let mut rng = SplitMix64::new(0x17_0016);
        for _ in 0..400 {
            let bit = rng.next_u64() as usize % (stream.len() * 8);
            let mut bad = stream.clone();
            bad[bit / 8] ^= 1 << (bit % 8);
            assert!(decode_terrain_cell_v2(&bad, &mut dec, &mut dec_holes, &mut tmp).is_err(), "bit {bit}");
            seal_cell(&mut bad);
            let _ = decode_terrain_cell_v2(&bad, &mut dec, &mut dec_holes, &mut tmp);
        }
        // The error names what is wrong.
        let sealed = |bytes: &[u8]| {
            let mut s = bytes.to_vec();
            seal_cell(&mut s);
            s
        };
        let long = [&stream[..], &[0]].concat();
        for (bad, error) in [
            (Vec::new(), CellDecodeError::TooShort),
            ([&stream[..9], &[stream[9] ^ 1], &stream[10..]].concat(), CellDecodeError::BadChecksum),
            (sealed(&[2, 0, 0, 0, 0, 0]), CellDecodeError::BadFlag),
            (sealed(&[1, 0, 0, 0, 0, 0]), CellDecodeError::BadLength),
            (sealed(&[0, 0, 0, 0, 0]), CellDecodeError::Truncated),
            (sealed(&[0, 0, 0, 0, 0, 0, 1, 0, 0, 0]), CellDecodeError::BadBlock),
            (sealed(&long), CellDecodeError::TrailingData),
        ] {
            assert_eq!(decode_terrain_cell_v2(&bad, &mut dec, &mut dec_holes, &mut tmp), Err(error));
        }
        // The baseline codec stores the same cell and sees the same damage.
        encode_terrain_cell_unblocked_baseline(&heights, &holes, &mut stream, &mut work);
        decode_terrain_cell_unblocked_baseline(&stream, &mut dec, &mut dec_holes, &mut tmp).unwrap();
        assert!(dec == heights && dec_holes == holes);
        assert!(decode_terrain_cell_unblocked_baseline(&stream[..900], &mut dec, &mut dec_holes, &mut tmp).is_err());
    }

    /// A sealed cell whose block `at` holds the codes that `codes` writes and whose other 288 blocks are zero.
    fn cell_with_block(at: usize, codes: impl Fn(&mut BitWriter)) -> Vec<u8> {
        let mut cell = vec![0u8; CELL_HEADER_BYTES + 1];
        let mut bw = BitWriter { buf: &mut cell, acc: 0, bits: 0 };
        for block in 0..289 {
            if block == at {
                codes(&mut bw);
            } else {
                bw.write_bits(0, 1);
            }
        }
        bw.flush();
        seal_cell(&mut cell);
        cell
    }

    /// Decodes a sealed cell. What decodes must be written again byte for byte, and a refusal leaves the outputs.
    fn decode_one_form(cell: &[u8]) -> Result<[i32; 16_641], CellDecodeError> {
        let (mut heights, mut holes, mut tmp) = ([-7i32; 16_641], [0xA5u8; 2048], [0i32; 16_641]);
        match decode_terrain_cell_v2(cell, &mut heights, &mut holes, &mut tmp) {
            Ok(_) => {
                let mut again = Vec::new();
                encode_terrain_cell_v2(&heights, &holes, &mut again, &mut tmp).expect("decoded heights fit");
                assert!(again == cell, "a second form of a cell of {} B", again.len());
                Ok(heights)
            }
            Err(e) => {
                assert!(heights == [-7; 16_641] && holes == [0xA5; 2048], "{e:?} changed the outputs");
                Err(e)
            }
        }
    }

    #[test]
    fn g17_terrain_cell_has_one_form() {
        // The first coefficient is coded with the parameter `k`, escaped or not.
        let one = |k: u32, u: u32, escape: bool| {
            decode_one_form(&cell_with_block(0, |bw| {
                bw.write_bits(1, 1);
                bw.write_bits(1, 8);
                bw.write_bits(k, 5);
                bw.write_bits(1, 8);
                if escape {
                    bw.write_bits(0x7FFF, 15);
                    bw.write_bits(u, 32);
                } else {
                    bw.write_bits((1 << (u >> k)) - 1, (u >> k) + 1);
                    bw.write_bits(u & ((1 << k) - 1), k);
                }
            }))
        };
        assert_eq!(one(2, 4, false).map(|h| h[0]), Ok(2));
        assert_eq!(one(1, 4, false), Err(CellDecodeError::BadBlock), "a parameter below the derived one");
        assert_eq!(one(3, 4, false), Err(CellDecodeError::BadBlock), "a parameter above the derived one");
        assert_eq!(one(0, 0, false), Err(CellDecodeError::BadBlock), "a zero coefficient under a mask bit");
        assert_eq!(one(2, 4, true), Err(CellDecodeError::BadBlock), "an escape that a Rice code can hold");
        // One corner coefficient of c gives a flat cell of height c. The last value that fits, the first that does
        // not, and a value that wraps.
        assert_eq!(one(20, zigzag_enc(0x7F_FFFF), true), Ok([0x7F_FFFF; 16_641]));
        assert_eq!(one(20, zigzag_enc(-0x80_0000), true), Ok([-0x80_0000; 16_641]));
        assert_eq!(one(20, zigzag_enc(0x80_0000), true), Err(CellDecodeError::BadHeight));
        assert_eq!(one(20, zigzag_enc(-0x80_0001), true), Err(CellDecodeError::BadHeight));
        assert_eq!(one(20, 0x7FFF_FFFF, true), Err(CellDecodeError::BadHeight));
        assert_eq!(one(20, u32::MAX, true), Err(CellDecodeError::BadHeight));

        // Blocks with these masks, each coefficient 2 and the right parameter. Blocks 16 and 288 are one sample
        // wide, blocks 272 and 288 are one sample high.
        let masks = |at: usize, row_mask: u32, col_masks: &[u32]| {
            decode_one_form(&cell_with_block(at, |bw| {
                bw.write_bits(1, 1);
                bw.write_bits(row_mask, 8);
                bw.write_bits(2, 5);
                for &cm in col_masks {
                    bw.write_bits(cm, 8);
                    for _ in 0..cm.count_ones() {
                        bw.write_bits(0b01, 2); // quotient 1
                        bw.write_bits(0, 2);
                    }
                }
            }))
            .map(|_| ())
        };
        for (at, row_mask, col_masks) in [(0, 3, &[1, 1][..]), (16, 3, &[1, 1]), (272, 1, &[3]), (288, 1, &[1])] {
            assert_eq!(masks(at, row_mask, col_masks), Ok(()), "block {at}");
        }
        for (at, row_mask, col_masks, what) in [
            (0, 0, &[][..], "a coded block without a row"),
            (0, 3, &[1, 0], "a row without a coefficient"),
            (16, 1, &[3], "a column past the right edge"),
            (288, 1, &[2], "a column past the last sample"),
            (272, 3, &[1, 1], "a row past the last one"),
        ] {
            assert_eq!(masks(at, row_mask, col_masks), Err(CellDecodeError::BadBlock), "{what}");
        }

        let sealed = |parts: &[&[u8]]| {
            let mut cell = parts.concat();
            seal_cell(&mut cell);
            cell
        };
        let flat = cell_with_block(0, |bw| bw.write_bits(0, 1));
        assert_eq!((flat.len(), decode_one_form(&flat)), (43, Ok([0; 16_641])));
        let empty_holes = sealed(&[&[0; CELL_HEADER_BYTES], &[1], &[0; 2048], &flat[6..]]);
        assert_eq!((empty_holes.len(), decode_one_form(&empty_holes)), (2_091, Err(CellDecodeError::BadFlag)));
        // A flat cell stored raw, and lengths at and past the largest one
        let raw = sealed(&[&[1, 0, 0, 0, 0], &[0; RAW_CELL_BYTES - CELL_HEADER_BYTES]]);
        assert_eq!(decode_one_form(&raw), Err(CellDecodeError::BadFlag));
        assert_eq!(decode_one_form(&sealed(&[&raw, &[0]])), Err(CellDecodeError::BadLength));
        assert_eq!(decode_one_form(&sealed(&[&raw[..RAW_CELL_BYTES - 1]])), Err(CellDecodeError::BadLength));
        assert_eq!(decode_one_form(&sealed(&[&[0; 5], &raw[5..]])), Err(CellDecodeError::BadLength));
        assert_eq!(decode_one_form(&vec![0; RAW_CELL_BYTES + 1]), Err(CellDecodeError::BadLength), "before the checksum");
        // Every flipped bit of the flat cell, sealed again
        for bit in 0..flat.len() * 8 {
            let mut bad = flat.clone();
            bad[bit / 8] ^= 1 << (bit % 8);
            let _ = decode_one_form(&sealed(&[&bad]));
        }
    }

    #[test]
    fn g17_terrain_cell_round_trips_byte_for_byte() {
        let mut rng = SplitMix64::new(0x17_0056);
        let (mut cell, mut work) = (Vec::new(), [0i32; 16_641]);
        let mut raw_cells = 0;
        for range in [0u32, 1, 3, 100, 5_000, 0xFFFF, 0x3F_FFFF, 0x7F_FFFF, 0xFF_FFFF] {
            for sparse in [1, 40] {
                let mut heights = [0i32; 16_641];
                for h in &mut heights {
                    if rng.next_u32() % sparse == 0 {
                        *h = (rng.next_u32() % (range + 1)) as i32 - (range / 2 + range % 2) as i32;
                    }
                }
                let mut holes = [0u8; 2048];
                holes[usize::from(range as u8)] = (range & 1) as u8;
                encode_terrain_cell_v2(&heights, &holes, &mut cell, &mut work).unwrap();
                assert!(decode_one_form(&cell) == Ok(heights), "range {range}, one in {sparse}");
                // `work` holds the coefficients.
                let coded = coded_cell_bytes(&work, holes == [0; 2048]);
                raw_cells += u32::from(cell[0] == 1);
                assert_eq!(cell.len(), coded.min(RAW_CELL_BYTES), "range {range}, one in {sparse}");
                assert_eq!(cell[0] == 1, coded >= RAW_CELL_BYTES);
                for _ in 0..40 {
                    let bit = rng.next_u64() as usize % (cell.len() * 8);
                    let mut bad = cell.clone();
                    bad[bit / 8] ^= 1 << (bit % 8);
                    seal_cell(&mut bad);
                    let _ = decode_one_form(&bad);
                }
            }
        }
        assert!(raw_cells > 0);
    }

    #[test]
    fn g17_baseline_cell_makes_the_same_checks() {
        // `codes` writes the 16,641 coefficients.
        let cell = |k: u8, codes: &dyn Fn(&mut BitWriter)| {
            let mut cell = vec![0u8; CELL_HEADER_BYTES + 2048];
            cell[0] = k;
            let mut bw = BitWriter { buf: &mut cell, acc: 0, bits: 0 };
            codes(&mut bw);
            bw.flush();
            seal_cell(&mut cell);
            cell
        };
        let one = |k: u8, u: u32| {
            cell(k, &|bw| {
                bw.write_bits(0x7FFF, 15);
                bw.write_bits(u, 32);
                for _ in 1..16_641 {
                    bw.write_bits(0, 1 + u32::from(k));
                }
            })
        };
        let flat = cell(0, &|bw| (0..16_641).for_each(|_| bw.write_bits(0, 1)));
        let decode = |cell: &[u8]| {
            let (mut heights, mut holes, mut tmp) = ([-7i32; 16_641], [0xA5u8; 2048], [0i32; 16_641]);
            let got = decode_terrain_cell_unblocked_baseline(cell, &mut heights, &mut holes, &mut tmp);
            assert!(got.is_ok() || (heights == [-7; 16_641] && holes == [0xA5; 2048]), "{got:?} changed the outputs");
            got
        };
        assert_eq!(decode(&flat), Ok(16_641));
        assert_eq!(decode(&one(0, 15)), Ok(16_641));
        assert_eq!(decode(&one(0, 14)), Err(CellDecodeError::BadBlock), "an escape that a Rice code can hold");
        assert_eq!(decode(&one(1, 60)), Err(CellDecodeError::BadFlag), "a parameter above the derived one");
        // Its mean over the cell is 1,024 to 2,047, so the parameter 10 is right and only the height is not.
        assert_eq!(decode(&one(10, zigzag_enc(0x100_0000))), Err(CellDecodeError::BadHeight));
        let mut long = [&flat[..], &[0]].concat();
        seal_cell(&mut long);
        assert_eq!(decode(&long), Err(CellDecodeError::TrailingData));
        assert_eq!(decode(&vec![0; BASELINE_CELL_MAX_BYTES + 1]), Err(CellDecodeError::BadLength));
    }

    /// Blocks of one call, each listed once.
    fn corridor(anchors: &[([f64; 3], [f32; 3], f32)], grounded: &[bool]) -> Vec<(i32, i32)> {
        let mut out = [(0i32, 0i32); 16];
        let (n, _) = schedule_corridor_blocks(anchors, grounded, &mut out);
        for i in 0..n {
            assert!(!out[..i].contains(&out[i]), "{:?} is listed twice", out[i]);
        }
        out[..n].to_vec()
    }

    #[test]
    fn g17_corridor_gives_every_flyer_the_blocks_it_needs_first() {
        let speed = 150.0f32;
        // One to four flyers far apart each get the block they are in and the one ahead.
        let apart: Vec<_> = (0..4).map(|k| ([4000.0 * f64::from(k) + 64.0, 200.0, 64.0], [speed, 0.0, 0.0], 0.0)).collect();
        for k in 1..=4 {
            let blocks = corridor(&apart[..k], &[false; 4]);
            assert_eq!(blocks.len(), [13, 16, 16, 16][k - 1]);
            for flyer in &apart[..k] {
                let home = det_floor_i64(flyer.0[0] / 128.0) as i32;
                assert!(blocks.contains(&(home, 0)) && blocks.contains(&(home + 1, 0)), "{k} flyers: {blocks:?}");
            }
        }
        // Dives and climbs keep four blocks that are at least two ahead.
        for degrees in [0.0f32, 35.0, 45.0, 60.0, 80.0, -30.0] {
            let (s, c) = det_sin_cos_f32(degrees * 0.017_453_292);
            let blocks = corridor(&[([64.0, 200.0, 64.0], [speed * c, -speed * s, 0.0], 0.0)], &[false]);
            assert!(blocks.iter().filter(|b| b.0 >= 2).count() >= 4, "{degrees} degrees: {blocks:?}");
        }
        // A turning flyer keeps the blocks around it and straight ahead.
        let turning = corridor(&[([64.0, 200.0, 64.0], [0.0, 0.0, speed], 1.05)], &[false]);
        for b in [(0, 0), (0, 1), (0, 2), (0, 3), (-1, -1), (1, -1), (1, 1), (-1, 1)] {
            assert!(turning.contains(&b), "{b:?} is missing from {turning:?}");
        }
        // Someone who stands still gets the nine blocks around, and a group shares its blocks.
        assert_eq!(corridor(&[([64.0, 0.0, 64.0], [0.0; 3], 0.0)], &[true]).len(), 9);
        let together: Vec<_> = (0..4).map(|k| ([20.0 * f64::from(k) + 24.0, 100.0, 64.0], [80.0, 0.0, 0.0], 0.0)).collect();
        let shared = corridor(&together, &[false; 4]);
        assert!((-1..=1).all(|z| (-1..=1).all(|x| shared.contains(&(x, z)))), "{shared:?}");
        // At every heading and turn rate one flyer keeps its block, its landing path and its neighbours.
        for heading in 0..72 {
            let (s, c) = det_sin_cos_f32(heading as f32 * 0.087_266_46);
            for yaw_rate in [0.0f32, 0.3, 1.05, 3.14] {
                let blocks = corridor(&[([64.0, 200.0, 64.0], [speed * c, 0.0, speed * s], yaw_rate)], &[false]);
                for b in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                    assert!(blocks.contains(&b), "heading {heading}, turn {yaw_rate}: {blocks:?}");
                }
            }
        }
    }

    #[test]
    fn g17_m2b_corridor_1_to_4_coop_and_180_turn() {
        let mut blocks = [(0i32, 0i32); 16];
        let anchors_4 = [
            ([0.0, 120.0, 0.0], [150.0, 0.0, 0.0], 3.14), // 180 deg U-turn rate!
            ([600.0, 140.0, 0.0], [-150.0, 0.0, 0.0], 0.0),
            ([0.0, 10.0, 500.0], [0.0, 0.0, 0.0], 0.0),    // ground teammate
            ([1000.0, 200.0, 1000.0], [0.0, 0.0, 150.0], 1.5),
        ];
        let (cnt, can_elide) = schedule_corridor_blocks(&anchors_4, &[false, false, true, false], &mut blocks);
        assert!(cnt <= 16);
        assert!(!can_elide, "G8 ground teammate prevents global prop elision");

        let (cnt_solo, can_elide_solo) = schedule_corridor_blocks(&anchors_4[..1], &[false], &mut blocks);
        assert!(cnt_solo <= 16 && can_elide_solo);
    }

    #[test]
    fn g17_toi_swept_capsule_no_tunnel_vs_discrete_4substep() {
        let roof_min = [-10.0, 3.0, -10.0];
        let roof_max = [10.0, 3.25, 10.0]; // 0.25 m thin roof!
        let (end_p, hit, sweeps) = toi_swept_capsule_ccd(
            [0.0, 4.05, 0.0],
            [0.0, -2.50, 0.0], // 150 m/s downward tick
            0.12,
            roof_min,
            roof_max,
        );
        assert!(hit);
        assert!(sweeps <= 4);
        assert!(end_p[1] >= 3.25 + 0.12 - 1e-3);
        // Negative control: 4-substep discrete tunnels right through, and 8 steps do not.
        let fall = |n| discrete_substeps([0.0, 4.05, 0.0], [0.0, -2.50, 0.0], 0.12, roof_min, roof_max, n);
        assert!(fall(4).1.is_none() && fall(8).1.is_some() && fall(8).0[1] >= 3.37);

        // Touching the roof, just off it, and up to 2 cm inside.
        for start in [3.60f32, 3.5999, 3.6001, 3.59, 3.585] {
            let (end, hit, _) = toi_swept_capsule_ccd([0.0, start, 0.0], [0.0, -2.50, 0.0], 0.35, roof_min, roof_max);
            assert!(hit && end[1] >= start - 1e-3, "from {start}: {end:?}");
        }
        // Shallow moves, where 1 mm of depth is up to 40 cm of path, also next to an edge of the roof.
        let sweep = |start, disp| toi_swept_capsule_ccd(start, disp, 0.35, roof_min, roof_max);
        for (start, disp) in [
            ([0.0f32, 3.599, 0.0], [2.0f32, -0.05, 0.0]),
            ([0.0, 3.595, 0.0], [0.33, -0.0027, 0.0]),
            ([-10.25, 3.599, 0.0], [0.33, -0.0027, 0.0]),
        ] {
            let (end, hit, _) = sweep(start, disp);
            assert!(hit && end[1] >= start[1] - 1e-4 && end[0] > start[0] + 0.9 * disp[0], "{start:?} + {disp:?}: {end:?}");
        }
        let mut rng = SplitMix64::new(0x17_0009);
        for _ in 0..20_000 {
            let start = [rng.f32_range(-10.3, 10.3), 3.60 - rng.f32_range(0.0, 0.019), rng.f32_range(-10.3, 10.3)];
            let down = [2.5f32, 0.1, 0.01, 0.001][(rng.next_u64() % 4) as usize];
            let disp = [rng.f32_range(-2.5, 2.5), -down * rng.f32_range(0.01, 1.0), rng.f32_range(-2.5, 2.5)];
            let (end, hit, _) = sweep(start, disp);
            assert!(hit && end[1] >= start[1] - 1e-4, "{start:?} + {disp:?}: {end:?}");
        }
        // Deeper than 2 cm nothing stops it, and on the way out nothing holds it.
        assert!(!sweep([0.0, 3.55, 0.0], [0.0, -2.5, 0.0]).1);
        assert!(!sweep([0.0, 3.599, 0.0], [2.0, 0.05, 0.0]).1);
        // High up, where an f32 step is up to a quarter of a millimetre.
        for altitude in [0.0f32, 1_500.0, 4_000.0] {
            for _ in 0..1_000 {
                let (low, high) = ([-10.0, altitude + 3.0, -10.0], [10.0, altitude + 3.25, 10.0]);
                let start = [rng.f32_range(-5.0, 5.0), altitude + 3.60 + rng.f32_range(0.0, 2.4), rng.f32_range(-5.0, 5.0)];
                let fall = [rng.f32_range(-0.5, 0.5), -2.50, rng.f32_range(-0.5, 0.5)];
                let (end, hit, _) = toi_swept_capsule_ccd(start, fall, 0.35, low, high);
                assert!(hit && end[1] >= altitude + 3.60 - 1e-3, "{start:?} -> {end:?}");
            }
        }
    }

    #[test]
    fn g17_kernel_gates_and_determinism() {
        let a = run_g17();
        let b = run_g17();
        assert_eq!(a.digest, b.digest);
        assert_kernel_passes(&a);
    }

    // ---- G18 Tests (6) ----

    #[test]
    fn g18_spell_impulse64_zero_pad_and_50km_rebase_0ulp_parity() {
        assert_eq!(size_of::<SpellImpulse64V2>(), 64);
        assert_eq!(offset_of!(SpellImpulse64V2, pad_u32), 60);
        let imp = SpellImpulse64V2 {
            origin_rel_xyz: [10.0, 5.0, 10.0],
            radius_m: 6.0,
            dir_or_axis: [0.0, 1.0, 0.0],
            radial_impulse_ns: 25.0,
            swirl_impulse_ns: 10.0,
            falloff_mode: 2,
            cell_xz: [781, -781], // ~50 km rebase
            rebase_epoch: 5,
            ..Default::default()
        };
        let mut bx = [0.0f32; 8];
        let mut by = [0.0f32; 8];
        let mut bz = [0.0f32; 8];
        for k in 0..8 {
            bx[k] = 9.0 + (k as f32) * 0.4;
            by[k] = 5.0;
            bz[k] = 10.2;
        }
        let mut dvx = [0.0f32; 8];
        let mut dvy = [0.0f32; 8];
        let mut dvz = [0.0f32; 8];
        let origin = impulse_origin_in(&imp, [781, -781], 5).unwrap();
        eval_spell_impulse_soa8(&imp, origin, &bx, &by, &bz, 0.5, &mut dvx, &mut dvy, &mut dvz);
        for k in 0..8 {
            let s = eval_spell_impulse_delta(&imp, origin, [bx[k], by[k], bz[k]], 0.5);
            assert_eq!(canon_zero_f32(dvx[k]).to_bits(), canon_zero_f32(s[0]).to_bits());
            assert_eq!(canon_zero_f32(dvy[k]).to_bits(), canon_zero_f32(s[1]).to_bits());
            assert_eq!(canon_zero_f32(dvz[k]).to_bits(), canon_zero_f32(s[2]).to_bits());
        }
        // Negative edge guards: r = 0 and radius_m = 0 -> 0 NaNs
        let mut z_imp = imp;
        z_imp.radius_m = 0.0;
        let z_dv = eval_spell_impulse_delta(&z_imp, z_imp.origin_rel_xyz, z_imp.origin_rel_xyz, 0.5);
        assert_eq!(z_dv, [0.0, 0.0, 0.0]);
        // A number that is not finite: the impulse is refused, whichever field holds it.
        let set: [fn(&mut SpellImpulse64V2, f32); 9] = [
            |i, v| i.origin_rel_xyz[0] = v,
            |i, v| i.origin_rel_xyz[1] = v,
            |i, v| i.origin_rel_xyz[2] = v,
            |i, v| i.radius_m = v,
            |i, v| i.dir_or_axis[0] = v,
            |i, v| i.dir_or_axis[1] = v,
            |i, v| i.dir_or_axis[2] = v,
            |i, v| i.radial_impulse_ns = v,
            |i, v| i.swirl_impulse_ns = v,
        ];
        for set in set {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut b_imp = imp;
                set(&mut b_imp, bad);
                assert_eq!(impulse_origin_in(&b_imp, [781, -781], 5), None);
            }
        }
        // Behind that check both forms still agree on a radius or a body position of NaN: no push.
        let mut n_imp = imp;
        n_imp.radius_m = f32::NAN;
        for (i, x) in [(n_imp, 9.0f32), (imp, f32::NAN)] {
            let mut dv = [[0.0f32; 8]; 3];
            let [dvx, dvy, dvz] = &mut dv;
            eval_spell_impulse_soa8(&i, origin, &[x; 8], &by, &bz, 0.5, dvx, dvy, dvz);
            assert_eq!(dv, [[0.0; 8]; 3]);
            assert_eq!(eval_spell_impulse_delta(&i, origin, [x, by[0], bz[0]], 0.5), [0.0; 3]);
        }
    }

    #[test]
    fn g18_an_impulse_reaches_bodies_of_other_cells_and_not_of_another_epoch() {
        // A blast 2 m from the corner of its cell.
        let imp = SpellImpulse64V2 {
            origin_rel_xyz: [62.0, 5.0, 2.0],
            radius_m: 8.0,
            dir_or_axis: [0.0, 1.0, 0.0],
            radial_impulse_ns: 25.0,
            swirl_impulse_ns: 10.0,
            cell_xz: [781, -781],
            rebase_epoch: 5,
            ..Default::default()
        };
        let push = |cell: [i16; 2], at: [f32; 3]| {
            impulse_origin_in(&imp, cell, 5).map(|o| eval_spell_impulse_delta(&imp, o, at, 0.5))
        };
        // One body seen from its own cell and from the four around it: the same place, the same push.
        let at = [65.0f32, 6.0, -1.0]; // from the impulse's cell
        let want = push([781, -781], at).unwrap();
        assert!(v3_len(want) > 1.0);
        for (dx, dz) in [(1i16, 0i16), (0, -1), (1, -1), (2, 1)] {
            let from = [at[0] - 64.0 * f32::from(dx), at[1], at[2] - 64.0 * f32::from(dz)];
            assert_eq!(push([781 + dx, -781 + dz], from).unwrap(), want);
        }
        // The same numbers in a far cell are another place.
        assert_eq!(push([700, 12], [62.0, 5.0, 3.0]), Some([0.0; 3]));
        assert_eq!(push([i16::MIN, i16::MAX], [62.0, 5.0, 3.0]), Some([0.0; 3]));
        // After a rebase, or before the one it belongs to, it is not applied.
        for epoch in [0, 4, 6, u16::MAX] {
            assert_eq!(impulse_origin_in(&imp, [781, -781], epoch), None);
        }
    }

    #[test]
    fn g18_wgsl_std140_ml_decal_light_bitmask_parity() {
        let mut decals = [([0.0f32; 4], [0.0f32; 2]); 64];
        for (i, d) in decals.iter_mut().enumerate() {
            let x = (i % 16) as f32;
            let y = ((i / 16) + 3) as f32;
            *d = ([x, y, x + 0.5, y + 0.5], [0.3, 0.8]);
        }
        let lights = [([3.0f32, 3.0, 7.0, 6.0], [0.1, 0.9]); 8];
        let mut z_bounds = [[0.2f32, 0.8]; 128];
        for tid in 0..32 {
            z_bounds[tid] = [0.0, 0.0]; // open sky in reverse-Z
        }
        let mut d_ubo = MlDecalUboVec4::default();
        let mut l_ubo = MlLightUboVec4::default();
        let (act, _) = pack_ml_decal_light_ubos(&decals, &lights, &z_bounds, &mut d_ubo, &mut l_ubo);
        assert_eq!(act, 96);
        // Tile (5, 4) -> tid = 4*16 + 5 = 69: light bits 0..8 all set (0xFF), decal index 21 set
        let tid = 69usize;
        let d_word = d_ubo.tiles[tid >> 1][(tid & 1) * 2];
        assert_ne!(d_word & (1u32 << 21), 0);
        let l_byte = (l_ubo.masks[tid >> 4][(tid >> 2) & 3] >> ((tid & 3) * 8)) & 0xFF;
        assert_eq!(l_byte, 0xFF);
        // Open sky tile (0, 0) has zero masks
        assert_eq!(d_ubo.tiles[0][0], 0);
        assert_eq!(l_ubo.masks[0][0] & 0xFF, 0);

        // What touches the camera has depth 1 and is no sky, and neither is an edge against the sky.
        let near = [([5.0f32, 4.0, 5.5, 4.5], [0.9, 1.0]); 64];
        for (bounds, seen) in [([1.0, 1.0], true), ([0.0, 0.95], true), ([0.0, 0.5], false), ([0.0, 0.0], false)] {
            z_bounds[tid] = bounds;
            pack_ml_decal_light_ubos(&near, &lights, &z_bounds, &mut d_ubo, &mut l_ubo);
            assert_eq!(d_ubo.tiles[tid >> 1][(tid & 1) * 2] == u32::MAX, seen, "{bounds:?}");
        }
    }

    #[test]
    fn g18_coarse_hash_refuses_a_33rd_occluder() {
        let occ = |k: usize| {
            let pos = [4.0 + 8.0 * (k % 8) as f32, 12.0, 4.0 + 8.0 * (k / 8) as f32];
            DynamicOccluder { pos, prev_pos: pos, radius: 1.0, mdf_slot: 0 }
        };
        let many: Vec<_> = (0..33).map(occ).collect();
        let mut grid = [0u32; 2048];
        assert!(update_coarse_mdf_hash_v2(&mut grid, &many).is_err());
        assert!(grid.iter().all(|c| *c == 0));
        update_coarse_mdf_hash_v2(&mut grid, &many[..32]).unwrap();
        for k in 0..32 {
            assert_eq!(grid[((k / 8) * 8 + 1) * 16 + k % 8], 1 << k);
        }
    }

    #[test]
    fn g18_coarse_hash_and_hierarchy_find_the_same_occluders() {
        let mut rng = SplitMix64::new(0x18_0038);
        // The distance is the number of the occluder, so the result tells which ones were found.
        let half: Vec<u16> = (0..32 * 4096).map(|i| f32_to_f16_bits((i / 4096) as f32 * 0.25)).collect();
        let byte: Vec<i8> = (0..32 * 4096).map(|i| det_round_rne_i32((i / 4096) as f32 * 0.25 * 127.0 / 8.0) as i8).collect();
        for n in [1usize, 2, 5, 32] {
            let mut place = || [rng.f32_range(2.0, 120.0), rng.f32_range(2.0, 30.0), rng.f32_range(10.0, 70.0)];
            let occluders: Vec<_> = (0..n)
                .map(|k| DynamicOccluder { prev_pos: place(), pos: place(), radius: 5.0, mdf_slot: k as u16 })
                .collect();
            let before: Vec<_> = occluders.iter().map(|o| DynamicOccluder { pos: o.prev_pos, ..*o }).collect();
            let mut grid = [0u32; 2048];
            update_coarse_mdf_hash_v2(&mut grid, &before).unwrap();
            update_coarse_mdf_hash_v2(&mut grid, &occluders).unwrap();
            let mut bvh = build_occluder_bvh(&before);
            assert_eq!(bvh.len(), 2 * n - 1);
            refit_occluder_bvh(&mut bvh, &occluders);
            let mut shaded = 0;
            for tile in (0..RC_TILES).step_by(7) {
                for dir in 0..RC_DIRS {
                    let depth = 0.1 + (tile % 90) as f32 * 0.01;
                    let (a, vis, _) = rc_trace_bvh(tile, depth, dir, &bvh, &occluders, &half);
                    let (b, _) = rc_trace_hash(tile, depth, dir, &grid, &occluders, &byte);
                    assert!((0..3).all(|k| (a[k] - b[k]).abs() < 0.05), "{n} occluders, tile {tile}, {dir}: {a:?} {b:?}");
                    shaded += usize::from(vis < 1.0);
                }
            }
            assert!(shaded > 0, "{n}");
        }
    }

    #[test]
    fn g18_swept_slots_match_all_pairs_at_boundaries_and_partial_groups() {
        let mut rng = SplitMix64::new(0x18_07_09);
        let mut grid = Box::new([[0u64; 2]; 2048]);
        let mut origins = [[0.0; 3]; 128];
        let mut slots = [SpellImpulse64V2::default(); 128];
        let mut positions = [[0.0; 3]; 87];
        let mut result = [[0.0; 3]; 87];
        for turn in 0..32 {
            grid.fill([0; 2]);
            let mut expected_tests = 0;
            for (i, b) in positions.iter_mut().enumerate() {
                *b = match i {
                    0..=7 => [4.0 + i as f32 / 8.0, 4.0, 4.0], // common masks
                    8 => [4.0f32.next_down(), 4.0, 4.0],
                    9 => [4.0f32.next_up(), 4.0, 4.0],
                    10 => [f32::MAX, f32::MIN, f32::MAX],
                    _ => [rng.f32_range(-4.0, 68.0), rng.f32_range(-4.0, 36.0), rng.f32_range(-4.0, 68.0)],
                };
            }
            for (i, imp) in slots.iter_mut().enumerate() {
                let special = [0, 63, 64, 127].contains(&i);
                *imp = SpellImpulse64V2 {
                    origin_rel_xyz: if special {
                        [4.0; 3]
                    } else {
                        [rng.f32_range(1.0, 63.0), rng.f32_range(1.0, 31.0), rng.f32_range(1.0, 63.0)]
                    },
                    dir_or_axis: [0.0, 1.0, 0.0],
                    radius_m: if special { [0.0, 4.0, 8.0, 1e20][turn % 4] } else { rng.f32_range(0.1, 12.0) },
                    falloff_mode: (i % 3) as u8,
                    radial_impulse_ns: rng.f32_range(-150.0, 150.0),
                    swirl_impulse_ns: rng.f32_range(-10.0, 10.0),
                    rebase_epoch: if i % 11 == 3 { 6 } else { 7 },
                    ..Default::default()
                };
                if i % 5 == 2 {
                    imp.cell_xz[0] = -1;
                    imp.origin_rel_xyz[0] += 64.0;
                }
                let Some(o) = impulse_origin_in(imp, [0; 2], 7) else { continue };
                origins[i] = o;
                for c in impulse_cells(o, imp.radius_m) {
                    grid[c][i >> 6] |= 1u64 << (i & 63);
                }
            }
            let inv = [0.0, 0.01, 0.25, 1e18][(turn / 4) % 4];
            let (tests, full) = apply_swept_impulses(&grid, &slots, &origins, &positions, inv, &mut result);
            assert!(full >= 1);
            for (&p, got) in positions.iter().zip(&result) {
                expected_tests += grid[impulse_cell_of(p)].iter().map(|w| w.count_ones() as usize).sum::<usize>();
                let mut sum = [0.0; 3];
                for imp in &slots {
                    if let Some(o) = impulse_origin_in(imp, [0; 2], 7) {
                        sum = v3_add(sum, eval_spell_impulse_delta(imp, o, p, inv));
                    }
                }
                assert_eq!(got.map(f32::to_bits), sum.map(canon_zero_f32).map(f32::to_bits));
                assert!(got.iter().all(|x| x.is_finite()));
            }
            assert_eq!(tests, expected_tests);
        }
        slots[0].dir_or_axis = [f32::MAX; 3];
        assert_eq!(impulse_origin_in(&slots[0], [0; 2], 7), None);
    }

    #[test]
    fn g18_inclusive_spans_reverse_depth_and_offscreen_extremes_match_all_tiles() {
        let mut rng = SplitMix64::new(0x18_7001);
        let mut decal = MlDecalUboVec4::default();
        let mut light = MlLightUboVec4::default();
        for _ in 0..128 {
            let mut make = || {
                let x = rng.f32_range(-5.0, 20.0);
                let y = rng.f32_range(-5.0, 12.0);
                (
                    [x, y, x + rng.f32_range(0.0, 5.0), y + rng.f32_range(0.0, 5.0)],
                    [rng.f32_range(0.0, 0.5), rng.f32_range(0.5, 1.0)],
                )
            };
            let mut ds = core::array::from_fn(|_| make());
            ds[31] = ([f32::MIN, f32::MIN, f32::MAX, f32::MAX], [0.0, 1.0]);
            ds[32] = ([4.0, 4.0, 4.0, 4.0], [0.5, 0.5]);
            ds[63] = ([4.0f32.next_up(), 0.0, 16.0, 8.0], [0.0, 0.5]);
            let ls = core::array::from_fn(|i| ds[63 - i]);
            let bounds = core::array::from_fn(|t| match t % 4 {
                0 => [0.0, 0.0],
                1 => [0.0, 0.5],
                2 => [1.0, 1.0],
                _ => [0.25, 0.75],
            });
            let (active, _) = pack_ml_decal_light_ubos(&ds, &ls, &bounds, &mut decal, &mut light);
            assert_eq!(active, 96);
            for (t, &[lo, hi]) in bounds.iter().enumerate() {
                let (x, y) = ((t % 16) as f32, (t / 16) as f32);
                let hit = |(p, z): ([f32; 4], [f32; 2])| {
                    hi > 0.0 && x + 1.0 >= p[0] && x <= p[2] && y + 1.0 >= p[1] && y <= p[3] && hi >= z[0] && lo <= z[1]
                };
                for (i, &d) in ds.iter().enumerate() {
                    let w = decal.tiles[t / 2][2 * (t % 2) + i / 32];
                    assert_eq!((w >> (i % 32)) & 1, u32::from(hit(d)));
                }
                for (i, &l) in ls.iter().enumerate() {
                    let w = light.masks[t / 16][(t / 4) % 4];
                    assert_eq!((w >> (8 * (t % 4) + i)) & 1, u32::from(hit(l)));
                }
            }
        }
        assert!(ml_span([f32::NAN; 4]).is_none());
        assert!(ml_span([2.0, 0.0, 1.0, 1.0]).is_none());
    }

    #[test]
    fn g18_palette_all_signed_codes_are_exact() {
        let packet = RcPacket::new();
        let colors = rc_palette(&packet);
        for code in i8::MIN..=i8::MAX {
            for dir in 0..RC_DIRS {
                let v = ((f32::from(code) * (8.0 / 127.0)).abs() * 0.25).clamp(0.1, 1.0);
                let [r, g, b] = eval_rc_sky_radiance(rc_ray_points(53, 0.5, dir).0, v);
                assert_eq!(colors[usize::from(code.unsigned_abs()).min(64)][dir], pack_rgb9e5(r, g, b));
            }
        }
    }

    #[test]
    fn g18_per_sample_masks_never_hide_contacts_at_rounding_or_clamp_edges() {
        let packet = RcPacket::new();
        let colors = rc_palette(&packet);
        let mut samples = [RcAxes::EMPTY; 32];
        let mut rng = SplitMix64::new(0x18_9002);
        let byte: Vec<_> = (0..32 * 4096).map(|_| rng.next_u32() as i8).collect();
        let mut grid = [0; 2048];
        let mut paths = [0; 3];
        for turn in 0..512 {
            let tile = match turn % 6 {
                0 => 0,
                1 => RC_TILES - 1,
                2 => RC_TILES_W - 1,
                3 => RC_TILES - RC_TILES_W,
                _ => rng.next_u32() as usize % RC_TILES,
            };
            let depth = match turn % 7 {
                0 => f32::MIN_POSITIVE,
                1 => 1.0,
                2 => 1.0f32.next_up(),
                _ => rng.f32_range(0.0, 1.0),
            };
            let p = rc_center(tile, depth);
            let n = [0, 1, 2, 3, 8, 32][(turn / 6) % 6];
            let occ: Vec<_> = (0..n)
                .map(|i| {
                    let point = (i + turn) % 32;
                    let mut pos = rc_ray_points(tile, depth, point / 4).1[point % 4];
                    let radius = match turn % 5 {
                        0 => 0.0,
                        1 => f32::MIN_POSITIVE,
                        _ => rng.f32_range(0.1, 8.0),
                    };
                    let k = i % 3;
                    pos[k] += if i & 1 == 0 { radius } else { -radius };
                    pos[k] = match turn % 3 {
                        0 => pos[k].next_up(),
                        1 => pos[k].next_down(),
                        _ => pos[k],
                    };
                    DynamicOccluder { pos, prev_pos: [0.0; 3], radius, mdf_slot: i as u16 }
                })
                .collect();
            update_coarse_mdf_hash_v2(&mut grid, &occ).unwrap();
            let axes = RcAxes::build(&packet, &occ, &mut samples, &mut 0);
            let candidates = axes.candidates(p);
            let (words, clear) =
                rc_byte_tile(tile, depth, &packet, &colors, &axes, &samples, &grid, &occ, &byte, &mut 0);
            paths[if clear {
                0
            } else if depth > 1.0 || candidates.count_ones() > 2 {
                2
            } else {
                1
            }] += 1;
            for dir in 0..RC_DIRS {
                let (ray, q) = rc_ray_points(tile, depth, dir);
                let mut nearest = 8.0f32;
                for (step, point) in q.into_iter().enumerate() {
                    for (i, o) in occ.iter().enumerate() {
                        if let Some(t) = o.texel(point) {
                            if depth <= 1.0 {
                                assert_ne!(candidates & (1 << i), 0);
                                assert_ne!(samples[i].candidates(p) & (1 << (dir * 4 + step)), 0);
                            }
                            nearest = nearest.min((f32::from(byte[t]) * (8.0 / 127.0)).abs());
                        }
                    }
                }
                let [r, g, b] = eval_rc_sky_radiance(ray, (nearest * 0.25).clamp(0.1, 1.0));
                assert_eq!(words[dir], pack_rgb9e5(r, g, b));
            }
        }
        assert!(paths.iter().all(|&n| n > 0), "{paths:?}");
    }

    #[test]
    fn g18_rebuild_clears_removed_shrunk_and_reused_slots_and_refuses_bad_bounds() {
        let mut grid = [0; 2048];
        let broad = DynamicOccluder { pos: [8.0; 3], prev_pos: [8.0; 3], radius: 8.0, mdf_slot: 0 };
        let narrow = DynamicOccluder { pos: [12.0; 3], radius: 1.0, ..broad };
        update_coarse_mdf_hash_v2(&mut grid, &[broad, broad]).unwrap();
        assert_eq!(grid[0], 3);
        update_coarse_mdf_hash_v2(&mut grid, &[narrow]).unwrap();
        assert_eq!(grid.iter().filter(|&&v| v != 0).count(), 1);
        assert_eq!(grid[0], 0);
        for bad in [
            DynamicOccluder { radius: -1.0, ..broad },
            DynamicOccluder { pos: [f32::NAN; 3], ..broad },
            DynamicOccluder { mdf_slot: 256, ..broad },
        ] {
            let before = grid;
            assert!(update_coarse_mdf_hash_v2(&mut grid, &[narrow, bad]).is_err());
            assert_eq!(grid, before);
        }
        update_coarse_mdf_hash_v2(&mut grid, &[]).unwrap();
        assert!(grid.iter().all(|&w| w == 0));
    }

    #[test]
    fn g18_output_digest_sees_one_changed_element() {
        let dv = vec![[1.0f32; 3]; 1024];
        let (decals, lights, hash) = (MlDecalUboVec4::default(), MlLightUboVec4::default(), [7u32; 2048]);
        let (active, radiance) = (vec![1u64; 900], vec![5u32; RC_TRACED * RC_DIRS]);
        let of = |dv: &[[f32; 3]], d: &MlDecalUboVec4, l: &MlLightUboVec4, h: &[u32; 2048], a: &[u64], r: &[u32]| {
            g18_output_digest(dv, d, l, h, a, r).finish()
        };
        let want = of(&dv, &decals, &lights, &hash, &active, &radiance);
        let (mut dv2, mut d2, mut l2, mut h2, mut a2, mut r2) =
            (dv.clone(), decals, lights, hash, active.clone(), radiance.clone());
        dv2[1023][2] = 1.000_000_1;
        d2.tiles[63][3] = 1;
        l2.masks[7][3] = 1;
        h2[2047] = 6;
        a2[899] = 0;
        r2[RC_TRACED * RC_DIRS - 1] = 4;
        for changed in [
            of(&dv2, &decals, &lights, &hash, &active, &radiance),
            of(&dv, &d2, &lights, &hash, &active, &radiance),
            of(&dv, &decals, &l2, &hash, &active, &radiance),
            of(&dv, &decals, &lights, &h2, &active, &radiance),
            of(&dv, &decals, &lights, &hash, &a2, &radiance),
            of(&dv, &decals, &lights, &hash, &active, &r2),
        ] {
            assert_ne!(changed, want);
        }
    }

    #[test]
    fn g15_instance_digest_sees_every_field() {
        let list = [SwarmInstancePrefix24::default(); 768];
        let of = |list: &[SwarmInstancePrefix24]| {
            let mut d = Digest::new();
            push_instances(&mut d, list);
            d.finish()
        };
        let changes: [fn(&mut SwarmInstancePrefix24); 7] = [
            |i| i.rel_pos[2] = 1e-6,
            |i| i.quat_s3 = 1,
            |i| i.scale_u16 = 1,
            |i| i.clip = 1,
            |i| i.flags = 1,
            |i| i.phase = 1,
            |i| i.tint = 1,
        ];
        for change in changes {
            let mut other = list;
            change(&mut other[767]);
            assert_ne!(of(&other), of(&list));
        }
    }

    #[test]
    fn g17_output_digest_sees_one_changed_element() {
        let out = G17Outputs {
            pos: vec![[1.0; 3]; 256],
            vel: vec![[1.0; 3]; 256],
            heights: vec![[9; 16_641]; 2],
            holes: vec![[0; 2048]; 2],
            blocks: vec![(0, 0); 13],
            crossings: 1,
            ccd_end: [0.0, 3.37, 0.0],
        };
        let want = out.digest().finish();
        let changes: [fn(&mut G17Outputs); 7] = [
            |o| o.pos[255][2] = 1.000_000_000_1,
            |o| o.vel[255][2] = 1.000_000_1,
            |o| o.heights[1][16_640] = 8,
            |o| o.holes[1][2047] = 1,
            |o| o.blocks[12].1 = 1,
            |o| o.crossings = 2,
            |o| o.ccd_end[1] = 3.3701,
        ];
        for change in changes {
            let mut other = out.clone();
            change(&mut other);
            assert_ne!(other.digest().finish(), want);
        }
    }

    #[test]
    fn g18_hi9_rgb9e5_rc_budget_and_hiz_sparse_tiles() {
        let rc_bytes = 1_038_090usize * 4;
        assert!(rc_bytes <= 5_767_168, "3.96 MiB <= 5.5 MiB");
        assert!(1_038_090usize * 8 > 5_767_168, "RGBA16F exceeds 5.5 MiB");
        // Verify RGB9E5 max clamping (no +Inf on HDR spike)
        let w = pack_rgb9e5(100_000.0, 100_000.0, 100_000.0);
        let u = unpack_rgb9e5(w);
        assert!(u[0].is_finite() && u[0] > 60_000.0);
    }

    #[test]
    fn g18_hi9_moving_occluder_zero_shadow_ghosts() {
        let mut grid = [0u32; 2048];
        let mut occ = [DynamicOccluder {
            pos: [12.0, 12.0, 12.0],
            prev_pos: [12.0, 12.0, 12.0],
            radius: 3.0,
            mdf_slot: 0,
        }];
        update_coarse_mdf_hash_v2(&mut grid, &occ).unwrap();
        let c_old = (1 * 8 + 1) * 16 + 1;
        assert_eq!(grid[c_old], 1);
        // Move occluder to [44, 12, 44] -> dirty-cell eviction clears c_old cleanly (0 ghosts!)
        occ[0].prev_pos = occ[0].pos;
        occ[0].pos = [44.0, 12.0, 44.0];
        update_coarse_mdf_hash_v2(&mut grid, &occ).unwrap();
        let c_new = (5 * 8 + 1) * 16 + 5;
        assert_eq!(grid[c_old], 0, "moving occluder left shadow ghost at old cell!");
        assert_eq!(grid[c_new], 1);
    }

    #[test]
    fn g18_kernel_gates_and_determinism() {
        let a = run_g18();
        let b = run_g18();
        assert_eq!(a.digest, b.digest);
        assert_kernel_passes(&a);
    }

    // ---- Cross-Cutting ABI & Hygiene Contract ----

    #[test]
    fn abi_proofs_and_run_by_id_contract() {
        assert!(abi_proof_count() >= 16);
        let all = run_all();
        assert_eq!(all.len(), 5);
        for (idx, id) in ["G14", "G15", "G16", "G17", "G18"].iter().enumerate() {
            assert_eq!(all[idx].id, *id);
            assert_kernel_passes(&all[idx]);
            let single = run_by_id(id).unwrap();
            assert_eq!(single.digest, all[idx].digest);
        }
        assert!(run_by_id("UNKNOWN").is_none());
    }
}
