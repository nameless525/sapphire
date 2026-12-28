// OpsStudioCore v2 — Motion UI, Springs, Virtual Scroll, Atlas Batching, Spatial Focus & .sloc v3.1 VM (O1–O5)
// Exclusive submodule for designs/tools/ops_studio_core_v2.rs (100% safe std-only Rust).
// ZERO FMA, ZERO libm transcendentals, ZERO steady-state heap allocations inside timed v2 loops.

use crate::{
    black_box_u64, blake3_256, blake3_hash64, det_isqrt_u64, fnv1a64, measure_pair_us, measure_us,
    mix_u64, reduction_pct, KernelReport, SplitMix64,
};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::mem::{align_of, offset_of, size_of, size_of_val};

// ============================================================================
// Pure-Rust Zero-libm / Zero-FMA Deterministic Math Helpers
// ============================================================================

#[inline]
fn canon_f32(x: f32) -> f32 {
    if x == 0.0 {
        0.0
    } else {
        x
    }
}

#[inline]
fn det_abs_f32(x: f32) -> f32 {
    f32::from_bits(x.to_bits() & 0x7FFF_FFFF)
}

#[inline]
fn det_round_i32(x: f64) -> i32 {
    if x >= 0.0 {
        (x + 0.5) as i32
    } else {
        (x - 0.5) as i32
    }
}

/// Pure IEEE-754 bit-seed + 4 Newton-Raphson iterations in f64 (0 libm, 0 FMA, < 0.5 ULP in f32).
#[inline]
fn det_sqrt_f32(x: f32) -> f32 {
    if x <= 0.0 || !x.is_finite() {
        return 0.0;
    }
    let (xn, post_scale) = if x < 1.0e-30 {
        ((x as f64) * 16_777_216.0, 1.0 / 4096.0)
    } else {
        (x as f64, 1.0)
    };
    let bits = (xn as f32).to_bits();
    let seed_bits = (bits >> 1).wrapping_add(0x1FC0_0000);
    let mut y = f32::from_bits(seed_bits) as f64;
    if y <= 0.0 || !y.is_finite() {
        y = 1.0;
    }
    y = 0.5 * (y + xn / y);
    y = 0.5 * (y + xn / y);
    y = 0.5 * (y + xn / y);
    y = 0.5 * (y + xn / y);
    canon_f32((y * post_scale) as f32)
}

/// Cody-Waite base-2 reduction + degree-9 Horner polynomial in f64 (0 libm, 0 FMA, < 0.5 ULP in f32).
/// Strictly handles x <= 0.0; clamps x <= -87.0 to 0.0 to prevent f32 subnormals.
#[inline]
fn det_exp_neg_f32(x: f32) -> f32 {
    if !x.is_finite() || x <= -87.0 {
        return 0.0;
    }
    if x >= 0.0 {
        return 1.0;
    }
    const INV_LN2: f64 = 1.4426950408889634;
    const LN2_HI: f64 = 0.6931471805599453;
    const LN2_LO: f64 = 2.3190468138462996e-17;
    let xd = x as f64;
    let k = det_round_i32(xd * INV_LN2);
    let kf = k as f64;
    let r = (xd - kf * LN2_HI) - kf * LN2_LO;
    let poly = 1.0
        + r * (1.0
            + r * (0.5
                + r * ((1.0 / 6.0)
                    + r * ((1.0 / 24.0)
                        + r * ((1.0 / 120.0)
                            + r * ((1.0 / 720.0)
                                + r * ((1.0 / 5040.0)
                                    + r * ((1.0 / 40320.0) + r * (1.0 / 362880.0)))))))));
    let exp_bits = ((1023i64 + (k as i64)) as u64) << 52;
    let scale = f64::from_bits(exp_bits);
    let res = (poly * scale) as f32;
    if res < 1.1754944e-38 {
        0.0
    } else {
        canon_f32(res)
    }
}

/// Cody-Waite quarter-period reduction + degree-11/12 Horner polynomials in f64 (0 libm, 0 FMA).
#[inline]
fn det_sin_cos_f32(x: f32) -> (f32, f32) {
    if !x.is_finite() {
        return (0.0, 1.0);
    }
    const INV_HALF_PI: f64 = 0.6366197723675814;
    const HALF_PI_HI: f64 = 1.5707963267948966;
    const HALF_PI_LO: f64 = 6.123233995736766e-17;
    let xd = x as f64;
    let q = det_round_i32(xd * INV_HALF_PI);
    let qf = q as f64;
    let r = (xd - qf * HALF_PI_HI) - qf * HALF_PI_LO;
    let r2 = r * r;
    let s = r
        * (1.0
            + r2 * ((-1.0 / 6.0)
                + r2 * ((1.0 / 120.0)
                    + r2 * ((-1.0 / 5040.0)
                        + r2 * ((1.0 / 362880.0) + r2 * (-1.0 / 39916800.0))))));
    let c = 1.0
        + r2 * (-0.5
            + r2 * ((1.0 / 24.0)
                + r2 * ((-1.0 / 720.0)
                    + r2 * ((1.0 / 40320.0)
                        + r2 * ((-1.0 / 3628800.0) + r2 * (1.0 / 479001600.0))))));
    let (sv, cv) = match q & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    };
    (canon_f32(sv as f32), canon_f32(cv as f32))
}

// ============================================================================
// Locked ABI Data Layouts & Compile-Time Proofs (O1–O5)
// ============================================================================

pub const DIRTY_LAYOUT: u8 = 1 << 0;
pub const DIRTY_SUBTREE: u8 = 1 << 1;
pub const DIRTY_QUAD: u8 = 1 << 2;
pub const CONTAIN_LAYOUT: u8 = 1 << 0;
pub const OPAQUE_OCCLUDER: u8 = 1 << 1;

/// O1: Retained layout node metadata (16 B exact, align 4).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeRetainMeta16 {
    pub subtree_end: u16,
    pub parent: u16,
    pub dirty_flags: u8,
    pub contain_flags: u8,
    pub tile_min_x: u8,
    pub tile_min_y: u8,
    pub tile_max_x: u8,
    pub tile_max_y: u8,
    pub quad_start: u16,
    pub quad_count: u16,
    pub _reserved: u16, // zero
}

/// O1: 32x18 damage-rect tile mask (576 tiles = 9 x u64 = 72 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DamageTileMask72 {
    pub bits: [u64; 9],
}

/// O1: 16-pill occupancy grid: 64x32 coarse bitmask (256 B) + 16 exact i16 AABBs (128 B)
/// + 16 previous AABBs (128 B) + priorities/metadata (64 B) = 576 B exact.
/// It is persistent, not a stack temporary: `prev_aabb`, `prev_valid_mask` and `base_free`
/// (140 B) carry the hysteresis from one frame to the next.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct PillGrid576 {
    pub coarse: [u64; 32],
    pub placed_aabb: [[i16; 4]; 16],
    pub prev_aabb: [[i16; 4]; 16],
    pub priorities: [u16; 16],
    pub placed_ids: [u8; 16],
    pub placed_count: u16,
    pub overflow_count: u16,
    pub prev_valid_mask: u16,
    /// Sixteen 5-bit counters: frames in a row in which a nudged pill's own anchor slot was free.
    pub base_free: [u8; 10],
}

/// O1: Single slot in the 9-slot intrinsic text-measure cache (16 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextMeasureSlot16 {
    pub known_wh: u32,
    pub avail_wh: u32,
    pub text_sig: u32,
    pub out_wh: u32,
}

/// O2: 2x2 closed-form analytical spring transition matrix (16 B exact, align 4).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpringPresetMat16 {
    pub pp: f32,
    pub pv: f32,
    pub vp: f32,
    pub vv: f32,
}

/// O2: Single entry in the bounded 32-entry motion-graph scrub journal (16 B exact).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpringJournalEntry16 {
    pub tick: u32,
    pub pos: f32,
    pub vel: f32,
    pub target: f32,
}

/// O2: Bounded 32-entry fixed ring journal per motion graph (512 B exact, zero heap leak).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug)]
pub struct SpringJournal32 {
    pub entries: [SpringJournalEntry16; 32],
}

/// O2: Recycled virtualized scroll row descriptor (16 B exact, align 4).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisibleRow16 {
    pub row_id: u32,
    pub item_identity: u32,
    pub local_y_q2: i16,
    pub height_px: u16,
    pub slot_flags: u16,
    pub sticky_group: u16,
}

/// O3: Canonical Single-SSBO UI quad instance (24 B exact, align 4).
/// Frozen ABI order: pos_q2_xy(0), size_q2_wh(4), color_rgba8(8), payload_a(12), payload_b(16), selector(20).
/// Selector layout: `prim:4 | clip:8 | xform:10 | flags:10`; the flags are `UI_FLAG_*`.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiQuadInstance24 {
    pub pos_q2_xy: u32,
    pub size_q2_wh: u32,
    pub color_rgba8: u32,
    pub payload_a: u32,
    pub payload_b: u32,
    pub selector: u32,
}

/// O3: Canonical WGSL std140-legal 64 B UI frame header (4 x 16 B, align 16, zero u16 scalars).
/// - `color_rows_origin_pw[0..3].xyz`: pre-multiplied `M_gamut * M_daltonize` 3x3 rows. `M_gamut` is the
///   identity for SDR, scRGB and EDR, whose surfaces have BT.709 primaries, and `M_bt2087` for HDR10-PQ only
/// - `color_rows_origin_pw[0..3].w`:   `(origin_x_px, origin_y_px, paper_white_scale)`
/// - `ctrl[0]`: `page_base`
/// - `ctrl[1]`: `glyph_stride:u8 | (glyph_height:u8 << 8) | (zone_c_width_shift:u8 << 16) | (hdr_output_mode:u4 << 24) | (map_layout_flags:u4 << 28)`
/// - `ctrl[2]`: `(zone_b_bytes >> 10):u16 | ((zone_c_bytes >> 10):u16 << 16)`
/// - `ctrl[3]`: `a_overflow_z_max:u16 | (zone_c_x:u16 << 16)`
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct UiHeader64 {
    pub color_rows_origin_pw: [[f32; 4]; 3],
    pub ctrl: [u32; 4],
}

/// O3: Legal WebGPU 256 B-aligned copy_buffer_to_texture upload band (16 B exact, align 4).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UploadBand16 {
    pub dst_x: u16,
    pub dst_y: u16,
    pub width: u16,
    pub height: u16,
    pub row_pitch: u32,
    pub src_offset: u32,
}

/// O4: Spatial focus graph node (24 B exact, align 4).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusNode24 {
    pub node_id: u32,
    pub bounds_q2: [i16; 4],
    pub nav_neighbors: [u16; 4],
    pub scope_id: u16,
    pub flags: u16,
}

/// O4: CommonUI-style FocusScope stack entry (8 B exact, align 2).
#[repr(C, align(2))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusScopeEntry8 {
    pub scope_id: u16,
    pub mode: u16,
    pub last_focus: u16,
    pub flags: u16,
}

/// O5: 16-bit .sloc v3.1 ICU MF2 bytecode instruction `[op:4 | imm:12]` (2 B exact, align 2).
#[repr(C, align(2))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocOp16(pub u16);

/// O5: Atlas-independent shaping cache key (16 B exact, align 8).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeRunKey16 {
    pub text_hash64: u64,
    pub font_style_px: u32,
    pub locale_script: u16,
    pub max_width_px: u16,
}

/// O5: Directory entry inside DetachedCaptionSlab8K (16 B exact, align 4).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptionDirEntry16 {
    pub caption_id: u32,
    pub offset: u16,
    pub stored_len: u16,
    pub raw_len: u16,
    pub flags: u16,
    pub locale_epoch: u32,
}

/// O5: Self-contained 8,192 B non-expanding detached caption slab (0 locale-bank pointers).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct DetachedCaptionSlab8K {
    pub dir: [CaptionDirEntry16; 64],
    pub pool: [u8; 7168],
}

const _: () = {
    assert!(size_of::<NodeRetainMeta16>() == 16);
    assert!(align_of::<NodeRetainMeta16>() == 4);
    assert!(size_of::<DamageTileMask72>() == 72);
    assert!(align_of::<DamageTileMask72>() == 8);
    assert!(size_of::<PillGrid576>() == 576);
    assert!(align_of::<PillGrid576>() == 8);
    assert!(size_of::<TextMeasureSlot16>() == 16);
    assert!(size_of::<SpringPresetMat16>() == 16);
    assert!(align_of::<SpringPresetMat16>() == 4);
    assert!(size_of::<SpringJournalEntry16>() == 16);
    assert!(size_of::<SpringJournal32>() == 512);
    assert!(size_of::<VisibleRow16>() == 16);
    assert!(align_of::<VisibleRow16>() == 4);
    assert!(size_of::<UiQuadInstance24>() == 24);
    assert!(align_of::<UiQuadInstance24>() == 4);
    assert!(offset_of!(UiQuadInstance24, pos_q2_xy) == 0);
    assert!(offset_of!(UiQuadInstance24, size_q2_wh) == 4);
    assert!(offset_of!(UiQuadInstance24, color_rgba8) == 8);
    assert!(offset_of!(UiQuadInstance24, payload_a) == 12);
    assert!(offset_of!(UiQuadInstance24, payload_b) == 16);
    assert!(offset_of!(UiQuadInstance24, selector) == 20);
    assert!(size_of::<UiHeader64>() == 64);
    assert!(align_of::<UiHeader64>() == 16);
    assert!(offset_of!(UiHeader64, color_rows_origin_pw) == 0);
    assert!(offset_of!(UiHeader64, ctrl) == 48);
    assert!(size_of::<UploadBand16>() == 16);
    assert!(align_of::<UploadBand16>() == 4);
    assert!(size_of::<FocusNode24>() == 24);
    assert!(align_of::<FocusNode24>() == 4);
    assert!(size_of::<FocusScopeEntry8>() == 8);
    assert!(align_of::<FocusScopeEntry8>() == 2);
    assert!(size_of::<LocOp16>() == 2);
    assert!(align_of::<LocOp16>() == 2);
    assert!(size_of::<ShapeRunKey16>() == 16);
    assert!(align_of::<ShapeRunKey16>() == 8);
    assert!(size_of::<CaptionDirEntry16>() == 16);
    assert!(align_of::<CaptionDirEntry16>() == 4);
    assert!(size_of::<DetachedCaptionSlab8K>() == 8192);
    assert!(align_of::<DetachedCaptionSlab8K>() == 16);
};

pub fn check_abi_layouts() {
    assert_eq!(size_of::<NodeRetainMeta16>(), 16);
    assert_eq!(size_of::<DamageTileMask72>(), 72);
    assert_eq!(size_of::<PillGrid576>(), 576);
    assert_eq!(size_of::<TextMeasureSlot16>(), 16);
    assert_eq!(size_of::<SpringPresetMat16>(), 16);
    assert_eq!(size_of::<SpringJournal32>(), 512);
    assert_eq!(size_of::<VisibleRow16>(), 16);
    assert_eq!(size_of::<UiQuadInstance24>(), 24);
    assert_eq!(offset_of!(UiQuadInstance24, payload_a), 12);
    assert_eq!(offset_of!(UiQuadInstance24, selector), 20);
    assert_eq!(size_of::<UiHeader64>(), 64);
    assert_eq!(offset_of!(UiHeader64, ctrl), 48);
    assert_eq!(size_of::<UploadBand16>(), 16);
    assert_eq!(size_of::<FocusNode24>(), 24);
    assert_eq!(size_of::<FocusScopeEntry8>(), 8);
    assert_eq!(size_of::<LocOp16>(), 2);
    assert_eq!(size_of::<ShapeRunKey16>(), 16);
    assert_eq!(size_of::<CaptionDirEntry16>(), 16);
    assert_eq!(size_of::<DetachedCaptionSlab8K>(), 8192);
}

// ============================================================================
// O1: Retained Dirty Layout + 9-Slot Text Cache + 32x18 Damage Cull + 16-Pill Solver
// ============================================================================

const O1_NODES: usize = 2048;
const O1_PANELS: usize = 32;
const O1_PANEL_SIZE: usize = 63; // 1 root + 32 * 63 = 2017 (+ 31 tail leaves = 2048)
const O1_SCREEN_W: i16 = 1920;
const O1_SCREEN_H: i16 = 1080;
const O1_TILE_W: i16 = 60; // 1920 / 32 = 60
const O1_TILE_H: i16 = 60; // 1080 / 18 = 60

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LayoutRect {
    x: i16,
    y: i16,
    w: i16,
    h: i16,
}

#[derive(Clone, Copy, Debug, Default)]
struct WidgetSpec {
    base_x: i16,
    base_y: i16,
    pref_w: i16,
    pref_h: i16,
    text_len: u16,
    font_px: u16,
    kind: u8, // 0=container, 1=row, 2=text_leaf, 3=bar_leaf
}

#[derive(Clone, Copy, Debug)]
struct TextMeasureCache9 {
    slots: [TextMeasureSlot16; 9],
    cursor: u8,
}

impl Default for TextMeasureCache9 {
    fn default() -> Self {
        Self {
            slots: [TextMeasureSlot16::default(); 9],
            cursor: 0,
        }
    }
}

impl TextMeasureCache9 {
    #[inline]
    fn measure_cached(
        &mut self,
        known_wh: u32,
        avail_wh: u32,
        text_len: u16,
        font_px: u16,
        work_counter: &mut u64,
    ) -> (i16, i16) {
        debug_assert!(font_px < 0x8000);
        let sig = ((text_len as u32) << 16) | ((font_px as u32) << 1) | 1;
        for slot in &self.slots {
            if slot.text_sig == sig && slot.known_wh == known_wh && slot.avail_wh == avail_wh {
                return ((slot.out_wh >> 16) as i16, (slot.out_wh & 0xFFFF) as i16);
            }
        }
        let (w, h) = measure_text_uncached(avail_wh, text_len, font_px, work_counter);
        let idx = self.cursor as usize;
        self.slots[idx] = TextMeasureSlot16 {
            known_wh,
            avail_wh,
            text_sig: sig,
            out_wh: (((w as u16) as u32) << 16) | ((h as u16) as u32),
        };
        self.cursor = if self.cursor + 1 >= 9 {
            0
        } else {
            self.cursor + 1
        };
        (w, h)
    }
}

/// Deterministic glyph-run text wrap measure (honest intrinsic measure cost).
#[inline]
fn measure_text_uncached(
    avail_wh: u32,
    text_len: u16,
    font_px: u16,
    work_counter: &mut u64,
) -> (i16, i16) {
    let avail_w = ((avail_wh >> 16) as i32).max(32);
    let glyph_w = ((font_px as i32) * 6 / 10).max(6);
    let line_h = ((font_px as i32) * 13 / 10).max(12);
    let mut line_w = 0i32;
    let mut max_w = 0i32;
    let mut lines = 1i32;
    let chars = text_len as i32;
    let mut i = 0i32;
    while i < chars {
        let adv = glyph_w + ((i & 3) == 0) as i32;
        if line_w + adv > avail_w && line_w > 0 {
            if line_w > max_w {
                max_w = line_w;
            }
            line_w = adv;
            lines += 1;
        } else {
            line_w += adv;
        }
        i += 1;
    }
    if line_w > max_w {
        max_w = line_w;
    }
    *work_counter += 1;
    (max_w.min(avail_w) as i16, (lines * line_h).min(240) as i16)
}

/// Damage tiles a rect touches: min_x, min_y, max_x, max_y, all inclusive.
#[inline]
fn rect_tiles(r: LayoutRect) -> [u8; 4] {
    let last = |v: i16, n: i16| v.saturating_add(n).saturating_sub(1).max(0);
    [
        (r.x.max(0) / O1_TILE_W).min(31) as u8,
        (r.y.max(0) / O1_TILE_H).min(17) as u8,
        (last(r.x, r.w) / O1_TILE_W).min(31) as u8,
        (last(r.y, r.h) / O1_TILE_H).min(17) as u8,
    ]
}

impl DamageTileMask72 {
    #[inline]
    fn clear(&mut self) {
        self.bits = [0u64; 9];
    }

    #[inline]
    fn mark_rect(&mut self, r: LayoutRect) {
        let min_x = (r.x.max(0) / O1_TILE_W).clamp(0, 31) as usize;
        let max_x = ((r.x.saturating_add(r.w).saturating_sub(1)).max(0) / O1_TILE_W).clamp(0, 31)
            as usize;
        let min_y = (r.y.max(0) / O1_TILE_H).clamp(0, 17) as usize;
        let max_y = ((r.y.saturating_add(r.h).saturating_sub(1)).max(0) / O1_TILE_H).clamp(0, 17)
            as usize;
        for ty in min_y..=max_y {
            for tx in min_x..=max_x {
                let idx = ty * 32 + tx;
                self.bits[idx >> 6] |= 1u64 << (idx & 63);
            }
        }
    }

    #[inline]
    fn intersects_tiles(&self, min_x: u8, min_y: u8, max_x: u8, max_y: u8) -> bool {
        for ty in (min_y as usize)..=(max_y as usize) {
            let row_base = ty * 32;
            let x0 = min_x as usize;
            let x1 = max_x as usize;
            let start_bit = row_base + x0;
            let word_idx = start_bit >> 6;
            let shift = start_bit & 63;
            let count = (x1 - x0 + 1) as u32;
            let mask = if count >= 64 {
                u64::MAX
            } else {
                ((1u64 << count) - 1) << shift
            };
            if (self.bits[word_idx] & mask) != 0 {
                return true;
            }
        }
        false
    }
}

#[inline]
fn aabb_overlap(a: [i16; 4], b: [i16; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

impl Default for PillGrid576 {
    fn default() -> Self {
        Self {
            coarse: [0u64; 32],
            placed_aabb: [[0; 4]; 16],
            prev_aabb: [[0; 4]; 16],
            priorities: [0; 16],
            placed_ids: [0; 16],
            placed_count: 0,
            overflow_count: 0,
            prev_valid_mask: 0,
            base_free: [0; 10],
        }
    }
}

/// A nudged pill goes back to its anchor slot after the slot was free for this many frames.
const PILL_RETURN_FRAMES: u16 = 30;

impl PillGrid576 {
    #[inline]
    fn base_free_frames(&self, i: usize) -> u16 {
        let (byte, shift) = (i * 5 / 8, i * 5 % 8);
        let hi = self.base_free.get(byte + 1).copied().unwrap_or(0);
        (u16::from_le_bytes([self.base_free[byte], hi]) >> shift) & 31
    }

    #[inline]
    fn set_base_free_frames(&mut self, i: usize, n: u16) {
        let (byte, shift) = (i * 5 / 8, i * 5 % 8);
        let hi = self.base_free.get(byte + 1).copied().unwrap_or(0);
        let word = u16::from_le_bytes([self.base_free[byte], hi]) & !(31 << shift) | n.min(31) << shift;
        let [lo, hi] = word.to_le_bytes();
        self.base_free[byte] = lo;
        if byte + 1 < self.base_free.len() {
            self.base_free[byte + 1] = hi;
        }
    }

    fn reset_frame(&mut self) {
        self.coarse = [0u64; 32];
        self.placed_count = 0;
        self.overflow_count = 0;
    }

    #[inline]
    fn coarse_cells(aabb: [i16; 4], vw: i16, vh: i16) -> (usize, usize, usize, usize) {
        let cx0 = (((aabb[0].max(0) as i32) * 64) / (vw as i32)).clamp(0, 63) as usize;
        let cx1 = (((aabb[2].saturating_sub(1).max(0) as i32) * 64) / (vw as i32)).clamp(0, 63)
            as usize;
        let cy0 = (((aabb[1].max(0) as i32) * 32) / (vh as i32)).clamp(0, 31) as usize;
        let cy1 = (((aabb[3].saturating_sub(1).max(0) as i32) * 32) / (vh as i32)).clamp(0, 31)
            as usize;
        (cx0, cx1, cy0, cy1)
    }

    #[inline]
    fn coarse_hit(&self, cx0: usize, cx1: usize, cy0: usize, cy1: usize) -> bool {
        let count = (cx1 - cx0 + 1) as u32;
        let mask = if count >= 64 {
            u64::MAX
        } else {
            ((1u64 << count) - 1) << cx0
        };
        for row in cy0..=cy1 {
            if (self.coarse[row] & mask) != 0 {
                return true;
            }
        }
        false
    }

    #[inline]
    fn coarse_mark(&mut self, cx0: usize, cx1: usize, cy0: usize, cy1: usize) {
        let count = (cx1 - cx0 + 1) as u32;
        let mask = if count >= 64 {
            u64::MAX
        } else {
            ((1u64 << count) - 1) << cx0
        };
        for row in cy0..=cy1 {
            self.coarse[row] |= mask;
        }
    }

    /// True when `cand` overlaps no pill placed so far this frame.
    #[inline]
    fn is_free(&self, cand: [i16; 4], vw: i16, vh: i16, work: &mut u64) -> bool {
        let (cx0, cx1, cy0, cy1) = Self::coarse_cells(cand, vw, vh);
        *work += 1;
        if self.coarse_hit(cx0, cx1, cy0, cy1) {
            for p in &self.placed_aabb[..self.placed_count as usize] {
                *work += 1;
                if aabb_overlap(cand, *p) {
                    return false;
                }
            }
        }
        true
    }

    #[inline]
    fn try_place_candidate(
        &mut self,
        idx_u8: u8,
        cand: [i16; 4],
        priority: u16,
        vw: i16,
        vh: i16,
        work: &mut u64,
    ) -> bool {
        if !self.is_free(cand, vw, vh, work) {
            return false;
        }
        let (cx0, cx1, cy0, cy1) = Self::coarse_cells(cand, vw, vh);
        let slot = self.placed_count as usize;
        self.placed_aabb[slot] = cand;
        self.prev_aabb[idx_u8 as usize] = cand;
        self.priorities[slot] = priority;
        self.placed_ids[slot] = idx_u8;
        self.placed_count += 1;
        self.coarse_mark(cx0, cx1, cy0, cy1);
        true
    }

    /// Pixel-exact 16-pill placement with 64x32 coarse broadphase, prev_aabb hysteresis (#0),
    /// and exact i16 AABB collision check.
    fn solve_16(
        &mut self,
        desired: &[[i16; 4]; 16],
        priorities: &[u16; 16],
        vw: i16,
        vh: i16,
        work: &mut u64,
    ) -> usize {
        self.reset_frame();
        let mut order = [0u8; 16];
        for i in 0..16 {
            order[i] = i as u8;
        }
        for i in 1..16 {
            let key = order[i];
            let kp = priorities[key as usize];
            let mut j = i;
            while j > 0 && priorities[order[j - 1] as usize] < kp {
                order[j] = order[j - 1];
                j -= 1;
            }
            order[j] = key;
        }

        const NUDGES: [(i16, i16); 9] = [
            (0, 0),
            (0, -40),
            (0, 40),
            (0, -80),
            (0, 80),
            (-160, 0),
            (160, 0),
            (-160, -40),
            (160, 40),
        ];
        const HYST_BAND_PX: i16 = 12;
        let prev_mask = self.prev_valid_mask;
        let mut next_mask = 0u16;

        for &idx_u8 in &order {
            let idx = idx_u8 as usize;
            let base = desired[idx];
            let w = base[2] - base[0];
            let h = base[3] - base[1];
            let mut placed = false;

            // Candidate #0: hysteresis — keep previous frame's placement (including valid nudge slots!)
            // when the anchor stays within the nudge+hysteresis envelope and the old slot is still collision-free.
            // A nudged pill leaves that slot once its own anchor slot was free for PILL_RETURN_FRAMES frames.
            let (bx, by) = (base[0].clamp(0, vw - w), base[1].clamp(0, vh - h));
            let home = [bx, by, bx + w, by + h];
            let nudged = (prev_mask & (1u16 << idx)) != 0
                && ((self.prev_aabb[idx][0] - bx).abs() > HYST_BAND_PX
                    || (self.prev_aabb[idx][1] - by).abs() > HYST_BAND_PX);
            let free_for = if nudged && self.is_free(home, vw, vh, work) {
                self.base_free_frames(idx) + 1
            } else {
                0
            };
            let go_home = free_for >= PILL_RETURN_FRAMES;
            self.set_base_free_frames(idx, if go_home { 0 } else { free_for });
            if !go_home && (prev_mask & (1u16 << idx)) != 0 {
                let prev = self.prev_aabb[idx];
                let pw = prev[2] - prev[0];
                let ph = prev[3] - prev[1];
                if pw == w
                    && ph == h
                    && (prev[0] - base[0]).abs() <= 160 + HYST_BAND_PX
                    && (prev[1] - base[1]).abs() <= 80 + HYST_BAND_PX
                    && prev[0] >= 0
                    && prev[1] >= 0
                    && prev[2] <= vw
                    && prev[3] <= vh
                {
                    if self.try_place_candidate(idx_u8, prev, priorities[idx], vw, vh, work) {
                        next_mask |= 1u16 << idx;
                        placed = true;
                    }
                }
            }

            if !placed {
                for &(dx, dy) in &NUDGES {
                    let x0 = (base[0].saturating_add(dx)).clamp(0, vw - w);
                    let y0 = (base[1].saturating_add(dy)).clamp(0, vh - h);
                    let cand = [x0, y0, x0 + w, y0 + h];
                    if self.try_place_candidate(idx_u8, cand, priorities[idx], vw, vh, work) {
                        next_mask |= 1u16 << idx;
                        placed = true;
                        break;
                    }
                }
            }
            if !placed {
                self.overflow_count += 1;
            }
        }
        self.prev_valid_mask = next_mask;
        self.placed_count as usize
    }
}

fn solve_pills_naive(
    desired: &[[i16; 4]; 16],
    priorities: &[u16; 16],
    vw: i16,
    vh: i16,
    out: &mut [[i16; 4]; 16],
    work: &mut u64,
) -> usize {
    let mut order = [0u8; 16];
    for i in 0..16 {
        order[i] = i as u8;
    }
    for i in 1..16 {
        let key = order[i];
        let kp = priorities[key as usize];
        let mut j = i;
        while j > 0 && priorities[order[j - 1] as usize] < kp {
            order[j] = order[j - 1];
            j -= 1;
        }
        order[j] = key;
    }
    const NUDGES: [(i16, i16); 9] = [
        (0, 0),
        (0, -40),
        (0, 40),
        (0, -80),
        (0, 80),
        (-160, 0),
        (160, 0),
        (-160, -40),
        (160, 40),
    ];
    let mut placed_count = 0usize;
    for &idx_u8 in &order {
        let idx = idx_u8 as usize;
        let base = desired[idx];
        let w = base[2] - base[0];
        let h = base[3] - base[1];
        for &(dx, dy) in &NUDGES {
            let x0 = (base[0].saturating_add(dx)).clamp(0, vw - w);
            let y0 = (base[1].saturating_add(dy)).clamp(0, vh - h);
            let cand = [x0, y0, x0 + w, y0 + h];
            let mut collides = false;
            for p in 0..placed_count {
                *work += 1;
                if aabb_overlap(cand, out[p]) {
                    collides = true;
                    break;
                }
            }
            if !collides {
                out[placed_count] = cand;
                placed_count += 1;
                break;
            }
        }
    }
    placed_count
}

#[derive(Clone)]
struct O1TreeFixture {
    meta: Vec<NodeRetainMeta16>,
    specs: Vec<WidgetSpec>,
    rects: Vec<LayoutRect>,
    quads: Vec<UiQuadInstance24>,
    text_caches: Vec<TextMeasureCache9>,
    dirty_l1: u32,
    dirty_l0: [u64; 32],
    occluders: Vec<u16>, // painter indices of opaque nodes, at most eight
}

impl O1TreeFixture {
    fn build(seed: u64) -> Self {
        let mut rng = SplitMix64::new(seed);
        let mut meta = vec![NodeRetainMeta16::default(); O1_NODES];
        let mut specs = vec![WidgetSpec::default(); O1_NODES];
        let rects = vec![LayoutRect::default(); O1_NODES];
        let quads = vec![UiQuadInstance24::default(); O1_NODES];
        let text_caches = vec![TextMeasureCache9::default(); O1_NODES];

        // Node 0: root viewport
        meta[0] = NodeRetainMeta16 {
            subtree_end: O1_NODES as u16,
            parent: 0,
            dirty_flags: DIRTY_LAYOUT | DIRTY_SUBTREE | DIRTY_QUAD,
            contain_flags: 0,
            tile_min_x: 0,
            tile_min_y: 0,
            tile_max_x: 31,
            tile_max_y: 17,
            quad_start: 0,
            quad_count: 1,
            _reserved: 0,
        };
        specs[0] = WidgetSpec {
            base_x: 0,
            base_y: 0,
            pref_w: O1_SCREEN_W,
            pref_h: O1_SCREEN_H,
            text_len: 0,
            font_px: 16,
            kind: 0,
        };

        let mut cursor = 1usize;
        for p in 0..O1_PANELS {
            let panel_idx = cursor;
            let end = (panel_idx + O1_PANEL_SIZE).min(O1_NODES);
            let px = ((p % 8) as i16) * 235 + 12;
            let py = ((p / 8) as i16) * 260 + 12;
            let is_occluder = p == 0;
            meta[panel_idx] = NodeRetainMeta16 {
                subtree_end: end as u16,
                parent: 0,
                dirty_flags: DIRTY_LAYOUT | DIRTY_SUBTREE | DIRTY_QUAD,
                contain_flags: CONTAIN_LAYOUT | if is_occluder { OPAQUE_OCCLUDER } else { 0 },
                tile_min_x: 0,
                tile_min_y: 0,
                tile_max_x: 0,
                tile_max_y: 0,
                quad_start: panel_idx as u16,
                quad_count: 1,
                _reserved: 0,
            };
            specs[panel_idx] = WidgetSpec {
                base_x: px,
                base_y: py,
                pref_w: 224,
                pref_h: 244,
                text_len: 0,
                font_px: 16,
                kind: 0,
            };
            cursor += 1;
            // 7 rows of 8 children each = 56 + 6 extra = 62 descendants per panel (depth <= 3)
            let mut local = 0usize;
            for r in 0..7 {
                if cursor >= end {
                    break;
                }
                let row_idx = cursor;
                let row_end = (row_idx + 9).min(end);
                meta[row_idx] = NodeRetainMeta16 {
                    subtree_end: row_end as u16,
                    parent: panel_idx as u16,
                    dirty_flags: DIRTY_LAYOUT | DIRTY_SUBTREE | DIRTY_QUAD,
                    contain_flags: 0,
                    tile_min_x: 0,
                    tile_min_y: 0,
                    tile_max_x: 0,
                    tile_max_y: 0,
                    quad_start: row_idx as u16,
                    quad_count: 1,
                    _reserved: 0,
                };
                specs[row_idx] = WidgetSpec {
                    base_x: px + 4,
                    base_y: py + 4 + (r as i16) * 32,
                    pref_w: 216,
                    pref_h: 30,
                    text_len: 0,
                    font_px: 14,
                    kind: 1,
                };
                cursor += 1;
                let mut col = 0usize;
                while cursor < row_end {
                    let leaf_idx = cursor;
                    let is_text = (local & 1) == 0;
                    meta[leaf_idx] = NodeRetainMeta16 {
                        subtree_end: (leaf_idx + 1) as u16,
                        parent: row_idx as u16,
                        dirty_flags: DIRTY_LAYOUT | DIRTY_QUAD,
                        contain_flags: 0,
                        tile_min_x: 0,
                        tile_min_y: 0,
                        tile_max_x: 0,
                        tile_max_y: 0,
                        quad_start: leaf_idx as u16,
                        quad_count: 1,
                        _reserved: 0,
                    };
                    specs[leaf_idx] = WidgetSpec {
                        base_x: px + 6 + (col as i16) * 26,
                        base_y: py + 6 + (r as i16) * 32,
                        pref_w: 24 + (rng.next_u32() % 48) as i16,
                        pref_h: 22,
                        text_len: if is_text {
                            12 + (rng.next_u32() % 28) as u16
                        } else {
                            0
                        },
                        font_px: 14,
                        kind: if is_text { 2 } else { 3 },
                    };
                    cursor += 1;
                    col += 1;
                    local += 1;
                }
            }
            while cursor < end {
                let leaf_idx = cursor;
                meta[leaf_idx] = NodeRetainMeta16 {
                    subtree_end: (leaf_idx + 1) as u16,
                    parent: panel_idx as u16,
                    dirty_flags: DIRTY_LAYOUT | DIRTY_QUAD,
                    contain_flags: 0,
                    tile_min_x: 0,
                    tile_min_y: 0,
                    tile_max_x: 0,
                    tile_max_y: 0,
                    quad_start: leaf_idx as u16,
                    quad_count: 1,
                    _reserved: 0,
                };
                specs[leaf_idx] = WidgetSpec {
                    base_x: px + 8,
                    base_y: py + 228,
                    pref_w: 180,
                    pref_h: 14,
                    text_len: 16,
                    font_px: 12,
                    kind: 2,
                };
                cursor += 1;
            }
        }
        // Tail nodes under root (uncontained)
        while cursor < O1_NODES {
            let idx = cursor;
            meta[idx] = NodeRetainMeta16 {
                subtree_end: (idx + 1) as u16,
                parent: 0,
                dirty_flags: DIRTY_LAYOUT | DIRTY_QUAD,
                contain_flags: 0,
                tile_min_x: 0,
                tile_min_y: 0,
                tile_max_x: 0,
                tile_max_y: 0,
                quad_start: idx as u16,
                quad_count: 1,
                _reserved: 0,
            };
            specs[idx] = WidgetSpec {
                base_x: 16 + ((idx - 2017) as i16) * 4,
                base_y: 16 + ((idx - 2017) as i16) * 4,
                pref_w: 32,
                pref_h: 18,
                text_len: 10,
                font_px: 12,
                kind: 2,
            };
            cursor += 1;
        }

        let mut tree = Self {
            meta,
            specs,
            rects,
            quads,
            text_caches,
            dirty_l1: u32::MAX,
            dirty_l0: [u64::MAX; 32],
            occluders: vec![1],
        };
        let mut init_work = 0u64;
        tree.layout_full_oracle(&mut init_work);
        tree.dirty_l1 = 0;
        tree.dirty_l0 = [0u64; 32];
        for m in &mut tree.meta {
            m.dirty_flags = 0;
        }
        tree
    }

    #[inline]
    fn set_tiles(&mut self, idx: usize, t: [u8; 4]) {
        let m = &mut self.meta[idx];
        [m.tile_min_x, m.tile_min_y, m.tile_max_x, m.tile_max_y] = t;
    }

    /// The meta tiles of a node with children bound the whole subtree: children may overflow their parent.
    fn grow_tiles(&mut self, idx: usize, child: usize) {
        let c = self.meta[child];
        let m = &mut self.meta[idx];
        m.tile_min_x = m.tile_min_x.min(c.tile_min_x);
        m.tile_min_y = m.tile_min_y.min(c.tile_min_y);
        m.tile_max_x = m.tile_max_x.max(c.tile_max_x);
        m.tile_max_y = m.tile_max_y.max(c.tile_max_y);
    }

    /// Writes a node and damages its old and new rect when anything it draws changed.
    fn place(&mut self, idx: usize, r: LayoutRect, damage: &mut Option<&mut DamageTileMask72>) {
        let (old_r, old_q) = (self.rects[idx], self.quads[idx]);
        self.write_node_rect_and_quad(idx, r);
        if let Some(d) = damage {
            if old_r != r || self.quads[idx] != old_q {
                d.mark_rect(old_r);
                d.mark_rect(r);
            }
        }
    }

    #[inline]
    fn write_node_rect_and_quad(&mut self, idx: usize, r: LayoutRect) {
        self.rects[idx] = r;
        self.set_tiles(idx, rect_tiles(r));

        let spec = self.specs[idx];
        let x_q2 = r.x.saturating_mul(4);
        let y_q2 = r.y.saturating_mul(4);
        let w_q2 = (r.w.max(0) as u16).saturating_mul(4);
        let h_q2 = (r.h.max(0) as u16).saturating_mul(4);
        self.quads[idx] = UiQuadInstance24 {
            pos_q2_xy: (((x_q2 as u16) as u32) << 16) | ((y_q2 as u16) as u32),
            size_q2_wh: ((w_q2 as u32) << 16) | (h_q2 as u32),
            color_rgba8: 0xE8F0_FFFFu32.wrapping_add((spec.text_len as u32) << 8),
            payload_a: (spec.text_len as u32) | ((spec.font_px as u32) << 16),
            payload_b: idx as u32,
            selector: pack_ui_selector(
                if spec.kind == 2 { 4 } else { 1 },
                (idx & 0xFF) as u8,
                (idx & 0x3FF) as u16,
                0, // no aux handle, no 24-px cell
            ),
        };
    }

    /// Measure a widget using 3 distinct Flexbox probes (min-content, max-content, final avail_w).
    #[inline]
    fn measure_widget_size(&mut self, idx: usize, use_cache: bool, work: &mut u64) -> (i16, i16) {
        *work += 1;
        let spec = self.specs[idx];
        if spec.kind == 2 {
            // 3 distinct Flexbox intrinsic probes: min-content (32px), max-content (unbounded), final pref_w
            const AVAIL_MIN: u32 = (32u32 << 16) | 240u32;
            const AVAIL_MAX: u32 = (0xFFFFu32 << 16) | 240u32;
            let avail_final = (((spec.pref_w.max(64) as u16) as u32) << 16) | 240u32;
            if use_cache {
                let (min_w, _) = self.text_caches[idx].measure_cached(
                    1,
                    AVAIL_MIN,
                    spec.text_len,
                    spec.font_px,
                    work,
                );
                let (max_w, _) = self.text_caches[idx].measure_cached(
                    2,
                    AVAIL_MAX,
                    spec.text_len,
                    spec.font_px,
                    work,
                );
                let (fw, fh) = self.text_caches[idx].measure_cached(
                    0,
                    avail_final,
                    spec.text_len,
                    spec.font_px,
                    work,
                );
                (fw.clamp(min_w, max_w.max(min_w)), fh)
            } else {
                let (min_w, _) = measure_text_uncached(AVAIL_MIN, spec.text_len, spec.font_px, work);
                let (max_w, _) = measure_text_uncached(AVAIL_MAX, spec.text_len, spec.font_px, work);
                let (fw, fh) = measure_text_uncached(avail_final, spec.text_len, spec.font_px, work);
                (fw.clamp(min_w, max_w.max(min_w)), fh)
            }
        } else {
            (spec.pref_w, spec.pref_h)
        }
    }

    /// Reflow a single contained panel (rows stack vertically so wrapped text pushes later sibling rows!).
    fn reflow_panel(
        &mut self,
        panel_idx: usize,
        use_cache: bool,
        mut damage: Option<&mut DamageTileMask72>,
        work: &mut u64,
    ) {
        let panel_end = self.meta[panel_idx].subtree_end as usize;
        let ps = self.specs[panel_idx];
        let panel_rect = LayoutRect {
            x: ps.base_x,
            y: ps.base_y,
            w: ps.pref_w,
            h: ps.pref_h,
        };
        self.place(panel_idx, panel_rect, &mut damage);
        *work += 1;

        let mut cursor_y = ps.base_y + 4;
        let mut i = panel_idx + 1;
        while i < panel_end {
            let spec = self.specs[i];
            if spec.kind == 1 {
                // Row container: measure children, compute row height, and advance sibling cursor_y!
                let row_end = self.meta[i].subtree_end as usize;
                let mut row_h = spec.pref_h;
                let mut child_y = cursor_y + 2;
                let mut c = i + 1;
                while c < row_end {
                    let (cw, ch) = self.measure_widget_size(c, use_cache, work);
                    let cr = LayoutRect {
                        x: self.specs[c].base_x,
                        y: child_y,
                        w: cw,
                        h: ch,
                    };
                    self.place(c, cr, &mut damage);
                    if ch + 4 > row_h {
                        row_h = ch + 4;
                    }
                    c += 1;
                }
                let rr = LayoutRect {
                    x: spec.base_x,
                    y: cursor_y,
                    w: spec.pref_w,
                    h: row_h,
                };
                self.place(i, rr, &mut damage);
                for c in i + 1..row_end {
                    self.grow_tiles(i, c);
                }
                self.grow_tiles(panel_idx, i);
                cursor_y = cursor_y.saturating_add(row_h + 2);
                child_y = child_y.saturating_add(0);
                let _ = child_y;
                i = row_end;
            } else {
                let (lw, lh) = self.measure_widget_size(i, use_cache, work);
                let lr = LayoutRect {
                    x: spec.base_x,
                    y: cursor_y,
                    w: lw,
                    h: lh,
                };
                self.place(i, lr, &mut damage);
                self.grow_tiles(panel_idx, i);
                cursor_y = cursor_y.saturating_add(lh + 2);
                i += 1;
            }
        }
    }

    /// Oracle, not a baseline: full-tree layout and text pass (all 32 panels + tail), no cache, every quad.
    fn layout_full_oracle(&mut self, work: &mut u64) -> usize {
        let root_r = LayoutRect {
            x: 0,
            y: 0,
            w: O1_SCREEN_W,
            h: O1_SCREEN_H,
        };
        self.write_node_rect_and_quad(0, root_r);
        *work += 1;
        for p in 0..O1_PANELS {
            let panel_idx = 1 + p * O1_PANEL_SIZE;
            self.reflow_panel(panel_idx, false, None, work);
        }
        let tail_start = 1 + O1_PANELS * O1_PANEL_SIZE;
        for i in tail_start..O1_NODES {
            let (w, h) = self.measure_widget_size(i, false, work);
            let spec = self.specs[i];
            let r = LayoutRect {
                x: spec.base_x,
                y: spec.base_y,
                w,
                h,
            };
            self.write_node_rect_and_quad(i, r);
            *work += 1;
        }
        *work += O1_NODES as u64; // full-screen quad upload
        O1_NODES
    }

    /// Mark node dirty, halting upward bubble at first `CONTAIN_LAYOUT` ancestor (depth <= 3).
    /// Returns the topmost ancestor marked dirty (for unit-test containment verification).
    fn mark_dirty_v2(&mut self, mut node: usize) -> usize {
        let mut depth = 0usize;
        loop {
            let word = node >> 6;
            let bit = node & 63;
            self.dirty_l0[word] |= 1u64 << bit;
            self.dirty_l1 |= 1u32 << word;
            self.meta[node].dirty_flags |= if depth == 0 {
                DIRTY_LAYOUT | DIRTY_QUAD
            } else {
                DIRTY_SUBTREE
            };
            if (self.meta[node].contain_flags & CONTAIN_LAYOUT) != 0 || node == 0 {
                return node;
            }
            node = self.meta[node].parent as usize;
            depth += 1;
            if depth > 8 {
                return node;
            }
        }
    }

    fn hidden(&self, idx: usize) -> bool {
        let r = self.rects[idx];
        self.occluders.iter().any(|&o| {
            let o = o as usize;
            let c = self.rects[o];
            idx < o && r.x >= c.x && r.y >= c.y && r.x + r.w <= c.x + c.w && r.y + r.h <= c.y + c.h
        })
    }

    /// Oracle for the emitted list: every node that touches damage and is not hidden, in painter order.
    fn emitted_oracle(&self, damage: &DamageTileMask72) -> Vec<UiQuadInstance24> {
        (0..O1_NODES)
            .filter(|&i| {
                let [a, b, c, d] = rect_tiles(self.rects[i]);
                damage.intersects_tiles(a, b, c, d) && !self.hidden(i)
            })
            .map(|i| self.quads[i])
            .collect()
    }

    /// M6 at line 77: layout runs only when something is dirty, only dirty subtrees are measured again and
    /// taffy keeps nine measured sizes for each node (`sapphire_ui/src/tree.rs`, taffy `CACHE_SIZE = 9`).
    /// M6 then rebuilds and uploads the whole quad list. Only that last part differs from v2.
    fn layout_m6_baseline(&mut self, work: &mut u64) -> usize {
        self.relayout_dirty(None, work);
        for i in 0..O1_NODES {
            self.write_node_rect_and_quad(i, self.rects[i]);
            *work += 1;
        }
        O1_NODES
    }

    /// 2-level dirty bitset, reflow of the dirty contained panels, 9-slot text cache.
    fn relayout_dirty(&mut self, mut damage: Option<&mut DamageTileMask72>, work: &mut u64) {
        let mut dirty_panels_mask = 0u32;
        let tail_start = 1 + O1_PANELS * O1_PANEL_SIZE;
        let mut l1 = self.dirty_l1;
        while l1 != 0 {
            let w_idx = l1.trailing_zeros() as usize;
            l1 &= l1 - 1;
            let mut bits = self.dirty_l0[w_idx];
            self.dirty_l0[w_idx] = 0;
            while bits != 0 {
                let b_idx = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let idx = (w_idx << 6) | b_idx;
                let flags = self.meta[idx].dirty_flags;
                self.meta[idx].dirty_flags = 0;
                if idx >= 1 && idx < tail_start {
                    let p = (idx - 1) / O1_PANEL_SIZE;
                    dirty_panels_mask |= 1u32 << p;
                } else if idx >= tail_start && (flags & (DIRTY_LAYOUT | DIRTY_QUAD)) != 0 {
                    let (w, h) = self.measure_widget_size(idx, true, work);
                    let spec = self.specs[idx];
                    let new_r = LayoutRect {
                        x: spec.base_x,
                        y: spec.base_y,
                        w,
                        h,
                    };
                    if let Some(d) = damage.as_deref_mut() {
                        d.mark_rect(self.rects[idx]);
                        d.mark_rect(new_r);
                    }
                    self.write_node_rect_and_quad(idx, new_r);
                }
            }
        }
        self.dirty_l1 = 0;

        // Reflow ONLY dirty contained panels (updating sibling row y offsets while clean siblings hit TextMeasureCache9!)
        let mut pm = dirty_panels_mask;
        while pm != 0 {
            let p = pm.trailing_zeros() as usize;
            pm &= pm - 1;
            let panel_idx = 1 + p * O1_PANEL_SIZE;
            self.reflow_panel(panel_idx, true, damage.as_deref_mut(), work);
        }
    }

    /// v2: the same dirty layout as M6, then only the quads that touch a damaged 32x18 tile.
    fn layout_and_cull_v2(
        &mut self,
        damage: &mut DamageTileMask72,
        dirty_quad_out: &mut [UiQuadInstance24],
        work: &mut u64,
    ) -> usize {
        damage.clear();
        self.relayout_dirty(Some(damage), work);

        // Painter order. A subtree is skipped when its bounds miss the damage; a node is hidden only by an
        // opaque node painted after it.
        let mut emitted = 0usize;
        if damage.bits.iter().any(|&w| w != 0) {
            dirty_quad_out[0] = self.quads[0]; // the root background
            emitted = 1;
        }
        let mut idx = 1usize;
        while emitted != 0 && idx < O1_NODES {
            let m = self.meta[idx];
            *work += 1;
            if !damage.intersects_tiles(m.tile_min_x, m.tile_min_y, m.tile_max_x, m.tile_max_y) {
                idx = m.subtree_end as usize;
                continue;
            }
            let [x0, y0, x1, y1] = rect_tiles(self.rects[idx]);
            if damage.intersects_tiles(x0, y0, x1, y1) && !self.hidden(idx) {
                dirty_quad_out[emitted] = self.quads[idx];
                emitted += 1;
            }
            idx += 1;
        }
        emitted
    }
}

fn make_pill_stress_4k(frame: u32) -> ([[i16; 4]; 16], [u16; 16]) {
    let mut desired = [[0i16; 4]; 16];
    let mut prio = [0u16; 16];
    for i in 0..16 {
        // Cluster around 4K screen center to force multi-pill overlap resolution
        let cluster = (i / 4) as i16;
        let x0 = 1600 + cluster * 180 + (((frame as i16) * 3 + (i as i16) * 11) & 31);
        let y0 = 960 + ((i % 4) as i16) * 20;
        desired[i] = [x0, y0, x0 + 150, y0 + 36];
        prio[i] = 1000 - (i as u16) * 17;
    }
    (desired, prio)
}

/// M6 arm: quad list, nine measured sizes for each node, dirty bits, placed pills.
fn o1_base_bytes(t: &O1TreeFixture, pills: &[[i16; 4]; 16]) -> u64 {
    (size_of_val(&t.quads[..])
        + size_of_val(&t.text_caches[..])
        + size_of_val(&t.dirty_l0)
        + size_of_val(&t.dirty_l1)
        + size_of_val(pills)) as u64
}

/// v2 arm: the same, plus the retained node metadata, the emitted list, the damage mask and the pill grid.
fn o1_v2_bytes(t: &O1TreeFixture, out: &[UiQuadInstance24], d: &DamageTileMask72, g: &PillGrid576) -> u64 {
    (size_of_val(&t.quads[..])
        + size_of_val(&t.text_caches[..])
        + size_of_val(&t.dirty_l0)
        + size_of_val(&t.dirty_l1)
        + size_of_val(&t.meta[..])
        + size_of_val(out)
        + size_of_val(d)
        + size_of_val(g)) as u64
}

fn run_o1() -> KernelReport {
    const FRAMES: usize = 64;
    let base_init = O1TreeFixture::build(0x0101_5A99_0001);
    let mut mutations = [(0usize, 0u16, 0i16); FRAMES * 4];
    let mut rng = SplitMix64::new(0x0101_7777_0001);
    // Pick 4 leaf widgets per frame inside 2 contained panels (so damage cull + reflow stay tight & realistic)
    for f in 0..FRAMES {
        let p_a = 2 + (rng.next_u32() as usize % 30);
        let p_b = 2 + ((p_a - 2 + 1) % 30);
        for m in 0..4 {
            let panel = if m < 2 { p_a } else { p_b };
            let panel_root = 1 + panel * O1_PANEL_SIZE;
            let leaf = panel_root + 2 + (rng.next_u32() as usize % 8);
            let new_len = 10 + (rng.next_u32() % 28) as u16;
            let new_w = 64 + (rng.next_u32() % 96) as i16;
            mutations[f * 4 + m] = (leaf, new_len, new_w);
        }
    }

    let mut base_tree = base_init.clone();
    let mut v2_tree = base_init.clone();
    let mut damage = DamageTileMask72::default();
    let mut pill_grid = PillGrid576::default();
    let mut naive_pills = [[0i16; 4]; 16];
    let mut dirty_quads = vec![UiQuadInstance24::default(); O1_NODES];
    let mut emitted_ok = true;

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut v2_max_emitted = 0usize;

    // Parity & work accounting pass
    for f in 0..FRAMES {
        let (pills, prios) = make_pill_stress_4k(f as u32);
        for m in 0..4 {
            let (leaf, new_len, new_w) = mutations[f * 4 + m];
            base_tree.specs[leaf].text_len = new_len;
            base_tree.specs[leaf].pref_w = new_w;
            v2_tree.specs[leaf].text_len = new_len;
            v2_tree.specs[leaf].pref_w = new_w;
            base_tree.mark_dirty_v2(leaf);
            v2_tree.mark_dirty_v2(leaf);
        }
        base_tree.layout_m6_baseline(&mut base_work);
        let _ = solve_pills_naive(&pills, &prios, 3840, 2160, &mut naive_pills, &mut base_work);

        let emitted = v2_tree.layout_and_cull_v2(&mut damage, &mut dirty_quads, &mut v2_work);
        emitted_ok &= dirty_quads[..emitted] == v2_tree.emitted_oracle(&damage)[..];
        if emitted > v2_max_emitted {
            v2_max_emitted = emitted;
        }
        let _ = pill_grid.solve_16(&pills, &prios, 3840, 2160, &mut v2_work);
    }

    // Rect and quad parity across all 2,048 nodes, for both arms, against the uncached full-tree oracle
    let mut oracle = base_tree.clone();
    oracle.layout_full_oracle(&mut 0);
    let parity_ok = [&base_tree, &v2_tree]
        .iter()
        .all(|t| t.rects == oracle.rects && t.quads == oracle.quads);
    let mut pill_overlap = false;
    let pc = pill_grid.placed_count as usize;
    for i in 0..pc {
        for j in (i + 1)..pc {
            if aabb_overlap(pill_grid.placed_aabb[i], pill_grid.placed_aabb[j]) {
                pill_overlap = true;
            }
        }
    }
    let contain_ok = v2_tree.mark_dirty_v2(1 + 5 * O1_PANEL_SIZE + 3) == 1 + 5 * O1_PANEL_SIZE;
    let uncontain_ok = v2_tree.mark_dirty_v2(2020) == 0;
    let invariant_ok = parity_ok && !pill_overlap && pc == 16 && contain_ok && uncontain_ok && emitted_ok;

    // Timed paired benchmark (zero heap allocations inside timed closures!)
    let mut t_base = base_init.clone();
    let mut t_v2 = base_init;
    let mut t_damage = DamageTileMask72::default();
    let mut t_pill_grid = PillGrid576::default();
    let mut t_naive_pills = [[0i16; 4]; 16];
    let mut t_dirty_quads = vec![UiQuadInstance24::default(); O1_NODES];
    let (pills0, prios0) = make_pill_stress_4k(7);

    let (base_us, v2_us, _b_ret, v2_ret) = measure_pair_us(
        2,
        8,
        || {
            let mut w = 0u64;
            let mut acc = 0u64;
            for f in 0..FRAMES {
                for m in 0..4 {
                    let (leaf, new_len, new_w) = mutations[f * 4 + m];
                    t_base.specs[leaf].text_len = new_len;
                    t_base.specs[leaf].pref_w = new_w;
                    t_base.mark_dirty_v2(leaf);
                }
                let q = t_base.layout_m6_baseline(&mut w);
                let p = solve_pills_naive(&pills0, &prios0, 3840, 2160, &mut t_naive_pills, &mut w);
                acc = acc.wrapping_add(q as u64).wrapping_add(p as u64);
            }
            acc ^ (t_base.quads[mutations[0].0].pos_q2_xy as u64)
        },
        || {
            let mut w = 0u64;
            let mut acc = 0u64;
            for f in 0..FRAMES {
                for m in 0..4 {
                    let (leaf, new_len, new_w) = mutations[f * 4 + m];
                    t_v2.specs[leaf].text_len = new_len;
                    t_v2.specs[leaf].pref_w = new_w;
                    t_v2.mark_dirty_v2(leaf);
                }
                let q = t_v2.layout_and_cull_v2(&mut t_damage, &mut t_dirty_quads, &mut w);
                let p = t_pill_grid.solve_16(&pills0, &prios0, 3840, 2160, &mut w);
                acc = acc.wrapping_add(q as u64).wrapping_add(p as u64);
            }
            acc ^ (t_v2.quads[mutations[0].0].pos_q2_xy as u64)
        },
    );

    let mut digest = 0x0101_0000_5A99_0001u64;
    for i in 0..O1_NODES {
        digest = mix_u64(digest, v2_tree.quads[i].pos_q2_xy as u64);
        digest = mix_u64(digest, v2_tree.quads[i].size_q2_wh as u64);
    }
    digest = mix_u64(digest, black_box_u64(v2_ret));

    // Resident state. Both arms keep the same specs and rects, which are left out. The upload of the
    // worst frame is a different quantity and is printed on its own.
    let baseline_bytes = o1_base_bytes(&v2_tree, &t_naive_pills);
    let v2_bytes = o1_v2_bytes(&v2_tree, &dirty_quads, &damage, &pill_grid);
    let (base_upload, v2_upload) =
        (O1_NODES * size_of::<UiQuadInstance24>(), v2_max_emitted * size_of::<UiQuadInstance24>());

    KernelReport {
        id: "O1",
        name: "ui_dirty_layout_damage_cull_v2",
        subsystem: "D19/UX1",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok,
        notes: format!(
            "2048n x 64fr dirty=4/fr upload_worst_frame={}B_vs_{}B pills={}/16 parity={} layout+text_cache=same_as_M6",
            v2_upload, base_upload, pc, parity_ok
        ),
    }
}

// ============================================================================
// O2: 3-Regime Zero-libm Analytical Spring + 100k-Row Fenwick BIT Virtual Scroll
// ============================================================================

const O2_SPRINGS: usize = 512;
const O2_SCROLL_ROWS: usize = 100_000;
const O2_BLOCK_SHIFT: usize = 4; // 16-row superblocks -> 6,250 BIT entries = 25 KiB!
const O2_BLOCK_SIZE: usize = 1 << O2_BLOCK_SHIFT;
const O2_NUM_BLOCKS: usize = O2_SCROLL_ROWS / O2_BLOCK_SIZE; // 6,250 exact
const O2_VIEWPORT_H: i32 = 1080;
const O2_MIN_ROW_PX: u16 = 24; // shorter rows are refused, so the row pool always covers the viewport
const O2_MAX_VIEWPORT_H: usize = 2160;

/// Rows a viewport can show, plus two rows of overscan. Sized once when the stage is set up.
const fn row_pool_len(max_viewport_h: usize, min_row_px: usize) -> usize {
    max_viewport_h.div_ceil(min_row_px) + 2
}
const O2_ROW_POOL: usize = row_pool_len(O2_MAX_VIEWPORT_H, O2_MIN_ROW_PX as usize); // 92 rows

impl SpringPresetMat16 {
    /// Closed-form 3-regime zero-libm/zero-FMA analytical spring matrix.
    /// Overdamped regime strictly uses negative roots r1, r2 <= 0 (zero cosh/sinh overflow).
    pub fn from_params(omega: f32, zeta: f32, dt: f32) -> Self {
        let w = if omega < 0.001 { 0.001 } else { omega };
        let z = if zeta < 0.0 { 0.0 } else { zeta };
        let h = if dt < 0.0 { 0.0 } else { dt };

        if det_abs_f32(z - 1.0) < 1.0e-4 {
            // Critically damped
            let wt = w * h;
            let e = det_exp_neg_f32(-wt);
            Self {
                pp: canon_f32(e * (1.0 + wt)),
                pv: canon_f32(e * h),
                vp: canon_f32(-e * w * wt),
                vv: canon_f32(e * (1.0 - wt)),
            }
        } else if z < 1.0 {
            // Underdamped
            let sq = det_sqrt_f32(1.0 - z * z);
            let wd = w * sq;
            let e = det_exp_neg_f32(-z * w * h);
            let (s, c) = det_sin_cos_f32(wd * h);
            let k = (z * w) / wd;
            Self {
                pp: canon_f32(e * (c + k * s)),
                pv: canon_f32(e * (s / wd)),
                vp: canon_f32(-e * ((w * w) / wd) * s),
                vv: canon_f32(e * (c - k * s)),
            }
        } else {
            // Overdamped: r1, r2 <= 0 strictly!
            let sq = det_sqrt_f32(z * z - 1.0);
            let r1 = -w * (z - sq);
            let r2 = -w * (z + sq);
            let e1 = det_exp_neg_f32(r1 * h);
            let e2 = det_exp_neg_f32(r2 * h);
            let denom = r1 - r2;
            let inv = if denom > 1.0e-12 { 1.0 / denom } else { 0.0 };
            Self {
                pp: canon_f32((r1 * e2 - r2 * e1) * inv),
                pv: canon_f32((e1 - e2) * inv),
                vp: canon_f32((r1 * r2 * (e2 - e1)) * inv),
                vv: canon_f32((r1 * e1 - r2 * e2) * inv),
            }
        }
    }

    #[inline]
    pub fn step(&self, pos: f32, vel: f32, target: f32) -> (f32, f32, bool) {
        let dx = pos - target;
        let dx_next = self.pp * dx + self.pv * vel;
        let v_next = self.vp * dx + self.vv * vel;
        let nx = canon_f32(target + dx_next);
        // Far from the origin one f32 step is larger than 1e-4 px, so a position that stops moving near
        // its target is also at rest.
        let settled = (det_abs_f32(dx_next) <= 1.0e-4 && det_abs_f32(v_next) <= 1.0e-3)
            || (nx == pos && det_abs_f32(dx_next) <= 0.05);
        if settled {
            (canon_f32(target), 0.0, true)
        } else {
            (nx, canon_f32(v_next), false)
        }
    }
}

impl Default for SpringJournal32 {
    fn default() -> Self {
        Self {
            entries: [SpringJournalEntry16::default(); 32],
        }
    }
}

struct SpringJournalRing {
    buf: SpringJournal32,
    head: usize,
    len: usize,
}

impl SpringJournalRing {
    fn new() -> Self {
        Self {
            buf: SpringJournal32::default(),
            head: 0,
            len: 0,
        }
    }

    fn record(&mut self, tick: u32, pos: f32, vel: f32, target: f32) {
        self.buf.entries[self.head] = SpringJournalEntry16 {
            tick,
            pos,
            vel,
            target,
        };
        self.head = (self.head + 1) & 31;
        if self.len < 32 {
            self.len += 1;
        }
    }

    fn scrub_to_tick(&self, target_tick: u32) -> Option<SpringJournalEntry16> {
        for i in 0..self.len {
            let idx = (self.head + 32 - 1 - i) & 31;
            let e = self.buf.entries[idx];
            if e.tick == target_tick {
                return Some(e);
            }
        }
        None
    }
}

#[derive(Clone)]
struct SpringBankSoA {
    pos: [f32; O2_SPRINGS],
    vel: [f32; O2_SPRINGS],
    target: [f32; O2_SPRINGS],
    preset: [u16; O2_SPRINGS],
    active_bits: [u64; 8],
    presets: [SpringPresetMat16; 8],
}

/// (omega, zeta) of the eight presets.
const O2_PRESETS: [(f32, f32); 8] = [
    (22.0, 0.55),
    (28.0, 0.72),
    (32.0, 1.00),
    (40.0, 1.00),
    (24.0, 1.35),
    (36.0, 1.60),
    (48.0, 0.85),
    (18.0, 1.15),
];

impl SpringBankSoA {
    fn build(seed: u64, dt: f32) -> Self {
        let mut rng = SplitMix64::new(seed);
        let presets = O2_PRESETS.map(|(omega, zeta)| SpringPresetMat16::from_params(omega, zeta, dt));
        let mut pos = [0.0f32; O2_SPRINGS];
        let vel = [0.0f32; O2_SPRINGS];
        let mut target = [0.0f32; O2_SPRINGS];
        let mut preset = [0u16; O2_SPRINGS];
        let mut active_bits = [0u64; 8];
        for i in 0..O2_SPRINGS {
            preset[i] = (i & 7) as u16;
            let v = ((rng.next_u32() % 400) as f32) * 0.5;
            pos[i] = v;
            // 64 springs start actively animating; 448 already settled at rest
            if i < 64 {
                target[i] = v + 120.0;
                active_bits[i >> 6] |= 1u64 << (i & 63);
            } else {
                target[i] = v;
            }
        }
        Self {
            pos,
            vel,
            target,
            preset,
            active_bits,
            presets,
        }
    }

    /// Baseline: the same springs and the same matrices, all 512 stepped every frame.
    fn step_all_baseline(&mut self, work: &mut u64) {
        for i in 0..O2_SPRINGS {
            let mat = self.presets[self.preset[i] as usize];
            (self.pos[i], self.vel[i], _) = mat.step(self.pos[i], self.vel[i], self.target[i]);
            *work += 1;
        }
    }

    /// Optimized v2: Active-bitset tzcnt + closed-form 1-step matrix + rest-snap sleep.
    fn step_analytical_v2(&mut self, work: &mut u64) -> u32 {
        let mut stepped = 0u32;
        for w in 0..8 {
            let mut bits = self.active_bits[w];
            let mut keep = bits;
            while bits != 0 {
                let b = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let idx = (w << 6) | b;
                let mat = self.presets[self.preset[idx] as usize];
                let (nx, nv, settled) = mat.step(self.pos[idx], self.vel[idx], self.target[idx]);
                self.pos[idx] = nx;
                self.vel[idx] = nv;
                if settled {
                    keep &= !(1u64 << b);
                }
                stepped += 1;
                *work += 1;
            }
            self.active_bits[w] = keep;
        }
        stepped
    }
}

/// 16-row superblock Fenwick BIT over 100,000 variable-height rows (225 KiB total RAM!).
#[derive(Clone)]
struct ScrollFenwick {
    heights: Vec<u16>,
    bit: Vec<u32>, // 1-indexed superblock sums: len = O2_NUM_BLOCKS + 1
    total_height: u64,
}

impl ScrollFenwick {
    fn build(seed: u64) -> Self {
        let mut rng = SplitMix64::new(seed);
        let mut heights = vec![0u16; O2_SCROLL_ROWS];
        let mut block_sums = vec![0u32; O2_NUM_BLOCKS];
        let mut total = 0u64;
        for i in 0..O2_SCROLL_ROWS {
            let h = 24 + (rng.next_u32() % 137) as u16; // 24..=160 px
            heights[i] = h;
            block_sums[i >> O2_BLOCK_SHIFT] += h as u32;
            total += h as u64;
        }
        let mut bit = vec![0u32; O2_NUM_BLOCKS + 1];
        for b in 1..=O2_NUM_BLOCKS {
            bit[b] = bit[b].wrapping_add(block_sums[b - 1]);
            let parent = b + (b & b.wrapping_neg());
            if parent <= O2_NUM_BLOCKS {
                bit[parent] = bit[parent].wrapping_add(bit[b]);
            }
        }
        Self {
            heights,
            bit,
            total_height: total,
        }
    }

    /// False, with nothing changed, when the row is shorter than the row pool was sized for.
    #[must_use]
    fn update_height(&mut self, row: usize, new_h: u16, work: &mut u64) -> bool {
        if new_h < O2_MIN_ROW_PX {
            return false;
        }
        let old_h = self.heights[row];
        self.heights[row] = new_h;
        let delta = (new_h as i64) - (old_h as i64);
        self.total_height = ((self.total_height as i64) + delta) as u64;
        let mut idx = (row >> O2_BLOCK_SHIFT) + 1;
        while idx <= O2_NUM_BLOCKS {
            self.bit[idx] = ((self.bit[idx] as i64) + delta) as u32;
            idx += idx & idx.wrapping_neg();
            *work += 1;
        }
        true
    }

    /// Writes the visible rows with i64->f32 viewport-local rebase. Both arms use it.
    fn fill_pool(
        &self,
        first_row: usize,
        first_row_y: i64,
        scroll_y: i64,
        viewport_h: i32,
        pool: &mut [VisibleRow16],
        work: &mut u64,
    ) -> usize {
        let (mut row, mut y) = (first_row, first_row_y);
        let mut count = 0usize;
        let end_y = scroll_y + (viewport_h as i64);
        while row < O2_SCROLL_ROWS && count < pool.len() && y < end_y {
            let h = self.heights[row];
            let local_y_f32 = (y - scroll_y) as f32;
            let local_y_q2 = (local_y_f32 * 4.0) as i16;
            pool[count] = VisibleRow16 {
                row_id: row as u32,
                item_identity: (row as u32).wrapping_mul(2654435761),
                local_y_q2,
                height_px: h,
                slot_flags: if count == 0 { 1 } else { 0 },
                sticky_group: (row / 256) as u16,
            };
            y += h as i64;
            row += 1;
            count += 1;
            *work += 1;
        }
        count
    }

    /// O(log N) binary lifting on superblock BIT (<= 13 steps) + <= 16-row L1 scan.
    fn resolve_viewport_v2(
        &self,
        scroll_y: i64,
        viewport_h: i32,
        pool: &mut [VisibleRow16],
        work: &mut u64,
    ) -> (usize, i64, usize) {
        let clamped_y = scroll_y.clamp(0, (self.total_height as i64).saturating_sub(1));
        let target = clamped_y as u32;
        let mut block = 0usize;
        let mut acc = 0u32;
        let mut step = 4096usize; // largest power of 2 <= 6250
        while step > 0 {
            let next = block + step;
            *work += 1;
            if next <= O2_NUM_BLOCKS && acc + self.bit[next] <= target {
                block = next;
                acc += self.bit[next];
            }
            step >>= 1;
        }
        let mut row = (block << O2_BLOCK_SHIFT).min(O2_SCROLL_ROWS - 1);
        let mut y = acc as i64;
        while row + 1 < O2_SCROLL_ROWS {
            let h = self.heights[row] as i64;
            *work += 1;
            if y + h > clamped_y {
                break;
            }
            y += h;
            row += 1;
        }
        let count = self.fill_pool(row, y, scroll_y, viewport_h, pool, work);
        (row, y, count)
    }

    /// Baseline: walk the same heights from row 0 and stop at the first visible row. No index at all.
    fn resolve_viewport_scan(
        &self,
        scroll_y: i64,
        viewport_h: i32,
        pool: &mut [VisibleRow16],
        work: &mut u64,
    ) -> (usize, i64, usize) {
        let clamped_y = scroll_y.clamp(0, (self.total_height as i64).saturating_sub(1));
        let (mut row, mut y) = (0usize, 0i64);
        while row + 1 < O2_SCROLL_ROWS {
            let h = self.heights[row] as i64;
            *work += 1;
            if y + h > clamped_y {
                break;
            }
            y += h;
            row += 1;
        }
        let count = self.fill_pool(row, y, scroll_y, viewport_h, pool, work);
        (row, y, count)
    }

    /// Bytes both arms read: one u16 height for each row.
    fn height_bytes(&self) -> usize {
        size_of_val(&self.heights[..])
    }
}

/// The fast rival of the Fenwick tree: row tops as prefix sums and a binary search. A query is as cheap,
/// but a height edit rewrites every later top.
struct PrefixScroll {
    tops: Vec<u32>, // O2_SCROLL_ROWS + 1
}

impl PrefixScroll {
    fn build(heights: &[u16]) -> Self {
        let mut tops = Vec::with_capacity(heights.len() + 1);
        let mut y = 0u32;
        tops.push(0);
        for &h in heights {
            y += h as u32;
            tops.push(y);
        }
        Self { tops }
    }

    fn update_height(&mut self, row: usize, old_h: u16, new_h: u16, work: &mut u64) {
        let delta = (new_h as i64) - (old_h as i64);
        for t in &mut self.tops[row + 1..] {
            *t = ((*t as i64) + delta) as u32;
            *work += 1;
        }
    }

    fn first_row(&self, scroll_y: i64, work: &mut u64) -> (usize, i64) {
        let total = self.tops[O2_SCROLL_ROWS] as i64;
        let y = scroll_y.clamp(0, total - 1) as u32;
        let (mut lo, mut hi) = (0usize, O2_SCROLL_ROWS); // tops[lo] <= y < tops[hi]
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            *work += 1;
            if self.tops[mid] <= y {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo, self.tops[lo] as i64)
    }
}

/// Position of a spring released at rest `x0` px from its target, after `t` seconds: exp(A t) in f64 by
/// scaling and squaring, so it shares no code with the f32 matrices.
fn spring_offset_f64(omega: f32, zeta: f32, x0: f64, t: f64) -> f64 {
    let (w, z) = (f64::from(omega), f64::from(zeta));
    let h = t / 1024.0;
    let a = [[0.0, h], [-w * w * h, -2.0 * z * w * h]];
    let mul = |p: [[f64; 2]; 2], q: [[f64; 2]; 2]| {
        let e = |r: usize, c: usize| p[r][0] * q[0][c] + p[r][1] * q[1][c];
        [[e(0, 0), e(0, 1)], [e(1, 0), e(1, 1)]]
    };
    let mut m = [[1.0, 0.0], [0.0, 1.0]];
    let mut term = m;
    for n in 1..=12 {
        term = mul(term, a).map(|row| row.map(|v| v / f64::from(n)));
        for r in 0..2 {
            for c in 0..2 {
                m[r][c] += term[r][c];
            }
        }
    }
    for _ in 0..10 {
        m = mul(m, m);
    }
    m[0][0] * x0
}

/// Every frame from 1/60 s to 0.3 s, while the springs still move: within 1e-3 of the step of the f64
/// closed form. A check at rest would also pass with all-zero matrices.
fn spring_trajectory_ok(init: &SpringBankSoA) -> bool {
    let mut bank = init.clone();
    (1..=18u32).all(|frame| {
        bank.step_analytical_v2(&mut 0);
        (0..64).all(|i| {
            let (omega, zeta) = O2_PRESETS[bank.preset[i] as usize];
            let step = f64::from(init.target[i]) - f64::from(init.pos[i]);
            let want = f64::from(init.target[i]) - spring_offset_f64(omega, zeta, step, f64::from(frame) / 60.0);
            let err = f64::from(bank.pos[i]) - want;
            err <= 1.0e-3 * step && -err <= 1.0e-3 * step
        })
    })
}

/// 30, 60, 120 and 240 Hz agree with one another and with the closed form at 0.1 s and 0.2 s (< 1e-4 of the step).
fn spring_vrr_ok(omega: f32, zeta: f32) -> bool {
    [1u32, 2].iter().all(|&tenths| {
        let want = 100.0 - spring_offset_f64(omega, zeta, 100.0, f64::from(tenths) / 10.0);
        [30u32, 60, 120, 240].iter().all(|&hz| {
            let mat = SpringPresetMat16::from_params(omega, zeta, 1.0f32 / (hz as f32));
            let (mut x, mut v) = (0.0f32, 0.0f32);
            for _ in 0..hz * tenths / 10 {
                (x, v, _) = mat.step(x, v, 100.0);
            }
            let err = f64::from(x) - want;
            err < 5.0e-3 && -err < 5.0e-3 // half of 1e-4 * 100 px, so any two rates are within 1e-4
        })
    })
}

/// Both arms: heights, row pool, spring positions, velocities, targets, preset ids and matrices.
fn o2_base_bytes(s: &ScrollFenwick, b: &SpringBankSoA, pool: &[VisibleRow16]) -> u64 {
    (s.height_bytes()
        + size_of_val(pool)
        + size_of_val(&b.pos)
        + size_of_val(&b.vel)
        + size_of_val(&b.target)
        + size_of_val(&b.preset)
        + size_of_val(&b.presets)) as u64
}

/// v2 adds the Fenwick tree, the active bits and the scrub journal.
fn o2_v2_bytes(s: &ScrollFenwick, b: &SpringBankSoA, pool: &[VisibleRow16], j: &SpringJournalRing) -> u64 {
    o2_base_bytes(s, b, pool) + (size_of_val(&s.bit[..]) + size_of_val(&b.active_bits) + size_of_val(j)) as u64
}

fn run_o2() -> KernelReport {
    let dt60 = 1.0f32 / 60.0;
    let bank_init = SpringBankSoA::build(0x0202_5A99_0002, dt60);
    let mut scroll = ScrollFenwick::build(0x0202_7777_0002);

    // 32 scroll queries spanning row 0..99,999 including extreme y > 6,000,000 px
    let mut queries = [0i64; 32];
    let mut rng = SplitMix64::new(0x0202_9999_0002);
    for (i, q) in queries.iter_mut().enumerate() {
        *q = if i == 31 {
            (scroll.total_height as i64) - 480
        } else {
            (rng.next_u64() % (scroll.total_height - 1080)) as i64
        };
    }

    let mut base_bank = bank_init.clone();
    let mut v2_bank = bank_init.clone();
    let mut pool = vec![VisibleRow16::default(); O2_ROW_POOL];
    let mut base_pool = pool.clone();
    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut prefix_work = 0u64;

    // Height edits before the queries. The scan writes one height, v2 also updates its tree and the
    // prefix sums rewrite every later row top.
    let mut prefix = PrefixScroll::build(&scroll.heights);
    let mut edits_ok = true;
    for (row, h) in [(50_000usize, 148u16), (99_999, 120)] {
        prefix.update_height(row, scroll.heights[row], h, &mut prefix_work);
        base_work += 1;
        v2_work += 1;
        edits_ok &= scroll.update_height(row, h, &mut v2_work);
    }

    let mut springs_equal = true;
    for _ in 0..120 {
        base_bank.step_all_baseline(&mut base_work);
        let _ = v2_bank.step_analytical_v2(&mut v2_work);
        springs_equal &= base_bank.pos == v2_bank.pos && base_bank.vel == v2_bank.vel;
    }
    let spring_base_work = 120 * O2_SPRINGS as u64;

    let mut scroll_parity_ok = edits_ok;
    let mut rebase_q13_2_ok = true;
    for &qy in &queries {
        let (br, by, bc) = scroll.resolve_viewport_scan(qy, O2_VIEWPORT_H, &mut base_pool, &mut base_work);
        let (vr, vy, vc) = scroll.resolve_viewport_v2(qy, O2_VIEWPORT_H, &mut pool, &mut v2_work);
        if br != vr || by != vy || bc != vc || base_pool[..bc] != pool[..vc] {
            scroll_parity_ok = false;
        }
        let (pr, py) = prefix.first_row(qy, &mut prefix_work);
        prefix_work += vc as u64;
        scroll_parity_ok &= (pr, py) == (vr, vy);
        for s in 0..vc {
            let lq = pool[s].local_y_q2;
            if lq < -1024 || lq > 6000 {
                rebase_q13_2_ok = false;
            }
        }
    }

    // Mid-flight trajectory against the f64 closed form, with a negative control: all-zero matrices end at
    // the same place and must fail.
    let mut dead_bank = bank_init.clone();
    dead_bank.presets = [SpringPresetMat16::default(); 8];
    let trajectory_ok = spring_trajectory_ok(&bank_init) && !spring_trajectory_ok(&dead_bank);

    let mut zero_denorm_ok = true;
    for i in 0..O2_SPRINGS {
        let px = v2_bank.pos[i];
        let vx = v2_bank.vel[i];
        if (px != 0.0 && det_abs_f32(px) < f32::MIN_POSITIVE)
            || (vx != 0.0 && det_abs_f32(vx) < f32::MIN_POSITIVE)
        {
            zero_denorm_ok = false;
        }
    }

    let vrr_ok = [(20.0f32, 0.6f32), (24.0, 1.0), (28.0, 1.5)]
        .iter()
        .all(|&(w, z)| spring_vrr_ok(w, z));
    // Critical boundary & extreme omega finite check
    let m_crit_lo = SpringPresetMat16::from_params(25.0, 1.0 - 1.0e-7, dt60);
    let m_crit_hi = SpringPresetMat16::from_params(25.0, 1.0 + 1.0e-7, dt60);
    let m_stiff = SpringPresetMat16::from_params(3000.0, 1.8, dt60);
    let finite_ok = m_crit_lo.pp.is_finite()
        && m_crit_hi.pp.is_finite()
        && m_stiff.pp.is_finite()
        && m_stiff.pv.is_finite()
        && m_stiff.vp.is_finite()
        && m_stiff.vv.is_finite();

    // Mid-flight interrupt + reverse scrub check
    let mut journal = SpringJournalRing::new();
    let m_int = SpringPresetMat16::from_params(24.0, 0.7, dt60);
    let (mut sx, mut sv) = (0.0f32, 0.0f32);
    for t in 0..20u32 {
        journal.record(t, sx, sv, 100.0);
        let (nx, nv, _) = m_int.step(sx, sv, 100.0);
        sx = nx;
        sv = nv;
    }
    let scrub_ok = match journal.scrub_to_tick(10) {
        Some(e) => e.pos > 0.0 && e.vel > 0.0 && e.tick == 10,
        None => false,
    };

    let invariant_ok = scroll_parity_ok
        && rebase_q13_2_ok
        && springs_equal
        && trajectory_ok
        && zero_denorm_ok
        && vrr_ok
        && finite_ok
        && scrub_ok;

    // Timed paired benchmark (zero heap allocs inside closures!)
    let mut t_base_bank = bank_init.clone();
    let mut t_v2_bank = bank_init.clone();
    let mut t_pool = vec![VisibleRow16::default(); O2_ROW_POOL];
    let mut t_base_pool = t_pool.clone();

    let (base_us, v2_us, _b_ret, v2_ret) = measure_pair_us(
        2,
        5,
        || {
            t_base_bank.pos = bank_init.pos;
            t_base_bank.vel = bank_init.vel;
            let mut w = 0u64;
            for _ in 0..120 {
                t_base_bank.step_all_baseline(&mut w);
            }
            let mut acc = 0u64;
            for &qy in &queries {
                let (r, y, c) = scroll.resolve_viewport_scan(qy, O2_VIEWPORT_H, &mut t_base_pool, &mut w);
                acc = acc
                    .wrapping_add(r as u64)
                    .wrapping_add(y as u64)
                    .wrapping_add(c as u64);
            }
            acc ^ (t_base_bank.pos[0].to_bits() as u64)
        },
        || {
            t_v2_bank.pos = bank_init.pos;
            t_v2_bank.vel = bank_init.vel;
            t_v2_bank.active_bits = bank_init.active_bits;
            let mut w = 0u64;
            for _ in 0..120 {
                let _ = t_v2_bank.step_analytical_v2(&mut w);
            }
            let mut acc = 0u64;
            for &qy in &queries {
                let (r, y, c) = scroll.resolve_viewport_v2(qy, O2_VIEWPORT_H, &mut t_pool, &mut w);
                acc = acc
                    .wrapping_add(r as u64)
                    .wrapping_add(y as u64)
                    .wrapping_add(c as u64);
            }
            acc ^ (t_v2_bank.pos[0].to_bits() as u64)
        },
    );

    let mut digest = 0x0202_0000_5A99_0002u64;
    for i in 0..64 {
        digest = mix_u64(digest, v2_bank.pos[i].to_bits() as u64);
    }
    for s in 0..16 {
        digest = mix_u64(digest, pool[s].row_id as u64);
        digest = mix_u64(digest, (pool[s].local_y_q2 as u16) as u64);
    }
    digest = mix_u64(digest, black_box_u64(v2_ret));

    let baseline_bytes = o2_base_bytes(&scroll, &base_bank, &base_pool);
    let v2_bytes = o2_v2_bytes(&scroll, &v2_bank, &pool, &journal);
    let prefix_bytes = baseline_bytes + size_of_val(&prefix.tops[..]) as u64;

    KernelReport {
        id: "O2",
        name: "ui_analytical_spring_scroll_v2",
        subsystem: "D19/UX2",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok,
        notes: format!(
            "midflight_f64={} vrr_0.1s_0.2s={} row_pool={} v2_work={} prefix_sum_rival: work={} bytes={}",
            trajectory_ok,
            vrr_ok,
            O2_ROW_POOL,
            v2_work,
            spring_base_work + prefix_work,
            prefix_bytes
        ),
    }
}

// ============================================================================
// O3: Legal 256 B-Aligned Generational Bump-Shelf Atlas + Single-SSBO + Daltonized HUD
// ============================================================================

const O3_ATLAS_W: usize = 1024;
const O3_ATLAS_H: usize = 512;
const O3_ZONE_B_X: usize = 512;
const O3_GLYPH_COUNT: usize = 512;
const O3_GLYPH_W: usize = 8;
const O3_GLYPH_H: usize = 16;

/// Selector bit 22: the record carries an aux handle.
pub const UI_FLAG_USE_AUX_HANDLE: u16 = 1;
/// Selector bit 23, read only for 4-bit coverage records: 1 = 24x24 cell (stride 12 B, 288 B),
/// 0 = 16x16 cell (stride 8 B, 128 B). Flag bits 2-9 are zero until assigned.
pub const UI_FLAG_CELL24: u16 = 2;

/// Pack canonical 24 B UiQuadInstance24 selector: `prim:4 | clip:8 | xform:10 | flags:10`.
#[inline]
pub fn pack_ui_selector(prim: u8, clip: u8, xform: u16, flags: u16) -> u32 {
    ((prim as u32) & 0xF)
        | (((clip as u32) & 0xFF) << 4)
        | (((xform as u32) & 0x3FF) << 12)
        | (((flags as u32) & 0x3FF) << 22)
}

#[inline]
pub fn unpack_ui_selector(sel: u32) -> (u8, u8, u16, u16) {
    (
        (sel & 0xF) as u8,
        ((sel >> 4) & 0xFF) as u8,
        ((sel >> 12) & 0x3FF) as u16,
        ((sel >> 22) & 0x3FF) as u16,
    )
}

/// Pure 3x3 matrix multiply (zero FMA) for CPU-side `M_ui_color = M_gamut * M_daltonize`.
#[inline]
fn mat3_mul(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = [[0.0f32; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    out
}

#[inline]
fn mat3_mul_vec(m: [[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

const M_BT2087_709_TO_2020: [[f32; 3]; 3] = [
    [0.627404, 0.329283, 0.043313],
    [0.069097, 0.919540, 0.011362],
    [0.016391, 0.088013, 0.895595],
];

/// Deuteranopia simulation matrix M_sim (preserves neutral white [1,1,1]).
const M_DEUTERANOPIA_SIM: [[f32; 3]; 3] = [
    [0.625000, 0.375000, 0.000000],
    [0.700000, 0.300000, 0.000000],
    [0.000000, 0.300000, 0.700000],
];

/// True Deuteranopia Daltonization CORRECTION matrix: `I + M_err_shift * (I - M_sim)`
/// where `M_err_shift = [[0.4, -0.4, 0.0], [0.0, 0.0, 0.0], [0.8, -0.8, 1.0]]`.
/// Preserves neutral `[1,1,1] -> [1,1,1]` exactly while shifting lost red-green error into red/blue!
const M_ST8_DALTONIZE_DEUTERANOPIA: [[f32; 3]; 3] = [
    [1.430000, -0.430000, 0.000000],
    [0.000000, 1.000000, 0.000000],
    [0.860000, -1.160000, 1.300000],
];

const M_IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// `hdr_output_mode` of `UiHeader64.ctrl[1]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HdrOutputMode {
    Sdr = 0,
    ScRgb = 1,
    Edr = 2,
    Hdr10Pq = 3,
}
const HDR_MODES: [HdrOutputMode; 4] =
    [HdrOutputMode::Sdr, HdrOutputMode::ScRgb, HdrOutputMode::Edr, HdrOutputMode::Hdr10Pq];

impl HdrOutputMode {
    /// SDR, scRGB and EDR surfaces have BT.709 primaries. Only HDR10-PQ is composed in Rec.2020.
    fn gamut(self) -> [[f32; 3]; 3] {
        match self {
            Self::Hdr10Pq => M_BT2087_709_TO_2020,
            _ => M_IDENTITY,
        }
    }

    /// scRGB 1.0 is 80 nits, EDR 1.0 is the SDR white (203 nits), pre-PQ linear 1.0 is 10,000 nits.
    fn paper_white_scale(self, nits: f32) -> f32 {
        match self {
            Self::Sdr => 1.0,
            Self::ScRgb => nits / 80.0,
            Self::Edr => nits / 203.0,
            Self::Hdr10Pq => nits / 10_000.0,
        }
    }
}

impl UiHeader64 {
    fn new_profile(desktop_1024: bool, daltonize: bool, mode: HdrOutputMode) -> Self {
        let m = if daltonize {
            mat3_mul(mode.gamut(), M_ST8_DALTONIZE_DEUTERANOPIA)
        } else {
            mode.gamut()
        };
        let glyph_stride: u32 = 8;
        let glyph_height: u32 = 16;
        let zone_c_width_shift: u32 = if desktop_1024 { 9 } else { 8 };
        let hdr_output_mode = mode as u32;
        let map_layout_flags: u32 = 1;
        let zone_b_kib: u32 = if desktop_1024 { 256 } else { 128 };
        let zone_c_kib: u32 = if desktop_1024 { 256 } else { 64 };
        let a_overflow_z_max: u32 = if desktop_1024 { 0 } else { 499 };
        let zone_c_x: u32 = if desktop_1024 { 512 } else { 768 };
        let paper_white_scale = mode.paper_white_scale(203.0);
        Self {
            color_rows_origin_pw: [
                [m[0][0], m[0][1], m[0][2], 0.0],
                [m[1][0], m[1][1], m[1][2], 0.0],
                [m[2][0], m[2][1], m[2][2], paper_white_scale],
            ],
            ctrl: [
                0,
                glyph_stride
                    | (glyph_height << 8)
                    | (zone_c_width_shift << 16)
                    | ((hdr_output_mode & 0xF) << 24)
                    | ((map_layout_flags & 0xF) << 28),
                (zone_b_kib & 0xFFFF) | ((zone_c_kib & 0xFFFF) << 16),
                (a_overflow_z_max & 0xFFFF) | ((zone_c_x & 0xFFFF) << 16),
            ],
        }
    }

    #[inline]
    fn m_ui_color(&self) -> [[f32; 3]; 3] {
        [
            [
                self.color_rows_origin_pw[0][0],
                self.color_rows_origin_pw[0][1],
                self.color_rows_origin_pw[0][2],
            ],
            [
                self.color_rows_origin_pw[1][0],
                self.color_rows_origin_pw[1][1],
                self.color_rows_origin_pw[1][2],
            ],
            [
                self.color_rows_origin_pw[2][0],
                self.color_rows_origin_pw[2][1],
                self.color_rows_origin_pw[2][2],
            ],
        ]
    }

    #[inline]
    fn zone_c_bytes(&self) -> u32 {
        ((self.ctrl[2] >> 16) & 0xFFFF) << 10
    }

    #[inline]
    fn zone_c_width_shift(&self) -> u32 {
        (self.ctrl[1] >> 16) & 0xFF
    }

    #[inline]
    fn zone_c_x(&self) -> u32 {
        (self.ctrl[3] >> 16) & 0xFFFF
    }

    #[inline]
    fn a_overflow_z_max(&self) -> u32 {
        self.ctrl[3] & 0xFFFF
    }

    /// Resolve Zone C atlas coordinate for ML (1024x512) or Desktop/MH (1024x1024), strictly in-bounds.
    #[inline]
    fn resolve_zone_c_coord(&self, byte_idx: u32) -> (u32, u32) {
        let zc_bytes = self.zone_c_bytes();
        let shift = self.zone_c_width_shift();
        let width_mask = (1u32 << shift) - 1;
        let clamped = byte_idx.min(zc_bytes - 1);
        let x = self.zone_c_x() + (clamped & width_mask);
        let y = if zc_bytes == 262_144 {
            512 + (clamped >> shift)
        } else {
            256 + (clamped >> shift)
        };
        (x, y)
    }

    /// Resolve A_overflow coordinate clamped strictly to z_max = 499 on ML (never leaking into folded pins [500..512)).
    #[inline]
    fn resolve_a_overflow_coord(&self, byte_idx: u32) -> (u32, u32) {
        let x = byte_idx & 511;
        let z_max = self.a_overflow_z_max();
        let z = if z_max == 0 {
            372
        } else {
            (372 + (byte_idx >> 9)).min(z_max)
        };
        (x, z)
    }
}

/// Glyph routing zone selector: strips subpixel_phase for SDF and routes Hangul (<=24px) to Zone B/C2!
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AtlasZone {
    ZoneASdf,
    ZoneBC2Alpha4,
}

#[inline]
fn route_glyph_zone(codepoint: u32, px_size: u16) -> AtlasZone {
    let is_hangul = (0xAC00..=0xD7A3).contains(&codepoint) || (0x1100..=0x11FF).contains(&codepoint);
    let is_cjk = (0x4E00..=0x9FFF).contains(&codepoint) || (0x3400..=0x4DBF).contains(&codepoint);
    if (is_hangul || is_cjk) && px_size <= 24 {
        AtlasZone::ZoneBC2Alpha4
    } else {
        AtlasZone::ZoneASdf
    }
}

/// Zone A SDF dedup key explicitly omits `subpixel_phase` (SDFs translate continuously in f32).
#[inline]
fn zone_a_sdf_dedup_key(font_id: u16, codepoint: u32, _subpixel_phase: u8) -> u64 {
    ((font_id as u64) << 32) | (codepoint as u64)
}

/// Generational Bump-Shelf Allocator in Zone B/C2 (`[512, 1024) x [0, 512)`).
/// Allocates newly rasterized glyphs contiguously at bump cursor so uploads pack into
/// 2..4 legal 256 B-aligned `UploadBand16` commands (`row_pitch == 512`, `0` compute PSOs, `0` gap clobber).
struct BumpShelfAtlasV2 {
    shelf_y: u16,
    cursor_x: u16,
    occupied_slots: [u64; 32], // 32 shelves * 64 slots of 8px = 512px wide Zone B/C2
}

impl BumpShelfAtlasV2 {
    fn new() -> Self {
        Self {
            shelf_y: 0,
            cursor_x: 0,
            occupied_slots: [0u64; 32],
        }
    }

    fn reset(&mut self) {
        self.shelf_y = 0;
        self.cursor_x = 0;
        self.occupied_slots = [0u64; 32];
    }

    /// Pack 512 freshly rasterized 8x16 glyphs contiguously into 2 legal 512x64 (pitch=512) bands.
    fn pack_bump_bands(
        &mut self,
        glyphs: &[[u8; O3_GLYPH_W * O3_GLYPH_H]; O3_GLYPH_COUNT],
        staging: &mut [u8],
        bands_out: &mut [UploadBand16; 8],
        coords_out: &mut [(u16, u16); O3_GLYPH_COUNT],
        work: &mut u64,
    ) -> usize {
        self.reset();
        const PITCH: usize = 512; // 512 % 256 == 0 (WebGPU legal!)
        const BAND_SHELVES: usize = 4; // 4 shelves * 16px = 64px high per band -> 2 bands for 8 shelves!
        const GLYPHS_PER_SHELF: usize = PITCH / O3_GLYPH_W; // 64
        const BAND_HEIGHT: usize = BAND_SHELVES * O3_GLYPH_H; // 64

        let mut band_count = 0usize;
        let mut g_idx = 0usize;
        let mut stage_off = 0usize;

        while g_idx < O3_GLYPH_COUNT {
            let start_shelf = (self.shelf_y as usize) / O3_GLYPH_H;
            let band_y = self.shelf_y;
            let mut rows_used = 0usize;
            for local_s in 0..BAND_SHELVES {
                if g_idx >= O3_GLYPH_COUNT {
                    break;
                }
                let abs_shelf = start_shelf + local_s;
                rows_used += O3_GLYPH_H;
                for slot in 0..GLYPHS_PER_SHELF {
                    if g_idx >= O3_GLYPH_COUNT {
                        break;
                    }
                    let gx = slot * O3_GLYPH_W;
                    let gy_local = local_s * O3_GLYPH_H;
                    let src = &glyphs[g_idx];
                    for r in 0..O3_GLYPH_H {
                        let dst_i = stage_off + (gy_local + r) * PITCH + gx;
                        let src_i = r * O3_GLYPH_W;
                        staging[dst_i..dst_i + O3_GLYPH_W]
                            .copy_from_slice(&src[src_i..src_i + O3_GLYPH_W]);
                    }
                    coords_out[g_idx] = ((O3_ZONE_B_X + gx) as u16, band_y + gy_local as u16);
                    self.occupied_slots[abs_shelf] |= 1u64 << slot;
                    g_idx += 1;
                }
            }
            bands_out[band_count] = UploadBand16 {
                dst_x: O3_ZONE_B_X as u16,
                dst_y: band_y,
                width: PITCH as u16,
                height: rows_used as u16,
                row_pitch: PITCH as u32,
                src_offset: stage_off as u32,
            };
            band_count += 1;
            stage_off += PITCH * BAND_HEIGHT;
            self.shelf_y += rows_used as u16;
            self.cursor_x = 0;
            *work += 1; // 1 GPU copy command per band!
        }
        band_count
    }

    /// Occupied-gap guard for sparse in-place overwrites on a single shelf.
    /// Explicitly refuses to coalesce two spans if ANY intervening slot is live/occupied!
    fn can_merge_sparse_slots(&self, shelf_idx: usize, slot_a: usize, slot_b: usize) -> bool {
        if shelf_idx >= 32 || slot_a >= 64 || slot_b >= 64 {
            return false;
        }
        let (lo, hi) = if slot_a <= slot_b {
            (slot_a, slot_b)
        } else {
            (slot_b, slot_a)
        };
        if hi <= lo + 1 {
            return true;
        }
        let gap_len = (hi - lo - 1) as u32;
        let gap_mask = ((1u64 << gap_len) - 1) << (lo + 1);
        (self.occupied_slots[shelf_idx] & gap_mask) == 0
    }
}

/// Apply UploadBand16 commands onto a software R8Unorm 1024x512 atlas texture.
fn apply_upload_bands(atlas: &mut [u8], staging: &[u8], bands: &[UploadBand16]) {
    for b in bands {
        let pitch = b.row_pitch as usize;
        let w = b.width as usize;
        let h = b.height as usize;
        let dx = b.dst_x as usize;
        let dy = b.dst_y as usize;
        let off = b.src_offset as usize;
        for r in 0..h {
            let dst_i = (dy + r) * O3_ATLAS_W + dx;
            let src_i = off + r * pitch;
            atlas[dst_i..dst_i + w].copy_from_slice(&staging[src_i..src_i + w]);
        }
    }
}

/// The buffers M6 keeps between frames for its glyph uploads (`UiPageBands`).
struct M6PageBands {
    order: Vec<u32>,
    bands: Vec<UploadBand16>,
    texels: Vec<u8>,
}

impl M6PageBands {
    fn new() -> Self {
        Self {
            order: Vec::with_capacity(O3_GLYPH_COUNT),
            bands: Vec::with_capacity(O3_GLYPH_COUNT),
            texels: vec![0; O3_GLYPH_COUNT * O3_GLYPH_W * O3_GLYPH_H],
        }
    }

    /// M6 `page_bands` (`sapphire_look/src/ui.rs`): sort by (y, x), join glyphs that touch at one y into a
    /// tight band, one texture write for each band. Returns the uploaded bytes.
    fn pack(
        &mut self,
        glyphs: &[[u8; O3_GLYPH_W * O3_GLYPH_H]; O3_GLYPH_COUNT],
        coords: &[(u16, u16); O3_GLYPH_COUNT],
        work: &mut u64,
    ) -> usize {
        self.order.clear();
        self.bands.clear();
        self.order.extend(0..O3_GLYPH_COUNT as u32);
        self.order.sort_unstable_by_key(|&i| (coords[i as usize].1, coords[i as usize].0));
        let (mut next, mut offset) = (0usize, 0usize);
        while next < O3_GLYPH_COUNT {
            let (x0, y0) = coords[self.order[next] as usize];
            let mut end = next + 1;
            while end < O3_GLYPH_COUNT
                && coords[self.order[end] as usize] == (x0 + ((end - next) * O3_GLYPH_W) as u16, y0)
            {
                end += 1;
            }
            let width = (end - next) * O3_GLYPH_W;
            for (k, &i) in self.order[next..end].iter().enumerate() {
                for r in 0..O3_GLYPH_H {
                    let to = offset + r * width + k * O3_GLYPH_W;
                    self.texels[to..to + O3_GLYPH_W]
                        .copy_from_slice(&glyphs[i as usize][r * O3_GLYPH_W..(r + 1) * O3_GLYPH_W]);
                }
            }
            self.bands.push(UploadBand16 {
                dst_x: x0,
                dst_y: y0,
                width: width as u16,
                height: O3_GLYPH_H as u16,
                row_pitch: width as u32,
                src_offset: offset as u32,
            });
            *work += 1; // one texture write
            offset += width * O3_GLYPH_H;
            next = end;
        }
        offset
    }

    fn bytes(&self) -> usize {
        self.order.capacity() * size_of::<u32>()
            + self.bands.capacity() * size_of::<UploadBand16>()
            + self.texels.capacity()
    }
}

/// M6 clips with a scissor, so every change of clip along the list is one draw (`UiRun`, `set_scissor_rect`).
fn m6_scissor_draws(clip_of_quad: &[u8], work: &mut u64) -> usize {
    let draws = clip_of_quad.chunk_by(|a, b| a == b).count();
    *work += draws as u64;
    draws
}

/// v2: the clip rectangles go into the instance buffer's prefix and the selector picks one of up to 256.
fn v2_clip_table(clips: &[[i16; 4]], table: &mut [[i16; 4]; 256], work: &mut u64) -> usize {
    assert!(clips.len() <= table.len(), "the clip field has 8 bits");
    table[..clips.len()].copy_from_slice(clips);
    *work += 1; // one draw
    1
}

fn o3_v2_bytes(
    staging: &[u8],
    bands: &[UploadBand16; 8],
    bump: &BumpShelfAtlasV2,
    header: &UiHeader64,
    clips: &[[i16; 4]; 256],
) -> u64 {
    (size_of_val(staging) + size_of_val(bands) + size_of_val(bump) + size_of_val(header) + size_of_val(clips)) as u64
}

fn run_o3() -> KernelReport {
    let mut rng = SplitMix64::new(0x0303_5A99_0003);
    let mut glyphs = [[0u8; O3_GLYPH_W * O3_GLYPH_H]; O3_GLYPH_COUNT];
    for g in &mut glyphs {
        for b in g.iter_mut() {
            *b = (rng.next_u32() & 0xFF) as u8;
        }
    }
    // 200 widgets, each with its own clip rectangle
    let clip_of_quad: [u8; 200] = std::array::from_fn(|i| i as u8);
    let clip_rects: [[i16; 4]; 200] =
        std::array::from_fn(|i| [i as i16 * 9, i as i16 * 5, i as i16 * 9 + 64, i as i16 * 5 + 32]);
    let mut clip_table = [[0i16; 4]; 256];

    let mut bump = BumpShelfAtlasV2::new();
    let mut v2_staging = vec![0u8; 65_536];
    let mut v2_bands = [UploadBand16::default(); 8];
    let mut coords = [(0u16, 0u16); O3_GLYPH_COUNT];
    let mut v2_atlas = vec![0u8; O3_ATLAS_W * O3_ATLAS_H];
    let mut m6 = M6PageBands::new();
    let mut base_atlas = vec![0u8; O3_ATLAS_W * O3_ATLAS_H];

    let mut v2_work = 0u64;
    let mut base_work = 0u64;

    let band_count = bump.pack_bump_bands(
        &glyphs,
        &mut v2_staging,
        &mut v2_bands,
        &mut coords,
        &mut v2_work,
    );
    apply_upload_bands(&mut v2_atlas, &v2_staging, &v2_bands[..band_count]);
    let v2_draws = v2_clip_table(&clip_rects, &mut clip_table, &mut v2_work);

    let base_upload = m6.pack(&glyphs, &coords, &mut base_work);
    apply_upload_bands(&mut base_atlas, &m6.texels, &m6.bands);
    let base_draws = m6_scissor_draws(&clip_of_quad, &mut base_work);
    let v2_upload: usize =
        v2_bands[..band_count].iter().map(|b| b.row_pitch as usize * b.height as usize).sum();

    // Semantic parity & invariant verification
    let atlas_exact = v2_atlas == base_atlas;
    let align_ok = band_count >= 2
        && band_count <= 4
        && v2_bands[..band_count]
            .iter()
            .all(|b| b.row_pitch % 256 == 0 && b.row_pitch > 0);

    // Occupied-gap guard check: shelf 0 has slots 0..64 occupied -> merging slot 0 & 2 MUST return false!
    let gap_guard_ok = !bump.can_merge_sparse_slots(0, 0, 2);

    // Hangul routing check: 400 Korean Hangul syllables all route to Zone B/C2 (0 Zone A overflows)
    let mut hangul_zone_a = 0usize;
    for s in 0..400u32 {
        if route_glyph_zone(0xAC00 + s * 7, 18) == AtlasZone::ZoneASdf {
            hangul_zone_a += 1;
        }
    }
    let hangul_ok = hangul_zone_a == 0
        && zone_a_sdf_dedup_key(1, 'A' as u32, 0) == zone_a_sdf_dedup_key(1, 'A' as u32, 3);

    // Desktop 1024^2 Zone C in-bounds + ML A_overflow z_max=499 + M_gamut * M_daltonize parity
    let hdr_desk = UiHeader64::new_profile(true, true, HdrOutputMode::Hdr10Pq);
    let hdr_ml = UiHeader64::new_profile(false, true, HdrOutputMode::Edr);
    let gamut_ok = HDR_MODES.iter().all(|&mode| {
        let h = UiHeader64::new_profile(false, false, mode);
        let want = if mode == HdrOutputMode::Hdr10Pq { M_BT2087_709_TO_2020 } else { M_IDENTITY };
        h.m_ui_color() == want && (h.ctrl[1] >> 24) & 0xF == mode as u32
    });
    let (zc_x, zc_y) = hdr_desk.resolve_zone_c_coord(262_143);
    let (_, ao_z) = hdr_ml.resolve_a_overflow_coord(500_000);
    let rgb = [0.85f32, 0.25, 0.15];
    let combined = mat3_mul_vec(hdr_desk.m_ui_color(), rgb);
    let seq = mat3_mul_vec(
        M_BT2087_709_TO_2020,
        mat3_mul_vec(M_ST8_DALTONIZE_DEUTERANOPIA, rgb),
    );
    // Verify Daltonization preserves neutral white [1,1,1] and boosts red-vs-green contrast under deuteranopia!
    let white = mat3_mul_vec(M_ST8_DALTONIZE_DEUTERANOPIA, [1.0, 1.0, 1.0]);
    let white_ok = det_abs_f32(white[0] - 1.0) < 1.0e-5
        && det_abs_f32(white[1] - 1.0) < 1.0e-5
        && det_abs_f32(white[2] - 1.0) < 1.0e-5;
    let sim_r_raw = mat3_mul_vec(M_DEUTERANOPIA_SIM, [0.85, 0.15, 0.15]);
    let sim_g_raw = mat3_mul_vec(M_DEUTERANOPIA_SIM, [0.15, 0.85, 0.15]);
    let sim_r_dal = mat3_mul_vec(
        M_DEUTERANOPIA_SIM,
        mat3_mul_vec(M_ST8_DALTONIZE_DEUTERANOPIA, [0.85, 0.15, 0.15]),
    );
    let sim_g_dal = mat3_mul_vec(
        M_DEUTERANOPIA_SIM,
        mat3_mul_vec(M_ST8_DALTONIZE_DEUTERANOPIA, [0.15, 0.85, 0.15]),
    );
    let dist_sq = |a: [f32; 3], b: [f32; 3]| -> f32 {
        let d0 = a[0] - b[0];
        let d1 = a[1] - b[1];
        let d2 = a[2] - b[2];
        d0 * d0 + d1 * d1 + d2 * d2
    };
    let contrast_boost_ok = dist_sq(sim_r_dal, sim_g_dal) > dist_sq(sim_r_raw, sim_g_raw) * 1.5;
    let color_ok = white_ok
        && gamut_ok
        && contrast_boost_ok
        && det_abs_f32(combined[0] - seq[0]) < 1.0e-5
        && det_abs_f32(combined[1] - seq[1]) < 1.0e-5
        && det_abs_f32(combined[2] - seq[2]) < 1.0e-5;
    let bounds_ok = zc_x < 1024
        && zc_y < 1024
        && ao_z == 499
        && hdr_desk.a_overflow_z_max() == 0
        && hdr_ml.resolve_zone_c_coord(0) == (768, 256)
        && hdr_ml.resolve_zone_c_coord(65_535) == (1023, 511);

    let sel = pack_ui_selector(9, 199, 777, 513);
    let sel_ok = unpack_ui_selector(sel) == (9, 199, 777, 513)
        && (base_draws, v2_draws) == (200, 1)
        && clip_table[..200] == clip_rects;

    let invariant_ok =
        atlas_exact && align_ok && gap_guard_ok && hangul_ok && color_ok && bounds_ok && sel_ok;

    // Timed paired benchmark (zero heap allocs inside closures!)
    let mut v2_coords = coords;
    let (base_us, v2_us, _b_ret, v2_ret) = measure_pair_us(
        2,
        24,
        || {
            let mut w = 0u64;
            let mut acc = 0u64;
            for _ in 0..4 {
                let c = m6.pack(&glyphs, &coords, &mut w);
                apply_upload_bands(&mut base_atlas, &m6.texels, &m6.bands);
                let d = m6_scissor_draws(&clip_of_quad, &mut w);
                acc = acc
                    .wrapping_add(c as u64)
                    .wrapping_add(d as u64)
                    .wrapping_add(base_atlas[512 * O3_ATLAS_W / 2 + 512] as u64);
            }
            acc
        },
        || {
            let mut w = 0u64;
            let mut acc = 0u64;
            for _ in 0..4 {
                let bc = bump.pack_bump_bands(
                    &glyphs,
                    &mut v2_staging,
                    &mut v2_bands,
                    &mut v2_coords,
                    &mut w,
                );
                apply_upload_bands(&mut v2_atlas, &v2_staging, &v2_bands[..bc]);
                let d = v2_clip_table(&clip_rects, &mut clip_table, &mut w);
                acc = acc
                    .wrapping_add(bc as u64)
                    .wrapping_add(d as u64)
                    .wrapping_add(v2_atlas[512 * O3_ATLAS_W / 2 + 512] as u64);
            }
            acc
        },
    );

    let atlas_hash = blake3_256(&v2_atlas);
    let mut digest = blake3_hash64(0x0303_0003, &atlas_hash);
    digest = mix_u64(digest, black_box_u64(v2_ret));

    // CPU state of the upload path. The atlas, the glyph bitmaps and the clip rectangles are the same on
    // both arms and are left out. Work counts GPU commands: texture writes and draws.
    let baseline_bytes = m6.bytes() as u64;
    let v2_bytes = o3_v2_bytes(&v2_staging, &v2_bands, &bump, &hdr_desk, &clip_table);

    KernelReport {
        id: "O3",
        name: "ui_atlas_batch_msdf_shelf_v2",
        subsystem: "D19/UX3a",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok,
        notes: format!(
            "glyph_writes={}_vs_{} glyph_upload={}B_vs_{}B draws_200_clips={}_vs_{} gamut_only_hdr10={}",
            band_count, m6.bands.len(), v2_upload, base_upload, v2_draws, base_draws, gamut_ok
        ),
    }
}

// ============================================================================
// O4: 16x9 O(1) Spatial Focus Grid + FocusScope Stack + Tarjan SCC + Kurtenbach Flicks
// ============================================================================

const O4_NODES: usize = 512;
const O4_GRID_W: usize = 16;
const O4_GRID_H: usize = 9;
const O4_CELLS: usize = O4_GRID_W * O4_GRID_H; // 144

const SCOPE_HUD_PASSTHROUGH: u16 = 0;
const SCOPE_MODAL_CAPTURE: u16 = 1;
const SCOPE_CONSENT_EXCLUSIVE: u16 = 2;
const SCOPE_NON_FOCUSABLE_OVERLAY: u16 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavDir {
    Up = 0,
    Down = 1,
    Left = 2,
    Right = 3,
}

#[derive(Clone)]
struct FocusGrid144 {
    cell_starts: [u16; O4_CELLS + 1],
    cell_nodes: [u16; O4_NODES],
}

impl Default for FocusGrid144 {
    fn default() -> Self {
        Self {
            cell_starts: [0; O4_CELLS + 1],
            cell_nodes: [0; O4_NODES],
        }
    }
}

#[inline]
fn node_center_q2(n: &FocusNode24) -> (i64, i64) {
    (
        ((n.bounds_q2[0] as i64) + (n.bounds_q2[2] as i64)) / 2,
        ((n.bounds_q2[1] as i64) + (n.bounds_q2[3] as i64)) / 2,
    )
}

#[inline]
fn dir_score_i64(sx: i64, sy: i64, cx: i64, cy: i64, dir: NavDir) -> Option<i64> {
    let (primary, ortho) = match dir {
        NavDir::Up => (sy - cy, (cx - sx).abs()),
        NavDir::Down => (cy - sy, (cx - sx).abs()),
        NavDir::Left => (sx - cx, (cy - sy).abs()),
        NavDir::Right => (cx - sx, (cy - sy).abs()),
    };
    if primary <= 0 || ortho > primary * 2 {
        return None;
    }
    Some(primary * primary + 4 * ortho * ortho)
}

struct FocusScopeStack {
    entries: [FocusScopeEntry8; 8],
    len: usize,
}

impl FocusScopeStack {
    fn new() -> Self {
        Self {
            entries: [FocusScopeEntry8::default(); 8],
            len: 0,
        }
    }

    /// False when the stack is full; the caller must then not open the surface. The last slot is kept for
    /// a consent scope, so eight other scopes can never lock consent out.
    #[must_use]
    fn push(&mut self, entry: FocusScopeEntry8) -> bool {
        let free = self.entries.len() - self.len;
        if free == 0 || (free == 1 && entry.mode != SCOPE_CONSENT_EXCLUSIVE) {
            return false;
        }
        self.entries[self.len] = entry;
        self.len += 1;
        true
    }

    /// The nearest scope that traps focus. HUD and overlay scopes above it do not release it.
    #[inline]
    fn trap(&self) -> Option<&FocusScopeEntry8> {
        self.entries[..self.len]
            .iter()
            .rev()
            .find(|e| matches!(e.mode, SCOPE_MODAL_CAPTURE | SCOPE_CONSENT_EXCLUSIVE))
    }

    /// The scope that owns focus: the trap, else the top scope that can hold focus at all.
    fn active(&self) -> Option<&FocusScopeEntry8> {
        self.trap().or_else(|| {
            self.entries[..self.len].iter().rev().find(|e| e.mode != SCOPE_NON_FOCUSABLE_OVERLAY)
        })
    }

    #[inline]
    fn allows_scope(&self, candidate_scope: u16) -> bool {
        if let Some(e) = self.trap() {
            return candidate_scope == e.scope_id;
        }
        !self.entries[..self.len]
            .iter()
            .any(|e| e.mode == SCOPE_NON_FOCUSABLE_OVERLAY && e.scope_id == candidate_scope)
    }
}

/// Zero-trig integer octant Kurtenbach flick classifier (0 libm, 0 FMA, 0/36,000 errors).
/// Returns octant 0..=7 (0=E, 1=NE, 2=N, 3=NW, 4=W, 5=SW, 6=S, 7=SE), or None inside deadzone.
#[inline]
pub fn classify_kurtenbach_octant(dx: i32, dy: i32, deadzone_sq: i64) -> Option<u8> {
    let x = dx as i64;
    let y = dy as i64;
    if x * x + y * y < deadzone_sq {
        return None;
    }
    // tan(22.5 deg) = sqrt(2) - 1 = 0.414213562373...
    const TAN_NUM: i64 = 414_213_562;
    const TAN_DEN: i64 = 1_000_000_000;
    let ax = x.abs();
    let ay = y.abs();
    let oct = if ay * TAN_DEN < ax * TAN_NUM {
        if x >= 0 { 0 } else { 4 }
    } else if ax * TAN_DEN < ay * TAN_NUM {
        if y >= 0 { 2 } else { 6 }
    } else if x >= 0 {
        if y >= 0 { 1 } else { 7 }
    } else if y >= 0 {
        3
    } else {
        5
    };
    Some(oct)
}

/// Naive polynomial atan2-based Kurtenbach classifier (baseline comparison).
#[inline]
fn classify_kurtenbach_baseline(dx: i32, dy: i32, deadzone_sq: i64, work: &mut u64) -> Option<u8> {
    let x = dx as i64;
    let y = dy as i64;
    if x * x + y * y < deadzone_sq {
        return None;
    }
    // Approximate atan2 via iterative binary-search CORDIC (12 iterations)
    let mut cx = x.abs() as f64;
    let mut cy = y.abs() as f64;
    let mut angle = 0.0f64;
    const ATAN_LUT: [f64; 12] = [
        0.7853981633974483,
        0.4636476090008061,
        0.24497866312686414,
        0.12435499454676144,
        0.06241880999595735,
        0.031239833430268277,
        0.015623728620476831,
        0.007812341060101111,
        0.0039062301319669718,
        0.0019531225164788188,
        0.0009765621895593195,
        0.0004882812111948983,
    ];
    let mut pow2 = 1.0f64;
    for &at in &ATAN_LUT {
        if cy >= 0.0 {
            let nx = cx + cy * pow2;
            let ny = cy - cx * pow2;
            cx = nx;
            cy = ny;
            angle += at;
        } else {
            let nx = cx - cy * pow2;
            let ny = cy + cx * pow2;
            cx = nx;
            cy = ny;
            angle -= at;
        }
        pow2 *= 0.5;
        *work += 1;
    }
    const PI: f64 = 3.141592653589793;
    let full = if x >= 0 && y >= 0 {
        angle
    } else if x < 0 && y >= 0 {
        PI - angle
    } else if x < 0 && y < 0 {
        PI + angle
    } else {
        2.0 * PI - angle
    };
    let oct = (det_round_i32(full * (4.0 / PI)) & 7) as u8;
    Some(oct)
}

fn build_focus_nodes(seed: u64) -> Vec<FocusNode24> {
    let mut rng = SplitMix64::new(seed);
    let mut nodes = vec![FocusNode24::default(); O4_NODES];
    // Scope 0 (HUD, 0..448): 32x14 grid layout; Scope 1 (Modal, 448..496): 8x6 grid; Scope 2 (Consent, 496..512): 4x4 grid
    for i in 0..O4_NODES {
        let (scope_id, gx, gy, w, h) = if i < 448 {
            let col = i % 32;
            let row = i / 32;
            let jitter_x = (rng.next_u32() % 5) as i16 - 2;
            let jitter_y = (rng.next_u32() % 5) as i16 - 2;
            (0u16, (col as i16) * 58 + 20 + jitter_x, (row as i16) * 74 + 20 + jitter_y, 48i16, 56i16)
        } else if i < 496 {
            let local = i - 448;
            let col = local % 8;
            let row = local / 8;
            (1u16, 480 + (col as i16) * 120, 220 + (row as i16) * 100, 96i16, 72i16)
        } else {
            let local = i - 496;
            let col = local % 4;
            let row = local / 4;
            (2u16, 720 + (col as i16) * 120, 380 + (row as i16) * 84, 96i16, 60i16)
        };
        nodes[i] = FocusNode24 {
            node_id: i as u32,
            bounds_q2: [gx * 4, gy * 4, (gx + w) * 4, (gy + h) * 4],
            nav_neighbors: [u16::MAX; 4],
            scope_id,
            flags: 0b111, // focusable | visible | enabled
        };
    }
    nodes
}

impl FocusGrid144 {
    #[inline]
    fn cell_of_q2(cx_q2: i64, cy_q2: i64) -> (usize, usize) {
        let cx = ((cx_q2 / 4).clamp(0, 1919) as usize * O4_GRID_W) / 1920;
        let cy = ((cy_q2 / 4).clamp(0, 1079) as usize * O4_GRID_H) / 1080;
        (cx.min(O4_GRID_W - 1), cy.min(O4_GRID_H - 1))
    }

    /// Sorts the nodes into the 144 cells: two passes over the nodes.
    fn bin_nodes(&mut self, nodes: &[FocusNode24], work: &mut u64) {
        *work += 2 * nodes.len() as u64;
        let mut counts = [0u16; O4_CELLS];
        for n in nodes.iter() {
            let (cx, cy) = node_center_q2(n);
            let (gx, gy) = Self::cell_of_q2(cx, cy);
            counts[gy * O4_GRID_W + gx] += 1;
        }
        let mut sum = 0u16;
        for c in 0..O4_CELLS {
            self.cell_starts[c] = sum;
            sum += counts[c];
        }
        self.cell_starts[O4_CELLS] = sum;
        let mut write_pos = [0u16; O4_CELLS];
        write_pos.copy_from_slice(&self.cell_starts[..O4_CELLS]);
        for (idx, n) in nodes.iter().enumerate() {
            let (cx, cy) = node_center_q2(n);
            let (gx, gy) = Self::cell_of_q2(cx, cy);
            let cell = gy * O4_GRID_W + gx;
            self.cell_nodes[write_pos[cell] as usize] = idx as u16;
            write_pos[cell] += 1;
        }
    }

    /// The neighbour of one node in one direction, for a layout that changes after a few presses.
    fn neighbor_on_demand(&self, nodes: &[FocusNode24], i: usize, dir: NavDir, work: &mut u64) -> u16 {
        let (sx, sy) = node_center_q2(&nodes[i]);
        self.ray_march_best(nodes, i, sx, sy, nodes[i].scope_id, dir, work)
    }

    fn build_and_cache_neighbors(&mut self, nodes: &mut [FocusNode24], work: &mut u64) {
        self.bin_nodes(nodes, work);
        // Precompute cached nav_neighbors[4] per node using 16x9 spatial cell ray-march!
        for i in 0..nodes.len() {
            let src = nodes[i];
            let (sx, sy) = node_center_q2(&src);
            for dir in [NavDir::Up, NavDir::Down, NavDir::Left, NavDir::Right] {
                let best = self.ray_march_best(nodes, i, sx, sy, src.scope_id, dir, work);
                nodes[i].nav_neighbors[dir as usize] = best;
            }
        }
    }

    /// 16x9 cell ray-march with exact early-exit lower-bound pruning (100% parity vs brute force).
    fn ray_march_best(
        &self,
        nodes: &[FocusNode24],
        src_idx: usize,
        sx: i64,
        sy: i64,
        scope_id: u16,
        dir: NavDir,
        work: &mut u64,
    ) -> u16 {
        let (gx0, gy0) = Self::cell_of_q2(sx, sy);
        let cell_w_q2: i64 = (1920 / O4_GRID_W as i64) * 4;
        let cell_h_q2: i64 = (1080 / O4_GRID_H as i64) * 4;
        let mut best_idx = u16::MAX;
        let mut best_score = i64::MAX;

        // Expand outward in Chebyshev rings r = 0..=15
        for ring in 0..16i32 {
            // Exact minimum possible score for any cell at ring >= 2
            if ring >= 2 && best_idx != u16::MAX {
                let min_cell_dim = cell_w_q2.min(cell_h_q2);
                let min_dist = ((ring as i64) - 1) * min_cell_dim;
                if min_dist * min_dist > best_score {
                    break;
                }
            }
            let min_gx = (gx0 as i32 - ring).max(0);
            let max_gx = (gx0 as i32 + ring).min(O4_GRID_W as i32 - 1);
            let min_gy = (gy0 as i32 - ring).max(0);
            let max_gy = (gy0 as i32 + ring).min(O4_GRID_H as i32 - 1);
            for gy in min_gy..=max_gy {
                for gx in min_gx..=max_gx {
                    if ring > 0
                        && gx > min_gx
                        && gx < max_gx
                        && gy > min_gy
                        && gy < max_gy
                    {
                        continue;
                    }
                    // Prune cells strictly behind source along direction
                    let behind = match dir {
                        NavDir::Up => gy > gy0 as i32,
                        NavDir::Down => gy < gy0 as i32,
                        NavDir::Left => gx > gx0 as i32,
                        NavDir::Right => gx < gx0 as i32,
                    };
                    if behind {
                        continue;
                    }
                    let cell = (gy as usize) * O4_GRID_W + (gx as usize);
                    let start = self.cell_starts[cell] as usize;
                    let end = self.cell_starts[cell + 1] as usize;
                    for slot in start..end {
                        let cand_idx = self.cell_nodes[slot] as usize;
                        *work += 1; // every node looked at, as in the full scan
                        if cand_idx == src_idx {
                            continue;
                        }
                        let cand = &nodes[cand_idx];
                        if cand.scope_id != scope_id || (cand.flags & 0b111) != 0b111 {
                            continue;
                        }
                        let (cx, cy) = node_center_q2(cand);
                        if let Some(sc) = dir_score_i64(sx, sy, cx, cy, dir) {
                            if sc < best_score
                                || (sc == best_score
                                    && (best_idx == u16::MAX
                                        || cand.node_id < nodes[best_idx as usize].node_id))
                            {
                                best_score = sc;
                                best_idx = cand_idx as u16;
                            }
                        }
                    }
                }
            }
        }
        best_idx
    }
}

fn nav_bruteforce_oracle(
    nodes: &[FocusNode24],
    src_idx: usize,
    scopes: &FocusScopeStack,
    dir: NavDir,
    pref_cross: Option<i64>,
    work: &mut u64,
) -> u16 {
    let src = &nodes[src_idx];
    let (mut sx, mut sy) = node_center_q2(src);
    if let Some(pc) = pref_cross {
        match dir {
            NavDir::Up | NavDir::Down => sx = pc,
            NavDir::Left | NavDir::Right => sy = pc,
        }
    }
    let mut best_idx = u16::MAX;
    let mut best_score = i64::MAX;
    for (idx, cand) in nodes.iter().enumerate() {
        *work += 1;
        if idx == src_idx || cand.scope_id != src.scope_id || !scopes.allows_scope(cand.scope_id) {
            continue;
        }
        if (cand.flags & 0b111) != 0b111 {
            continue;
        }
        let (cx, cy) = node_center_q2(cand);
        if let Some(sc) = dir_score_i64(sx, sy, cx, cy, dir) {
            if sc < best_score
                || (sc == best_score
                    && (best_idx == u16::MAX || cand.node_id < nodes[best_idx as usize].node_id))
            {
                best_score = sc;
                best_idx = idx as u16;
            }
        }
    }
    best_idx
}

/// Iterative O(V + E) Tarjan SCC deadlock prover (zero recursion, zero heap allocs).
/// Returns `(scc_count, sink_trap_count)`: any sink SCC with < all scope nodes is a focus trap!
struct TarjanScratch {
    index: [u16; O4_NODES],
    lowlink: [u16; O4_NODES],
    on_stack: [u8; O4_NODES],
    tarjan_stack: [u16; O4_NODES],
    call_node: [u16; O4_NODES],
    call_edge: [u8; O4_NODES],
    scc_id: [u16; O4_NODES],
    scc_size: [u16; O4_NODES],
    scc_has_out: [u8; O4_NODES],
}

impl Default for TarjanScratch {
    fn default() -> Self {
        Self {
            index: [u16::MAX; O4_NODES],
            lowlink: [0; O4_NODES],
            on_stack: [0; O4_NODES],
            tarjan_stack: [0; O4_NODES],
            call_node: [0; O4_NODES],
            call_edge: [0; O4_NODES],
            scc_id: [u16::MAX; O4_NODES],
            scc_size: [0; O4_NODES],
            scc_has_out: [0; O4_NODES],
        }
    }
}

impl TarjanScratch {
    fn verify_scope_no_deadlock(
        &mut self,
        nodes: &[FocusNode24],
        scope_id: u16,
        work: &mut u64,
    ) -> (usize, usize) {
        let n = nodes.len();
        self.index[..n].fill(u16::MAX);
        self.on_stack[..n].fill(0);
        self.scc_id[..n].fill(u16::MAX);
        let mut next_index = 0u16;
        let mut t_top = 0usize;
        let mut scc_count = 0usize;
        let mut scope_nodes = 0usize;

        for start in 0..n {
            if nodes[start].scope_id != scope_id {
                continue;
            }
            scope_nodes += 1;
            if self.index[start] != u16::MAX {
                continue;
            }
            let mut c_top = 0usize;
            self.call_node[c_top] = start as u16;
            self.call_edge[c_top] = 0;
            c_top += 1;
            self.index[start] = next_index;
            self.lowlink[start] = next_index;
            next_index += 1;
            self.tarjan_stack[t_top] = start as u16;
            t_top += 1;
            self.on_stack[start] = 1;

            while c_top > 0 {
                let u = self.call_node[c_top - 1] as usize;
                let e = self.call_edge[c_top - 1] as usize;
                if e < 4 {
                    self.call_edge[c_top - 1] = (e + 1) as u8;
                    let w = nodes[u].nav_neighbors[e];
                    *work += 1;
                    if w != u16::MAX && (w as usize) < n && nodes[w as usize].scope_id == scope_id {
                        let wu = w as usize;
                        if self.index[wu] == u16::MAX {
                            self.index[wu] = next_index;
                            self.lowlink[wu] = next_index;
                            next_index += 1;
                            self.tarjan_stack[t_top] = w;
                            t_top += 1;
                            self.on_stack[wu] = 1;
                            self.call_node[c_top] = w;
                            self.call_edge[c_top] = 0;
                            c_top += 1;
                        } else if self.on_stack[wu] != 0 {
                            if self.index[wu] < self.lowlink[u] {
                                self.lowlink[u] = self.index[wu];
                            }
                        }
                    }
                } else {
                    c_top -= 1;
                    if c_top > 0 {
                        let parent = self.call_node[c_top - 1] as usize;
                        if self.lowlink[u] < self.lowlink[parent] {
                            self.lowlink[parent] = self.lowlink[u];
                        }
                    }
                    if self.lowlink[u] == self.index[u] {
                        let sid = scc_count as u16;
                        let mut sz = 0u16;
                        loop {
                            t_top -= 1;
                            let w = self.tarjan_stack[t_top] as usize;
                            self.on_stack[w] = 0;
                            self.scc_id[w] = sid;
                            sz += 1;
                            if w == u {
                                break;
                            }
                        }
                        self.scc_size[scc_count] = sz;
                        self.scc_has_out[scc_count] = 0;
                        scc_count += 1;
                    }
                }
            }
        }
        // Check outgoing inter-SCC edges to identify isolated/sink trap SCCs
        for u in 0..n {
            if nodes[u].scope_id != scope_id {
                continue;
            }
            let su = self.scc_id[u];
            for &w in &nodes[u].nav_neighbors {
                if w != u16::MAX && (w as usize) < n && nodes[w as usize].scope_id == scope_id {
                    let sw = self.scc_id[w as usize];
                    if sw != su {
                        self.scc_has_out[su as usize] = 1;
                    }
                }
            }
        }
        let mut trap_sccs = 0usize;
        if scc_count > 1 && scope_nodes > 0 {
            for s in 0..scc_count {
                if self.scc_has_out[s] == 0 && (self.scc_size[s] as usize) < scope_nodes {
                    trap_sccs += 1;
                }
            }
        }
        (scc_count, trap_sccs)
    }
}

const MOUSE_JITTER_DEADZONE_Q2: i64 = 16; // 4.0 px in Q13.2

/// Mouse-jitter deadzone filter (`>= 4 px` intentional pointer move before stealing gamepad focus).
#[inline]
pub fn should_switch_pointer_focus(dx_q2: i32, dy_q2: i32) -> bool {
    let dx = dx_q2 as i64;
    let dy = dy_q2 as i64;
    dx * dx + dy * dy >= MOUSE_JITTER_DEADZONE_Q2 * MOUSE_JITTER_DEADZONE_Q2
}

/// Cross-axis memory state (`preferred_x` preserved across vertical moves, `preferred_y` across horizontal).
#[derive(Clone, Copy, Debug, Default)]
struct FocusNavMemory {
    preferred_x_q2: Option<i64>,
    preferred_y_q2: Option<i64>,
}

impl FocusNavMemory {
    fn navigate(
        &mut self,
        grid: &FocusGrid144,
        nodes: &[FocusNode24],
        src_idx: usize,
        scopes: &FocusScopeStack,
        dir: NavDir,
        work: &mut u64,
    ) -> u16 {
        let src = &nodes[src_idx];
        if !scopes.allows_scope(src.scope_id) {
            return u16::MAX;
        }
        let (sx0, sy0) = node_center_q2(src);
        let (sx, sy) = match dir {
            NavDir::Up | NavDir::Down => {
                let px = *self.preferred_x_q2.get_or_insert(sx0);
                self.preferred_y_q2 = None;
                (px, sy0)
            }
            NavDir::Left | NavDir::Right => {
                let py = *self.preferred_y_q2.get_or_insert(sy0);
                self.preferred_x_q2 = None;
                (sx0, py)
            }
        };
        if sx == sx0 && sy == sy0 {
            *work += 1;
            let n = nodes[src_idx].nav_neighbors[dir as usize];
            if n != u16::MAX && (nodes[n as usize].flags & 0b111) == 0b111 {
                return n;
            }
        }
        grid.ray_march_best(nodes, src_idx, sx, sy, src.scope_id, dir, work)
    }
}

/// Deterministic orphan fallback when the focused widget becomes disabled, hidden, or deleted.
fn resolve_orphan_focus(
    nodes: &[FocusNode24],
    lost_idx: usize,
    scopes: &FocusScopeStack,
) -> Option<u16> {
    if lost_idx < nodes.len() {
        let lost = &nodes[lost_idx];
        if (lost.flags & 0b111) == 0b111 && scopes.allows_scope(lost.scope_id) {
            return Some(lost_idx as u16);
        }
        // 1. First valid directional neighbor in active scope
        for &nb in &lost.nav_neighbors {
            if nb != u16::MAX
                && (nb as usize) < nodes.len()
                && (nodes[nb as usize].flags & 0b111) == 0b111
                && scopes.allows_scope(nodes[nb as usize].scope_id)
            {
                return Some(nb);
            }
        }
    }
    // 2. Last focus of the scope that owns focus, if still enabled
    if let Some(e) = scopes.active() {
        let lf = e.last_focus as usize;
        if lf < nodes.len()
            && (nodes[lf].flags & 0b111) == 0b111
            && scopes.allows_scope(nodes[lf].scope_id)
        {
            return Some(lf as u16);
        }
    }
    // 3. Lowest node_id enabled node in an allowed scope
    let mut best: Option<(u32, u16)> = None;
    for (idx, n) in nodes.iter().enumerate() {
        if (n.flags & 0b111) == 0b111 && scopes.allows_scope(n.scope_id) {
            match best {
                None => best = Some((n.node_id, idx as u16)),
                Some((bid, _)) if n.node_id < bid => best = Some((n.node_id, idx as u16)),
                _ => {}
            }
        }
    }
    best.map(|(_, idx)| idx)
}

fn o4_base_bytes(nodes: &[FocusNode24], scopes: &FocusScopeStack, tarjan: &TarjanScratch) -> u64 {
    (size_of_val(nodes) + size_of_val(scopes) + size_of_val(tarjan)) as u64
}

fn run_o4() -> KernelReport {
    let mut nodes = build_focus_nodes(0x0404_5A99_0004);
    let mut grid = FocusGrid144::default();
    let mut tarjan = TarjanScratch::default();
    let mut base_tarjan = TarjanScratch::default();

    let mut build_w = 0u64;
    grid.build_and_cache_neighbors(&mut nodes, &mut build_w);

    // 4,096 navigation presses + 1,024 Kurtenbach flicks
    let mut presses = [(0usize, NavDir::Right); 4096];
    let mut flicks = [(0i32, 0i32); 1024];
    let mut rng = SplitMix64::new(0x0404_7777_0004);
    for p in &mut presses {
        let src = (rng.next_u32() as usize) % 448;
        let dir = match rng.next_u32() & 3 {
            0 => NavDir::Up,
            1 => NavDir::Down,
            2 => NavDir::Left,
            _ => NavDir::Right,
        };
        *p = (src, dir);
    }
    for f in &mut flicks {
        let dx = ((rng.next_u32() % 2001) as i32) - 1000;
        let dy = ((rng.next_u32() % 2001) as i32) - 1000;
        *f = (dx, dy);
    }

    let mut hud_scopes = FocusScopeStack::new();
    let mut push_ok = hud_scopes.push(FocusScopeEntry8 {
        scope_id: 0,
        mode: SCOPE_HUD_PASSTHROUGH,
        last_focus: 0,
        flags: 1,
    });

    // Parity verification + work accounting
    let mut base_work = 0u64;
    let mut v2_work = build_w;
    let mut dir_parity_ok = true;
    for &(src, dir) in &presses {
        let b_tgt = nav_bruteforce_oracle(&nodes, src, &hud_scopes, dir, None, &mut base_work);
        let v_tgt = nodes[src].nav_neighbors[dir as usize];
        v2_work += 1;
        if b_tgt != v_tgt {
            dir_parity_ok = false;
        }
    }

    // Both arms prove the same graph with Tarjan, the standard O(V + E) method: 1,792 edge visits each.
    let (_, b_traps) = base_tarjan.verify_scope_no_deadlock(&nodes, 0, &mut base_work);
    let (_scc_cnt, v_traps) = tarjan.verify_scope_no_deadlock(&nodes, 0, &mut v2_work);

    // A real layout change is followed by a few presses. Work for 1, 4 and 16 of them, three ways: scan
    // all nodes, cache every neighbour first, or sort the cells and look only from the focused node.
    let mut few = [[0u64; 3]; 3];
    let mut on_demand_ok = true;
    for (row, n) in few.iter_mut().zip([1usize, 4, 16]) {
        let mut g = FocusGrid144::default();
        row[1] = build_w + n as u64;
        g.bin_nodes(&nodes, &mut row[2]);
        for &(src, dir) in &presses[..n] {
            let want = nav_bruteforce_oracle(&nodes, src, &hud_scopes, dir, None, &mut row[0]);
            on_demand_ok &= g.neighbor_on_demand(&nodes, src, dir, &mut row[2]) == want;
        }
    }

    let mut flick_parity_ok = true;
    for &(dx, dy) in &flicks {
        let bo = classify_kurtenbach_baseline(dx, dy, 10_000, &mut base_work);
        let vo = classify_kurtenbach_octant(dx, dy, 10_000);
        v2_work += 1;
        if bo != vo {
            flick_parity_ok = false;
        }
    }

    // ConsentExclusive scope escape block check
    let mut consent_scopes = FocusScopeStack::new();
    push_ok &= consent_scopes.push(FocusScopeEntry8 {
        scope_id: 0,
        mode: SCOPE_HUD_PASSTHROUGH,
        last_focus: 0,
        flags: 1,
    });
    push_ok &= consent_scopes.push(FocusScopeEntry8 {
        scope_id: 2,
        mode: SCOPE_CONSENT_EXCLUSIVE,
        last_focus: 496,
        flags: 1,
    });
    // A HUD scope opened over the consent sheet does not release it.
    push_ok &= consent_scopes.push(FocusScopeEntry8 {
        scope_id: 0,
        mode: SCOPE_HUD_PASSTHROUGH,
        last_focus: 0,
        flags: 1,
    });
    let consent_blocks_hud =
        push_ok && !consent_scopes.allows_scope(0) && consent_scopes.allows_scope(2);

    // Negative control: inject isolated 2-button focus trap in scope 0 and prove Tarjan SCC catches it!
    let mut trap_nodes = nodes.clone();
    trap_nodes[446].nav_neighbors = [447, 447, 447, 447];
    trap_nodes[447].nav_neighbors = [446, 446, 446, 446];
    let mut trap_w = 0u64;
    let (_tscc, trap_detected) = tarjan.verify_scope_no_deadlock(&trap_nodes, 0, &mut trap_w);
    let trap_ok = v_traps == 0 && b_traps == v_traps && trap_detected >= 1;

    // Cross-axis memory, >= 4px mouse-jitter deadzone, & deterministic orphan fallback check
    let mut mem = FocusNavMemory::default();
    let mut mem_w = 0u64;
    let m1 = mem.navigate(&grid, &nodes, 10, &hud_scopes, NavDir::Down, &mut mem_w);
    let ux4_ok = m1 != u16::MAX
        && mem.preferred_x_q2.is_some()
        && !should_switch_pointer_focus(12, 8)
        && should_switch_pointer_focus(16, 0)
        && {
            let mut orphan_nodes = nodes.clone();
            orphan_nodes[10].flags = 0;
            resolve_orphan_focus(&orphan_nodes, 10, &hud_scopes).is_some()
        };

    let invariant_ok =
        dir_parity_ok && on_demand_ok && flick_parity_ok && consent_blocks_hud && trap_ok && ux4_ok;

    // Timed paired benchmark: includes grid.build_and_cache_neighbors() INSIDE timed v2 loop (apples-to-apples!)
    let mut t_nodes = nodes.clone();
    let mut t_grid = FocusGrid144::default();
    let (base_us, v2_us, _b_ret, v2_ret) = measure_pair_us(
        1,
        2,
        || {
            let mut w = 0u64;
            let mut acc = 0u64;
            for &(src, dir) in &presses {
                acc = acc.wrapping_add(
                    nav_bruteforce_oracle(&nodes, src, &hud_scopes, dir, None, &mut w) as u64,
                );
            }
            let (sccs, traps) = base_tarjan.verify_scope_no_deadlock(&nodes, 0, &mut w);
            acc = acc.wrapping_add((sccs + traps) as u64);
            for &(dx, dy) in &flicks {
                if let Some(o) = classify_kurtenbach_baseline(dx, dy, 10_000, &mut w) {
                    acc = acc.wrapping_add(o as u64);
                }
            }
            acc
        },
        || {
            let mut w = 0u64;
            let mut acc = 0u64;
            t_grid.build_and_cache_neighbors(&mut t_nodes, &mut w);
            for &(src, dir) in &presses {
                acc = acc.wrapping_add(t_nodes[src].nav_neighbors[dir as usize] as u64);
            }
            let (sccs, traps) = tarjan.verify_scope_no_deadlock(&t_nodes, 0, &mut w);
            acc = acc.wrapping_add((sccs + traps) as u64);
            for &(dx, dy) in &flicks {
                if let Some(o) = classify_kurtenbach_octant(dx, dy, 10_000) {
                    acc = acc.wrapping_add(o as u64);
                }
            }
            acc
        },
    );

    let mut digest = 0x0404_0000_5A99_0004u64;
    for n in &nodes {
        digest = mix_u64(digest, n.nav_neighbors[0] as u64);
        digest = mix_u64(digest, n.nav_neighbors[3] as u64);
    }
    digest = mix_u64(digest, black_box_u64(v2_ret));

    // Both arms: nodes, scope stack, Tarjan scratch. v2 adds the cell index.
    let baseline_bytes = o4_base_bytes(&nodes, &hud_scopes, &base_tarjan);
    let v2_bytes = o4_base_bytes(&nodes, &hud_scopes, &tarjan) + size_of_val(&grid) as u64;

    KernelReport {
        id: "O4",
        name: "ui_spatial_focus_graph_v2",
        subsystem: "D19/UX4",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok,
        notes: format!(
            "4096 presses on ONE layout: build={} then 1 per press, scan=512 per press; \
             per layout change with 1/4/16 presses scan|full_cache|on_demand={}|{}|{} {}|{}|{} {}|{}|{} traps={}={}",
            build_w,
            few[0][0], few[0][1], few[0][2],
            few[1][0], few[1][1], few[1][2],
            few[2][0], few[2][1], few[2][2],
            v_traps, b_traps
        ),
    }
}

// ============================================================================
// O5: ChunkIndexV2 + 14-Op Zero-Alloc .sloc v3.1 ICU MF2 VM + Non-Expanding 8 KiB Slab
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum LocaleId {
    En = 0,
    Ja = 1,
    ZhHans = 2,
    ZhHant = 3,
    Ko = 4,
    Es = 5,
    Fr = 6,
    De = 7,
    Ar = 8,
}

const ALL_LOCALES: [LocaleId; 9] = [
    LocaleId::En,
    LocaleId::Ja,
    LocaleId::ZhHans,
    LocaleId::ZhHant,
    LocaleId::Ko,
    LocaleId::Es,
    LocaleId::Fr,
    LocaleId::De,
    LocaleId::Ar,
];

/// CLDR cardinal plural category of an integer (0=Zero, 1=One, 2=Two, 3=Few, 4=Many, 5=Other).
/// Spanish and French use "many" for whole multiples of a million.
#[inline]
pub fn cldr_cardinal_plural(locale: LocaleId, n: i64) -> u8 {
    let a = n.unsigned_abs();
    match locale {
        LocaleId::Ja | LocaleId::ZhHans | LocaleId::ZhHant | LocaleId::Ko => 5,
        LocaleId::En | LocaleId::De => {
            if a == 1 {
                1
            } else {
                5
            }
        }
        LocaleId::Es | LocaleId::Fr => {
            if a == 1 || (a == 0 && locale == LocaleId::Fr) {
                1
            } else if a != 0 && a % 1_000_000 == 0 {
                4
            } else {
                5
            }
        }
        LocaleId::Ar => {
            if a == 0 {
                0
            } else if a == 1 {
                1
            } else if a == 2 {
                2
            } else {
                let m100 = a % 100;
                if (3..=10).contains(&m100) {
                    3
                } else if (11..=99).contains(&m100) {
                    4
                } else {
                    5
                }
            }
        }
    }
}

// 14-op .sloc v3.1 ICU MF2 bytecode opcodes (4-bit op | 12-bit imm)
const OP_HALT: u16 = 0;
const OP_EMIT_LIT: u16 = 1;
const OP_EMIT_ARG_FSI_PDI: u16 = 2;
const OP_EMIT_INT: u16 = 3;
const OP_EMIT_FIXED: u16 = 4;
const OP_SELECT_CLDR_PLURAL: u16 = 5;
const OP_SELECT_GENDER: u16 = 6;
const OP_EMIT_DATE: u16 = 7;
const OP_EMIT_CURRENCY: u16 = 8;
const OP_PUSH_SPAN: u16 = 9;
const OP_POP_SPAN: u16 = 10;
const OP_JUMP_REL: u16 = 11;
const OP_FALLBACK_LOCALE: u16 = 12;
const OP_NOP: u16 = 13;

impl LocOp16 {
    #[inline]
    pub const fn new(op: u16, imm: u16) -> Self {
        Self(((op & 0xF) << 12) | (imm & 0x0FFF))
    }

    #[inline]
    pub const fn op(self) -> u16 {
        self.0 >> 12
    }

    #[inline]
    pub const fn imm(self) -> u16 {
        self.0 & 0x0FFF
    }
}

#[derive(Clone, Copy, Debug)]
struct LocArgs<'a> {
    name: &'a str,
    count: i64,
    fixed_x100: i64,
    gender: u8,     // 0=other, 1=fem, 2=masc
    ymd: (u16, u8, u8),
    /// An amount in minor units of an ISO 4217 currency. The price decides the currency, never the language.
    amount_minor: i64,
    currency: [u8; 3],
    exponent: u8, // digits after the decimal separator: 0 for JPY and KRW, 2 for USD and EUR
}

/// Why a message could not be formatted. The output buffer then holds no usable text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocFormatError {
    Overflow,
    BadCurrency,
    /// Bytecode that `verify_sloc` refuses.
    BadProgram,
}
type LocResult<T> = Result<T, LocFormatError>;

#[derive(Clone, Copy, Debug, Default)]
struct SpanMark {
    style_id: u16,
    start: u16,
    end: u16,
}

/// All or nothing: text is never cut, so UTF-8 stays whole and an isolate is always closed.
#[inline]
fn push_bytes(out: &mut [u8; 512], len: &mut usize, src: &[u8]) -> LocResult<()> {
    let end = *len + src.len();
    let Some(dst) = out.get_mut(*len..end) else {
        return Err(LocFormatError::Overflow);
    };
    dst.copy_from_slice(src);
    *len = end;
    Ok(())
}

#[inline]
fn push_i64_ascii(out: &mut [u8; 512], len: &mut usize, v: i64) -> LocResult<()> {
    if (0..10).contains(&v) {
        return push_bytes(out, len, &[b'0' + (v as u8)]);
    }
    if (10..100).contains(&v) {
        let u = v as u8;
        let d0 = b'0' + (u / 10);
        let d1 = b'0' + (u % 10);
        return push_bytes(out, len, &[d0, d1]);
    }
    if (100..10000).contains(&v) {
        let u = v as u32;
        if u < 1000 {
            let d0 = b'0' + (u / 100) as u8;
            let rem = u % 100;
            let d1 = b'0' + (rem / 10) as u8;
            let d2 = b'0' + (rem % 10) as u8;
            return push_bytes(out, len, &[d0, d1, d2]);
        } else {
            let hi = u / 100;
            let lo = u % 100;
            let buf = [
                b'0' + (hi / 10) as u8,
                b'0' + (hi % 10) as u8,
                b'0' + (lo / 10) as u8,
                b'0' + (lo % 10) as u8,
            ];
            return push_bytes(out, len, &buf);
        }
    }
    let mut tmp = [0u8; 24];
    let mut pos = 24usize;
    let neg = v < 0;
    let mut u = v.unsigned_abs();
    while u > 0 {
        pos -= 1;
        tmp[pos] = b'0' + (u % 10) as u8;
        u /= 10;
    }
    if neg {
        pos -= 1;
        tmp[pos] = b'-';
    }
    push_bytes(out, len, &tmp[pos..])
}

/// Group separator, decimal separator and the fewest whole digits that are grouped. Spanish leaves
/// four digits together.
fn number_marks(locale: LocaleId) -> (&'static str, &'static str, usize) {
    match locale {
        LocaleId::De => (".", ",", 4),
        LocaleId::Es => (".", ",", 5),
        LocaleId::Fr => ("\u{202F}", ",", 4),
        _ => (",", ".", 4),
    }
}

/// `minor` units with `exponent` digits after the locale's decimal separator.
fn push_decimal(
    out: &mut [u8; 512],
    len: &mut usize,
    locale: LocaleId,
    minor: i64,
    exponent: u8,
    grouped: bool,
) -> LocResult<()> {
    let e = exponent as usize;
    if e > 18 {
        return Err(LocFormatError::BadCurrency);
    }
    let mut digits = [b'0'; 20]; // right-aligned, with leading zeros
    let mut u = minor.unsigned_abs();
    let mut first = digits.len();
    while u > 0 {
        first -= 1;
        digits[first] = b'0' + (u % 10) as u8;
        u /= 10;
    }
    let first = first.min(digits.len() - e - 1); // at least one whole digit
    let (whole, frac) = digits[first..].split_at(digits.len() - e - first);
    let (group, point, min_grouped) = number_marks(locale);
    if minor < 0 {
        push_bytes(out, len, b"-")?;
    }
    for (i, d) in whole.iter().enumerate() {
        if grouped && i > 0 && (whole.len() - i) % 3 == 0 && whole.len() >= min_grouped {
            push_bytes(out, len, group.as_bytes())?;
        }
        push_bytes(out, len, &[*d])?;
    }
    if e > 0 {
        push_bytes(out, len, point.as_bytes())?;
        push_bytes(out, len, frac)?;
    }
    Ok(())
}

/// The ISO 4217 code goes after the amount in German, French, Spanish and Arabic, before it elsewhere. This is
/// the order in memory, as in CLDR 48; right-to-left display is the job of the text layout.
fn currency_code_first(locale: LocaleId) -> bool {
    !matches!(locale, LocaleId::De | LocaleId::Fr | LocaleId::Es | LocaleId::Ar)
}

#[inline]
fn is_banned_bidi_or_newline(cp: u32) -> bool {
    cp < 0x20 // includes LF, VT, FF and CR
        || (0x7F..=0x9F).contains(&cp) // includes U+0085, a bidi paragraph separator
        || cp == 0x061C
        || cp == 0x200E
        || cp == 0x200F
        || cp == 0x2028
        || cp == 0x2029
        || (0x202A..=0x202E).contains(&cp)
        || (0x2066..=0x2069).contains(&cp)
}

/// Sanitize dynamic arg: strip C0 and C1 control characters and dangerous BiDi/line-sep controls
/// (`U+061C, U+200E/200F, U+2028/2029, U+202A..=202E, U+2066..=2069`) and wrap in `U+2068 (FSI) ... U+2069 (PDI)`.
#[inline]
fn emit_sanitized_fsi_pdi(out: &mut [u8; 512], len: &mut usize, s: &str) -> LocResult<bool> {
    const FSI: [u8; 3] = [0xE2, 0x81, 0xA8]; // U+2068
    const PDI: [u8; 3] = [0xE2, 0x81, 0xA9]; // U+2069
    push_bytes(out, len, &FSI)?;
    if s.is_ascii() {
        let bytes = s.as_bytes();
        if !bytes.iter().any(u8::is_ascii_control) {
            push_bytes(out, len, bytes)?;
            push_bytes(out, len, &PDI)?;
            return Ok(false);
        }
        for &b in bytes {
            if !b.is_ascii_control() {
                push_bytes(out, len, &[b])?;
            }
        }
        push_bytes(out, len, &PDI)?;
        return Ok(true);
    }
    let mut stripped_spoof = false;
    let mut buf = [0u8; 4];
    for ch in s.chars() {
        let cp = ch as u32;
        if is_banned_bidi_or_newline(cp) {
            stripped_spoof = true;
            continue;
        }
        let enc = ch.encode_utf8(&mut buf);
        push_bytes(out, len, enc.as_bytes())?;
    }
    push_bytes(out, len, &PDI)?;
    Ok(stripped_spoof)
}

/// Why cooked `.sloc` data is refused at load. Nothing of it is used then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlocLoadError {
    /// The operation at `pc` is unknown, or its operand, jump or span is wrong.
    Bytecode { pc: usize },
    /// The IDs, offsets, size or text of a chunk are wrong.
    Chunk { index: usize },
    /// The coarse directory is not the one of these chunks.
    Directory,
}

/// Checks a compiled pattern once at load: known opcodes, operands inside the literal pool and zero where an
/// operation takes none, jumps that move on and stay inside the program, and spans that open at most 8 times
/// and close. No jump depends on an argument, so a program has one path.
fn verify_sloc(ops: &[LocOp16], lit_pool: &[&str]) -> Result<(), SlocLoadError> {
    for (pc, ins) in ops.iter().enumerate() {
        let imm = usize::from(ins.imm());
        let ok = match ins.op() {
            OP_EMIT_LIT | OP_FALLBACK_LOCALE => imm < lit_pool.len(),
            OP_SELECT_CLDR_PLURAL => imm + 6 <= lit_pool.len(),
            OP_SELECT_GENDER => imm + 3 <= lit_pool.len(),
            OP_JUMP_REL => imm > 0 && pc + imm <= ops.len(),
            OP_PUSH_SPAN => true,
            // A message has one argument of each kind
            op => op <= OP_NOP && imm == 0,
        };
        if !ok {
            return Err(SlocLoadError::Bytecode { pc });
        }
    }
    let (mut pc, mut opened, mut depth) = (0usize, 0usize, 0usize);
    while pc < ops.len() && ops[pc].op() != OP_HALT {
        match ops[pc].op() {
            OP_PUSH_SPAN if opened < 8 => (opened, depth) = (opened + 1, depth + 1),
            OP_POP_SPAN if depth > 0 => depth -= 1,
            OP_PUSH_SPAN | OP_POP_SPAN => return Err(SlocLoadError::Bytecode { pc }),
            _ => {}
        }
        pc += if ops[pc].op() == OP_JUMP_REL { usize::from(ops[pc].imm()) } else { 1 };
    }
    if depth == 0 { Ok(()) } else { Err(SlocLoadError::Bytecode { pc }) }
}

/// Zero-alloc 14-op .sloc v3.1 ICU MF2 bytecode VM writing directly into stack `[u8; 512]`.
/// Text that does not fit is an error, never a cut string. `verify_sloc` has passed the program at load; one
/// that it did not see still ends in `BadProgram` and not in missing text.
fn exec_sloc_vm(
    locale: LocaleId,
    ops: &[LocOp16],
    lit_pool: &[&str],
    args: &LocArgs<'_>,
    out: &mut [u8; 512],
    spans: &mut [SpanMark; 8],
    work: &mut u64,
) -> LocResult<(usize, usize, bool)> {
    let mut len = 0usize;
    let mut span_cnt = 0usize;
    let mut span_stack = [0usize; 8];
    let mut span_depth = 0usize;
    let mut spoof_rejected = false;
    let mut pc = 0usize;
    let lit = |i: usize| lit_pool.get(i).map(|s| s.as_bytes()).ok_or(LocFormatError::BadProgram);

    while pc < ops.len() {
        let ins = ops[pc];
        let op = ins.op();
        let imm = ins.imm() as usize;
        *work += 1;
        match op {
            OP_HALT => break,
            OP_EMIT_LIT | OP_FALLBACK_LOCALE => {
                push_bytes(out, &mut len, lit(imm)?)?;
                pc += 1;
            }
            OP_EMIT_ARG_FSI_PDI => {
                if emit_sanitized_fsi_pdi(out, &mut len, args.name)? {
                    spoof_rejected = true;
                }
                pc += 1;
            }
            OP_EMIT_INT => {
                push_i64_ascii(out, &mut len, args.count)?;
                pc += 1;
            }
            OP_EMIT_FIXED => {
                push_decimal(out, &mut len, locale, args.fixed_x100, 2, false)?;
                pc += 1;
            }
            OP_SELECT_CLDR_PLURAL => {
                // Jump table of 6 slots right after this opcode; slot = cldr category 0..5
                let cat = cldr_cardinal_plural(locale, args.count) as usize;
                push_bytes(out, &mut len, lit(imm + cat)?)?;
                pc += 1;
            }
            OP_SELECT_GENDER => {
                let g = (args.gender as usize).min(2);
                push_bytes(out, &mut len, lit(imm + g)?)?;
                pc += 1;
            }
            OP_EMIT_DATE => {
                let (y, m, d) = args.ymd;
                match locale {
                    LocaleId::Ja | LocaleId::ZhHans | LocaleId::ZhHant | LocaleId::Ko => {
                        push_i64_ascii(out, &mut len, y as i64)?;
                        push_bytes(out, &mut len, b"/")?;
                        push_i64_ascii(out, &mut len, m as i64)?;
                        push_bytes(out, &mut len, b"/")?;
                        push_i64_ascii(out, &mut len, d as i64)?;
                    }
                    LocaleId::De | LocaleId::Fr | LocaleId::Es | LocaleId::Ar => {
                        push_i64_ascii(out, &mut len, d as i64)?;
                        push_bytes(out, &mut len, b".")?;
                        push_i64_ascii(out, &mut len, m as i64)?;
                        push_bytes(out, &mut len, b".")?;
                        push_i64_ascii(out, &mut len, y as i64)?;
                    }
                    LocaleId::En => {
                        push_i64_ascii(out, &mut len, y as i64)?;
                        push_bytes(out, &mut len, b"-")?;
                        push_i64_ascii(out, &mut len, m as i64)?;
                        push_bytes(out, &mut len, b"-")?;
                        push_i64_ascii(out, &mut len, d as i64)?;
                    }
                }
                pc += 1;
            }
            OP_EMIT_CURRENCY => {
                if !args.currency.iter().all(u8::is_ascii_uppercase) {
                    return Err(LocFormatError::BadCurrency);
                }
                if currency_code_first(locale) {
                    push_bytes(out, &mut len, &args.currency)?;
                    push_bytes(out, &mut len, b" ")?;
                    push_decimal(out, &mut len, locale, args.amount_minor, args.exponent, true)?;
                } else {
                    push_decimal(out, &mut len, locale, args.amount_minor, args.exponent, true)?;
                    push_bytes(out, &mut len, b" ")?;
                    push_bytes(out, &mut len, &args.currency)?;
                }
                pc += 1;
            }
            OP_PUSH_SPAN => {
                let Some(span) = spans.get_mut(span_cnt) else {
                    return Err(LocFormatError::BadProgram);
                };
                *span = SpanMark { style_id: imm as u16, start: len as u16, end: len as u16 };
                span_stack[span_depth] = span_cnt;
                span_depth += 1;
                span_cnt += 1;
                pc += 1;
            }
            OP_POP_SPAN => {
                if span_depth == 0 {
                    return Err(LocFormatError::BadProgram);
                }
                span_depth -= 1;
                spans[span_stack[span_depth]].end = len as u16;
                pc += 1;
            }
            OP_JUMP_REL => {
                if imm == 0 || pc + imm > ops.len() {
                    return Err(LocFormatError::BadProgram);
                }
                pc += imm;
            }
            OP_NOP => {
                pc += 1;
            }
            _ => return Err(LocFormatError::BadProgram),
        }
    }
    if span_depth != 0 {
        return Err(LocFormatError::BadProgram);
    }
    *work += len as u64; // bytes written, as on the M6 arm
    Ok((len, span_cnt, spoof_rejected))
}

/// ChunkIndexV2: 256-entry coarse bucket directory + per-chunk `first_loc_id: u32`
/// + intra-chunk `u16` offsets stored inside each 4 KiB chunk. An entry never spans chunks: the codex cook
/// splits long text into paragraphs, one LocId each, and LocIds are dense.
struct SlocChunk4K {
    first_loc_id: u32,
    entry_count: u16,
    offsets: Vec<u16>,
    payload: Vec<u8>,
}

/// Largest entry: 4,096 B less the 12 B header and offsets of a one-entry chunk.
const SLOC_MAX_ENTRY_BYTES: usize = 4_084;

/// Why the string cook stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocCookError {
    EntryTooLong { loc_id: u32, bytes: u32 },
    IdGap { after: u32, found: u32 },
}

/// Cooked data passes `check` once at load, before the first `get`.
struct ChunkIndexV2 {
    coarse_buckets: [u16; 256],
    bucket_shift: u32,
    chunks: Vec<SlocChunk4K>,
}

impl ChunkIndexV2 {
    fn build(entries: &[(u32, &[u8])]) -> Result<Self, LocCookError> {
        let mut chunks: Vec<SlocChunk4K> = Vec::new();
        let mut cur_first = 0u32;
        let mut cur_offsets: Vec<u16> = Vec::new();
        let mut cur_payload: Vec<u8> = Vec::new();

        for (i, &(loc_id, data)) in entries.iter().enumerate() {
            if data.len() > SLOC_MAX_ENTRY_BYTES {
                return Err(LocCookError::EntryTooLong { loc_id, bytes: data.len() as u32 });
            }
            if i > 0 && entries[i - 1].0.checked_add(1) != Some(loc_id) {
                return Err(LocCookError::IdGap { after: entries[i - 1].0, found: loc_id });
            }
            let needed = cur_payload.len() + data.len() + (cur_offsets.len() + 2) * 2 + 8;
            if !cur_offsets.is_empty() && needed > 4096 {
                cur_offsets.push(cur_payload.len() as u16);
                chunks.push(SlocChunk4K {
                    first_loc_id: cur_first,
                    entry_count: (cur_offsets.len() - 1) as u16,
                    offsets: cur_offsets,
                    payload: cur_payload,
                });
                cur_offsets = Vec::new();
                cur_payload = Vec::new();
            }
            if cur_offsets.is_empty() {
                cur_first = loc_id;
            }
            cur_offsets.push(cur_payload.len() as u16);
            cur_payload.extend_from_slice(data);
        }
        if !cur_offsets.is_empty() {
            cur_offsets.push(cur_payload.len() as u16);
            chunks.push(SlocChunk4K {
                first_loc_id: cur_first,
                entry_count: (cur_offsets.len() - 1) as u16,
                offsets: cur_offsets,
                payload: cur_payload,
            });
        }

        let (bucket_shift, coarse_buckets) = Self::directory(&chunks);
        Ok(Self {
            coarse_buckets,
            bucket_shift,
            chunks,
        })
    }

    /// The smallest shift that puts the last ID below bucket 256, and for each bucket the last chunk that starts
    /// at or before the bucket's first ID. IDs of `chunks` rise.
    fn directory(chunks: &[SlocChunk4K]) -> (u32, [u16; 256]) {
        let max_id = chunks.last().map_or(0, |c| c.first_loc_id + (u32::from(c.entry_count) - 1));
        let mut shift = 0u32;
        while (max_id >> shift) >= 256 {
            shift += 1;
        }
        let buckets = std::array::from_fn(|b| {
            let key = (b as u32) << shift;
            chunks.partition_point(|c| c.first_loc_id <= key).saturating_sub(1) as u16
        });
        (shift, buckets)
    }

    /// Checks everything that `get` reads: each chunk has 1 or more entries of whole UTF-8 text between offsets
    /// that rise from 0 to the end of its payload, fits 4 KiB and starts at the ID after the chunk before it, and
    /// the directory is the one that the cook derives from the chunks.
    fn check(&self) -> Result<(), SlocLoadError> {
        if self.chunks.len() > 1 << 16 {
            return Err(SlocLoadError::Directory); // a bucket is a `u16`
        }
        let mut next_id = self.chunks.first().map(|c| c.first_loc_id);
        for (index, c) in self.chunks.iter().enumerate() {
            let sized = c.entry_count > 0
                && c.offsets.len() == usize::from(c.entry_count) + 1
                && 8 + c.offsets.len() * 2 + c.payload.len() <= 4096
                && c.offsets[0] == 0
                && usize::from(c.offsets[c.offsets.len() - 1]) == c.payload.len()
                && next_id == Some(c.first_loc_id);
            let text = |w: &[u16]| {
                let entry = c.payload.get(usize::from(w[0])..usize::from(w[1]));
                entry.is_some_and(|e| std::str::from_utf8(e).is_ok())
            };
            // The last ID of the chunk must exist; the one after it only if a chunk follows
            let last = c.first_loc_id.checked_add(u32::from(c.entry_count).saturating_sub(1));
            if !sized || last.is_none() || !c.offsets.windows(2).all(text) {
                return Err(SlocLoadError::Chunk { index });
            }
            next_id = last.and_then(|id| id.checked_add(1));
        }
        if Self::directory(&self.chunks) != (self.bucket_shift, self.coarse_buckets) {
            return Err(SlocLoadError::Directory);
        }
        Ok(())
    }

    #[inline]
    fn get(&self, loc_id: u32, work: &mut u64) -> Option<&[u8]> {
        if self.chunks.is_empty() {
            return None;
        }
        let b = ((loc_id >> self.bucket_shift) as usize).min(255);
        let mut lo = self.coarse_buckets[b] as usize;
        let mut hi = if b + 1 < 256 {
            (self.coarse_buckets[b + 1] as usize + 1).min(self.chunks.len())
        } else {
            self.chunks.len()
        };
        while lo + 1 < hi {
            let mid = (lo + hi) >> 1;
            *work += 1;
            if self.chunks[mid].first_loc_id <= loc_id {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        *work += 1;
        let ch = &self.chunks[lo];
        if loc_id < ch.first_loc_id {
            return None;
        }
        let local = (loc_id - ch.first_loc_id) as usize;
        if local >= ch.entry_count as usize {
            return None;
        }
        let s = ch.offsets[local] as usize;
        let e = ch.offsets[local + 1] as usize;
        Some(&ch.payload[s..e])
    }
}

/// Fast word-wise 64-bit hash over actual formatted UTF-8 bytes (8 B/iter, 100% content-addressed).
#[inline]
fn hash_utf8_words(bytes: &[u8]) -> u64 {
    let mut h = 0x510C_9E37_79B9_7F4Au64 ^ (bytes.len() as u64);
    let mut chunks = bytes.chunks_exact(8);
    for c in &mut chunks {
        let w = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        h = (h ^ w).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    }
    let rem = chunks.remainder();
    if !rem.is_empty() {
        let mut tail = 0u64;
        for (i, &b) in rem.iter().enumerate() {
            tail |= (b as u64) << (i * 8);
        }
        h = (h ^ tail).wrapping_mul(0x94D0_49BB_1331_11EB);
    }
    (h ^ (h >> 31)) | 1
}

/// 64-entry open-addressed shaping run cache (atlas-independent ShapeRunKey16).
struct ShapeRunCache64 {
    keys: [ShapeRunKey16; 64],
    advance_px: [u32; 64],
}

impl Default for ShapeRunCache64 {
    fn default() -> Self {
        Self {
            keys: [ShapeRunKey16::default(); 64],
            advance_px: [0; 64],
        }
    }
}

impl ShapeRunCache64 {
    #[inline]
    fn shape_cached(&mut self, key: ShapeRunKey16, bytes: &[u8], work: &mut u64) -> u32 {
        let base = (key.text_hash64 as usize) & 63;
        for probe in 0..16usize {
            let slot = (base + probe) & 63;
            let k = self.keys[slot];
            if k == key && k.text_hash64 != 0 {
                *work += 1;
                return self.advance_px[slot];
            }
            if k.text_hash64 == 0 {
                let adv = shape_uncached_bytes(bytes, work);
                self.keys[slot] = key;
                self.advance_px[slot] = adv;
                return adv;
            }
        }
        let adv = shape_uncached_bytes(bytes, work);
        self.keys[base] = key;
        self.advance_px[base] = adv;
        adv
    }
}

#[inline]
fn shape_uncached_bytes(bytes: &[u8], work: &mut u64) -> u32 {
    let mut adv = 0u32;
    let mut prev_cls = 0u8;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        let (step, base_adv, cls) = if b < 0x80 {
            (1usize, 8u32, (b & 7))
        } else if (b & 0xE0) == 0xC0 {
            (2usize, 10u32, 8)
        } else if (b & 0xF0) == 0xE0 {
            (3usize, 16u32, 9) // CJK / Arabic / BiDi
        } else {
            (4usize, 18u32, 10)
        };
        // Per-pair kerning + BiDi contextual shaping work
        let kern = if prev_cls == cls { 1u32 } else { 0u32 };
        adv += base_adv + kern;
        prev_cls = cls;
        i += step;
        *work += 2;
    }
    adv
}

/// Non-expanding LZ4-Tiny / Raw-Bypass compressor: strictly `<= 1.00x` raw length!
fn lz4_tiny_compress(raw: &[u8], out: &mut [u8]) -> Option<usize> {
    let n = raw.len();
    if n < 8 || out.len() < n {
        return None;
    }
    let mut i = 0usize;
    let mut o = 0usize;
    while i < n {
        // Search back up to 63 bytes for a >= 4-byte match
        let mut best_len = 0usize;
        let mut best_off = 0usize;
        let start = i.saturating_sub(63);
        let mut j = start;
        while j < i {
            let mut m = 0usize;
            while i + m < n && m < 18 && raw[j + m] == raw[i + m] {
                m += 1;
            }
            if m >= 4 && m > best_len {
                best_len = m;
                best_off = i - j;
            }
            j += 1;
        }
        if best_len >= 4 {
            if o + 2 >= n {
                return None; // Would not shrink -> Raw-Bypass!
            }
            // Match token: high bit 1, low 7 bits = (len - 4) | (off << 4)? Use 2 bytes: [0x80 | (len-4), off]
            out[o] = 0x80 | ((best_len - 4) as u8);
            out[o + 1] = best_off as u8;
            o += 2;
            i += best_len;
        } else {
            // Collect literal run up to 64 bytes
            let lit_start = i;
            i += 1;
            while i < n && (i - lit_start) < 64 {
                // Stop if a 4-byte match starts here
                let mut found = false;
                let s0 = i.saturating_sub(63);
                for jj in s0..i {
                    if i + 4 <= n && raw[jj..jj + 4] == raw[i..i + 4] {
                        found = true;
                        break;
                    }
                }
                if found {
                    break;
                }
                i += 1;
            }
            let lit_len = i - lit_start;
            if o + 1 + lit_len >= n {
                return None; // Would not shrink -> Raw-Bypass!
            }
            out[o] = lit_len as u8; // high bit 0 -> literal run
            o += 1;
            out[o..o + lit_len].copy_from_slice(&raw[lit_start..i]);
            o += lit_len;
        }
    }
    if o < n { Some(o) } else { None }
}

fn lz4_tiny_decompress(src: &[u8], out: &mut [u8]) -> usize {
    let mut i = 0usize;
    let mut o = 0usize;
    while i < src.len() && o < out.len() {
        let tok = src[i];
        i += 1;
        if (tok & 0x80) != 0 {
            if i >= src.len() {
                break;
            }
            let mlen = ((tok & 0x7F) as usize) + 4;
            let moff = src[i] as usize;
            i += 1;
            if moff == 0 || moff > o {
                break;
            }
            for _ in 0..mlen {
                if o >= out.len() {
                    break;
                }
                out[o] = out[o - moff];
                o += 1;
            }
        } else {
            let llen = tok as usize;
            let take = llen.min(src.len() - i).min(out.len() - o);
            out[o..o + take].copy_from_slice(&src[i..i + take]);
            i += take;
            o += take;
        }
    }
    o
}

/// Worst case of a byte-escape string code: every non-ASCII byte misses the symbol table and costs an
/// escape and the byte. No table is trained here, so this bounds FSST and does not measure it.
fn escape_code_worst_case_len(raw: &[u8]) -> usize {
    let mut out_len = 0usize;
    for &b in raw {
        if b < 0x80 {
            out_len += 1;
        } else {
            out_len += 2; // escape + literal byte
        }
    }
    out_len
}

impl Default for DetachedCaptionSlab8K {
    fn default() -> Self {
        Self {
            dir: [CaptionDirEntry16::default(); 64],
            pool: [0u8; 7168],
        }
    }
}

impl DetachedCaptionSlab8K {
    fn reset(&mut self) {
        self.dir = [CaptionDirEntry16::default(); 64];
    }

    /// Stores a copy of `raw`. When the pool is full, live captions move down over the holes that replaced
    /// ones left, once, and the write is tried again. False, with every caption kept, when it still
    /// does not fit. `read_caption` copies out, so no reader holds a slice across the move.
    fn write_caption(&mut self, slot: usize, caption_id: u32, epoch: u32, raw: &[u8], pool_cursor: &mut usize) -> bool {
        if slot >= 64 || raw.len() > 512 {
            return false;
        }
        let mut comp_buf = [0u8; 512];
        let (data, flags) = match lz4_tiny_compress(raw, &mut comp_buf[..raw.len()]) {
            Some(clen) if clen < raw.len() => (&comp_buf[..clen], 1u16),
            _ => (raw, 0u16), // Raw-Bypass: strictly <= 1.00x!
        };
        if *pool_cursor + data.len() > self.pool.len() {
            let others = self.dir.iter().enumerate().filter(|&(i, _)| i != slot);
            let live: usize = others.map(|(_, e)| e.stored_len as usize).sum();
            if live + data.len() > self.pool.len() {
                return false;
            }
            self.dir[slot] = CaptionDirEntry16::default(); // replaced below
            *pool_cursor = self.compact();
        }
        let off = *pool_cursor;
        self.pool[off..off + data.len()].copy_from_slice(data);
        *pool_cursor += data.len();
        self.dir[slot] = CaptionDirEntry16 {
            caption_id,
            offset: off as u16,
            stored_len: data.len() as u16,
            raw_len: raw.len() as u16,
            flags,
            locale_epoch: epoch,
        };
        true
    }

    /// Moves the live captions to the front in offset order and returns the bytes they take.
    fn compact(&mut self) -> usize {
        let mut order: [u8; 64] = std::array::from_fn(|i| i as u8);
        order.sort_unstable_by_key(|&i| self.dir[i as usize].offset);
        let mut to = 0usize;
        for i in order {
            let e = &mut self.dir[i as usize];
            let (from, n) = (e.offset as usize, e.stored_len as usize);
            if n > 0 {
                self.pool.copy_within(from..from + n, to);
                e.offset = to as u16;
                to += n;
            }
        }
        to
    }

    fn read_caption(&self, slot: usize, out: &mut [u8; 512]) -> usize {
        if slot >= 64 {
            return 0;
        }
        let e = self.dir[slot];
        if e.raw_len == 0 {
            return 0;
        }
        let s = e.offset as usize;
        let slice = &self.pool[s..s + e.stored_len as usize];
        if (e.flags & 1) != 0 {
            lz4_tiny_decompress(slice, &mut out[..e.raw_len as usize])
        } else {
            let n = slice.len().min(512);
            out[..n].copy_from_slice(&slice[..n]);
            n
        }
    }
}

/// Independent oracle for the output bytes: parses the template text again for every call.
fn format_template_oracle(
    locale: LocaleId,
    template: &str,
    args: &LocArgs<'_>,
    work: &mut u64,
) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let bytes = template.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        *work += 1;
        if bytes[i] == b'{' {
            if let Some(rel_end) = template[i..].find('}') {
                let expr = &template[i + 1..i + rel_end];
                if let Some(arrow) = expr.find("->") {
                    // Runtime Fluent/MF2 plural select parser: `$count -> [zero]..|[one]..|*[other]..`
                    let cat = cldr_cardinal_plural(locale, args.count);
                    let want = match cat {
                        0 => "[zero]",
                        1 => "[one]",
                        2 => "[two]",
                        3 => "[few]",
                        4 => "[many]",
                        _ => "*[other]",
                    };
                    let branches = &expr[arrow + 2..];
                    let mut chosen = "";
                    for part in branches.split('|') {
                        *work += part.len() as u64;
                        let p = part.trim();
                        if let Some(rest) = p.strip_prefix(want) {
                            chosen = rest.trim();
                            break;
                        }
                        if let Some(rest) = p.strip_prefix("*[other]") {
                            chosen = rest.trim();
                        }
                    }
                    out.push_str(chosen);
                } else {
                    match expr {
                        "name" => {
                            out.push('\u{2068}');
                            for ch in args.name.chars() {
                                if !is_banned_bidi_or_newline(ch as u32) {
                                    out.push(ch);
                                }
                            }
                            out.push('\u{2069}');
                        }
                        "count" => {
                            out.push_str(&args.count.to_string());
                        }
                        "fixed" => {
                            let u = args.fixed_x100.unsigned_abs();
                            let sign = if args.fixed_x100 < 0 { "-" } else { "" };
                            let point = number_marks(locale).1;
                            out.push_str(&format!("{sign}{}{point}{:02}", u / 100, u % 100));
                        }
                        "date" => {
                            let (y, m, d) = args.ymd;
                            let s = match locale {
                                LocaleId::Ja
                                | LocaleId::ZhHans
                                | LocaleId::ZhHant
                                | LocaleId::Ko => format!("{y}/{m}/{d}"),
                                LocaleId::De | LocaleId::Fr | LocaleId::Es | LocaleId::Ar => {
                                    format!("{d}.{m}.{y}")
                                }
                                LocaleId::En => format!("{y}-{m}-{d}"),
                            };
                            out.push_str(&s);
                        }
                        "curr" => {
                            let (group, point, min_grouped) = number_marks(locale);
                            let e = args.exponent as usize;
                            let all = format!("{:0>width$}", args.amount_minor.unsigned_abs(), width = e + 1);
                            let (whole, frac) = all.split_at(all.len() - e);
                            let mut num = String::from(if args.amount_minor < 0 { "-" } else { "" });
                            for (k, d) in whole.chars().enumerate() {
                                if k > 0 && (whole.len() - k) % 3 == 0 && whole.len() >= min_grouped {
                                    num.push_str(group);
                                }
                                num.push(d);
                            }
                            if e > 0 {
                                num = num + point + frac;
                            }
                            let code = String::from_utf8_lossy(&args.currency);
                            if currency_code_first(locale) {
                                out.push_str(&format!("{code} {num}"));
                            } else {
                                out.push_str(&format!("{num} {code}"));
                            }
                        }
                        _ => {}
                    }
                }
                i += rel_end + 1;
                continue;
            }
        }
        let ch = template[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn plural_forms_for(locale: LocaleId) -> [&'static str; 6] {
    match locale {
        LocaleId::En => ["0 items", "item", "items", "items", "items", "items"],
        LocaleId::Ja => ["個", "個", "個", "個", "個", "個"],
        LocaleId::ZhHans => ["件", "件", "件", "件", "件", "件"],
        LocaleId::ZhHant => ["件", "件", "件", "件", "件", "件"],
        LocaleId::Ko => ["개", "개", "개", "개", "개", "개"],
        LocaleId::Es => ["artículos", "artículo", "artículos", "artículos", "de artículos", "artículos"],
        LocaleId::Fr => ["objet", "objet", "objets", "objets", "d’objets", "objets"],
        LocaleId::De => ["Stücke", "Stück", "Stücke", "Stücke", "Stücke", "Stücke"],
        LocaleId::Ar => ["لا عناصر", "عنصر واحد", "عنصران", "عناصر قليلة", "عنصراً", "عنصر"],
    }
}

fn build_locale_program(locale: LocaleId) -> ([LocOp16; 10], [&'static str; 10], &'static str) {
    let forms = plural_forms_for(locale);
    let prefix = match locale {
        LocaleId::En => "Hero ",
        LocaleId::Ja => "勇者",
        LocaleId::ZhHans => "勇者",
        LocaleId::ZhHant => "勇者",
        LocaleId::Ko => "용사 ",
        LocaleId::Es => "Héroe ",
        LocaleId::Fr => "Héros ",
        LocaleId::De => "Held ",
        LocaleId::Ar => "البطل ",
    };
    let mid = ": ";
    let sep = " | ";
    let lit_pool: [&'static str; 10] = [
        prefix, mid, sep, " ", forms[0], forms[1], forms[2], forms[3], forms[4], forms[5],
    ];
    let ops = [
        LocOp16::new(OP_EMIT_LIT, 0),
        LocOp16::new(OP_PUSH_SPAN, 1),
        LocOp16::new(OP_EMIT_ARG_FSI_PDI, 0),
        LocOp16::new(OP_POP_SPAN, 0),
        LocOp16::new(OP_EMIT_LIT, 1),
        LocOp16::new(OP_EMIT_INT, 0),
        LocOp16::new(OP_EMIT_LIT, 3),
        LocOp16::new(OP_SELECT_CLDR_PLURAL, 4),
        LocOp16::new(OP_EMIT_LIT, 2),
        LocOp16::new(OP_EMIT_DATE, 0),
    ];
    let template = match locale {
        LocaleId::En => "Hero {name}: {count} {count -> [zero] 0 items | [one] item | *[other] items} | {date}",
        LocaleId::Ja => "勇者{name}: {count} {count -> *[other] 個} | {date}",
        LocaleId::ZhHans => "勇者{name}: {count} {count -> *[other] 件} | {date}",
        LocaleId::ZhHant => "勇者{name}: {count} {count -> *[other] 件} | {date}",
        LocaleId::Ko => "용사 {name}: {count} {count -> *[other] 개} | {date}",
        LocaleId::Es => "Héroe {name}: {count} {count -> [one] artículo | [many] de artículos | *[other] artículos} | {date}",
        LocaleId::Fr => "Héros {name}: {count} {count -> [one] objet | [many] d’objets | *[other] objets} | {date}",
        LocaleId::De => "Held {name}: {count} {count -> [one] Stück | *[other] Stücke} | {date}",
        LocaleId::Ar => "البطل {name}: {count} {count -> [zero] لا عناصر | [one] عنصر واحد | [two] عنصران | [few] عناصر قليلة | [many] عنصراً | *[other] عنصر} | {date}",
    };
    (ops, lit_pool, template)
}

/// One part of a message as M6 holds it: parsed when the table loads, walked for each call.
enum M6Part {
    Lit(&'static str),
    Name,
    Count,
    Date,
    Plural([&'static str; 6]),
}

/// M6 at line 77: string keys, parsed patterns, one scratch String owned by the caller
/// (`sapphire_loc/src/localizer.rs` `resolve`) and a cache of shaped text (`sapphire_text/src/shape.rs`).
struct M6Loc {
    table: HashMap<&'static str, Vec<M6Part>>,
    scratch: String,
    shapes: HashMap<u64, (Box<str>, u32)>,
    captions: [String; 4],
}

impl M6Loc {
    fn new(programs: &[([LocOp16; 10], [&'static str; 10], &'static str); 9], keys: &[&'static str; 9]) -> Self {
        let parts = |(ops, lits, _): &([LocOp16; 10], [&'static str; 10], &'static str)| -> Vec<M6Part> {
            let part = |op: &LocOp16| {
                let imm = op.imm() as usize;
                Some(match op.op() {
                    OP_EMIT_LIT => M6Part::Lit(lits[imm]),
                    OP_EMIT_ARG_FSI_PDI => M6Part::Name,
                    OP_EMIT_INT => M6Part::Count,
                    OP_EMIT_DATE => M6Part::Date,
                    OP_SELECT_CLDR_PLURAL => M6Part::Plural(std::array::from_fn(|c| lits[imm + c])),
                    _ => return None, // span marks
                })
            };
            let mut v: Vec<M6Part> = ops.iter().filter_map(part).collect();
            v.shrink_to_fit();
            v
        };
        Self {
            table: keys.iter().copied().zip(programs.iter().map(parts)).collect(),
            scratch: String::new(),
            shapes: HashMap::new(),
            captions: Default::default(),
        }
    }

    /// Formats into the scratch string. Work: key bytes hashed, parts walked, bytes written.
    fn format(&mut self, key: &str, locale: LocaleId, args: &LocArgs<'_>, work: &mut u64) {
        let out = &mut self.scratch;
        out.clear();
        *work += key.len() as u64;
        for part in self.table.get(key).map(Vec::as_slice).unwrap_or(&[]) {
            *work += 1;
            match part {
                M6Part::Lit(s) => out.push_str(s),
                M6Part::Name => {
                    out.push('\u{2068}');
                    out.extend(args.name.chars().filter(|&c| !is_banned_bidi_or_newline(c as u32)));
                    out.push('\u{2069}');
                }
                M6Part::Count => {
                    let _ = write!(out, "{}", args.count);
                }
                M6Part::Date => {
                    let (y, m, d) = args.ymd;
                    let _ = match locale {
                        LocaleId::Ja | LocaleId::ZhHans | LocaleId::ZhHant | LocaleId::Ko => {
                            write!(out, "{y}/{m}/{d}")
                        }
                        LocaleId::De | LocaleId::Fr | LocaleId::Es | LocaleId::Ar => {
                            write!(out, "{d}.{m}.{y}")
                        }
                        LocaleId::En => write!(out, "{y}-{m}-{d}"),
                    };
                }
                M6Part::Plural(forms) => {
                    out.push_str(forms[cldr_cardinal_plural(locale, args.count) as usize]);
                }
            }
        }
        *work += out.len() as u64;
    }

    /// The scratch text shaped. Work: bytes hashed, then the bytes compared on a hit.
    fn shape(&mut self, locale: LocaleId, work: &mut u64) -> u32 {
        let text = self.scratch.as_str();
        let key = hash_utf8_words(text.as_bytes()) ^ (locale as u64);
        *work += text.len() as u64;
        if let Some((held, adv)) = self.shapes.get(&key) {
            if **held == *text {
                *work += text.len() as u64;
                return *adv;
            }
        }
        let adv = shape_uncached_bytes(text.as_bytes(), work);
        self.shapes.insert(key, (text.into(), adv));
        adv
    }

    /// Heap and inline bytes held between calls. The literal text itself is the same on both arms.
    fn bytes(&self) -> u64 {
        let parts: usize = self.table.values().map(|v| v.capacity() * size_of::<M6Part>()).sum();
        let held: usize = self.shapes.values().map(|(t, _)| t.len()).sum();
        let captions: usize = self.captions.iter().map(String::capacity).sum();
        (size_of_val(self)
            + self.table.capacity() * size_of::<(&str, Vec<M6Part>)>()
            + parts
            + self.scratch.capacity()
            + self.shapes.capacity() * size_of::<(u64, (Box<str>, u32))>()
            + held
            + captions) as u64
    }
}

/// v2: op words and literal references, caption slab, output buffer, span marks, shape cache.
fn o5_v2_bytes(
    programs: &[([LocOp16; 10], [&'static str; 10], &'static str); 9],
    slab: &DetachedCaptionSlab8K,
    out: &[u8; 512],
    spans: &[SpanMark; 8],
    cache: &ShapeRunCache64,
) -> u64 {
    let code: usize = programs.iter().map(|(ops, lits, _)| size_of_val(ops) + size_of_val(lits)).sum();
    (code + size_of_val(slab) + size_of_val(out) + size_of_val(spans) + size_of_val(cache)) as u64
}

/// Prices in every locale: the same amount and currency everywhere, only separators and order differ.
const O5_PRICES: [(i64, [u8; 3], u8); 4] =
    [(1999, *b"JPY", 0), (1999, *b"USD", 2), (-1_234_567, *b"EUR", 2), (1_234_567, *b"KWD", 3)];
const O5_PRICE_OPS: [LocOp16; 2] = [LocOp16::new(OP_EMIT_CURRENCY, 0), LocOp16::new(OP_HALT, 0)];

fn run_o5() -> KernelReport {
    const CALLS: usize = 4096;
    let mut programs = [([LocOp16::default(); 10], [""; 10], ""); 9];
    const LOC_KEYS: [&str; 9] = [
        "hud.hero.loot.en",
        "hud.hero.loot.ja",
        "hud.hero.loot.zh_hans",
        "hud.hero.loot.zh_hant",
        "hud.hero.loot.ko",
        "hud.hero.loot.es",
        "hud.hero.loot.fr",
        "hud.hero.loot.de",
        "hud.hero.loot.ar",
    ];
    for (i, &loc) in ALL_LOCALES.iter().enumerate() {
        programs[i] = build_locale_program(loc);
    }
    let mut m6 = M6Loc::new(&programs, &LOC_KEYS);

    // Build ChunkIndexV2 with 64 verbose codex entries spanning >= 4 chunks (each 240 B -> 15,360 B = 4 chunks!)
    let mut codex_blobs = Vec::with_capacity(64);
    for i in 0..64u32 {
        let s = format!(
            "Codex#{i:02}: Sapphire lore entry verifying multi-chunk ChunkIndexV2 spans cleanly across four 4 KiB blocks without any fixed-64 block corruption [tag={:08x}].............................................................................",
            fnv1a64(&i.to_le_bytes()) as u32
        );
        codex_blobs.push(s.into_bytes());
    }
    let codex_refs: Vec<(u32, &[u8])> = codex_blobs
        .iter()
        .enumerate()
        .map(|(i, b)| (i as u32, b.as_slice()))
        .collect();
    let chunk_index = ChunkIndexV2::build(&codex_refs).expect("dense ids and short entries");

    // A CJK caption is stored in no more than its raw bytes
    let cjk_caption_60 = "蒼穹の境界に響く古の詠唱、失われた星図が静かに光を放ち、旅人たちは新たな時代への扉を押し開いて歩き出した。";
    let mut slab = DetachedCaptionSlab8K::default();
    let mut pool_cursor = 0usize;
    let cjk_stored_ok = slab.write_caption(0, 1001, 1, cjk_caption_60.as_bytes(), &mut pool_cursor);
    let cjk_stored_len = slab.dir[0].stored_len as usize;
    let cjk_raw_len = cjk_caption_60.len();
    let escape_worst = escape_code_worst_case_len(cjk_caption_60.as_bytes());
    let mut cjk_readback = [0u8; 512];
    let cjk_read_n = slab.read_caption(0, &mut cjk_readback);
    let cjk_ok = cjk_stored_ok
        && cjk_stored_len <= cjk_raw_len
        && &cjk_readback[..cjk_read_n] == cjk_caption_60.as_bytes();

    // Verify all 64 codex entries across >= 4 chunks, after the checks that a load makes
    let mut codex_w = 0u64;
    let mut codex_ok = chunk_index.chunks.len() >= 4
        && chunk_index.check().is_ok()
        && programs.iter().all(|(ops, lits, _)| verify_sloc(ops, lits).is_ok())
        && verify_sloc(&O5_PRICE_OPS, &[]).is_ok();
    for i in 0..64u32 {
        if chunk_index.get(i, &mut codex_w) != Some(codex_blobs[i as usize].as_slice()) {
            codex_ok = false;
        }
    }

    // Workload calls: 54 distinct active HUD/dialogue entries (ALL 9 locales x ALL 6 Arabic plural forms 0,1,2,5,42,100)
    // repeated across frames (~76 frames = 4,096 calls), fitting cleanly in 64-entry ShapeRunCache64!
    const ARABIC_COUNTS: [i64; 6] = [0, 1, 2, 5, 42, 100];
    const NAMES: [&str; 4] = ["Aoi", "Ren", "Sora", "Kaito"];

    let mut stack_buf = [0u8; 512];
    let mut spans = [SpanMark::default(); 8];
    let mut shape_cache = ShapeRunCache64::default();
    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut utf8_parity_ok = true;

    for call in 0..CALLS {
        let slot_id = call % 54;
        let loc_idx = slot_id % 9;
        let loc = ALL_LOCALES[loc_idx];
        let count = ARABIC_COUNTS[slot_id / 9];
        let name = NAMES[loc_idx & 3];
        let args = LocArgs {
            name,
            count,
            fixed_x100: -50,
            gender: (slot_id % 3) as u8,
            ymd: (2026, 12, 17),
            amount_minor: 1995,
            currency: *b"USD",
            exponent: 2,
        };

        // M6: string key, parsed parts into the caller's String, shape cache that compares the text
        m6.format(LOC_KEYS[loc_idx], loc, &args, &mut base_work);
        let b_adv = m6.shape(loc, &mut base_work);
        if call < 4 {
            m6.captions[call].clear();
            m6.captions[call].push_str(&m6.scratch);
        }
        let oracle = format_template_oracle(loc, programs[loc_idx].2, &args, &mut 0);

        // v2: dense LocId + 14-op zero-alloc stack VM + ShapeRunCache64 keyed by actual formatted UTF-8 hash
        let (ref ops, ref pool, _) = programs[loc_idx];
        let (v_len, _sc, _spoof) = exec_sloc_vm(
            loc,
            ops,
            pool,
            &args,
            &mut stack_buf,
            &mut spans,
            &mut v2_work,
        )
        .expect("every message fits 512 bytes");
        v2_work += v_len as u64; // bytes hashed
        let key = ShapeRunKey16 {
            text_hash64: hash_utf8_words(&stack_buf[..v_len]),
            font_style_px: 0x0010_0100,
            locale_script: loc_idx as u16,
            max_width_px: 480,
        };
        let v_adv = shape_cache.shape_cached(key, &stack_buf[..v_len], &mut v2_work);
        if call < 4 {
            utf8_parity_ok &= slab.write_caption(1 + call, call as u32, 1, &stack_buf[..v_len], &mut pool_cursor);
        }

        if oracle.as_bytes() != &stack_buf[..v_len] || m6.scratch != oracle || v_adv != b_adv {
            utf8_parity_ok = false;
        }
    }

    // BiDi U+202E RLO spoof rejection check
    let spoof_args = LocArgs {
        name: "Evil\u{202E}Admin",
        count: 1,
        fixed_x100: 100,
        gender: 0,
        ymd: (2026, 12, 17),
        amount_minor: 500,
        currency: *b"USD",
        exponent: 2,
    };
    let mut sp_w = 0u64;
    let (sp_len, sp_cnt, spoof_caught) = exec_sloc_vm(
        LocaleId::En,
        &programs[0].0,
        &programs[0].1,
        &spoof_args,
        &mut stack_buf,
        &mut spans,
        &mut sp_w,
    )
    .expect("a short name fits");
    let sp_str = std::str::from_utf8(&stack_buf[..sp_len]).unwrap_or("");
    let bidi_ok = spoof_caught
        && sp_cnt == 1
        && spans[0].style_id == 1
        && spans[0].start < spans[0].end
        && !sp_str.contains('\u{202E}')
        && sp_str.contains('\u{2068}')
        && sp_str.contains('\u{2069}');

    // A -> B -> C locale swap: captions are copies, so each one still reads back
    let swap_ok = {
        let mut s2 = DetachedCaptionSlab8K::default();
        let mut cur = 0usize;
        let stored = s2.write_caption(0, 1, 1, "Locale A line".as_bytes(), &mut cur)
            && s2.write_caption(1, 2, 2, cjk_caption_60.as_bytes(), &mut cur)
            && s2.write_caption(2, 3, 3, "البطل 100 عنصر".as_bytes(), &mut cur);
        let mut tmp = [0u8; 512];
        let n0 = s2.read_caption(0, &mut tmp);
        let ok0 = &tmp[..n0] == b"Locale A line";
        let n1 = s2.read_caption(1, &mut tmp);
        let ok1 = &tmp[..n1] == cjk_caption_60.as_bytes();
        let n2 = s2.read_caption(2, &mut tmp);
        let ok2 = &tmp[..n2] == "البطل 100 عنصر".as_bytes();
        stored && ok0 && ok1 && ok2
    };

    let invariant_ok = utf8_parity_ok && codex_ok && cjk_ok && bidi_ok && swap_ok;

    // Timed paired benchmark (zero heap allocs inside v2 closure!)
    let mut t_buf = [0u8; 512];
    let mut t_spans = [SpanMark::default(); 8];
    let mut t_cache = ShapeRunCache64::default();
    let mut t_slab = DetachedCaptionSlab8K::default();
    let mut t_m6 = M6Loc::new(&programs, &LOC_KEYS);

    let (base_us, v2_us, _b_ret, v2_ret) = measure_pair_us(
        2,
        6,
        || {
            let mut w = 0u64;
            let mut acc = 0u64;
            for call in 0..CALLS {
                let slot_id = call % 54;
                let loc_idx = slot_id % 9;
                let loc = ALL_LOCALES[loc_idx];
                let args = LocArgs {
                    name: NAMES[loc_idx & 3],
                    count: ARABIC_COUNTS[slot_id / 9],
                    fixed_x100: -50,
                    gender: 0,
                    ymd: (2026, 12, 17),
                    amount_minor: 1995,
                    currency: *b"USD",
                    exponent: 2,
                };
                t_m6.format(LOC_KEYS[loc_idx], loc, &args, &mut w);
                let adv = t_m6.shape(loc, &mut w);
                if call < 4 {
                    t_m6.captions[call].clear();
                    t_m6.captions[call].push_str(&t_m6.scratch);
                }
                acc = acc.wrapping_add(adv as u64).wrapping_add(t_m6.scratch.len() as u64);
            }
            acc
        },
        || {
            let mut w = 0u64;
            let mut acc = 0u64;
            t_slab.reset();
            let mut cur = 0usize;
            for call in 0..CALLS {
                let slot_id = call % 54;
                let loc_idx = slot_id % 9;
                let loc = ALL_LOCALES[loc_idx];
                let count = ARABIC_COUNTS[slot_id / 9];
                let args = LocArgs {
                    name: NAMES[loc_idx & 3],
                    count,
                    fixed_x100: -50,
                    gender: 0,
                    ymd: (2026, 12, 17),
                    amount_minor: 1995,
                    currency: *b"USD",
                    exponent: 2,
                };
                let (ref ops, ref pool, _) = programs[loc_idx];
                let (v_len, _, _) =
                    exec_sloc_vm(loc, ops, pool, &args, &mut t_buf, &mut t_spans, &mut w)
                        .unwrap_or_default();
                let key = ShapeRunKey16 {
                    text_hash64: hash_utf8_words(&t_buf[..v_len]),
                    font_style_px: 0x0010_0100,
                    locale_script: loc_idx as u16,
                    max_width_px: 480,
                };
                let adv = t_cache.shape_cached(key, &t_buf[..v_len], &mut w);
                if call < 4 {
                    let _ = t_slab.write_caption(call, call as u32, 1, &t_buf[..v_len], &mut cur);
                }
                acc = acc.wrapping_add(adv as u64).wrapping_add(v_len as u64);
            }
            acc
        },
    );

    let mut price_ok = true;
    let mut digest = 0x0505_0000_5A99_0005u64;
    for (i, &loc) in ALL_LOCALES.iter().enumerate() {
        let args = LocArgs {
            name: "Aoi",
            count: ARABIC_COUNTS[i % 6],
            fixed_x100: 1250,
            gender: 0,
            ymd: (2026, 12, 17),
            amount_minor: 1995,
            currency: *b"USD",
            exponent: 2,
        };
        let mut w = 0u64;
        let (n, _, _) = exec_sloc_vm(
            loc,
            &programs[i].0,
            &programs[i].1,
            &args,
            &mut stack_buf,
            &mut spans,
            &mut w,
        )
        .expect("every message fits 512 bytes");
        digest = mix_u64(digest, fnv1a64(&stack_buf[..n]));
        for (amount_minor, currency, exponent) in O5_PRICES {
            let args = LocArgs { amount_minor, currency, exponent, ..args };
            let priced = exec_sloc_vm(loc, &O5_PRICE_OPS, &[], &args, &mut stack_buf, &mut spans, &mut w);
            let (n, _, _) = priced.expect("a price fits 512 bytes");
            price_ok &= &stack_buf[..n] == format_template_oracle(loc, "{curr}", &args, &mut w).as_bytes();
            digest = mix_u64(digest, fnv1a64(&stack_buf[..n]));
        }
    }
    digest = mix_u64(digest, black_box_u64(v2_ret));
    let invariant_ok = invariant_ok && price_ok;

    let baseline_bytes = m6.bytes();
    let v2_bytes = o5_v2_bytes(&programs, &slab, &stack_buf, &spans, &shape_cache);

    KernelReport {
        id: "O5",
        name: "loc_sloc_bytecode_shaping_v2",
        subsystem: "D19/UX6",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(baseline_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok,
        notes: format!(
            "work=bytes written+hashed+compared, both arms cache shaped text; CJK stored {}B<=raw {}B \
             (escape-code worst case {}B, not measured); {} codex chunks",
            cjk_stored_len,
            cjk_raw_len,
            escape_worst,
            chunk_index.chunks.len()
        ),
    }
}

// ============================================================================
// Public Submodule Entrypoint
// ============================================================================

pub fn run_all() -> Vec<KernelReport> {
    check_abi_layouts();
    // Touch det_isqrt_u64 & measure_us lightly in a const-time sanity check to keep imports clean
    let _ = black_box_u64(det_isqrt_u64(144));
    let _ = measure_us(0, 1, || black_box_u64(1));
    vec![run_o1(), run_o2(), run_o3(), run_o4(), run_o5()]
}

// ============================================================================
// Comprehensive Unit Tests & Negative Controls (>= 15 required; 21 provided)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o1_exact_rect_and_quad_parity_vs_full_tree_oracle() {
        let mut base = O1TreeFixture::build(0xA101);
        let mut v2 = base.clone();
        let mut dmg = DamageTileMask72::default();
        let mut out = vec![UiQuadInstance24::default(); O1_NODES];
        let mut bw = 0u64;
        let mut vw = 0u64;
        for step in 0..8usize {
            let leaf = 1 + (3 + step) * O1_PANEL_SIZE + 4;
            base.specs[leaf].text_len = 20 + (step as u16) * 3;
            v2.specs[leaf].text_len = 20 + (step as u16) * 3;
            v2.mark_dirty_v2(leaf);
            base.layout_full_oracle(&mut bw);
            let emitted = v2.layout_and_cull_v2(&mut dmg, &mut out, &mut vw);
            assert!(emitted < 256, "damage tile cull must avoid full-screen rebuild");
        }
        assert_eq!(base.rects, v2.rects);
        assert_eq!(base.quads, v2.quads);
    }

    #[test]
    fn o1_layout_contained_halts_bubble_while_uncontained_propagates() {
        let mut tree = O1TreeFixture::build(0xA102);
        let contained_panel = 1 + 4 * O1_PANEL_SIZE;
        let contained_leaf = contained_panel + 5;
        let top_contained = tree.mark_dirty_v2(contained_leaf);
        assert_eq!(top_contained, contained_panel);
        assert_eq!(tree.meta[0].dirty_flags, 0);

        let top_uncontained = tree.mark_dirty_v2(2030);
        assert_eq!(top_uncontained, 0);
        assert_ne!(tree.meta[0].dirty_flags, 0);
    }

    #[test]
    fn o1_pill_grid_zero_overlap_4k_16_pill_stress() {
        let mut grid = PillGrid576::default();
        let (desired, prios) = make_pill_stress_4k(19);
        let mut w = 0u64;
        let placed = grid.solve_16(&desired, &prios, 3840, 2160, &mut w);
        assert_eq!(placed, 16);
        for i in 0..placed {
            for j in (i + 1)..placed {
                assert!(
                    !aabb_overlap(grid.placed_aabb[i], grid.placed_aabb[j]),
                    "pills {} and {} overlap!",
                    i,
                    j
                );
            }
        }
    }

    #[test]
    fn o1_pill_grid_hysteresis_2_frame_pan_no_oscillation() {
        let mut grid = PillGrid576::default();
        let (desired_f0, prios) = make_pill_stress_4k(10);
        let mut w = 0u64;
        assert_eq!(grid.solve_16(&desired_f0, &prios, 3840, 2160, &mut w), 16);
        let f0_prev = grid.prev_aabb;

        // Pan all pills by +4 px (inside 12 px hysteresis deadband): placed positions must NOT oscillate!
        let mut desired_f1 = desired_f0;
        for d in &mut desired_f1 {
            d[0] += 4;
            d[2] += 4;
            d[1] += 3;
            d[3] += 3;
        }
        let placed1 = grid.solve_16(&desired_f1, &prios, 3840, 2160, &mut w);
        assert_eq!(placed1, 16);
        let mut stayed = 0usize;
        for i in 0..16 {
            if grid.prev_aabb[i] == f0_prev[i] {
                stayed += 1;
            }
        }
        assert!(stayed >= 12, "hysteresis must hold pills steady during 4px pan, only {stayed}/16 held");
        for i in 0..placed1 {
            for j in (i + 1)..placed1 {
                assert!(!aabb_overlap(grid.placed_aabb[i], grid.placed_aabb[j]));
            }
        }
    }

    #[test]
    fn o1_nudged_pill_returns_to_its_free_anchor_after_30_frames() {
        let mut grid = PillGrid576::default();
        let mut want = [[0i16; 4]; 16];
        for (i, d) in want.iter_mut().enumerate() {
            *d = [200 * i as i16, 100, 200 * i as i16 + 150, 136];
        }
        let mut prio = [500u16; 16];
        prio[0] = 1000;
        want[1] = [1000, 1500, 1150, 1536];
        want[0] = want[1]; // pill 0 blocks pill 1
        let mut w = 0;
        assert_eq!(grid.solve_16(&want, &prio, 3840, 2160, &mut w), 16);
        assert_eq!(grid.prev_aabb[1], [1000, 1460, 1150, 1496]);
        want[0] = [0, 100, 150, 136]; // the blocker leaves
        for frame in 1..PILL_RETURN_FRAMES {
            grid.solve_16(&want, &prio, 3840, 2160, &mut w);
            assert_eq!(grid.prev_aabb[1][1], 1460, "frame {frame}");
        }
        // one blocked frame starts the count again
        want[0] = want[1];
        grid.solve_16(&want, &prio, 3840, 2160, &mut w);
        want[0] = [0, 100, 150, 136];
        for _ in 1..PILL_RETURN_FRAMES {
            grid.solve_16(&want, &prio, 3840, 2160, &mut w);
        }
        assert_eq!(grid.prev_aabb[1][1], 1460);
        grid.solve_16(&want, &prio, 3840, 2160, &mut w);
        assert_eq!(grid.prev_aabb[1], want[1]);
        // the 5-bit counters do not disturb one another
        for i in 0..16 {
            grid.set_base_free_frames(i, (i as u16 * 7) & 31);
        }
        for i in 0..16 {
            assert_eq!(grid.base_free_frames(i), (i as u16 * 7) & 31);
        }
    }

    #[test]
    fn o1_m6_baseline_does_the_same_layout_and_bytes_are_the_allocated_state() {
        let mut full = O1TreeFixture::build(0xA10A);
        let mut m6 = full.clone();
        let mut v2 = full.clone();
        let (mut mw, mut vw) = (0u64, 0u64);
        let mut d = DamageTileMask72::default();
        let mut out = vec![UiQuadInstance24::default(); O1_NODES];
        for step in 0..12usize {
            for t in [&mut full, &mut m6, &mut v2] {
                let leaf = 1 + (step % 30) * O1_PANEL_SIZE + 2 + step % 7;
                t.specs[leaf].text_len = 10 + step as u16 * 5;
                t.mark_dirty_v2(leaf);
            }
            full.layout_full_oracle(&mut 0);
            m6.layout_m6_baseline(&mut mw);
            v2.layout_and_cull_v2(&mut d, &mut out, &mut vw);
            assert!(m6.rects == full.rects && m6.quads == full.quads, "step {step}");
            assert!(v2.rects == full.rects && v2.quads == full.quads, "step {step}");
        }
        // the layout part costs both arms the same, so the baseline is at most 12 * 2,048 above it
        assert!(mw > 12 * 2048 && vw < mw);
        let g = PillGrid576::default();
        assert_eq!(o1_base_bytes(&m6, &[[0; 4]; 16]), 2048 * (24 + 148) + 256 + 4 + 128);
        assert_eq!(o1_v2_bytes(&v2, &out, &d, &g), 2048 * (24 + 148 + 16 + 24) + 256 + 4 + 72 + 576);
    }

    #[test]
    fn o1_dirty_panel_sibling_reflow_exact_parity() {
        let mut base = O1TreeFixture::build(0xA109);
        let mut v2 = base.clone();
        let mut dmg = DamageTileMask72::default();
        let mut out = vec![UiQuadInstance24::default(); O1_NODES];
        let mut bw = 0u64;
        let mut vw = 0u64;
        // Mutate a text leaf in row 0 of panel 4 to long wrapped text -> must push rows 1..6 down!
        let panel = 1 + 4 * O1_PANEL_SIZE;
        let row0_leaf = panel + 2;
        let row2 = panel + 1 + 2 * 9;
        let old_row2_y = v2.rects[row2].y;
        base.specs[row0_leaf].text_len = 80;
        base.specs[row0_leaf].pref_w = 64;
        v2.specs[row0_leaf].text_len = 80;
        v2.specs[row0_leaf].pref_w = 64;
        v2.mark_dirty_v2(row0_leaf);
        base.layout_full_oracle(&mut bw);
        let _ = v2.layout_and_cull_v2(&mut dmg, &mut out, &mut vw);
        assert!(
            v2.rects[row2].y > old_row2_y,
            "sibling row 2 must reflow downward when row 0 text wraps"
        );
        assert_eq!(base.rects, v2.rects);
        assert_eq!(base.quads, v2.quads);
    }

    #[test]
    fn o2_spring_30_60_120_240hz_vrr_trajectory_parity() {
        for &(omega, zeta) in &[(18.0f32, 0.5f32), (24.0, 1.0), (30.0, 1.6)] {
            assert!(spring_vrr_ok(omega, zeta), "omega={omega} zeta={zeta}");
        }
    }

    #[test]
    fn o2_spring_midflight_check_rejects_zero_and_wrong_matrices() {
        let bank = SpringBankSoA::build(0xB201, 1.0 / 60.0);
        assert!(spring_trajectory_ok(&bank));
        let mut bad = bank.clone();
        bad.presets = [SpringPresetMat16::default(); 8];
        assert!(!spring_trajectory_ok(&bad), "zero matrices jump to the target at once");
        bad = bank.clone();
        bad.presets[4].pv *= 1.02;
        assert!(!spring_trajectory_ok(&bad), "a 2% error in one matrix");
        // the f64 reference: undamped, after half a period, is at the mirror position
        let half = std::f64::consts::PI / 24.0;
        assert!((spring_offset_f64(24.0, 0.0, 100.0, half) + 100.0).abs() < 1e-9);
    }

    #[test]
    fn o2_spring_settles_for_targets_up_to_50000_px() {
        for (omega, zeta) in O2_PRESETS {
            for hz in [60u32, 120, 240] {
                let mat = SpringPresetMat16::from_params(omega, zeta, 1.0 / hz as f32);
                for target in [1_000.0f32, 1_900.0, 2_100.0, 8_192.0, 50_000.0] {
                    let (mut x, mut v, mut rest) = (target - 120.0, 0.0f32, false);
                    for _ in 0..20 * hz {
                        (x, v, rest) = mat.step(x, v, target);
                        if rest {
                            break;
                        }
                    }
                    assert!(rest && x == target && v == 0.0, "omega={omega} zeta={zeta} hz={hz} target={target} x={x}");
                }
            }
        }
    }

    #[test]
    fn o2_row_pool_covers_the_viewport_with_the_shortest_rows() {
        let mut s = ScrollFenwick::build(0xB203);
        for row in 0..200 {
            assert!(s.update_height(row, O2_MIN_ROW_PX, &mut 0));
        }
        assert!(!s.update_height(5, O2_MIN_ROW_PX - 1, &mut 0), "a shorter row is refused");
        assert_eq!(s.heights[5], O2_MIN_ROW_PX);
        let mut pool = vec![VisibleRow16::default(); O2_ROW_POOL];
        for (vh, want) in [(1080, 46), (2160, 91)] {
            let (first, y, n) = s.resolve_viewport_v2(12, vh, &mut pool, &mut 0);
            assert_eq!((first, y, n), (0, 0, want));
            let last = pool[n - 1];
            assert!(i32::from(last.local_y_q2) / 4 + i32::from(last.height_px) >= vh, "blank at the bottom");
        }
    }

    #[test]
    fn o2_three_scroll_methods_agree_and_bytes_are_the_allocated_state() {
        let mut s = ScrollFenwick::build(0xB204);
        let mut p = PrefixScroll::build(&s.heights);
        for (row, h) in [(0usize, 60u16), (77_777, 24), (99_999, 160)] {
            p.update_height(row, s.heights[row], h, &mut 0);
            assert!(s.update_height(row, h, &mut 0));
        }
        let (mut a, mut b) = (vec![VisibleRow16::default(); O2_ROW_POOL], vec![VisibleRow16::default(); O2_ROW_POOL]);
        let mut rng = SplitMix64::new(9);
        for i in 0..64 {
            let y = [-5, 0, 59, 60, s.total_height as i64 + 9].get(i).copied().unwrap_or((rng.next_u64() % s.total_height) as i64);
            let r = s.resolve_viewport_scan(y, 1080, &mut a, &mut 0);
            assert_eq!(r, s.resolve_viewport_v2(y, 1080, &mut b, &mut 0));
            assert_eq!(a[..r.2], b[..r.2]);
            assert_eq!(p.first_row(y, &mut 0), (r.0, r.1));
        }
        let bank = SpringBankSoA::build(1, 1.0 / 60.0);
        let springs = 512 * 14 + 8 * 16;
        assert_eq!(o2_base_bytes(&s, &bank, &a), 200_000 + 92 * 16 + springs);
        let ring = SpringJournalRing::new();
        assert_eq!(o2_v2_bytes(&s, &bank, &a, &ring), 200_000 + 92 * 16 + springs + 25_004 + 64 + 528);
    }

    #[test]
    fn o2_spring_critical_boundary_and_extreme_omega_finite_zero_nan() {
        let dt = 1.0 / 60.0;
        let lo = SpringPresetMat16::from_params(25.0, 1.0 - 1.0e-7, dt);
        let mid = SpringPresetMat16::from_params(25.0, 1.0, dt);
        let hi = SpringPresetMat16::from_params(25.0, 1.0 + 1.0e-7, dt);
        assert!(det_abs_f32(lo.pp - mid.pp) < 1.0e-4);
        assert!(det_abs_f32(hi.pp - mid.pp) < 1.0e-4);
        let stiff = SpringPresetMat16::from_params(3000.0, 1.8, dt);
        assert!(stiff.pp.is_finite() && stiff.pv.is_finite() && stiff.vp.is_finite() && stiff.vv.is_finite());
        let (x1, v1, _) = stiff.step(0.0, 0.0, 100.0);
        assert!(x1.is_finite() && v1.is_finite());
        let (x2, v2, settled) = stiff.step(x1, v1, 100.0);
        assert!(x2.is_finite() && v2.is_finite() && settled);
    }

    #[test]
    fn o2_spring_interrupt_and_reverse_scrub_exact_restore() {
        let dt = 1.0 / 60.0;
        let mat = SpringPresetMat16::from_params(24.0, 0.65, dt);
        let mut ring = SpringJournalRing::new();
        let (mut x, mut v) = (10.0f32, 0.0f32);
        let mut saved = (0.0f32, 0.0f32);
        for t in 0..40u32 {
            let tgt = if t < 15 { 100.0 } else { -50.0 };
            ring.record(t, x, v, tgt);
            if t == 22 {
                saved = (x, v);
            }
            let (nx, nv, _) = mat.step(x, v, tgt);
            x = nx;
            v = nv;
        }
        let rec = ring.scrub_to_tick(22).expect("tick 22 must remain in 32-entry ring");
        assert_eq!(rec.pos.to_bits(), saved.0.to_bits());
        assert_eq!(rec.vel.to_bits(), saved.1.to_bits());
    }

    #[test]
    fn o2_fenwick_virtual_scroll_row_99999_rebase_and_exact_parity() {
        let mut scroll = ScrollFenwick::build(0xB202);
        assert!(scroll.update_height(0, 160, &mut 0) && scroll.update_height(99_999, 144, &mut 0));
        assert!(scroll.total_height > 6_000_000, "100k rows must exceed 6M px");
        let mut pool = vec![VisibleRow16::default(); O2_ROW_POOL];
        let mut base_pool = pool.clone();
        let mut bw = 0u64;
        let mut vw = 0u64;
        let q_end = (scroll.total_height as i64) - 200;
        let b = scroll.resolve_viewport_scan(q_end, 1080, &mut base_pool, &mut bw);
        let v = scroll.resolve_viewport_v2(q_end, 1080, &mut pool, &mut vw);
        assert_eq!(b, v);
        assert!(pool[v.2 - 1].row_id == 99_999);
        for s in 0..v.2 {
            // Rebased local_y_q2 stays safely inside Q13.2 [-8192..8191] despite y > 6M px!
            assert!(pool[s].local_y_q2 >= -1024 && pool[s].local_y_q2 <= 6000);
        }
    }

    #[test]
    fn o3_bump_shelf_byte_exact_atlas_and_256b_alignment() {
        let mut rng = SplitMix64::new(0xC303);
        let mut glyphs = [[0u8; O3_GLYPH_W * O3_GLYPH_H]; O3_GLYPH_COUNT];
        for g in &mut glyphs {
            for b in g.iter_mut() {
                *b = (rng.next_u32() & 0xFF) as u8;
            }
        }
        let mut bump = BumpShelfAtlasV2::new();
        let mut v2_stage = vec![0u8; 65_536];
        let mut bands = [UploadBand16::default(); 8];
        let mut coords = [(0u16, 0u16); O3_GLYPH_COUNT];
        let mut v2_atlas = vec![0u8; O3_ATLAS_W * O3_ATLAS_H];
        let mut m6 = M6PageBands::new();
        let mut base_atlas = vec![0u8; O3_ATLAS_W * O3_ATLAS_H];
        let mut vw = 0u64;
        let mut bw = 0u64;
        let bc = bump.pack_bump_bands(&glyphs, &mut v2_stage, &mut bands, &mut coords, &mut vw);
        assert!((2..=4).contains(&bc));
        for b in &bands[..bc] {
            assert_eq!(b.row_pitch % 256, 0);
        }
        apply_upload_bands(&mut v2_atlas, &v2_stage, &bands[..bc]);
        // M6 joins the same glyphs into tight bands: as many bytes, one write for each shelf
        assert_eq!(m6.pack(&glyphs, &coords, &mut bw), 65_536);
        assert_eq!(m6.bands.len(), 8);
        apply_upload_bands(&mut base_atlas, &m6.texels, &m6.bands);
        assert_eq!(v2_atlas, base_atlas);
        // glyphs with gaps between them stay apart, in any order
        for (i, c) in coords.iter_mut().enumerate() {
            let k = (i * 37) % O3_GLYPH_COUNT;
            *c = ((k % 64 * 16) as u16, (k / 64 * 16) as u16);
        }
        base_atlas.fill(0);
        assert_eq!(m6.pack(&glyphs, &coords, &mut bw), 65_536);
        assert_eq!(m6.bands.len(), 512);
        apply_upload_bands(&mut base_atlas, &m6.texels, &m6.bands);
        for (g, &(x, y)) in glyphs.iter().zip(&coords) {
            for r in 0..O3_GLYPH_H {
                let at = (y as usize + r) * O3_ATLAS_W + x as usize;
                assert_eq!(base_atlas[at..at + 8], g[r * 8..r * 8 + 8]);
            }
        }
        let h = UiHeader64::new_profile(true, false, HdrOutputMode::Sdr);
        assert_eq!(m6.bytes(), 512 * 4 + 512 * 16 + 65_536);
        assert_eq!(o3_v2_bytes(&v2_stage, &bands, &bump, &h, &[[0; 4]; 256]), 65_536 + 128 + 264 + 64 + 2_048);
        assert_eq!(m6_scissor_draws(&[1, 1, 2, 1], &mut bw), 3);
    }

    #[test]
    fn o3_gamut_matrix_and_paper_white_follow_the_output_mode() {
        for mode in HDR_MODES {
            let h = UiHeader64::new_profile(false, false, mode);
            let red = mat3_mul_vec(h.m_ui_color(), [1.0, 0.0, 0.0]);
            let want = if mode == HdrOutputMode::Hdr10Pq { [0.627404, 0.069097, 0.016391] } else { [1.0, 0.0, 0.0] };
            assert_eq!(red, want, "{mode:?}");
        }
        let scale = |mode| UiHeader64::new_profile(false, true, mode).color_rows_origin_pw[2][3];
        assert_eq!(HDR_MODES.map(scale), [1.0, 203.0 / 80.0, 1.0, 0.0203]);
        assert_eq!(pack_ui_selector(0, 0, 0, UI_FLAG_USE_AUX_HANDLE), 1 << 22);
        assert_eq!(pack_ui_selector(0, 0, 0, UI_FLAG_CELL24), 1 << 23);
    }

    #[test]
    fn o3_occupied_gap_guard_refuses_clobber_merge() {
        let mut bump = BumpShelfAtlasV2::new();
        // Occupy slot 1 between dirty slots 0 and 2 -> MUST refuse cross-gap merge!
        bump.occupied_slots[0] = 1u64 << 1;
        assert!(!bump.can_merge_sparse_slots(0, 0, 2));
        // Clear slot 1 -> empty gap may safely merge!
        bump.occupied_slots[0] = 0;
        assert!(bump.can_merge_sparse_slots(0, 0, 2));
    }

    #[test]
    fn o3_hangul_400_syllables_zone_b_c2_zero_zone_a_overflow() {
        let mut zone_a_hits = 0usize;
        for i in 0..400u32 {
            if route_glyph_zone(0xAC00 + i * 11, 20) == AtlasZone::ZoneASdf {
                zone_a_hits += 1;
            }
        }
        assert_eq!(zone_a_hits, 0);
        // Zone A SDF key must be invariant to subpixel_phase!
        assert_eq!(
            zone_a_sdf_dedup_key(1, 'A' as u32, 0),
            zone_a_sdf_dedup_key(1, 'A' as u32, 3)
        );
    }

    #[test]
    fn o3_desktop_1024_zone_c_bounds_and_bt2087_daltonize_parity() {
        let hdr_desk = UiHeader64::new_profile(true, true, HdrOutputMode::Hdr10Pq);
        let hdr_ml = UiHeader64::new_profile(false, true, HdrOutputMode::ScRgb);
        assert_eq!(hdr_desk.a_overflow_z_max(), 0);
        assert_eq!(hdr_ml.a_overflow_z_max(), 499);
        assert_eq!(hdr_ml.resolve_zone_c_coord(0), (768, 256));
        assert_eq!(hdr_ml.resolve_zone_c_coord(65_535), (1023, 511));
        assert_eq!(hdr_desk.ctrl[2] & 0xFFFF, 256);
        assert_eq!(hdr_ml.ctrl[2] & 0xFFFF, 128);
        let (x0, y0) = hdr_desk.resolve_zone_c_coord(0);
        let (x1, y1) = hdr_desk.resolve_zone_c_coord(262_143);
        assert!((512..1024).contains(&x0) && (512..1024).contains(&y0));
        assert!((512..1024).contains(&x1) && (512..1024).contains(&y1));
        let (_, z_clamped) = hdr_ml.resolve_a_overflow_coord(1_000_000);
        assert_eq!(z_clamped, 499);

        // Verify frozen UiQuadInstance24 ABI offsets
        assert_eq!(offset_of!(UiQuadInstance24, pos_q2_xy), 0);
        assert_eq!(offset_of!(UiQuadInstance24, size_q2_wh), 4);
        assert_eq!(offset_of!(UiQuadInstance24, color_rgba8), 8);
        assert_eq!(offset_of!(UiQuadInstance24, payload_a), 12);
        assert_eq!(offset_of!(UiQuadInstance24, payload_b), 16);
        assert_eq!(offset_of!(UiQuadInstance24, selector), 20);

        // Verify neutral white [1,1,1] preserved AND red-vs-green deuteranopic contrast boosted!
        let white = mat3_mul_vec(M_ST8_DALTONIZE_DEUTERANOPIA, [1.0, 1.0, 1.0]);
        for c in 0..3 {
            assert!(det_abs_f32(white[c] - 1.0) < 1.0e-5);
        }
        let sim_r_raw = mat3_mul_vec(M_DEUTERANOPIA_SIM, [0.85, 0.15, 0.15]);
        let sim_g_raw = mat3_mul_vec(M_DEUTERANOPIA_SIM, [0.15, 0.85, 0.15]);
        let sim_r_dal = mat3_mul_vec(
            M_DEUTERANOPIA_SIM,
            mat3_mul_vec(M_ST8_DALTONIZE_DEUTERANOPIA, [0.85, 0.15, 0.15]),
        );
        let sim_g_dal = mat3_mul_vec(
            M_DEUTERANOPIA_SIM,
            mat3_mul_vec(M_ST8_DALTONIZE_DEUTERANOPIA, [0.15, 0.85, 0.15]),
        );
        let d_raw = (sim_r_raw[0] - sim_g_raw[0]) * (sim_r_raw[0] - sim_g_raw[0])
            + (sim_r_raw[1] - sim_g_raw[1]) * (sim_r_raw[1] - sim_g_raw[1])
            + (sim_r_raw[2] - sim_g_raw[2]) * (sim_r_raw[2] - sim_g_raw[2]);
        let d_dal = (sim_r_dal[0] - sim_g_dal[0]) * (sim_r_dal[0] - sim_g_dal[0])
            + (sim_r_dal[1] - sim_g_dal[1]) * (sim_r_dal[1] - sim_g_dal[1])
            + (sim_r_dal[2] - sim_g_dal[2]) * (sim_r_dal[2] - sim_g_dal[2]);
        assert!(d_dal > d_raw * 1.5, "Daltonization must boost deuteranopic red-vs-green contrast");

        let rgb = [0.9f32, 0.3, 0.2];
        let fused = mat3_mul_vec(hdr_desk.m_ui_color(), rgb);
        let two_step = mat3_mul_vec(
            M_BT2087_709_TO_2020,
            mat3_mul_vec(M_ST8_DALTONIZE_DEUTERANOPIA, rgb),
        );
        for c in 0..3 {
            assert!(det_abs_f32(fused[c] - two_step[c]) < 1.0e-5);
        }
    }

    #[test]
    fn o3_single_ssbo_selector_200_clips_single_draw() {
        for prim in 0..16u8 {
            let sel = pack_ui_selector(prim, 200, 999, 777);
            assert_eq!(unpack_ui_selector(sel), (prim, 200, 999, 777));
        }
    }

    #[test]
    fn o4_spatial_grid_100pct_directional_parity_vs_bruteforce() {
        let mut nodes = build_focus_nodes(0xD404);
        let mut grid = FocusGrid144::default();
        let mut w = 0u64;
        grid.build_and_cache_neighbors(&mut nodes, &mut w);
        let mut scopes = FocusScopeStack::new();
        assert!(scopes.push(scope(0, SCOPE_HUD_PASSTHROUGH, 0)));
        for i in 0..448usize {
            for dir in [NavDir::Up, NavDir::Down, NavDir::Left, NavDir::Right] {
                let oracle = nav_bruteforce_oracle(&nodes, i, &scopes, dir, None, &mut w);
                assert_eq!(
                    nodes[i].nav_neighbors[dir as usize], oracle,
                    "mismatch at node {} dir {:?}",
                    i, dir
                );
            }
        }
    }

    #[test]
    fn o4_consent_exclusive_scope_blocks_hud_escape() {
        let mut stack = FocusScopeStack::new();
        assert!(stack.push(scope(0, SCOPE_HUD_PASSTHROUGH, 10)));
        assert!(stack.push(scope(2, SCOPE_CONSENT_EXCLUSIVE, 496)));
        assert!(!stack.allows_scope(0));
        assert!(!stack.allows_scope(1));
        assert!(stack.allows_scope(2));
        // a HUD or an overlay opened later does not release the trap
        assert!(stack.push(scope(0, SCOPE_HUD_PASSTHROUGH, 11)));
        assert!(stack.push(scope(7, SCOPE_NON_FOCUSABLE_OVERLAY, 0)));
        assert!(!stack.allows_scope(0) && !stack.allows_scope(7) && stack.allows_scope(2));
        // and a lost widget falls back inside the trap, not to the HUD on top
        let nodes = build_focus_nodes(0xD40A);
        assert_eq!(resolve_orphan_focus(&nodes, 5, &stack), Some(496));
        let mut off = nodes.clone();
        off[496].flags = 0;
        assert_eq!(resolve_orphan_focus(&off, 5, &stack), Some(497));
    }

    fn scope(scope_id: u16, mode: u16, last_focus: u16) -> FocusScopeEntry8 {
        FocusScopeEntry8 { scope_id, mode, last_focus, flags: 1 }
    }

    #[test]
    fn o4_scope_stack_refuses_the_ninth_and_keeps_a_slot_for_consent() {
        for mode in [SCOPE_HUD_PASSTHROUGH, SCOPE_MODAL_CAPTURE, SCOPE_NON_FOCUSABLE_OVERLAY] {
            let mut s = FocusScopeStack::new();
            for i in 0..7 {
                assert!(s.push(scope(10 + i, mode, 0)), "mode {mode} depth {i}");
            }
            assert!(!s.push(scope(99, mode, 0)), "the eighth slot is for consent, mode {mode}");
            assert!(s.push(scope(2, SCOPE_CONSENT_EXCLUSIVE, 496)));
            assert!(s.allows_scope(2) && !s.allows_scope(10) && !s.allows_scope(99));
            for m in 0..4 {
                assert!(!s.push(scope(50, m, 0)), "depth 9, mode {m}");
            }
            assert_eq!(s.len, 8);
        }
        // an overlay never gets focus, with nothing else open or with a HUD
        let mut s = FocusScopeStack::new();
        assert!(s.push(scope(0, SCOPE_HUD_PASSTHROUGH, 3)) && s.push(scope(7, SCOPE_NON_FOCUSABLE_OVERLAY, 0)));
        assert!(!s.allows_scope(7) && s.allows_scope(0) && s.allows_scope(1));
        assert_eq!(s.active().map(|e| e.last_focus), Some(3));
    }

    #[test]
    fn o4_on_demand_neighbour_matches_the_scan_and_bytes_are_the_allocated_state() {
        let nodes = build_focus_nodes(0xD40B);
        let mut grid = FocusGrid144::default();
        let (mut scan, mut demand) = (0u64, 0u64);
        grid.bin_nodes(&nodes, &mut demand);
        assert_eq!(demand, 1024);
        let mut scopes = FocusScopeStack::new();
        for i in 0..O4_NODES {
            for dir in [NavDir::Up, NavDir::Down, NavDir::Left, NavDir::Right] {
                let want = nav_bruteforce_oracle(&nodes, i, &scopes, dir, None, &mut scan);
                assert_eq!(grid.neighbor_on_demand(&nodes, i, dir, &mut demand), want, "node {i} {dir:?}");
            }
        }
        assert!(demand < scan);
        assert!(scopes.push(scope(0, SCOPE_HUD_PASSTHROUGH, 0)));
        let t = TarjanScratch::default();
        assert_eq!(o4_base_bytes(&nodes, &scopes, &t), 512 * 24 + 72 + 512 * 15);
        assert_eq!(size_of::<FocusGrid144>(), 145 * 2 + 1024);
    }

    #[test]
    fn o4_tarjan_scc_catches_injected_2_button_focus_trap() {
        let mut nodes = build_focus_nodes(0xD405);
        let mut grid = FocusGrid144::default();
        let mut tarjan = TarjanScratch::default();
        let mut w = 0u64;
        grid.build_and_cache_neighbors(&mut nodes, &mut w);
        let (_, clean_traps) = tarjan.verify_scope_no_deadlock(&nodes, 0, &mut w);
        assert_eq!(clean_traps, 0);

        // Inject isolated 2-button focus trap
        nodes[446].nav_neighbors = [447, 447, 447, 447];
        nodes[447].nav_neighbors = [446, 446, 446, 446];
        let (_, trap_count) = tarjan.verify_scope_no_deadlock(&nodes, 0, &mut w);
        assert!(trap_count >= 1, "Tarjan SCC must detect injected focus trap!");
    }

    #[test]
    fn o4_kurtenbach_integer_octant_zero_errors_36000_samples() {
        const PI: f64 = 3.141592653589793;
        let mut errors = 0usize;
        for step in 0..36_000i32 {
            // Avoid exact 22.5 deg boundary tie by +0.005 deg offset
            let deg = (step as f64) * 0.01 + 0.005;
            let rad = (deg * (PI / 180.0)) as f32;
            let (s, c) = det_sin_cos_f32(rad);
            let dx = det_round_i32((c as f64) * 100_000.0);
            let dy = det_round_i32((s as f64) * 100_000.0);
            let got = classify_kurtenbach_octant(dx, dy, 100).expect("outside deadzone");
            let expected = (det_round_i32(deg / 45.0) & 7) as u8;
            if got != expected {
                errors += 1;
            }
        }
        assert_eq!(errors, 0, "Kurtenbach integer octant had {} errors", errors);
    }

    #[test]
    fn o5_all_9_locales_and_6_arabic_plural_forms_exact_parity() {
        let mut buf = [0u8; 512];
        let mut spans = [SpanMark::default(); 8];
        let mut w = 0u64;
        // Verify all 6 Arabic CLDR plural forms explicitly
        assert_eq!(cldr_cardinal_plural(LocaleId::Ar, 0), 0);
        assert_eq!(cldr_cardinal_plural(LocaleId::Ar, 1), 1);
        assert_eq!(cldr_cardinal_plural(LocaleId::Ar, 2), 2);
        assert_eq!(cldr_cardinal_plural(LocaleId::Ar, 7), 3);
        assert_eq!(cldr_cardinal_plural(LocaleId::Ar, 42), 4);
        assert_eq!(cldr_cardinal_plural(LocaleId::Ar, 100), 5);

        for &loc in &ALL_LOCALES {
            let (ops, pool, tmpl) = build_locale_program(loc);
            for &cnt in &[0i64, 1, 2, 5, 42, 100] {
                let args = LocArgs {
                    name: "Sapphire",
                    count: cnt,
                    fixed_x100: 150,
                    gender: 0,
                    ymd: (2026, 12, 17),
                    amount_minor: 999,
                    currency: *b"USD",
                    exponent: 2,
                };
                let (n, _, _) = exec_sloc_vm(loc, &ops, &pool, &args, &mut buf, &mut spans, &mut w).unwrap();
                let oracle = format_template_oracle(loc, tmpl, &args, &mut w);
                assert_eq!(&buf[..n], oracle.as_bytes());
            }
        }
    }

    #[test]
    fn o5_chunk_index_v2_64_verbose_codex_4_chunks() {
        let mut blobs = Vec::with_capacity(64);
        for i in 0..64u32 {
            blobs.push(format!("VerboseCodexEntry#{i:02}::{}", "X".repeat(220)).into_bytes());
        }
        let refs: Vec<(u32, &[u8])> = blobs
            .iter()
            .enumerate()
            .map(|(i, b)| (i as u32, b.as_slice()))
            .collect();
        let idx = ChunkIndexV2::build(&refs).unwrap();
        assert!(idx.chunks.len() >= 4);
        let mut w = 0u64;
        for i in 0..64u32 {
            assert_eq!(idx.get(i, &mut w), Some(blobs[i as usize].as_slice()));
        }
    }

    #[test]
    fn o5_detached_caption_slab_never_expands_cjk() {
        let cjk = "蒼穹の境界に響く古の詠唱、失われた星図が静かに光を放ち、旅人たちは新たな時代への扉を押し開いて歩き出した。";
        let mut slab = DetachedCaptionSlab8K::default();
        let mut cur = 0usize;
        assert!(slab.write_caption(0, 42, 1, cjk.as_bytes(), &mut cur));
        assert!(slab.dir[0].stored_len as usize <= cjk.len());
        // the bound for a byte-escape code: two bytes for each byte that is not ASCII
        assert_eq!(escape_code_worst_case_len(cjk.as_bytes()), 2 * cjk.len());
        assert_eq!(escape_code_worst_case_len(b"abc"), 3);
        let mut out = [0u8; 512];
        let n = slab.read_caption(0, &mut out);
        assert_eq!(&out[..n], cjk.as_bytes());
    }

    #[test]
    fn o5_bidi_rlo_spoof_rejected_fsi_pdi_and_rapid_locale_swap_zero_uaf() {
        let (ops, pool, _) = build_locale_program(LocaleId::En);
        let args = LocArgs {
            name: "Player\u{202E}Spoof",
            count: 3,
            fixed_x100: 100,
            gender: 0,
            ymd: (2026, 12, 17),
            amount_minor: 100,
            currency: *b"USD",
            exponent: 2,
        };
        let mut buf = [0u8; 512];
        let mut spans = [SpanMark::default(); 8];
        let mut w = 0u64;
        let (n, sc, rejected) = exec_sloc_vm(LocaleId::En, &ops, &pool, &args, &mut buf, &mut spans, &mut w).unwrap();
        let text = std::str::from_utf8(&buf[..n]).unwrap();
        assert!(rejected);
        assert!(!text.contains('\u{202E}'));
        assert!(text.contains('\u{2068}') && text.contains('\u{2069}'));
        assert_eq!(sc, 1);

        // Rapid A -> B -> C swap in DetachedCaptionSlab8K
        let mut slab = DetachedCaptionSlab8K::default();
        let mut cur = 0usize;
        for epoch in 1..=16u32 {
            let line = format!("SwapLine epoch={} テスト", epoch);
            assert!(slab.write_caption((epoch - 1) as usize, epoch, epoch, line.as_bytes(), &mut cur));
        }
        let mut read_buf = [0u8; 512];
        for epoch in 1..=16u32 {
            let expected = format!("SwapLine epoch={} テスト", epoch);
            let rn = slab.read_caption((epoch - 1) as usize, &mut read_buf);
            assert_eq!(&read_buf[..rn], expected.as_bytes());
        }
    }

    #[test]
    fn o4_cross_axis_memory_mouse_deadzone_and_orphan_fallback() {
        let mut nodes = build_focus_nodes(0xD409);
        let mut grid = FocusGrid144::default();
        let mut w = 0u64;
        grid.build_and_cache_neighbors(&mut nodes, &mut w);
        let mut scopes = FocusScopeStack::new();
        assert!(scopes.push(scope(0, SCOPE_HUD_PASSTHROUGH, 5)));

        // 1. Cross-axis memory preserves preferred_x across vertical steps and clears on horizontal move
        let mut mem = FocusNavMemory::default();
        let start = 10usize;
        let (expected_px, _) = node_center_q2(&nodes[start]);
        let next1 = mem.navigate(&grid, &nodes, start, &scopes, NavDir::Down, &mut w);
        assert_ne!(next1, u16::MAX);
        assert_eq!(mem.preferred_x_q2, Some(expected_px));
        let next2 = mem.navigate(&grid, &nodes, next1 as usize, &scopes, NavDir::Down, &mut w);
        assert_ne!(next2, u16::MAX);
        assert_eq!(mem.preferred_x_q2, Some(expected_px));
        let _ = mem.navigate(&grid, &nodes, next2 as usize, &scopes, NavDir::Right, &mut w);
        assert_eq!(mem.preferred_x_q2, None);
        assert!(mem.preferred_y_q2.is_some());

        // 2. >= 4 px (16 Q13.2) mouse-jitter deadzone
        assert!(!should_switch_pointer_focus(12, 8)); // ~3.6 px -> ignored
        assert!(should_switch_pointer_focus(16, 0));  // 4.0 px -> switches

        // 3. Deterministic orphan fallback when focused node is disabled
        nodes[10].flags = 0; // disable node 10
        let fb = resolve_orphan_focus(&nodes, 10, &scopes).expect("must recover valid focus");
        assert_ne!(fb, 10);
        assert_eq!(nodes[fb as usize].flags & 0b111, 0b111);
    }

    #[test]
    fn o5_negative_fixed_zero_decimal_jpy_krw_and_full_bidi_newline_strip() {
        let mut buf = [0u8; 512];
        let mut spans = [SpanMark::default(); 8];
        let mut w = 0u64;
        let ops_fix_curr = [
            LocOp16::new(OP_EMIT_FIXED, 0),
            LocOp16::new(OP_EMIT_LIT, 0),
            LocOp16::new(OP_EMIT_CURRENCY, 0),
            LocOp16::new(OP_HALT, 0),
        ];
        let pool = [" | "];
        let args_neg = LocArgs {
            name: "A\nB\rC\u{85}\u{B}\u{C}\t\u{9F}\u{200E}\u{200F}\u{061C}\u{2028}\u{2029}\u{202E}Z",
            count: 1,
            fixed_x100: -50,
            gender: 0,
            ymd: (2026, 12, 17),
            amount_minor: -50,
            currency: *b"USD",
            exponent: 2,
        };
        let mut both = |loc: LocaleId, args: &LocArgs<'_>| {
            let (n, _, _) = exec_sloc_vm(loc, &ops_fix_curr, &pool, args, &mut buf, &mut spans, &mut w).unwrap();
            let got = std::str::from_utf8(&buf[..n]).unwrap().to_string();
            assert_eq!(got, format_template_oracle(loc, "{fixed} | {curr}", args, &mut w));
            got
        };
        assert_eq!(both(LocaleId::En, &args_neg), "-0.50 | USD -0.50");
        // the same amount in the same currency in every language; only separators and order differ
        let yen = LocArgs { fixed_x100: -5, amount_minor: 1999, currency: *b"JPY", exponent: 0, ..args_neg };
        assert_eq!(both(LocaleId::En, &yen), "-0.05 | JPY 1,999");
        assert_eq!(both(LocaleId::Ja, &yen), "-0.05 | JPY 1,999");
        assert_eq!(both(LocaleId::Ar, &yen), "-0.05 | 1,999 JPY");
        assert_eq!(both(LocaleId::De, &yen), "-0,05 | 1.999 JPY");
        assert_eq!(both(LocaleId::Es, &yen), "-0,05 | 1999 JPY");
        assert_eq!(both(LocaleId::Fr, &yen), "-0,05 | 1\u{202F}999 JPY");
        let usd = LocArgs { amount_minor: 1999, currency: *b"USD", exponent: 2, ..yen };
        assert_eq!(both(LocaleId::En, &usd), "-0.05 | USD 19.99");
        assert_eq!(both(LocaleId::Ja, &usd), "-0.05 | USD 19.99");
        assert_eq!(both(LocaleId::De, &usd), "-0,05 | 19,99 USD");
        // Literal strings, because the oracle shares the order and the separators with the kernel. From ICU 78.3
        // with CLDR 48, which also has a no-break space before or after the code and U+200F before Arabic amounts.
        for (loc, yen_text, usd_text) in [
            (LocaleId::En, "JPY 1,234,567", "USD 1,234.50"),
            (LocaleId::Ja, "JPY 1,234,567", "USD 1,234.50"),
            (LocaleId::ZhHans, "JPY 1,234,567", "USD 1,234.50"),
            (LocaleId::ZhHant, "JPY 1,234,567", "USD 1,234.50"),
            (LocaleId::Ko, "JPY 1,234,567", "USD 1,234.50"),
            (LocaleId::Es, "1.234.567 JPY", "1234,50 USD"),
            (LocaleId::Fr, "1\u{202F}234\u{202F}567 JPY", "1\u{202F}234,50 USD"),
            (LocaleId::De, "1.234.567 JPY", "1.234,50 USD"),
            (LocaleId::Ar, "1,234,567 JPY", "1,234.50 USD"),
        ] {
            let texts = [LocArgs { amount_minor: 1_234_567, ..yen }, LocArgs { amount_minor: 123_450, ..usd }].map(|a| both(loc, &a));
            assert!(texts[0].ends_with(&format!(" | {yen_text}")) && texts[1].ends_with(&format!(" | {usd_text}")), "{texts:?}");
        }
        for loc in ALL_LOCALES {
            for (amount_minor, currency, exponent) in O5_PRICES {
                both(loc, &LocArgs { amount_minor, currency, exponent, ..usd });
            }
            both(loc, &LocArgs { amount_minor: i64::MIN, exponent: 4, ..usd });
            both(loc, &LocArgs { amount_minor: 0, ..usd });
        }
        for bad in [LocArgs { currency: *b"usd", ..usd }, LocArgs { exponent: 19, ..usd }] {
            let r = exec_sloc_vm(LocaleId::En, &O5_PRICE_OPS, &[], &bad, &mut buf, &mut spans, &mut w);
            assert_eq!(r, Err(LocFormatError::BadCurrency));
        }

        // Full BiDi & ASCII newline sanitization
        let ops_arg = [LocOp16::new(OP_EMIT_ARG_FSI_PDI, 0), LocOp16::new(OP_HALT, 0)];
        let (n_arg, _, stripped) = exec_sloc_vm(LocaleId::En, &ops_arg, &pool, &args_neg, &mut buf, &mut spans, &mut w).unwrap();
        let s_arg = std::str::from_utf8(&buf[..n_arg]).unwrap();
        assert!(stripped);
        assert_eq!(s_arg, "\u{2068}ABCZ\u{2069}");

        // Pure ASCII with \n/\r must also strip newlines (no early-return bypass!)
        let args_ascii_nl = LocArgs { name: "Line1\r\n\u{B}\u{C}\u{7F}Line2", ..args_neg };
        let (n_nl, _, stripped_nl) = exec_sloc_vm(LocaleId::En, &ops_arg, &pool, &args_ascii_nl, &mut buf, &mut spans, &mut w).unwrap();
        assert!(stripped_nl);
        assert_eq!(std::str::from_utf8(&buf[..n_nl]).unwrap(), "\u{2068}Line1Line2\u{2069}");
    }

    #[test]
    fn o5_overflow_is_an_error_and_never_a_cut_string() {
        let ops = [LocOp16::new(OP_EMIT_ARG_FSI_PDI, 0), LocOp16::new(OP_HALT, 0)];
        let mut buf = [0u8; 512];
        let mut spans = [SpanMark::default(); 8];
        let mut run = |name: &str| {
            let args = LocArgs {
                name,
                count: 1,
                fixed_x100: 0,
                gender: 0,
                ymd: (2026, 12, 17),
                amount_minor: 0,
                currency: *b"USD",
                exponent: 2,
            };
            exec_sloc_vm(LocaleId::En, &ops, &[], &args, &mut buf, &mut spans, &mut 0)
                .map(|(n, _, _)| String::from_utf8(buf[..n].to_vec()).unwrap())
        };
        assert_eq!(run(&"漢".repeat(200)), Err(LocFormatError::Overflow));
        assert_eq!(run(&"a".repeat(600)), Err(LocFormatError::Overflow));
        // 506 B of text and the two 3 B isolate marks fill the buffer; one byte more fails
        assert_eq!(run(&"a".repeat(506)).map(|s| (s.len(), s.ends_with('\u{2069}'))), Ok((512, true)));
        assert_eq!(run(&"a".repeat(507)), Err(LocFormatError::Overflow));
        let mut len = 510;
        assert_eq!(push_i64_ascii(&mut [0; 512], &mut len, 12345), Err(LocFormatError::Overflow));
        assert_eq!(len, 510);
    }

    #[test]
    fn o5_plural_categories_match_icu_for_0_to_2000000() {
        // Fold of `Intl.PluralRules` over 0..=2,000,000 from ICU 78.3 with CLDR 48: h = h * 31 + category.
        const ICU: [(LocaleId, u32); 9] = [
            (LocaleId::En, 0xd4ba_6889),
            (LocaleId::Ja, 0x7ea6_9805),
            (LocaleId::ZhHans, 0x7ea6_9805),
            (LocaleId::ZhHant, 0x7ea6_9805),
            (LocaleId::Ko, 0x7ea6_9805),
            (LocaleId::Es, 0xb067_3087),
            (LocaleId::Fr, 0x1ccd_7083),
            (LocaleId::De, 0xd4ba_6889),
            (LocaleId::Ar, 0x8f96_45e1),
        ];
        for (loc, want) in ICU {
            let got = (0..=2_000_000i64).fold(0u32, |h, n| {
                h.wrapping_mul(31).wrapping_add(cldr_cardinal_plural(loc, n) as u32)
            });
            assert_eq!(got, want, "{loc:?}");
        }
        for (loc, n, want) in [(LocaleId::Es, 1_000_000, 4), (LocaleId::Fr, 3_000_000, 4), (LocaleId::De, 1_000_000, 5)] {
            assert_eq!(cldr_cardinal_plural(loc, n), want);
        }
    }

    #[test]
    fn o5_string_cook_rejects_long_entries_and_id_gaps() {
        let long = vec![b'x'; SLOC_MAX_ENTRY_BYTES + 1];
        let fits = &long[..SLOC_MAX_ENTRY_BYTES];
        let idx = ChunkIndexV2::build(&[(1, b"a"), (2, fits), (3, b"b")]).unwrap();
        for c in &idx.chunks {
            assert!(8 + c.offsets.len() * 2 + c.payload.len() <= 4096);
        }
        assert_eq!(idx.get(2, &mut 0), Some(fits));
        assert_eq!(idx.get(3, &mut 0), Some(&b"b"[..]));
        let err = |e: &[(u32, &[u8])]| ChunkIndexV2::build(e).err();
        assert_eq!(err(&[(6, b"a"), (7, &long)]), Some(LocCookError::EntryTooLong { loc_id: 7, bytes: 4_085 }));
        assert_eq!(err(&[(1, b"a"), (2, b"b"), (5, b"c")]), Some(LocCookError::IdGap { after: 2, found: 5 }));
        assert_eq!(err(&[(1, b"a"), (1, b"b")]), Some(LocCookError::IdGap { after: 1, found: 1 }));
    }

    #[test]
    fn o5_chunk_index_check_refuses_what_a_lookup_cannot_trust() {
        let texts: Vec<Vec<u8>> = (0..300u32).map(|i| format!("Zeile {i} – {}", "ü".repeat(i as usize % 60)).into_bytes()).collect();
        let refs: Vec<(u32, &[u8])> = texts.iter().enumerate().map(|(i, t)| (i as u32 + 40, t.as_slice())).collect();
        let good = || ChunkIndexV2::build(&refs).unwrap();
        let chunks = good().chunks.len();
        assert!(chunks >= 4 && good().bucket_shift == 1);
        assert_eq!(good().check(), Ok(()));
        assert_eq!(ChunkIndexV2::build(&[]).unwrap().check(), Ok(()));
        assert_eq!(ChunkIndexV2::build(&[(u32::MAX, b"last id")]).unwrap().check(), Ok(()));

        type Edit = fn(&mut ChunkIndexV2);
        let refused = |what: &str, want: SlocLoadError, edit: Edit| {
            let mut bad = good();
            edit(&mut bad);
            assert_eq!(bad.check(), Err(want), "{what}");
        };
        let chunk = |index| SlocLoadError::Chunk { index };
        refused("a bucket at the chunk count", SlocLoadError::Directory, |x| x.coarse_buckets[255] = x.chunks.len() as u16);
        refused("a bucket on the wrong chunk", SlocLoadError::Directory, |x| x.coarse_buckets[200] -= 1);
        refused("buckets that fall", SlocLoadError::Directory, |x| x.coarse_buckets.swap(20, 160));
        refused("another shift", SlocLoadError::Directory, |x| x.bucket_shift = 2);
        refused("a shift past 31", SlocLoadError::Directory, |x| x.bucket_shift = 40);
        refused("one entry more", chunk(1), |x| x.chunks[1].entry_count += 1);
        refused("one entry less", chunk(1), |x| x.chunks[1].entry_count -= 1);
        refused("the largest count", chunk(1), |x| x.chunks[1].entry_count = u16::MAX);
        refused("no entry", chunk(1), |x| (x.chunks[1].entry_count, x.chunks[1].offsets) = (0, vec![0]));
        refused("no offsets", chunk(1), |x| x.chunks[1].offsets.clear());
        refused("a first offset above 0", chunk(0), |x| x.chunks[0].offsets[0] = 1);
        refused("a falling offset", chunk(2), |x| x.chunks[2].offsets.swap(3, 4));
        refused("an offset past the payload", chunk(2), |x| x.chunks[2].offsets[3] = u16::MAX);
        refused("a last offset past the payload", chunk(2), |x| *x.chunks[2].offsets.last_mut().unwrap() += 1);
        refused("a trailing byte", chunk(2), |x| x.chunks[2].payload.push(b'x'));
        refused("an entry that ends inside a character", chunk(0), |x| x.chunks[0].offsets[1] -= 2);
        refused("a gap in the ids", chunk(2), |x| x.chunks[2].first_loc_id += 1);
        refused("chunks in the wrong order", chunk(1), |x| x.chunks.swap(1, 2));
        refused("ids past u32", chunk(0), |x| x.chunks[0].first_loc_id = u32::MAX);
        refused("a chunk above 4 KiB", chunk(0), |x| {
            let c = &mut x.chunks[0];
            c.payload.resize(4096, b'x');
            *c.offsets.last_mut().unwrap() = 4096;
        });
    }

    #[test]
    fn o5_bytecode_that_the_load_check_refuses_never_gives_text() {
        let lits = ["a", "b", "c", "d", "e", "f"];
        let run = |ops: &[LocOp16]| {
            let args = LocArgs {
                name: "n",
                count: 100,
                fixed_x100: 0,
                gender: 2,
                ymd: (2026, 12, 17),
                amount_minor: 0,
                currency: *b"USD",
                exponent: 2,
            };
            let (mut buf, mut spans) = ([0u8; 512], [SpanMark::default(); 8]);
            exec_sloc_vm(LocaleId::Ar, ops, &lits, &args, &mut buf, &mut spans, &mut 0)
                .map(|(n, _, _)| String::from_utf8(buf[..n].to_vec()).unwrap())
        };
        let op = LocOp16::new;
        let (lit, push, pop) = (op(OP_EMIT_LIT, 0), op(OP_PUSH_SPAN, 7), op(OP_POP_SPAN, 0));
        for loc in ALL_LOCALES {
            let (ops, pool, _) = build_locale_program(loc);
            assert_eq!(verify_sloc(&ops, &pool), Ok(()));
        }
        // At the limits: the last literal of each kind, a jump to the end, 8 spans
        let spans8 = [[push, pop]; 8].concat();
        for (ops, text) in [
            (vec![op(OP_EMIT_LIT, 5), op(OP_SELECT_CLDR_PLURAL, 0), op(OP_SELECT_GENDER, 3)], "fff"),
            (vec![lit, op(OP_JUMP_REL, 2), lit], "a"),
            (vec![op(OP_JUMP_REL, 1), op(OP_FALLBACK_LOCALE, 1), op(OP_NOP, 0), op(OP_HALT, 0), lit], "b"),
            (spans8.clone(), ""),
            (vec![], ""),
        ] {
            assert_eq!(verify_sloc(&ops, &lits), Ok(()), "{ops:?}");
            assert_eq!(run(&ops).as_deref(), Ok(text), "{ops:?}");
        }
        for (ops, pc) in [
            (vec![lit, LocOp16(0xFFFF)], 1),
            (vec![lit, LocOp16(0xE000)], 1),
            (vec![op(OP_EMIT_LIT, 6)], 0),
            (vec![op(OP_FALLBACK_LOCALE, 4_095)], 0),
            (vec![op(OP_SELECT_CLDR_PLURAL, 1)], 0),
            (vec![op(OP_SELECT_GENDER, 4)], 0),
            (vec![lit, op(OP_JUMP_REL, 3), lit], 1),
            (vec![op(OP_JUMP_REL, 0), lit], 0),
            (vec![pop], 0),
            (vec![push, lit], 2),
            (vec![push, op(OP_HALT, 0), pop], 1),
            (vec![push, op(OP_JUMP_REL, 2), pop], 3),
            ([&spans8[..], &[push, pop]].concat(), 16),
        ] {
            assert_eq!(verify_sloc(&ops, &lits), Err(SlocLoadError::Bytecode { pc }), "{ops:?}");
            assert_eq!(run(&ops), Err(LocFormatError::BadProgram), "{ops:?}");
        }
        // Operations without an operand, and one that no path reaches
        for code in [OP_HALT, OP_EMIT_ARG_FSI_PDI, OP_EMIT_INT, OP_EMIT_FIXED, OP_EMIT_DATE, OP_EMIT_CURRENCY, OP_POP_SPAN, OP_NOP] {
            assert_eq!(verify_sloc(&[push, op(code, 1), pop], &lits), Err(SlocLoadError::Bytecode { pc: 1 }));
        }
        assert_eq!(verify_sloc(&[op(OP_HALT, 0), LocOp16(0xF000)], &lits), Err(SlocLoadError::Bytecode { pc: 1 }));
        // Every first operation before a literal: what the check passes also runs
        for word in 0..=u16::MAX {
            let ops = [LocOp16(word), lit];
            if verify_sloc(&ops, &lits).is_ok() {
                assert!(run(&ops).is_ok(), "{word:#x}");
            }
        }
    }

    #[test]
    fn o5_caption_pool_never_fills_up_with_replaced_captions() {
        let mut slab = DetachedCaptionSlab8K::default();
        let mut cur = 0usize;
        let mut rng = SplitMix64::new(0x0505);
        let mut live: [Vec<u8>; 4] = Default::default();
        let mut out = [0u8; 512];
        for i in 0..1_000u32 {
            let slot = i as usize & 3;
            live[slot] = (0..100 + rng.next_u32() % 400).map(|_| rng.next_u32() as u8).collect();
            assert!(slab.write_caption(slot, i, i, &live[slot], &mut cur), "write {i}, cursor {cur}");
            for (s, want) in live.iter().enumerate().filter(|(_, w)| !w.is_empty()) {
                let n = slab.read_caption(s, &mut out);
                assert_eq!(&out[..n], &want[..], "slot {s} after write {i}");
            }
        }
        // really full: the write is refused and nothing that was there is lost
        slab.reset();
        cur = 0;
        for slot in 0..14 {
            let raw: Vec<u8> = (0..512).map(|_| rng.next_u32() as u8).collect();
            assert!(slab.write_caption(slot, slot as u32, 1, &raw, &mut cur));
        }
        let before = (slab.dir, slab.pool);
        assert!(!slab.write_caption(20, 20, 1, b"no room for these", &mut cur));
        assert!(before == (slab.dir, slab.pool));
    }

    /// A locale bank with one pin for each of six readers. Its bytes are overwritten when it is freed, which
    /// happens when `free_at` pins are left: 0 is right, 1 is the broken control.
    struct LocaleBank {
        text: [u8; 32],
        pins: u8,
    }

    impl LocaleBank {
        fn load(&mut self, text: &[u8; 32]) -> bool {
            if self.pins != 0 {
                return false;
            }
            *self = Self { text: *text, pins: 0b11_1111 };
            true
        }

        fn ack(&mut self, consumer: u8, free_at: u32) {
            self.pins &= !(1 << consumer);
            if self.pins.count_ones() <= free_at {
                self.text = [0xDD; 32];
            }
        }
    }

    #[test]
    fn o5_720_ack_orders_never_read_a_freed_locale_bank() {
        const A: &[u8; 32] = b"locale A: the bank being retired";
        const B: &[u8; 32] = b"locale B: the bank being shown..";
        // One swap A -> B -> A. Returns false when a reader sees anything but the text it pinned.
        let swap = |order: &[u8; 6], free_at: u32| {
            let mut banks = [LocaleBank { text: [0; 32], pins: 0 }, LocaleBank { text: [0; 32], pins: 0 }];
            assert!(banks[0].load(A) && banks[1].load(B));
            let mut slab = DetachedCaptionSlab8K::default();
            let mut cur = 0usize;
            assert!(slab.write_caption(0, 1, 1, &banks[0].text, &mut cur));
            let mut clean = true;
            for &consumer in order {
                assert!(!banks[0].load(A), "a pinned bank is not loaded over");
                clean &= banks[0].text == *A && banks[1].text == *B;
                banks[0].ack(consumer, free_at);
            }
            assert_eq!(banks[0].text, [0xDD; 32]);
            let mut out = [0u8; 512];
            let n = slab.read_caption(0, &mut out);
            assert_eq!(&out[..n], A, "the caption is a copy and outlives the bank");
            assert!(banks[0].load(A));
            clean
        };
        let mut orders = Vec::new();
        let mut order = [0u8, 1, 2, 3, 4, 5];
        fn permute(k: usize, order: &mut [u8; 6], out: &mut Vec<[u8; 6]>) {
            if k == 6 {
                out.push(*order);
            }
            for i in k..6 {
                order.swap(k, i);
                permute(k + 1, order, out);
                order.swap(k, i);
            }
        }
        permute(0, &mut order, &mut orders);
        assert_eq!(orders.len(), 720);
        assert!(orders.iter().all(|o| swap(o, 0)));
        assert!(!orders.iter().any(|o| swap(o, 1)), "control: freed after five acks, the sixth reader sees it");
    }

    #[test]
    fn o5_m6_arm_writes_the_same_text_and_bytes_are_the_allocated_state() {
        let programs = ALL_LOCALES.map(build_locale_program);
        const KEYS: [&str; 9] = ["en", "ja", "zh1", "zh2", "ko", "es", "fr", "de", "ar"];
        let mut m6 = M6Loc::new(&programs, &KEYS);
        let mut buf = [0u8; 512];
        let mut spans = [SpanMark::default(); 8];
        for (i, loc) in ALL_LOCALES.into_iter().enumerate() {
            for count in [0i64, 1, 2, 5, 42, 100, -3, 1_000_000] {
                let args = LocArgs {
                    name: "So\u{202E}ra",
                    count,
                    fixed_x100: 0,
                    gender: 0,
                    ymd: (2026, 1, 9),
                    amount_minor: 0,
                    currency: *b"USD",
                    exponent: 2,
                };
                let (ops, lits, text) = &programs[i];
                let (n, _, _) = exec_sloc_vm(loc, ops, lits, &args, &mut buf, &mut spans, &mut 0).unwrap();
                m6.format(KEYS[i], loc, &args, &mut 0);
                assert_eq!(m6.scratch.as_bytes(), &buf[..n]);
                assert_eq!(m6.scratch, format_template_oracle(loc, text, &args, &mut 0));
                let adv = m6.shape(loc, &mut 0);
                assert_eq!(adv, shape_uncached_bytes(&buf[..n], &mut 0));
            }
        }
        assert_eq!(m6.shapes.len(), 72);
        assert!(m6.bytes() as usize > 72 * 32 + m6.shapes.values().map(|(t, _)| t.len()).sum::<usize>());
        let (slab, cache) = (DetachedCaptionSlab8K::default(), ShapeRunCache64::default());
        assert_eq!(o5_v2_bytes(&programs, &slab, &buf, &spans, &cache), 9 * (20 + 160) + 8192 + 512 + 48 + 64 * 20);
    }

    #[test]
    fn ui_loc_abi_layouts_and_all_5_kernels_invariants_pass() {
        check_abi_layouts();
        let reports = run_all();
        assert_eq!(reports.len(), 5);
        for r in &reports {
            assert!(r.invariant_ok, "{} invariant failed: {}", r.id, r.notes);
        }
    }

    #[test]
    fn a5_o1_emits_every_visible_change() {
        let mut t = O1TreeFixture::build(0xA5);
        let mut d = DamageTileMask72::default();
        let mut out = vec![UiQuadInstance24::default(); O1_NODES];
        let mut w = 0;
        // same rect, new text: a font size that keeps the measured size would be missed by a rect test
        for node in [2017usize, 2047, 70, 1 + 5 * O1_PANEL_SIZE + 4] {
            t.quads[node].color_rgba8 ^= 1; // stands for any content the screen does not show yet
            t.mark_dirty_v2(node);
            let n = t.layout_and_cull_v2(&mut d, &mut out, &mut w);
            assert!(out[..n].contains(&t.quads[node]), "node {node}");
            assert_eq!(out[0], t.quads[0], "root background first");
            assert_eq!(out[..n], t.emitted_oracle(&d)[..]);
        }
        // nothing dirty: nothing emitted
        assert_eq!(t.layout_and_cull_v2(&mut d, &mut out, &mut w), 0);
        // an opaque panel painted last hides what is under it, never what is over it
        t.occluders = vec![1 + 9 * O1_PANEL_SIZE as u16];
        let top = 1 + 9 * O1_PANEL_SIZE;
        t.specs[top] = WidgetSpec { base_x: 0, base_y: 0, pref_w: 600, pref_h: 600, ..t.specs[top] };
        t.mark_dirty_v2(top);
        let n = t.layout_and_cull_v2(&mut d, &mut out, &mut w);
        assert!(!out[..n].contains(&t.quads[1]), "panel 0 is under it");
        assert!(out[..n].contains(&t.quads[2017]), "tail nodes are over it");
        // sizes 14 and 15 do not share a cache slot
        let mut c = TextMeasureCache9::default();
        let a = c.measure_cached(0, 100 << 16, 20, 14, &mut w);
        let b = c.measure_cached(0, 100 << 16, 20, 15, &mut w);
        assert_eq!((a, b), (measure_text_uncached(100 << 16, 20, 14, &mut w), measure_text_uncached(100 << 16, 20, 15, &mut w)));
    }
}
