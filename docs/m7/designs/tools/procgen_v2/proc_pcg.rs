// ProcGenCore v2 — Deterministic PCG & World-Gen Kernels (P7–P12)
// Exclusive submodule for designs/tools/procgen_core_v2.rs (100% safe std-only Rust).
// ZERO FMA, ZERO libm transcendentals, ZERO steady-state heap allocations inside timed v2 loops.

use crate::{
    det_isqrt_u64, fade_q16, measure_pair_us, morton2_encode, philox4x32_10, reduction_pct,
    CoreVertexMl16, Fnv1a64, KernelResult, Q16_ONE,
};
use std::mem::{align_of, offset_of, size_of};

// ============================================================================
// Locked #[repr(C)] POD ABI Struct Inventory
// ============================================================================

/// P7 sparse `8x8` active micro-tile water+sediment slab (`512 B`, align `4`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveMicroTile512 {
    pub water_q16: [i32; 64],
    pub sed_q16: [i32; 64],
}

impl Default for ActiveMicroTile512 {
    fn default() -> Self {
        Self {
            water_q16: [0; 64],
            sed_q16: [0; 64],
        }
    }
}

/// P7 `256`-micro-tile active bitmask for `128x128` terrain (`32 B`, align `8`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileActiveMask32 {
    pub bits: [u64; 4],
}

impl TileActiveMask32 {
    #[inline]
    pub fn set(&mut self, tile_idx: usize) {
        self.bits[tile_idx >> 6] |= 1u64 << (tile_idx & 63);
    }

    #[inline]
    pub fn get(&self, tile_idx: usize) -> bool {
        ((self.bits[tile_idx >> 6] >> (tile_idx & 63)) & 1) != 0
    }

    #[inline]
    pub fn clear_all(&mut self) {
        self.bits = [0; 4];
    }

    #[inline]
    pub fn count_ones(&self) -> u32 {
        self.bits[0].count_ones()
            + self.bits[1].count_ones()
            + self.bits[2].count_ones()
            + self.bits[3].count_ones()
    }
}

/// P8 packed D8 outflow direction (low 4 bits, `0..=8`) and DAG indegree (high 4 bits, `0..=8`) (`1 B`, align `1`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HydroOutflowPacked1 {
    pub dir_indeg: u8,
}

impl HydroOutflowPacked1 {
    #[inline]
    pub fn dir(self) -> u8 {
        self.dir_indeg & 0x0F
    }

    #[inline]
    pub fn indeg(self) -> u8 {
        self.dir_indeg >> 4
    }

    #[inline]
    pub fn set_dir(&mut self, dir: u8) {
        self.dir_indeg = (self.dir_indeg & 0xF0) | (dir & 0x0F);
    }

    #[inline]
    pub fn inc_indeg(&mut self) {
        let cur = self.dir_indeg >> 4;
        self.dir_indeg = (self.dir_indeg & 0x0F) | ((cur + 1) << 4);
    }

    #[inline]
    pub fn dec_indeg(&mut self) -> u8 {
        let next = (self.dir_indeg >> 4) - 1;
        self.dir_indeg = (self.dir_indeg & 0x0F) | (next << 4);
        next
    }
}

/// P9 compact biome + exclusion/tombstone mask (`2 B`, align `2`).
#[repr(C, align(2))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BiomeMask2 {
    pub slope_moist: u8,
    pub flags_tomb: u8,
}

/// P9 spatial-hash grid cell candidate (`8 B`, align `4`).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HashGridCell8 {
    /// Offset inside the 4 m cell, `0..1024`.
    pub off_x_q8: u16,
    pub off_y_q8: u16,
    pub class_state: u8,
    pub yaw_u8: u8,
    pub prio_lo: u16,
}

/// P9 `D15 BI3a` exact-position `16`-tree Morton micro-block (`40 B`, align `2`).
/// Replaces lossy 64-ROM templates: `8 B` header (`anchor_x_q2`, `anchor_z_q2` at `0.25 m`
/// covering `0..16,383.75 m`, `alive_mask: u16` tombstone mask, `species_id: u8`, `tint_seed: u8`)
/// + `16 × 2 B` exact delta slots `[dx_u6 | dz_u6 << 6 | yaw_u2 << 12 | scale_u2 << 14]`
/// with `<= 12.5 cm` (`<= 32 Q8`) per-axis position accuracy.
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

/// P10 WFC tile prototype metadata (`8 B`, align `2`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WfcTileProto8 {
    pub weight_u16: u16,
    pub exits_mask: u8,
    pub role_flags: u8,
    pub key_or_lock_bit: u8,
    pub pad: [u8; 3],
}

/// P10 compact delta-undo trail entry without `u64` padding (`12 B`, align `4`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WfcTrailEntry12 {
    pub prev_domain_lo: u32,
    pub prev_domain_hi: u32,
    pub cell: u16,
    pub level: u8,
    pub prev_conflict: u8,
}

impl WfcTrailEntry12 {
    #[inline]
    pub fn new(cell: u16, level: u8, prev_conflict: u8, prev_domain: u64) -> Self {
        Self {
            prev_domain_lo: prev_domain as u32,
            prev_domain_hi: (prev_domain >> 32) as u32,
            cell,
            level,
            prev_conflict,
        }
    }

    #[inline]
    pub fn prev_domain(self) -> u64 {
        u64::from(self.prev_domain_lo) | (u64::from(self.prev_domain_hi) << 32)
    }
}

/// P10 solved cell, field for field the `WfcCellOut16` row of `luau_api_idl.toml` (`16 B`, align `16`).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WfcCellOut16 {
    pub cx: u16,
    pub cy: u16,
    pub cz: u16,
    pub tile_id: u16,
    pub rot_q90: u8,
    /// Bit 0 connected, bit 1 collar, bit 2 pinned, then the tile role in bits 3..=7.
    pub flags: u8,
    pub biome_or_zone: u16,
    pub commit_tick_lo: u32,
}

impl WfcCellOut16 {
    pub fn to_le_bytes(self) -> [u8; 16] {
        let mut b = [0u8; 16];
        b[0..2].copy_from_slice(&self.cx.to_le_bytes());
        b[2..4].copy_from_slice(&self.cy.to_le_bytes());
        b[4..6].copy_from_slice(&self.cz.to_le_bytes());
        b[6..8].copy_from_slice(&self.tile_id.to_le_bytes());
        b[8] = self.rot_q90;
        b[9] = self.flags;
        b[10..12].copy_from_slice(&self.biome_or_zone.to_le_bytes());
        b[12..16].copy_from_slice(&self.commit_tick_lo.to_le_bytes());
        b
    }
}

/// P11 stackless compiled CGA grammar rule (`16 B`, align `4`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CgaRule16 {
    pub param_q12: i32,
    pub socket_req_mask: u32,
    pub rule_id: u16,
    pub child_off: u16,
    pub op: u8,
    pub axis_flags: u8,
    pub split_count: u8,
    pub weight_q8: u8,
}

/// P11 stackless CGA evaluation scope at exact `1/4096 m` (`Q12`) (`32 B`, align `4`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CgaScope32 {
    pub origin_q12: [i32; 3],
    pub size_q12: [i32; 3],
    pub rule_yaw_depth: u32,
    pub lot_id: u32,
}

/// P11 `D29 PL4` compact `.mstamp` placement (`16 B`, align `4`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompactMstamp16 {
    pub placement_id: u32,
    pub template_id: u16,
    /// Index into the page dictionary and nothing else.
    pub page_ref: u16,
    /// Root: centimetres about the centre of the 512 m page, +-25,600. With `SOCKET_CHAINED`: parent id
    /// low and high half, then parent socket (low byte) and child socket.
    pub offset_or_parent: [i16; 3],
    /// Yaw on the page in 1/4096 turn, of a chained row too (bits 0 to 11), alive (12), chained (13), exact
    /// root (14), zero (15).
    pub yaw_flags: u16,
}

/// P11 unclamped urban desirability accumulator (`8 B`, align `2`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ZoneAccum8 {
    pub trade_access: i16,
    pub civic_safety: i16,
    pub amenity: i16,
    pub pollution: i16,
}

/// P11 clamped resident urban desirability tile (`4 B`, align `1`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ZoneTile4 {
    pub trade_access_i8: i8,
    pub civic_safety_i8: i8,
    pub amenity_i8: i8,
    pub pollution_i8: i8,
}

/// P12 stackless L-system bytecode instruction (`8 B`, align `2`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LsysRuleOp8 {
    pub param_q12: i16,
    pub op: u8,
    pub rule_ref: u8,
    pub seg_sides: u8,
    pub flags: u8,
    pub pad: u16,
}

/// P12 pure-integer Q15/Q12 turtle frame (`32 B`, align `4`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurtleState32 {
    pub pos_q12: [i32; 3],
    pub basis_q15: [i16; 9],
    pub radius_q12: u16,
}

/// P12 8-axis symmetric tight quantized k-DOP convex hull (`32 B`, align `2`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kdop16Hull32 {
    pub min_slab_q8: [i16; 8],
    pub max_slab_q8: [i16; 8],
}

impl Default for Kdop16Hull32 {
    fn default() -> Self {
        Self {
            min_slab_q8: [i16::MAX; 8],
            max_slab_q8: [i16::MIN; 8],
        }
    }
}

// Compile-time ABI layout proofs for the locked POD structs
const _: () = assert!(size_of::<ActiveMicroTile512>() == 512 && align_of::<ActiveMicroTile512>() == 4);
const _: () = assert!(size_of::<TileActiveMask32>() == 32 && align_of::<TileActiveMask32>() == 8);
const _: () = assert!(size_of::<HydroOutflowPacked1>() == 1 && align_of::<HydroOutflowPacked1>() == 1);
const _: () = assert!(size_of::<BiomeMask2>() == 2 && align_of::<BiomeMask2>() == 2);
const _: () = assert!(size_of::<HashGridCell8>() == 8 && align_of::<HashGridCell8>() == 4);
const _: () = assert!(size_of::<TreeClusterExact40>() == 40 && align_of::<TreeClusterExact40>() == 2);
const _: () = assert!(
    offset_of!(TreeClusterExact40, alive_mask) == 4
        && offset_of!(TreeClusterExact40, species_id) == 6
        && offset_of!(TreeClusterExact40, slots) == 8
);
const _: () = assert!(size_of::<WfcTileProto8>() == 8 && align_of::<WfcTileProto8>() == 2);
const _: () = assert!(size_of::<WfcTrailEntry12>() == 12 && align_of::<WfcTrailEntry12>() == 4);
const _: () = assert!(size_of::<WfcCellOut16>() == 16 && align_of::<WfcCellOut16>() == 16);
const _: () = assert!(size_of::<CgaRule16>() == 16 && align_of::<CgaRule16>() == 4);
const _: () = assert!(size_of::<CgaScope32>() == 32 && align_of::<CgaScope32>() == 4);
const _: () = assert!(size_of::<CompactMstamp16>() == 16 && align_of::<CompactMstamp16>() == 4);
const _: () = assert!(size_of::<ZoneAccum8>() == 8 && align_of::<ZoneAccum8>() == 2);
const _: () = assert!(size_of::<ZoneTile4>() == 4 && align_of::<ZoneTile4>() == 1);
const _: () = assert!(size_of::<LsysRuleOp8>() == 8 && align_of::<LsysRuleOp8>() == 2);
const _: () = assert!(size_of::<TurtleState32>() == 32 && align_of::<TurtleState32>() == 4);
const _: () = assert!(size_of::<CoreVertexMl16>() == 16 && align_of::<CoreVertexMl16>() == 4);
const _: () = assert!(size_of::<Kdop16Hull32>() == 32 && align_of::<Kdop16Hull32>() == 2);

const _: () = assert!(offset_of!(ActiveMicroTile512, sed_q16) == 256);
const _: () = assert!(offset_of!(HashGridCell8, prio_lo) == 6);
const _: () = assert!(
    offset_of!(WfcTrailEntry12, cell) == 8
        && offset_of!(WfcTrailEntry12, level) == 10
        && offset_of!(WfcTrailEntry12, prev_conflict) == 11
);
const _: () = assert!(
    offset_of!(WfcCellOut16, cx) == 0
        && offset_of!(WfcCellOut16, cy) == 2
        && offset_of!(WfcCellOut16, cz) == 4
        && offset_of!(WfcCellOut16, tile_id) == 6
        && offset_of!(WfcCellOut16, rot_q90) == 8
        && offset_of!(WfcCellOut16, flags) == 9
        && offset_of!(WfcCellOut16, biome_or_zone) == 10
        && offset_of!(WfcCellOut16, commit_tick_lo) == 12
);
const _: () = assert!(offset_of!(CgaScope32, lot_id) == 28);
const _: () = assert!(offset_of!(CompactMstamp16, yaw_flags) == 14);
const _: () = assert!(offset_of!(TurtleState32, radius_q12) == 30);
const _: () = assert!(offset_of!(Kdop16Hull32, max_slab_q8) == 16);

pub fn check_abi_layouts() {
    assert_eq!(size_of::<ActiveMicroTile512>(), 512);
    assert_eq!(align_of::<ActiveMicroTile512>(), 4);
    assert_eq!(size_of::<TileActiveMask32>(), 32);
    assert_eq!(align_of::<TileActiveMask32>(), 8);
    assert_eq!(size_of::<HydroOutflowPacked1>(), 1);
    assert_eq!(align_of::<HydroOutflowPacked1>(), 1);
    assert_eq!(size_of::<BiomeMask2>(), 2);
    assert_eq!(align_of::<BiomeMask2>(), 2);
    assert_eq!(size_of::<HashGridCell8>(), 8);
    assert_eq!(align_of::<HashGridCell8>(), 4);
    assert_eq!(size_of::<TreeClusterExact40>(), 40);
    assert_eq!(align_of::<TreeClusterExact40>(), 2);
    assert_eq!(size_of::<WfcTileProto8>(), 8);
    assert_eq!(align_of::<WfcTileProto8>(), 2);
    assert_eq!(size_of::<WfcTrailEntry12>(), 12);
    assert_eq!(align_of::<WfcTrailEntry12>(), 4);
    assert_eq!(size_of::<WfcCellOut16>(), 16);
    assert_eq!(align_of::<WfcCellOut16>(), 16);
    assert_eq!(size_of::<CgaRule16>(), 16);
    assert_eq!(align_of::<CgaRule16>(), 4);
    assert_eq!(size_of::<CgaScope32>(), 32);
    assert_eq!(align_of::<CgaScope32>(), 4);
    assert_eq!(size_of::<CompactMstamp16>(), 16);
    assert_eq!(align_of::<CompactMstamp16>(), 4);
    assert_eq!(size_of::<ZoneAccum8>(), 8);
    assert_eq!(align_of::<ZoneAccum8>(), 2);
    assert_eq!(size_of::<ZoneTile4>(), 4);
    assert_eq!(align_of::<ZoneTile4>(), 1);
    assert_eq!(size_of::<LsysRuleOp8>(), 8);
    assert_eq!(align_of::<LsysRuleOp8>(), 2);
    assert_eq!(size_of::<TurtleState32>(), 32);
    assert_eq!(align_of::<TurtleState32>(), 4);
    assert_eq!(size_of::<CoreVertexMl16>(), 16);
    assert_eq!(align_of::<CoreVertexMl16>(), 4);
    assert_eq!(size_of::<Kdop16Hull32>(), 32);
    assert_eq!(align_of::<Kdop16Hull32>(), 2);
    assert!(size_of::<WfcOffStepScratch>() <= 16_384);
}

// ============================================================================
// P7 — Exact-Quiescence Sparse Active-Tile Erosion (D15 BI8a/BI9)
// ============================================================================

const P7_W: usize = 128;
const P7_H: usize = 128;
const P7_N: usize = P7_W * P7_H;
const P7_TW: usize = 16;
const P7_TH: usize = 16;
const P7_NTILES: usize = P7_TW * P7_TH; // 256 micro-tiles of 8x8
const P7_MAX_SLOTS: usize = 64;
const P7_STEPS: usize = 48;
const P7_TALUS_Q16: i32 = 36_864; // 0.5625 m/cell slope threshold
const P7_MAX_CAP_Q16: i32 = 24_576;
const P7_MAX_ERODE_Q16: i32 = 4_096;

#[inline]
fn p7_value_noise_q16(x_q16: i32, y_q16: i32, seed: [u32; 2]) -> i32 {
    let ix = x_q16 >> 16;
    let iy = y_q16 >> 16;
    let fx = x_q16 & 0xFFFF;
    let fy = y_q16 & 0xFFFF;
    let ux = fade_q16(fx) as i64;
    let uy = fade_q16(fy) as i64;

    let h00 = (philox4x32_10([ix as u32, iy as u32, 0, 7], seed)[0] & 0xFFFF) as i64;
    let h10 = (philox4x32_10([(ix + 1) as u32, iy as u32, 0, 7], seed)[0] & 0xFFFF) as i64;
    let h01 = (philox4x32_10([ix as u32, (iy + 1) as u32, 0, 7], seed)[0] & 0xFFFF) as i64;
    let h11 = (philox4x32_10([(ix + 1) as u32, (iy + 1) as u32, 0, 7], seed)[0] & 0xFFFF) as i64;

    let a = h00 + (((h10 - h00) * ux) >> 16);
    let b = h01 + (((h11 - h01) * ux) >> 16);
    (a + (((b - a) * uy) >> 16)) as i32
}

struct P7Scene {
    init_h: Vec<i32>,
    init_w: Vec<i32>,
    init_s: Vec<i32>,
    lock_bits: [u64; 256],
}

impl P7Scene {
    fn validate(&self) -> Result<(), P7Error> {
        if [self.init_h.len(), self.init_w.len(), self.init_s.len()] != [P7_N; 3]
            || self.init_w.iter().chain(&self.init_s).any(|&v| v < 0)
        {
            return Err(P7Error::InvalidInput);
        }
        Ok(())
    }
}

fn p7_build_scene(seed: u64) -> P7Scene {
    let key = [seed as u32, (seed >> 32) as u32];
    let mut init_h = vec![0i32; P7_N];
    let mut init_w = vec![0i32; P7_N];
    let init_s = vec![0i32; P7_N];
    let mut lock_bits = [0u64; 256];

    // Alpine volcanic spire + watershed localized around (x=42..62, y=42..62)
    // surrounded by broad coastal plains & settled rolling plateaus (exact quiescence).
    for y in 0..P7_H {
        for x in 0..P7_W {
            let idx = y * P7_W + x;
            let dx = (x as i32) - 52;
            let dy = (y as i32) - 52;
            let dist2 = dx * dx + dy * dy;

            // Gentle coastal plain base (slope << TALUS_Q16)
            let plain = ((x as i32) * 128) + ((y as i32) * 96);

            // Domain-warped ridge peak inside radius 11 cells -> ~16-24 active micro-tiles
            let mut h = plain + 65_536;
            if dist2 < 121 {
                let falloff = (121 - dist2) as i64;
                let wx = ((x as i32) << 13) + (p7_value_noise_q16((x as i32) << 13, (y as i32) << 13, key) >> 2);
                let wy = ((y as i32) << 13) + (p7_value_noise_q16((x as i32) << 13, (y as i32) << 13, [key[0] ^ 0x55, key[1]]) >> 2);
                let ridge_raw = p7_value_noise_q16(wx, wy, [key[0] ^ 0x99, key[1] ^ 0x33]);
                let ridge = (Q16_ONE - (ridge_raw - 32_768).abs() * 2).max(0) as i64;
                let peak = (falloff * falloff * (56_000 + ridge)) / (121 * 121);
                h += (peak * 6) as i32;
                if dist2 < 49 {
                    init_w[idx] = 18_432 + ((ridge as i32) >> 3);
                }
            }
            init_h[idx] = h;
        }
    }

    // BI9-locked graded mountain road ribbon (256 locked cells: 2 cells wide along y = 48..50)
    for x in 0..P7_W {
        for dy in 0..2 {
            let y = 48 + dy;
            let idx = y * P7_W + x;
            lock_bits[idx >> 6] |= 1u64 << (idx & 63);
        }
    }

    P7Scene {
        init_h,
        init_w,
        init_s,
        lock_bits,
    }
}

#[inline]
fn p7_is_locked(lock_bits: &[u64; 256], idx: usize) -> bool {
    ((lock_bits[idx >> 6] >> (idx & 63)) & 1) != 0
}

/// Computes exact outgoing fluxes `(wf[4], sf[4], tf[4])` from cell `(x, y)` toward N,S,E,W
/// purely from read-only `(h, w, s)` values (0 scan-order bias, exact conservation).
#[inline]
fn p7_cell_outflow(
    hc: i32,
    wc: i32,
    sc: i32,
    c_locked: bool,
    hn: [i32; 4],
    wn: [i32; 4],
    n_valid: [bool; 4],
    n_locked: [bool; 4],
) -> ([i32; 4], [i32; 4], [i32; 4]) {
    let mut wf = [0i32; 4];
    let mut sf = [0i32; 4];
    let mut tf = [0i32; 4];

    if wc > 0 {
        let surf_c = (hc as i64) + (wc as i64);
        let mut raw = [0i64; 4];
        let mut sum_raw = 0i64;
        for d in 0..4 {
            if n_valid[d] {
                let surf_n = (hn[d] as i64) + (wn[d] as i64);
                if surf_c > surf_n {
                    let f = ((surf_c - surf_n) >> 3).min(wc as i64);
                    raw[d] = f;
                    sum_raw += f;
                }
            }
        }
        if sum_raw > 0 {
            let w64 = wc as i64;
            if sum_raw > w64 {
                for d in 0..4 {
                    wf[d] = ((raw[d] * w64) / sum_raw) as i32;
                }
            } else {
                for d in 0..4 {
                    wf[d] = raw[d] as i32;
                }
            }
            if sc > 0 {
                let s64 = sc as i64;
                for d in 0..4 {
                    if wf[d] > 0 {
                        sf[d] = ((s64 * (wf[d] as i64)) / w64) as i32;
                    }
                }
            }
        }
    }

    if !c_locked {
        for d in 0..4 {
            if n_valid[d] && !n_locked[d] {
                let dh = (hc as i64) - (hn[d] as i64);
                if dh > P7_TALUS_Q16 as i64 {
                    tf[d] = ((dh - P7_TALUS_Q16 as i64) >> 4) as i32;
                }
            }
        }
    }

    (wf, sf, tf)
}

#[inline]
fn p7_apply_local_physics(
    hc: i32,
    wc: i32,
    sc: i32,
    c_locked: bool,
    sum_out_w: i64,
    sum_in_w: i64,
    sum_out_s: i64,
    sum_in_s: i64,
    sum_out_t: i64,
    sum_in_t: i64,
) -> Result<(i32, i32, i32), P7Error> {
    // At most four i32 fluxes in either direction. Keep the full sum, then
    // reject a nonrepresentable candidate instead of wrapping terrain mass.
    let mut w_new = i64::from(wc) - sum_out_w + sum_in_w;
    let s_mid = i64::from(sc) - sum_out_s + sum_in_s;
    let h_mid = i64::from(hc) - sum_out_t + sum_in_t;

    let (h_new, s_new) = if c_locked {
        (h_mid, s_mid)
    } else {
        let vel = sum_out_w + sum_in_w;
        let cap = (vel >> 2).min(P7_MAX_CAP_Q16 as i64);
        if s_mid < cap && vel > 0 {
            let erode = ((cap - s_mid) >> 3).min(P7_MAX_ERODE_Q16 as i64);
            (h_mid - erode, s_mid + erode)
        } else if s_mid > cap {
            let diff = s_mid - cap;
            let deposit = if diff < 8 { diff } else { diff >> 3 };
            (h_mid + deposit, s_mid - deposit)
        } else {
            (h_mid, s_mid)
        }
    };

    if w_new > 0 {
        w_new -= (w_new + 63) >> 6;
    }

    if !(0..=i64::from(i32::MAX)).contains(&w_new) || !(0..=i64::from(i32::MAX)).contains(&s_new) {
        return Err(P7Error::Unrepresentable);
    }
    let h = i32::try_from(h_new).map_err(|_| P7Error::Unrepresentable)?;
    Ok((h, w_new as i32, s_new as i32))
}

#[derive(Clone, Copy, Default)]
struct P7Flux {
    w: [i32; 4], // toward N, S, E, W
    s: [i32; 4],
    t: [i32; 4],
}

/// Dense solver: double-buffered height, water and sediment plus three rows of fluxes.
/// It is the baseline of P7 and also its fallback above `P7_MAX_SLOTS` active tiles.
struct P7Dense {
    cur: [Vec<i32>; 3], // h, w, s
    nxt: [Vec<i32>; 3],
    lock_bits: [u64; 256],
    flux: [[P7Flux; P7_W]; 3], // rows y - 1, y, y + 1, indexed by y % 3
}

impl P7Dense {
    fn new() -> Self {
        let grid = || [vec![0i32; P7_N], vec![0i32; P7_N], vec![0i32; P7_N]];
        Self {
            cur: grid(),
            nxt: grid(),
            lock_bits: [0; 256],
            flux: [[P7Flux::default(); P7_W]; 3],
        }
    }

    fn bytes(&self) -> u64 {
        (self.cur.iter().chain(&self.nxt).map(|v| v.capacity() * size_of::<i32>()).sum::<usize>()
            + size_of_val(&self.lock_bits)
            + size_of_val(&self.flux)) as u64
    }

    fn reset(&mut self, scene: &P7Scene) {
        self.cur[0].copy_from_slice(&scene.init_h);
        self.cur[1].copy_from_slice(&scene.init_w);
        self.cur[2].copy_from_slice(&scene.init_s);
        self.lock_bits = scene.lock_bits;
    }

    fn flux_row(&mut self, y: usize) {
        let [h, w, s] = &self.cur;
        for x in 0..P7_W {
            let i = y * P7_W + x;
            let valid = [y > 0, y + 1 < P7_H, x + 1 < P7_W, x > 0];
            let idx = [i.wrapping_sub(P7_W), i + P7_W, i + 1, i.wrapping_sub(1)];
            let (mut hn, mut wn, mut locked) = ([0i32; 4], [0i32; 4], [false; 4]);
            for d in 0..4 {
                if valid[d] {
                    hn[d] = h[idx[d]];
                    wn[d] = w[idx[d]];
                    locked[d] = p7_is_locked(&self.lock_bits, idx[d]);
                }
            }
            let own = p7_is_locked(&self.lock_bits, i);
            let (w, s, t) = p7_cell_outflow(h[i], w[i], s[i], own, hn, wn, valid, locked);
            self.flux[y % 3][x] = P7Flux { w, s, t };
        }
    }

    fn step(&mut self) -> Result<(), P7Error> {
        self.flux_row(0);
        for y in 0..P7_H {
            if y + 1 < P7_H {
                self.flux_row(y + 1);
            }
            for x in 0..P7_W {
                let i = y * P7_W + x;
                let own = self.flux[y % 3][x];
                let none = P7Flux::default();
                let from = [
                    if y > 0 { self.flux[(y + 2) % 3][x] } else { none },
                    if y + 1 < P7_H { self.flux[(y + 1) % 3][x] } else { none },
                    if x + 1 < P7_W { self.flux[y % 3][x + 1] } else { none },
                    if x > 0 { self.flux[y % 3][x - 1] } else { none },
                ];
                let out = |f: [i32; 4]| f.iter().map(|&v| i64::from(v)).sum::<i64>();
                // The northern neighbour sends through its S flux, and so on.
                let inflow = |f: [[i32; 4]; 4]| {
                    i64::from(f[0][1]) + i64::from(f[1][0]) + i64::from(f[2][3]) + i64::from(f[3][2])
                };
                let (h, w, s) = p7_apply_local_physics(
                    self.cur[0][i],
                    self.cur[1][i],
                    self.cur[2][i],
                    p7_is_locked(&self.lock_bits, i),
                    out(own.w),
                    inflow(from.map(|f| f.w)),
                    out(own.s),
                    inflow(from.map(|f| f.s)),
                    out(own.t),
                    inflow(from.map(|f| f.t)),
                )?;
                self.nxt[0][i] = h;
                self.nxt[1][i] = w;
                self.nxt[2][i] = s;
            }
        }
        std::mem::swap(&mut self.cur, &mut self.nxt);
        Ok(())
    }

    fn run(&mut self, scene: &P7Scene, steps: usize) -> Result<u64, P7Error> {
        scene.validate()?;
        self.reset(scene);
        for _ in 0..steps {
            self.step()?;
        }
        Ok((steps * P7_N) as u64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum P7Error {
    InvalidInput,
    Unrepresentable,
    /// More than `P7_MAX_SLOTS` tiles are active and the job was admitted without dense scratch.
    DenseScratchNotAdmitted { active_tiles: u32 },
}

/// Sediment of a dry, locked cell inside a sleeping tile. It cannot move or settle until water
/// arrives, so the tile gives its slot back and keeps only these rows.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrozenSed8 {
    pub cell: u32,
    pub sed_q16: i32,
}
const _: () = assert!(size_of::<FrozenSed8>() == 8);

/// Rows of the frozen store. A tile whose rows do not fit simply stays active.
const P7_FROZEN_CAP: usize = 512;

/// A height difference moves material only when `(dh - talus) >> 4` is not zero.
const P7_WAKE_SLOPE_Q16: u32 = P7_TALUS_Q16 as u32 + 15;

struct P7V2Buffers {
    h_q16: Vec<i32>,
    lock_bits: [u64; 256],
    active_mask: TileActiveMask32,
    next_mask: TileActiveMask32,
    tile_slot: [u8; P7_NTILES],
    pool_a: Vec<ActiveMicroTile512>,
    pool_b: Vec<ActiveMicroTile512>,
    next_h: Vec<[i32; 64]>,
    local_scratch: [i32; 400], // 10x10x4 L1D-hot tile+halo cache (1,600 B)
    int_wf: [[i32; 4]; 64],    // L1D tile outgoing water flux (1,024 B, billed!)
    int_sf: [[i32; 4]; 64],    // L1D tile outgoing sediment flux (1,024 B, billed!)
    int_out_t: [i32; 64],      // L1D tile outgoing thermal sum (256 B, billed!)
    frozen: Vec<FrozenSed8>,
    /// Admitted by the cook job for scenes that can exceed `P7_MAX_SLOTS` active tiles.
    dense: Option<Box<P7Dense>>,
    in_dense: bool,
}

impl P7V2Buffers {
    fn new() -> Self {
        Self {
            h_q16: vec![0i32; P7_N],
            lock_bits: [0u64; 256],
            active_mask: TileActiveMask32::default(),
            next_mask: TileActiveMask32::default(),
            tile_slot: [u8::MAX; P7_NTILES],
            pool_a: vec![ActiveMicroTile512::default(); P7_MAX_SLOTS],
            pool_b: vec![ActiveMicroTile512::default(); P7_MAX_SLOTS],
            next_h: vec![[0i32; 64]; P7_MAX_SLOTS],
            local_scratch: [0i32; 400],
            int_wf: [[0; 4]; 64],
            int_sf: [[0; 4]; 64],
            int_out_t: [0; 64],
            frozen: Vec::with_capacity(P7_FROZEN_CAP),
            dense: None,
            in_dense: false,
        }
    }

    fn bytes(&self) -> u64 {
        (self.h_q16.capacity() * size_of::<i32>()
            + size_of_val(&self.lock_bits)
            + size_of_val(&self.active_mask)
            + size_of_val(&self.next_mask)
            + size_of_val(&self.tile_slot)
            + (self.pool_a.capacity() + self.pool_b.capacity()) * size_of::<ActiveMicroTile512>()
            + self.next_h.capacity() * size_of::<[i32; 64]>()
            + size_of_val(&self.local_scratch)
            + size_of_val(&self.int_wf)
            + size_of_val(&self.int_sf)
            + size_of_val(&self.int_out_t)
            + self.frozen.capacity() * size_of::<FrozenSed8>()) as u64
            + self.dense.as_ref().map_or(0, |d| d.bytes())
    }

    /// Final or intermediate `(h, w, s)` of a cell from whichever store holds it.
    fn read_cell(&self, x: usize, y: usize) -> (i32, i32, i32) {
        let i = y * P7_W + x;
        if let (true, Some(d)) = (self.in_dense, &self.dense) {
            return (d.cur[0][i], d.cur[1][i], d.cur[2][i]);
        }
        let (w, s) = self.read_ws(x, y);
        let asleep = self.tile_slot[(y >> 3) * P7_TW + (x >> 3)] == u8::MAX;
        let frozen = if asleep { self.frozen.iter().find(|f| f.cell as usize == i) } else { None };
        (self.h_q16[i], w, s + frozen.map_or(0, |f| f.sed_q16))
    }

    #[inline]
    fn read_ws(&self, x: usize, y: usize) -> (i32, i32) {
        let tid = (y >> 3) * P7_TW + (x >> 3);
        let slot = self.tile_slot[tid];
        if slot == u8::MAX {
            (0, 0)
        } else {
            let local = ((y & 7) << 3) | (x & 7);
            let slab = &self.pool_a[slot as usize];
            (slab.water_q16[local], slab.sed_q16[local])
        }
    }

    /// Computes initial active_mask, tile_slot, and pool_a directly from raw scene inputs
    /// inside the timed run (symmetric with baseline reset!).
    fn reset(&mut self, scene: &P7Scene) -> Result<(), P7Error> {
        scene.validate()?;
        self.in_dense = false;
        self.frozen.clear();
        self.h_q16.copy_from_slice(&scene.init_h);
        self.lock_bits = scene.lock_bits;
        self.active_mask.clear_all();
        self.next_mask.clear_all();
        self.tile_slot.fill(u8::MAX);

        let mut seed_active = TileActiveMask32::default();
        for ty in 0..P7_TH {
            let base_y = ty << 3;
            for tx in 0..P7_TW {
                let base_x = tx << 3;
                let tid = ty * P7_TW + tx;
                let mut active = false;
                let mut wake_n = false;
                let mut wake_s = false;
                let mut wake_e = false;
                let mut wake_w = false;

                for ly in 0..8usize {
                    let y = base_y + ly;
                    let row = y * P7_W;
                    let lock_row = ((self.lock_bits[y * 2 + (tx >> 3)] >> ((tx & 7) << 3)) & 0xFF) as u8;
                    let lock_n = if y > 0 {
                        ((self.lock_bits[(y - 1) * 2 + (tx >> 3)] >> ((tx & 7) << 3)) & 0xFF) as u8
                    } else {
                        0xFF
                    };
                    let lock_s = if y + 1 < P7_H {
                        ((self.lock_bits[(y + 1) * 2 + (tx >> 3)] >> ((tx & 7) << 3)) & 0xFF) as u8
                    } else {
                        0xFF
                    };
                    for lx in 0..8usize {
                        let x = base_x + lx;
                        let i = row + x;
                        let ws = scene.init_w[i] | scene.init_s[i];
                        if ws != 0 {
                            active = true;
                            if ly == 0 { wake_n = true; }
                            if ly == 7 { wake_s = true; }
                            if lx == 7 { wake_e = true; }
                            if lx == 0 { wake_w = true; }
                        }
                        let need_slope = !active
                            || (ly == 0 && !wake_n)
                            || (ly == 7 && !wake_s)
                            || (lx == 7 && !wake_e)
                            || (lx == 0 && !wake_w);
                        if need_slope && ((lock_row >> lx) & 1) == 0 {
                            let hc = self.h_q16[i];
                            if ((lock_n >> lx) & 1) == 0 && hc.abs_diff(self.h_q16[i - P7_W]) > P7_WAKE_SLOPE_Q16 {
                                active = true; if ly == 0 { wake_n = true; }
                            }
                            if ((lock_s >> lx) & 1) == 0 && hc.abs_diff(self.h_q16[i + P7_W]) > P7_WAKE_SLOPE_Q16 {
                                active = true; if ly == 7 { wake_s = true; }
                            }
                            if x + 1 < P7_W && !p7_is_locked(&self.lock_bits, i + 1) && hc.abs_diff(self.h_q16[i + 1]) > P7_WAKE_SLOPE_Q16 {
                                active = true; if lx == 7 { wake_e = true; }
                            }
                            if x > 0 && !p7_is_locked(&self.lock_bits, i - 1) && hc.abs_diff(self.h_q16[i - 1]) > P7_WAKE_SLOPE_Q16 {
                                active = true; if lx == 0 { wake_w = true; }
                            }
                        }
                    }
                }
                if active {
                    seed_active.set(tid);
                    if wake_n && ty > 0 { seed_active.set(tid - P7_TW); }
                    if wake_s && ty + 1 < P7_TH { seed_active.set(tid + P7_TW); }
                    if wake_e && tx + 1 < P7_TW { seed_active.set(tid + 1); }
                    if wake_w && tx > 0 { seed_active.set(tid - 1); }
                }
            }
        }

        let active_tiles = seed_active.count_ones();
        if active_tiles as usize > P7_MAX_SLOTS {
            let dense = self.dense.as_mut().ok_or(P7Error::DenseScratchNotAdmitted { active_tiles })?;
            dense.reset(scene);
            self.in_dense = true;
            return Ok(());
        }
        let mut next_slot = 0usize;
        for w_idx in 0..4 {
            let mut bits = seed_active.bits[w_idx];
            while bits != 0 {
                let b = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let tid = (w_idx << 6) | b;
                self.tile_slot[tid] = next_slot as u8;
                let tx = tid % P7_TW;
                let ty = tid / P7_TW;
                let slab = &mut self.pool_a[next_slot];
                for ly in 0..8 {
                    let row = ((ty << 3) + ly) * P7_W + (tx << 3);
                    let lrow = ly << 3;
                    slab.water_q16[lrow..lrow + 8].copy_from_slice(&scene.init_w[row..row + 8]);
                    slab.sed_q16[lrow..lrow + 8].copy_from_slice(&scene.init_s[row..row + 8]);
                }
                self.active_mask.set(tid);
                next_slot += 1;
            }
        }
        Ok(())
    }

    /// Evaluates one micro-tile `tid` strictly from read-only snapshot (`h_q16`, `pool_a`)
    /// into its owned output slot (`next_h[slot]`, `pool_b[slot]`). 100% order-independent.
    /// Computes outgoing pipe fluxes ONCE per interior cell + ONCE per wet halo edge cell!
    fn eval_single_tile(&mut self, tid: usize) -> Result<(), P7Error> {
        let slot = self.tile_slot[tid] as usize;
        let tx = tid % P7_TW;
        let ty = tid / P7_TW;
        let base_x = tx << 3;
        let base_y = ty << 3;

        // Fast-load L1D-resident 10x10 local height/water/sed/lock cache inside local_scratch
        // Pre-fetch neighbor tile slots once (5 lookups instead of 100!)
        let slot_self = slot;
        let slot_n = if ty > 0 { self.tile_slot[tid - P7_TW] } else { u8::MAX };
        let slot_s = if ty + 1 < P7_TH { self.tile_slot[tid + P7_TW] } else { u8::MAX };
        let slot_e = if tx + 1 < P7_TW { self.tile_slot[tid + 1] } else { u8::MAX };
        let slot_w = if tx > 0 { self.tile_slot[tid - 1] } else { u8::MAX };

        // 8x8 interior direct load from pool_a[slot_self] using 1-shift row lock bitmasks!
        let self_slab = &self.pool_a[slot_self];
        let mut any_wet = false;
        for ly in 0..8usize {
            let gy = base_y + ly;
            let grow = gy * P7_W + base_x;
            let sy = ly + 1;
            let lrow = ly << 3;
            let lock_row = ((self.lock_bits[gy * 2 + (tx >> 3)] >> ((tx & 7) << 3)) & 0xFF) as u8;
            for lx in 0..8usize {
                let gi = grow + lx;
                let off = (sy * 10 + (lx + 1)) * 4;
                let local = lrow | lx;
                let w = self_slab.water_q16[local];
                if w > 0 {
                    any_wet = true;
                }
                self.local_scratch[off] = self.h_q16[gi];
                self.local_scratch[off + 1] = w;
                self.local_scratch[off + 2] = self_slab.sed_q16[local];
                self.local_scratch[off + 3] = i32::from((lock_row >> lx) & 1);
            }
        }
        // 4 halo border strips (N, S, W, E — 32 cells total)
        let lock_n_row = if base_y > 0 {
            ((self.lock_bits[(base_y - 1) * 2 + (tx >> 3)] >> ((tx & 7) << 3)) & 0xFF) as u8
        } else {
            0xFF
        };
        let lock_s_row = if base_y + 8 < P7_H {
            ((self.lock_bits[(base_y + 8) * 2 + (tx >> 3)] >> ((tx & 7) << 3)) & 0xFF) as u8
        } else {
            0xFF
        };
        for lx in 0..8usize {
            let gx = base_x + lx;
            let off_n = (lx + 1) * 4;
            if base_y > 0 {
                let gi = (base_y - 1) * P7_W + gx;
                let (w, s) = if slot_n != u8::MAX {
                    let l = (7 << 3) | lx;
                    let sl = &self.pool_a[slot_n as usize];
                    (sl.water_q16[l], sl.sed_q16[l])
                } else {
                    (0, 0)
                };
                if w > 0 { any_wet = true; }
                self.local_scratch[off_n] = self.h_q16[gi];
                self.local_scratch[off_n + 1] = w;
                self.local_scratch[off_n + 2] = s;
                self.local_scratch[off_n + 3] = i32::from((lock_n_row >> lx) & 1);
            } else {
                self.local_scratch[off_n..off_n + 4].copy_from_slice(&[0, 0, 0, -1]);
            }
            let off_s = (90 + lx + 1) * 4;
            if base_y + 8 < P7_H {
                let gi = (base_y + 8) * P7_W + gx;
                let (w, s) = if slot_s != u8::MAX {
                    let sl = &self.pool_a[slot_s as usize];
                    (sl.water_q16[lx], sl.sed_q16[lx])
                } else {
                    (0, 0)
                };
                if w > 0 { any_wet = true; }
                self.local_scratch[off_s] = self.h_q16[gi];
                self.local_scratch[off_s + 1] = w;
                self.local_scratch[off_s + 2] = s;
                self.local_scratch[off_s + 3] = i32::from((lock_s_row >> lx) & 1);
            } else {
                self.local_scratch[off_s..off_s + 4].copy_from_slice(&[0, 0, 0, -1]);
            }
        }
        for ly in 0..8usize {
            let gy = base_y + ly;
            let sy = ly + 1;
            let off_w = (sy * 10) * 4;
            if base_x > 0 {
                let gi = gy * P7_W + (base_x - 1);
                let (w, s) = if slot_w != u8::MAX {
                    let l = (ly << 3) | 7;
                    let sl = &self.pool_a[slot_w as usize];
                    (sl.water_q16[l], sl.sed_q16[l])
                } else {
                    (0, 0)
                };
                if w > 0 { any_wet = true; }
                self.local_scratch[off_w] = self.h_q16[gi];
                self.local_scratch[off_w + 1] = w;
                self.local_scratch[off_w + 2] = s;
                self.local_scratch[off_w + 3] = i32::from(p7_is_locked(&self.lock_bits, gi));
            } else {
                self.local_scratch[off_w..off_w + 4].copy_from_slice(&[0, 0, 0, -1]);
            }
            let off_e = (sy * 10 + 9) * 4;
            if base_x + 8 < P7_W {
                let gi = gy * P7_W + (base_x + 8);
                let (w, s) = if slot_e != u8::MAX {
                    let l = ly << 3;
                    let sl = &self.pool_a[slot_e as usize];
                    (sl.water_q16[l], sl.sed_q16[l])
                } else {
                    (0, 0)
                };
                if w > 0 { any_wet = true; }
                self.local_scratch[off_e] = self.h_q16[gi];
                self.local_scratch[off_e + 1] = w;
                self.local_scratch[off_e + 2] = s;
                self.local_scratch[off_e + 3] = i32::from(p7_is_locked(&self.lock_bits, gi));
            } else {
                self.local_scratch[off_e..off_e + 4].copy_from_slice(&[0, 0, 0, -1]);
            }
        }

        // Fast dry-tile path: when zero water exists in the 10x10 region, skip all hydraulic
        // flux buffers & halo flux calls and evaluate pure thermal slump + sediment settling!
        if !any_wet {
            for ly in 0..8usize {
                let gy = base_y + ly;
                let sy = ly + 1;
                let lrow = ly << 3;
                for lx in 0..8usize {
                    let gx = base_x + lx;
                    let sx = lx + 1;
                    let local = lrow | lx;
                    let off = (sy * 10 + sx) * 4;
                    let hc = self.local_scratch[off];
                    let sc = self.local_scratch[off + 2];
                    let c_locked = self.local_scratch[off + 3] == 1;
                    let mut sum_out_t = 0i64;
                    let mut sum_in_t = 0i64;
                    if !c_locked {
                        let n_valid = [gy > 0, gy + 1 < P7_H, gx + 1 < P7_W, gx > 0];
                        let n_offs = [
                            ((sy - 1) * 10 + sx) * 4,
                            ((sy + 1) * 10 + sx) * 4,
                            (sy * 10 + (sx + 1)) * 4,
                            (sy * 10 + (sx - 1)) * 4,
                        ];
                        for d in 0..4 {
                            if n_valid[d] && self.local_scratch[n_offs[d] + 3] == 0 {
                                let dh = (hc as i64).wrapping_sub(self.local_scratch[n_offs[d]] as i64);
                                if dh > P7_TALUS_Q16 as i64 {
                                    sum_out_t = sum_out_t.wrapping_add((dh.wrapping_sub(P7_TALUS_Q16 as i64)) >> 4);
                                } else if -dh > P7_TALUS_Q16 as i64 {
                                    sum_in_t = sum_in_t.wrapping_add(((-dh).wrapping_sub(P7_TALUS_Q16 as i64)) >> 4);
                                }
                            }
                        }
                    }
                    let (h_new, w_new, s_new) =
                        p7_apply_local_physics(hc, 0, sc, c_locked, 0, 0, 0, 0, sum_out_t, sum_in_t)?;
                    self.next_h[slot][local] = h_new;
                    self.pool_b[slot].water_q16[local] = w_new;
                    self.pool_b[slot].sed_q16[local] = s_new;
                }
            }
            return Ok(());
        }

        // Pass 1 (inside L1D billed flux arrays): compute outgoing (wf, sf, sum_out_t) ONCE per 8x8 interior cell!
        for ly in 0..8usize {
            let gy = base_y + ly;
            let sy = ly + 1;
            let lrow = ly << 3;
            for lx in 0..8usize {
                let gx = base_x + lx;
                let sx = lx + 1;
                let off = (sy * 10 + sx) * 4;
                let hc = self.local_scratch[off];
                let wc = self.local_scratch[off + 1];
                let c_locked = self.local_scratch[off + 3] == 1;
                let local = lrow | lx;

                if wc == 0 {
                    self.int_wf[local] = [0; 4];
                    self.int_sf[local] = [0; 4];
                    let mut st = 0i32;
                    if !c_locked {
                        let n_valid = [gy > 0, gy + 1 < P7_H, gx + 1 < P7_W, gx > 0];
                        let n_offs = [
                            ((sy - 1) * 10 + sx) * 4,
                            ((sy + 1) * 10 + sx) * 4,
                            (sy * 10 + (sx + 1)) * 4,
                            (sy * 10 + (sx - 1)) * 4,
                        ];
                        for d in 0..4 {
                            if n_valid[d] && self.local_scratch[n_offs[d] + 3] == 0 {
                                let dh = (hc as i64).wrapping_sub(self.local_scratch[n_offs[d]] as i64);
                                if dh > P7_TALUS_Q16 as i64 {
                                    st = st.wrapping_add(((dh.wrapping_sub(P7_TALUS_Q16 as i64)) >> 4) as i32);
                                }
                            }
                        }
                    }
                    self.int_out_t[local] = st;
                    continue;
                }
                let sc = self.local_scratch[off + 2];
                let n_valid = [gy > 0, gy + 1 < P7_H, gx + 1 < P7_W, gx > 0];
                let n_offs = [
                    ((sy - 1) * 10 + sx) * 4,
                    ((sy + 1) * 10 + sx) * 4,
                    (sy * 10 + (sx + 1)) * 4,
                    (sy * 10 + (sx - 1)) * 4,
                ];
                let mut hn = [0i32; 4];
                let mut wn = [0i32; 4];
                let mut n_locked = [false; 4];
                for d in 0..4 {
                    if n_valid[d] {
                        let o = n_offs[d];
                        hn[d] = self.local_scratch[o];
                        wn[d] = self.local_scratch[o + 1];
                        n_locked[d] = self.local_scratch[o + 3] == 1;
                    }
                }
                let (wf, sf, tf) =
                    p7_cell_outflow(hc, wc, sc, c_locked, hn, wn, n_valid, n_locked);
                self.int_wf[local] = wf;
                self.int_sf[local] = sf;
                self.int_out_t[local] = tf[0].wrapping_add(tf[1]).wrapping_add(tf[2]).wrapping_add(tf[3]);
            }
        }

        // Compute inward hydraulic/sediment flux ONLY for the <= 32 wet border halo cells,
        // reading directly from local_scratch + pre-fetched neighbor tile slots (zero read_ws on interior halo!)
        let mut halo_in_n_w = [0i32; 8];
        let mut halo_in_n_s = [0i32; 8];
        let mut halo_in_s_w = [0i32; 8];
        let mut halo_in_s_s = [0i32; 8];
        let mut halo_in_e_w = [0i32; 8];
        let mut halo_in_e_s = [0i32; 8];
        let mut halo_in_w_w = [0i32; 8];
        let mut halo_in_w_s = [0i32; 8];

        if slot_n != u8::MAX && base_y > 0 {
            let sl_n = &self.pool_a[slot_n as usize];
            let ngy = base_y - 1;
            let has_nn = ngy > 0;
            for lx in 0..8usize {
                let off = (lx + 1) * 4;
                let n_w = self.local_scratch[off + 1];
                if n_w <= 0 {
                    continue;
                }
                let ngx = base_x + lx;
                let n_h = self.local_scratch[off];
                let n_s = self.local_scratch[off + 2];
                let nb_valid = [has_nn, true, ngx + 1 < P7_W, ngx > 0];
                let mut nb_hn = [0i32; 4];
                let mut nb_wn = [0i32; 4];
                if has_nn {
                    nb_hn[0] = self.h_q16[(ngy - 1) * P7_W + ngx];
                    nb_wn[0] = sl_n.water_q16[(6 << 3) | lx];
                }
                let off_s_in = (10 + lx + 1) * 4;
                nb_hn[1] = self.local_scratch[off_s_in];
                nb_wn[1] = self.local_scratch[off_s_in + 1];
                if nb_valid[2] {
                    if lx < 7 {
                        let oe = (lx + 2) * 4;
                        nb_hn[2] = self.local_scratch[oe];
                        nb_wn[2] = self.local_scratch[oe + 1];
                    } else {
                        nb_hn[2] = self.h_q16[ngy * P7_W + (ngx + 1)];
                        nb_wn[2] = self.read_ws(ngx + 1, ngy).0;
                    }
                }
                if nb_valid[3] {
                    if lx > 0 {
                        let ow = lx * 4;
                        nb_hn[3] = self.local_scratch[ow];
                        nb_wn[3] = self.local_scratch[ow + 1];
                    } else {
                        nb_hn[3] = self.h_q16[ngy * P7_W + (ngx - 1)];
                        nb_wn[3] = self.read_ws(ngx - 1, ngy).0;
                    }
                }
                let (nwf, nsf, _) =
                    p7_cell_outflow(n_h, n_w, n_s, true, nb_hn, nb_wn, nb_valid, [false; 4]);
                halo_in_n_w[lx] = nwf[1];
                halo_in_n_s[lx] = nsf[1];
            }
        }
        if slot_s != u8::MAX && base_y + 8 < P7_H {
            let sl_s = &self.pool_a[slot_s as usize];
            let ngy = base_y + 8;
            let has_ss = ngy + 1 < P7_H;
            for lx in 0..8usize {
                let off = (90 + lx + 1) * 4;
                let n_w = self.local_scratch[off + 1];
                if n_w <= 0 {
                    continue;
                }
                let ngx = base_x + lx;
                let n_h = self.local_scratch[off];
                let n_s = self.local_scratch[off + 2];
                let nb_valid = [true, has_ss, ngx + 1 < P7_W, ngx > 0];
                let mut nb_hn = [0i32; 4];
                let mut nb_wn = [0i32; 4];
                let off_n_in = (80 + lx + 1) * 4;
                nb_hn[0] = self.local_scratch[off_n_in];
                nb_wn[0] = self.local_scratch[off_n_in + 1];
                if has_ss {
                    nb_hn[1] = self.h_q16[(ngy + 1) * P7_W + ngx];
                    nb_wn[1] = sl_s.water_q16[(1 << 3) | lx];
                }
                if nb_valid[2] {
                    if lx < 7 {
                        let oe = (90 + lx + 2) * 4;
                        nb_hn[2] = self.local_scratch[oe];
                        nb_wn[2] = self.local_scratch[oe + 1];
                    } else {
                        nb_hn[2] = self.h_q16[ngy * P7_W + (ngx + 1)];
                        nb_wn[2] = self.read_ws(ngx + 1, ngy).0;
                    }
                }
                if nb_valid[3] {
                    if lx > 0 {
                        let ow = (90 + lx) * 4;
                        nb_hn[3] = self.local_scratch[ow];
                        nb_wn[3] = self.local_scratch[ow + 1];
                    } else {
                        nb_hn[3] = self.h_q16[ngy * P7_W + (ngx - 1)];
                        nb_wn[3] = self.read_ws(ngx - 1, ngy).0;
                    }
                }
                let (nwf, nsf, _) =
                    p7_cell_outflow(n_h, n_w, n_s, true, nb_hn, nb_wn, nb_valid, [false; 4]);
                halo_in_s_w[lx] = nwf[0];
                halo_in_s_s[lx] = nsf[0];
            }
        }
        if slot_w != u8::MAX && base_x > 0 {
            let sl_w = &self.pool_a[slot_w as usize];
            let ngx = base_x - 1;
            let has_ww = ngx > 0;
            for ly in 0..8usize {
                let off = ((ly + 1) * 10) * 4;
                let n_w = self.local_scratch[off + 1];
                if n_w <= 0 {
                    continue;
                }
                let ngy = base_y + ly;
                let n_h = self.local_scratch[off];
                let n_s = self.local_scratch[off + 2];
                let nb_valid = [ngy > 0, ngy + 1 < P7_H, true, has_ww];
                let mut nb_hn = [0i32; 4];
                let mut nb_wn = [0i32; 4];
                if nb_valid[0] {
                    if ly > 0 {
                        let on = (ly * 10) * 4;
                        nb_hn[0] = self.local_scratch[on];
                        nb_wn[0] = self.local_scratch[on + 1];
                    } else {
                        nb_hn[0] = self.h_q16[(ngy - 1) * P7_W + ngx];
                        nb_wn[0] = self.read_ws(ngx, ngy - 1).0;
                    }
                }
                if nb_valid[1] {
                    if ly < 7 {
                        let os = ((ly + 2) * 10) * 4;
                        nb_hn[1] = self.local_scratch[os];
                        nb_wn[1] = self.local_scratch[os + 1];
                    } else {
                        nb_hn[1] = self.h_q16[(ngy + 1) * P7_W + ngx];
                        nb_wn[1] = self.read_ws(ngx, ngy + 1).0;
                    }
                }
                let off_e_in = ((ly + 1) * 10 + 1) * 4;
                nb_hn[2] = self.local_scratch[off_e_in];
                nb_wn[2] = self.local_scratch[off_e_in + 1];
                if has_ww {
                    nb_hn[3] = self.h_q16[ngy * P7_W + (ngx - 1)];
                    nb_wn[3] = sl_w.water_q16[(ly << 3) | 6];
                }
                let (nwf, nsf, _) =
                    p7_cell_outflow(n_h, n_w, n_s, true, nb_hn, nb_wn, nb_valid, [false; 4]);
                halo_in_w_w[ly] = nwf[2];
                halo_in_w_s[ly] = nsf[2];
            }
        }
        if slot_e != u8::MAX && base_x + 8 < P7_W {
            let sl_e = &self.pool_a[slot_e as usize];
            let ngx = base_x + 8;
            let has_ee = ngx + 1 < P7_W;
            for ly in 0..8usize {
                let off = ((ly + 1) * 10 + 9) * 4;
                let n_w = self.local_scratch[off + 1];
                if n_w <= 0 {
                    continue;
                }
                let ngy = base_y + ly;
                let n_h = self.local_scratch[off];
                let n_s = self.local_scratch[off + 2];
                let nb_valid = [ngy > 0, ngy + 1 < P7_H, has_ee, true];
                let mut nb_hn = [0i32; 4];
                let mut nb_wn = [0i32; 4];
                if nb_valid[0] {
                    if ly > 0 {
                        let on = (ly * 10 + 9) * 4;
                        nb_hn[0] = self.local_scratch[on];
                        nb_wn[0] = self.local_scratch[on + 1];
                    } else {
                        nb_hn[0] = self.h_q16[(ngy - 1) * P7_W + ngx];
                        nb_wn[0] = self.read_ws(ngx, ngy - 1).0;
                    }
                }
                if nb_valid[1] {
                    if ly < 7 {
                        let os = ((ly + 2) * 10 + 9) * 4;
                        nb_hn[1] = self.local_scratch[os];
                        nb_wn[1] = self.local_scratch[os + 1];
                    } else {
                        nb_hn[1] = self.h_q16[(ngy + 1) * P7_W + ngx];
                        nb_wn[1] = self.read_ws(ngx, ngy + 1).0;
                    }
                }
                if has_ee {
                    nb_hn[2] = self.h_q16[ngy * P7_W + (ngx + 1)];
                    nb_wn[2] = sl_e.water_q16[(ly << 3) | 1];
                }
                let off_w_in = ((ly + 1) * 10 + 8) * 4;
                nb_hn[3] = self.local_scratch[off_w_in];
                nb_wn[3] = self.local_scratch[off_w_in + 1];
                let (nwf, nsf, _) =
                    p7_cell_outflow(n_h, n_w, n_s, true, nb_hn, nb_wn, nb_valid, [false; 4]);
                halo_in_e_w[ly] = nwf[3];
                halo_in_e_s[ly] = nsf[3];
            }
        }

        // Pass 2: Gather incoming fluxes straight from L1D `int_wf`/`int_sf` + halo strips directly into output slots!
        for ly in 0..8usize {
            let gy = base_y + ly;
            let sy = ly + 1;
            let lrow = ly << 3;
            for lx in 0..8usize {
                let gx = base_x + lx;
                let sx = lx + 1;
                let local = lrow | lx;
                let off = (sy * 10 + sx) * 4;
                let hc = self.local_scratch[off];
                let wc = self.local_scratch[off + 1];
                let sc = self.local_scratch[off + 2];
                let c_locked = self.local_scratch[off + 3] == 1;

                let wf = self.int_wf[local];
                let sf = self.int_sf[local];
                let sum_out_w = (wf[0] as i64)
                    .wrapping_add(wf[1] as i64)
                    .wrapping_add(wf[2] as i64)
                    .wrapping_add(wf[3] as i64);
                let sum_out_s = (sf[0] as i64)
                    .wrapping_add(sf[1] as i64)
                    .wrapping_add(sf[2] as i64)
                    .wrapping_add(sf[3] as i64);
                let sum_out_t = self.int_out_t[local] as i64;

                let (in_nw, in_ns) = if ly > 0 {
                    (self.int_wf[local - 8][1], self.int_sf[local - 8][1])
                } else {
                    (halo_in_n_w[lx], halo_in_n_s[lx])
                };
                let (in_sw, in_ss) = if ly < 7 {
                    (self.int_wf[local + 8][0], self.int_sf[local + 8][0])
                } else {
                    (halo_in_s_w[lx], halo_in_s_s[lx])
                };
                let (in_ew, in_es) = if lx < 7 {
                    (self.int_wf[local + 1][3], self.int_sf[local + 1][3])
                } else {
                    (halo_in_e_w[ly], halo_in_e_s[ly])
                };
                let (in_ww, in_ws) = if lx > 0 {
                    (self.int_wf[local - 1][2], self.int_sf[local - 1][2])
                } else {
                    (halo_in_w_w[ly], halo_in_w_s[ly])
                };
                let sum_in_w = (in_nw as i64)
                    .wrapping_add(in_sw as i64)
                    .wrapping_add(in_ew as i64)
                    .wrapping_add(in_ww as i64);
                let sum_in_s = (in_ns as i64)
                    .wrapping_add(in_ss as i64)
                    .wrapping_add(in_es as i64)
                    .wrapping_add(in_ws as i64);

                let mut sum_in_t = 0i64;
                if !c_locked {
                    let n_valid = [gy > 0, gy + 1 < P7_H, gx + 1 < P7_W, gx > 0];
                    let n_offs = [
                        ((sy - 1) * 10 + sx) * 4,
                        ((sy + 1) * 10 + sx) * 4,
                        (sy * 10 + (sx + 1)) * 4,
                        (sy * 10 + (sx - 1)) * 4,
                    ];
                    for d in 0..4 {
                        if n_valid[d] && self.local_scratch[n_offs[d] + 3] == 0 {
                            let dh = (self.local_scratch[n_offs[d]] as i64).wrapping_sub(hc as i64);
                            if dh > P7_TALUS_Q16 as i64 {
                                sum_in_t = sum_in_t.wrapping_add((dh.wrapping_sub(P7_TALUS_Q16 as i64)) >> 4);
                            }
                        }
                    }
                }

                let (h_new, w_new, s_new) = p7_apply_local_physics(
                    hc, wc, sc, c_locked, sum_out_w, sum_in_w, sum_out_s, sum_in_s, sum_out_t,
                    sum_in_t,
                )?;
                self.next_h[slot][local] = h_new;
                self.pool_b[slot].water_q16[local] = w_new;
                self.pool_b[slot].sed_q16[local] = s_new;
            }
        }
        Ok(())
    }

    /// Writes the sparse state into the dense buffers. Called between two steps.
    fn enter_dense(&mut self, active_tiles: u32) -> Result<(), P7Error> {
        let mut dense = self.dense.take().ok_or(P7Error::DenseScratchNotAdmitted { active_tiles })?;
        for y in 0..P7_H {
            for x in 0..P7_W {
                let (h, w, s) = self.read_cell(x, y);
                let i = y * P7_W + x;
                dense.cur[0][i] = h;
                dense.cur[1][i] = w;
                dense.cur[2][i] = s;
            }
        }
        dense.lock_bits = self.lock_bits;
        self.dense = Some(dense);
        self.in_dense = true;
        Ok(())
    }

    /// Moves the sediment of a tile that has no work left into the frozen store.
    /// Returns false, and changes nothing, when the rows do not fit.
    fn freeze_tile(&mut self, tid: usize) -> bool {
        let slab = &self.pool_a[self.tile_slot[tid] as usize];
        let rows = slab.sed_q16.iter().filter(|&&s| s != 0).count();
        if self.frozen.len() + rows > P7_FROZEN_CAP {
            return false;
        }
        let base = (tid / P7_TW * 8) * P7_W + tid % P7_TW * 8;
        for (l, &sed_q16) in slab.sed_q16.iter().enumerate() {
            if sed_q16 != 0 {
                let cell = (base + (l >> 3) * P7_W + (l & 7)) as u32;
                self.frozen.push(FrozenSed8 { cell, sed_q16 });
            }
        }
        true
    }

    /// Gives a woken tile its frozen sediment back.
    fn thaw_tile(&mut self, tid: usize, slot: usize) {
        let slab = &mut self.pool_a[slot];
        self.frozen.retain(|f| {
            let (x, y) = (f.cell as usize % P7_W, f.cell as usize / P7_W);
            if (y >> 3) * P7_TW + (x >> 3) != tid {
                return true;
            }
            slab.sed_q16[(y & 7) << 3 | (x & 7)] = f.sed_q16;
            false
        });
    }

    fn run_with_order(
        &mut self,
        scene: &P7Scene,
        reverse_order: bool,
        shard_w: usize,
        steps: usize,
    ) -> Result<u64, P7Error> {
        self.reset(scene)?;
        let mut work = 0u64;
        let mut active_list = [0usize; P7_NTILES];

        for _ in 0..steps {
            if let (true, Some(dense)) = (self.in_dense, self.dense.as_mut()) {
                dense.step()?;
                work += P7_N as u64;
                continue;
            }
            // Collect active tiles via TZCNT over TileActiveMask32
            let mut active_len = 0usize;
            for word_idx in 0..4 {
                let mut bits = self.active_mask.bits[word_idx];
                while bits != 0 {
                    let b = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    active_list[active_len] = (word_idx << 6) | b;
                    active_len += 1;
                }
            }

            // Phase 1: Pure read-only tile evaluation (supports arbitrary order / W-shard traversal)
            if reverse_order {
                for idx in (0..active_len).rev() {
                    self.eval_single_tile(active_list[idx])?;
                }
            } else if shard_w > 1 {
                for s in 0..shard_w {
                    let mut idx = s;
                    while idx < active_len {
                        self.eval_single_tile(active_list[idx])?;
                        idx += shard_w;
                    }
                }
            } else {
                for idx in 0..active_len {
                    self.eval_single_tile(active_list[idx])?;
                }
            }
            work += (active_len as u64) * (64 + 32); // cells plus halo cells

            // Publish next heights and swap slabs only after every active tile succeeded.
            for idx in 0..active_len {
                let tid = active_list[idx];
                let slot = self.tile_slot[tid] as usize;
                let tx = tid % P7_TW;
                let ty = tid / P7_TW;
                let base_x = tx << 3;
                let base_y = ty << 3;
                let next = &self.next_h[slot];
                for ly in 0..8 {
                    let row = (base_y + ly) * P7_W + base_x;
                    let lrow = ly << 3;
                    self.h_q16[row..row + 8].copy_from_slice(&next[lrow..lrow + 8]);
                }
            }
            std::mem::swap(&mut self.pool_a, &mut self.pool_b);

            // Fast quiescence check using 1-shift byte-aligned row lock bitmask
            self.next_mask.clear_all();
            for idx in 0..active_len {
                let tid = active_list[idx];
                let slot = self.tile_slot[tid] as usize;
                let tx = tid % P7_TW;
                let ty = tid / P7_TW;
                let base_x = tx << 3;
                let base_y = ty << 3;
                let slab = &self.pool_a[slot];

                let mut stay_active = false;
                let mut wake_n = false;
                let mut wake_s = false;
                let mut wake_e = false;
                let mut wake_w = false;

                for ly in 0..8 {
                    let y = base_y + ly;
                    let row = y * P7_W;
                    let lrow = ly << 3;
                    let lock_row = ((self.lock_bits[y * 2 + (tx >> 3)] >> ((tx & 7) << 3)) & 0xFF) as u8;
                    let lock_n = if y > 0 {
                        ((self.lock_bits[(y - 1) * 2 + (tx >> 3)] >> ((tx & 7) << 3)) & 0xFF) as u8
                    } else {
                        0xFF
                    };
                    let lock_s = if y + 1 < P7_H {
                        ((self.lock_bits[(y + 1) * 2 + (tx >> 3)] >> ((tx & 7) << 3)) & 0xFF) as u8
                    } else {
                        0xFF
                    };
                    for lx in 0..8 {
                        let x = base_x + lx;
                        let i = row + x;
                        let local = lrow | lx;
                        let ws = slab.water_q16[local] | slab.sed_q16[local];
                        // Dry sediment on a locked cell can neither move nor settle.
                        let moves = slab.water_q16[local] != 0
                            || (ws != 0 && ((lock_row >> lx) & 1) == 0);
                        if moves {
                            stay_active = true;
                            if ly == 0 { wake_n = true; }
                            if ly == 7 { wake_s = true; }
                            if lx == 7 { wake_e = true; }
                            if lx == 0 { wake_w = true; }
                        }
                        // Once stay_active is true, strictly interior cells (1..7, 1..7) cannot wake
                        // any neighbor tile -> skip all 4 neighbor slope checks on interior cells!
                        let need_slope = !stay_active
                            || (ly == 0 && !wake_n)
                            || (ly == 7 && !wake_s)
                            || (lx == 7 && !wake_e)
                            || (lx == 0 && !wake_w);
                        if need_slope && ((lock_row >> lx) & 1) == 0 {
                            let hc = self.h_q16[i];
                            if ((lock_n >> lx) & 1) == 0 && hc.abs_diff(self.h_q16[i - P7_W]) > P7_WAKE_SLOPE_Q16 {
                                stay_active = true;
                                if ly == 0 { wake_n = true; }
                            }
                            if ((lock_s >> lx) & 1) == 0 && hc.abs_diff(self.h_q16[i + P7_W]) > P7_WAKE_SLOPE_Q16 {
                                stay_active = true;
                                if ly == 7 { wake_s = true; }
                            }
                            let e_unlocked = if lx < 7 {
                                ((lock_row >> (lx + 1)) & 1) == 0
                            } else {
                                x + 1 < P7_W && !p7_is_locked(&self.lock_bits, i + 1)
                            };
                            if e_unlocked && hc.abs_diff(self.h_q16[i + 1]) > P7_WAKE_SLOPE_Q16 {
                                stay_active = true;
                                if lx == 7 { wake_e = true; }
                            }
                            let w_unlocked = if lx > 0 {
                                ((lock_row >> (lx - 1)) & 1) == 0
                            } else {
                                x > 0 && !p7_is_locked(&self.lock_bits, i - 1)
                            };
                            if w_unlocked && hc.abs_diff(self.h_q16[i - 1]) > P7_WAKE_SLOPE_Q16 {
                                stay_active = true;
                                if lx == 0 { wake_w = true; }
                            }
                        }
                    }
                }

                if stay_active { self.next_mask.set(tid); }
                if wake_n && ty > 0 { self.next_mask.set(tid - P7_TW); }
                if wake_s && ty + 1 < P7_TH { self.next_mask.set(tid + P7_TW); }
                if wake_e && tx + 1 < P7_TW { self.next_mask.set(tid + 1); }
                if wake_w && tx > 0 { self.next_mask.set(tid - 1); }
            }

            // Reclaim slots of quiescent tiles and allocate zeroed slots for newly woken tiles
            let mut slot_used = 0u64; // 64-bit bitmask replacing [bool; 64] linear scan!
            for idx in 0..active_len {
                let tid = active_list[idx];
                let s = self.tile_slot[tid];
                if s != u8::MAX {
                    if self.next_mask.get(tid) || !self.freeze_tile(tid) {
                        self.next_mask.set(tid);
                        slot_used |= 1u64 << s;
                    } else {
                        self.tile_slot[tid] = u8::MAX;
                    }
                }
            }
            let active_tiles = self.next_mask.count_ones();
            if active_tiles as usize > P7_MAX_SLOTS {
                self.enter_dense(active_tiles)?;
                continue;
            }
            for w_idx in 0..4 {
                let mut bits = self.next_mask.bits[w_idx];
                while bits != 0 {
                    let b = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let tid = (w_idx << 6) | b;
                    if self.tile_slot[tid] == u8::MAX {
                        let s = (!slot_used).trailing_zeros() as usize; // at most 64 tiles are set
                        slot_used |= 1u64 << s;
                        self.pool_a[s] = ActiveMicroTile512::default();
                        self.tile_slot[tid] = s as u8;
                        self.thaw_tile(tid, s);
                    }
                }
            }
            self.active_mask = self.next_mask;
        }
        Ok(work)
    }

    fn total_mass_i64(&self) -> i64 {
        let mut sum = 0i64;
        for y in 0..P7_H {
            for x in 0..P7_W {
                let (h, _, s) = self.read_cell(x, y);
                sum += (h as i64) + (s as i64);
            }
        }
        sum
    }

    fn digest(&self) -> u64 {
        let mut h = Fnv1a64::new();
        for y in 0..P7_H {
            for x in 0..P7_W {
                let (z, w, s) = self.read_cell(x, y);
                h.write_i32(z);
                h.write_i32(w);
                h.write_i32(s);
            }
        }
        h.finish()
    }
}

fn run_p7() -> KernelResult {
    let scene = p7_build_scene(0x5A99_0007_1007_0007);
    let mut base_buf = P7Dense::new();
    let mut v2_buf = P7V2Buffers::new();

    let mut base_work = 0u64;
    let mut v2_work = 0u64;

    let (base_us, v2_us, _, _) = measure_pair_us(
        1,
        3,
        || {
            base_work = base_buf.run(&scene, P7_STEPS).unwrap();
            (base_buf.cur[0][52 * P7_W + 52] as u64) ^ (base_buf.cur[1][50 * P7_W + 50] as u64)
        },
        || {
            v2_work = v2_buf.run_with_order(&scene, false, 1, P7_STEPS).expect("fixture stays below 64 tiles");
            (v2_buf.h_q16[52 * P7_W + 52] as u64) ^ (v2_buf.read_ws(50, 50).0 as u64)
        },
    );

    // Verify 0-LSB parity, exact mass conservation, and BI9 lock preservation
    let mut parity_ok = true;
    for y in 0..P7_H {
        for x in 0..P7_W {
            let i = y * P7_W + x;
            if v2_buf.read_cell(x, y) != (base_buf.cur[0][i], base_buf.cur[1][i], base_buf.cur[2][i]) {
                parity_ok = false;
                break;
            }
        }
    }
    let start_mass: i64 = scene
        .init_h
        .iter()
        .zip(scene.init_s.iter())
        .map(|(&h, &s)| (h as i64) + (s as i64))
        .sum();
    let mass_ok = v2_buf.total_mass_i64() == start_mass;
    let mut lock_ok = true;
    for i in 0..P7_N {
        if p7_is_locked(&scene.lock_bits, i) && v2_buf.h_q16[i] != scene.init_h[i] {
            lock_ok = false;
            break;
        }
    }

    let base_bytes = base_buf.bytes();
    let v2_bytes = v2_buf.bytes();
    let digest = v2_buf.digest();
    let active_end = v2_buf.active_mask.count_ones();

    KernelResult {
        id: "P7",
        name: "pcg_terrain_active_erosion_v2",
        subsystem: "D15 BI8a/BI9",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok: parity_ok && mass_ok && lock_ok,
        notes: format!(
            "0-LSB parity={parity_ok}, i64 mass={mass_ok}, BI9 locks={lock_ok}, end_active_tiles={active_end}/256"
        ),
    }
}

// ============================================================================
// P8 — 33-Bucket LZCNT Monotone Radix Priority-Flood (Full i32 Q16.16) & u32 Streaming Kahn
// One tile in memory. The spill graph between tiles and the river spline export of BI8b are planned
// work: nothing here builds or measures them.
// ============================================================================

const P8_W: usize = 128;
const P8_H: usize = 128;
const P8_N: usize = P8_W * P8_H;
const P8_RADIX_BUCKETS: usize = 33; // buckets 0..=32 for full 32-bit sign-flipped i32 keys!
const P8_EMPTY_U32: u32 = u32::MAX;
const P8_D8_DX: [isize; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
const P8_D8_DY: [isize; 8] = [-1, -1, 0, 1, 1, 1, 0, -1];
const P8_LAKE_OUTLETS: [usize; 2] = [38 * P8_W + 44, 88 * P8_W + 82];

#[derive(Clone)]
struct P8Terrain {
    w: usize,
    h: usize,
    h_raw: Vec<i32>, // full signed i32 Q16.16 elevation (zero 12-bit truncation!)
    lake_outlets: [usize; 2],
}

fn p8_build_terrain(seed: u64) -> P8Terrain {
    p8_build_terrain_sized(P8_W, P8_H, seed, P8_LAKE_OUTLETS)
}

fn p8_build_terrain_sized(
    w: usize,
    h: usize,
    seed: u64,
    lake_outlets: [usize; 2],
) -> P8Terrain {
    let key = [seed as u32, (seed >> 32) as u32];
    let n = w * h;
    let mut h_raw = vec![0i32; n];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let n0 = p7_value_noise_q16((x as i32) << 12, (y as i32) << 12, key);
            let n1 = p7_value_noise_q16((x as i32) << 14, (y as i32) << 14, [key[0] ^ 0x77, key[1]]);
            // Full i32 Q16.16 elevation (fine low-12-bit sub-meter variation + multi-km range)
            let mut elev = (1200 << 12) + ((n0 >> 2) + (n1 >> 3));

            // Nested craters (forcing genuine depression filling)
            let dx1 = (x as i32) - 44;
            let dy1 = (y as i32) - 38;
            let r1 = dx1 * dx1 + dy1 * dy1;
            if r1 < 400 {
                elev -= (((400 - r1) * 2).min(700)) << 12;
            }
            let dx2 = (x as i32) - 82;
            let dy2 = (y as i32) - 88;
            let r2 = dx2 * dx2 + dy2 * dy2;
            if r2 < 484 {
                elev -= (((484 - r2) * 2).min(800)) << 12;
            }
            // Wide glacial flat plateau (forcing flat-breaking)
            if (24..=52).contains(&x) && (72..=104).contains(&y) {
                elev = 1480 << 12;
            }
            // Inner depression without lake outlet
            let dx3 = (x as i32) - 92;
            let dy3 = (y as i32) - 34;
            let r3 = dx3 * dx3 + dy3 * dy3;
            if r3 < 225 {
                elev -= ((225 - r3) * 3) << 12;
            }
            h_raw[i] = elev;
        }
    }
    // Lower the 2 protected authored lake outlets slightly so they naturally drain basins
    for &lo in &lake_outlets {
        if lo < n {
            h_raw[lo] = h_raw[lo].min(640 << 12);
        }
    }
    P8Terrain {
        w,
        h,
        h_raw,
        lake_outlets,
    }
}

#[inline]
fn p8_is_outlet_dims(w: usize, h: usize, i: usize, lakes: &[usize; 2]) -> bool {
    let x = i % w;
    let y = i / w;
    x == 0 || y == 0 || x + 1 == w || y + 1 == h || i == lakes[0] || i == lakes[1]
}

#[inline]
fn p8_is_outlet(i: usize, lakes: &[usize; 2]) -> bool {
    p8_is_outlet_dims(P8_W, P8_H, i, lakes)
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
struct P8HeapItem {
    elev: i32,
    cell: u32,
}

/// Barnes Priority-Flood with a binary heap for higher cells and a FIFO for cells at or below the
/// current level. `order` is that FIFO; what it has already served is the drainage order, so flow
/// accumulation walks it backwards and needs no sort.
struct P8BaselineBuffers {
    w: usize,
    h: usize,
    heap: Vec<P8HeapItem>,
    order: Vec<u32>,
    dist: Vec<u32>,
    filled_i32: Vec<i32>,
    accum_u32: Vec<u32>,
    visited: Vec<u8>,
    d8: Vec<u8>,
}

impl P8BaselineBuffers {
    fn new() -> Self {
        Self::with_dims(P8_W, P8_H)
    }

    fn with_dims(w: usize, h: usize) -> Self {
        let n = w * h;
        Self {
            w,
            h,
            heap: Vec::with_capacity(n),
            order: Vec::with_capacity(n),
            dist: vec![0u32; n],
            filled_i32: vec![0i32; n],
            accum_u32: vec![0u32; n],
            visited: vec![0u8; n],
            d8: vec![8u8; n],
        }
    }

    fn bytes(&self) -> u64 {
        (self.heap.capacity() * size_of::<P8HeapItem>()
            + (self.order.capacity() + self.dist.capacity()) * size_of::<u32>()
            + self.filled_i32.capacity() * size_of::<i32>()
            + self.accum_u32.capacity() * size_of::<u32>()
            + self.visited.capacity()
            + self.d8.capacity()) as u64
    }

    #[inline]
    fn heap_push(&mut self, item: P8HeapItem, work: &mut u64) {
        let mut idx = self.heap.len();
        self.heap.push(item);
        *work += 1;
        while idx > 0 {
            let parent = (idx - 1) >> 1;
            *work += 1;
            if self.heap[idx] < self.heap[parent] {
                self.heap.swap(idx, parent);
                idx = parent;
            } else {
                break;
            }
        }
    }

    #[inline]
    fn heap_pop(&mut self, work: &mut u64) -> Option<P8HeapItem> {
        if self.heap.is_empty() {
            return None;
        }
        let top = self.heap[0];
        let last = self.heap.pop().unwrap();
        *work += 1;
        if !self.heap.is_empty() {
            self.heap[0] = last;
            let len = self.heap.len();
            let mut idx = 0usize;
            loop {
                let left = (idx << 1) + 1;
                if left >= len {
                    break;
                }
                let right = left + 1;
                let smallest = if right < len && self.heap[right] < self.heap[left] {
                    right
                } else {
                    left
                };
                *work += 1;
                if self.heap[smallest] < self.heap[idx] {
                    self.heap.swap(idx, smallest);
                    idx = smallest;
                } else {
                    break;
                }
            }
        }
        Some(top)
    }

    fn run(&mut self, terrain: &P8Terrain) -> u64 {
        let w = terrain.w;
        let h = terrain.h;
        let n = w * h;
        debug_assert_eq!(self.w, w);
        debug_assert_eq!(self.h, h);
        let mut work = 0u64;
        self.heap.clear();
        self.order.clear();
        self.visited.fill(0);

        for i in 0..n {
            if p8_is_outlet_dims(w, h, i, &terrain.lake_outlets) {
                let e = terrain.h_raw[i];
                self.filled_i32[i] = e;
                self.visited[i] = 1;
                self.heap_push(P8HeapItem { elev: e, cell: i as u32 }, &mut work);
            }
        }

        let mut head = 0usize;
        loop {
            if head == self.order.len() {
                // All heap cells of the next level start its flat together, at distance 0.
                let Some(first) = self.heap_pop(&mut work) else {
                    break;
                };
                self.dist[first.cell as usize] = 0;
                self.order.push(first.cell);
                while self.heap.first().is_some_and(|top| top.elev == first.elev) {
                    let same = self.heap_pop(&mut work).expect("the heap has a top");
                    self.dist[same.cell as usize] = 0;
                    self.order.push(same.cell);
                }
            }
            let u = self.order[head] as usize;
            head += 1;
            work += 2; // FIFO pop, counted as in v2
            let fu = self.filled_i32[u];
            let ux = (u % w) as isize;
            let uy = (u / w) as isize;
            for d in 0..8 {
                let nx = ux + P8_D8_DX[d];
                let ny = uy + P8_D8_DY[d];
                if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                    continue;
                }
                work += 1; // symmetric 8-neighbor inspection
                let nb = (ny as usize) * w + (nx as usize);
                if self.visited[nb] == 0 {
                    self.visited[nb] = 1;
                    let raw = terrain.h_raw[nb];
                    if raw <= fu {
                        self.filled_i32[nb] = fu;
                        self.dist[nb] = self.dist[u] + 1;
                        self.order.push(nb as u32);
                        work += 1; // FIFO push
                    } else {
                        self.filled_i32[nb] = raw;
                        self.heap_push(P8HeapItem { elev: raw, cell: nb as u32 }, &mut work);
                    }
                }
            }
        }

        // D8 outflow: the neighbour with the smallest (level, flat distance, cell).
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let mut best_dir = 8u8;
                if !p8_is_outlet_dims(w, h, i, &terrain.lake_outlets) {
                    let mut best_key = (self.filled_i32[i], self.dist[i], i as u32);
                    for d in 0..8 {
                        let nx = (x as isize) + P8_D8_DX[d];
                        let ny = (y as isize) + P8_D8_DY[d];
                        if nx >= 0 && ny >= 0 && nx < w as isize && ny < h as isize {
                            work += 1; // symmetric 8-neighbor D8 inspection
                            let nb = (ny as usize) * w + (nx as usize);
                            let key = (self.filled_i32[nb], self.dist[nb], nb as u32);
                            if key < best_key {
                                best_key = key;
                                best_dir = d as u8;
                            }
                        }
                    }
                }
                self.d8[i] = best_dir;
            }
        }

        self.accum_u32.fill(1);
        for &cell in self.order.iter().rev() {
            let u = cell as usize;
            let d = self.d8[u] as usize;
            if d < 8 {
                let nx = ((u % w) as isize + P8_D8_DX[d]) as usize;
                let ny = ((u / w) as isize + P8_D8_DY[d]) as usize;
                self.accum_u32[ny * w + nx] += self.accum_u32[u];
            }
            work += 1;
        }
        work
    }

    /// Cells whose level, outflow or accumulation differs from `v2`.
    fn mismatches(&self, v2: &P8V2Buffers) -> usize {
        (0..self.filled_i32.len())
            .filter(|&i| {
                (self.filled_i32[i], self.d8[i], self.accum_u32[i])
                    != (v2.filled_i32[i], v2.outflow[i].dir(), v2.dist_or_accum_u32[i])
            })
            .count()
    }
}

// The 128² edit worker can shrink the two bucket directories without
// narrowing a height or a flow. The general 256² path needs u32 indices.
trait P8Index: Copy + Eq + Into<u32> {
    const EMPTY: Self;
    fn cell(i: u32) -> Self;
}

impl P8Index for u32 {
    const EMPTY: Self = u32::MAX;
    fn cell(i: u32) -> Self { i }
}

impl P8Index for u16 {
    const EMPTY: Self = u16::MAX;
    fn cell(i: u32) -> Self { i as u16 }
}

type P8V2Buffers = P8Flood<u32>;

struct P8Flood<I> {
    bucket_head: [I; P8_RADIX_BUCKETS],
    bucket_tail: [I; P8_RADIX_BUCKETS],
    non_empty_mask: u64,
    last_min_key: u32,
    filled_i32: Vec<i32>,
    dist_or_accum_u32: Vec<u32>,
    visited_bits: Vec<u64>,
    outflow: Vec<HydroOutflowPacked1>,
}

impl<I: P8Index> P8Flood<I> {
    fn new() -> Self {
        Self::with_dims(P8_W, P8_H)
    }

    fn with_dims(w: usize, h: usize) -> Self {
        let n = w * h;
        assert!(n <= I::EMPTY.into() as usize);
        let words = (n + 63) >> 6;
        Self {
            bucket_head: [I::EMPTY; P8_RADIX_BUCKETS],
            bucket_tail: [I::EMPTY; P8_RADIX_BUCKETS],
            non_empty_mask: 0,
            last_min_key: 0,
            filled_i32: vec![0i32; n],
            dist_or_accum_u32: vec![0u32; n],
            visited_bits: vec![0u64; words],
            outflow: vec![HydroOutflowPacked1::default(); n],
        }
    }

    fn bytes(&self) -> u64 {
        (size_of_val(&self.bucket_head)
            + size_of_val(&self.bucket_tail)
            + size_of_val(&self.non_empty_mask)
            + size_of_val(&self.last_min_key)
            + self.plane_bytes()) as u64
    }

    fn plane_bytes(&self) -> usize {
        self.filled_i32.capacity() * size_of::<i32>()
            + self.dist_or_accum_u32.capacity() * size_of::<u32>()
            + self.visited_bits.capacity() * size_of::<u64>()
            + self.outflow.capacity() * size_of::<HydroOutflowPacked1>()
    }

    /// Order-preserving bijection from signed `i32` Q16.16 elevation to monotone `u32` radix key.
    #[inline(always)]
    fn elev_key(elev: i32) -> u32 {
        (elev as u32) ^ 0x8000_0000
    }

    #[inline(always)]
    fn bucket_for(&self, key: u32) -> usize {
        debug_assert!(key >= self.last_min_key);
        let x = key ^ self.last_min_key;
        if x == 0 {
            0
        } else {
            (32 - x.leading_zeros()) as usize
        }
    }

    #[inline(always)]
    fn bucket_push(&mut self, key: u32, cell: u32) {
        let b = self.bucket_for(key);
        self.dist_or_accum_u32[cell as usize] = P8_EMPTY_U32;
        let old_tail = self.bucket_tail[b];
        if old_tail == I::EMPTY {
            self.bucket_head[b] = I::cell(cell);
        } else {
            self.dist_or_accum_u32[old_tail.into() as usize] = cell;
        }
        self.bucket_tail[b] = I::cell(cell);
        self.non_empty_mask |= 1u64 << b;
    }

    fn bucket_pop_all_min(
        &mut self,
        plain_head: &mut u32,
        plain_tail: &mut u32,
        work: &mut u64,
    ) -> bool {
        if self.non_empty_mask == 0 {
            return false;
        }
        let b = self.non_empty_mask.trailing_zeros() as usize;
        if b > 0 {
            let mut cur = self.bucket_head[b].into();
            let mut min_k = u32::MAX;
            while cur != P8_EMPTY_U32 {
                *work += 1;
                let k = Self::elev_key(self.filled_i32[cur as usize]);
                if k < min_k {
                    min_k = k;
                }
                cur = self.dist_or_accum_u32[cur as usize];
            }
            self.last_min_key = min_k;
            let mut node = self.bucket_head[b].into();
            self.bucket_head[b] = I::EMPTY;
            self.bucket_tail[b] = I::EMPTY;
            self.non_empty_mask &= !(1u64 << b);
            while node != P8_EMPTY_U32 {
                *work += 1;
                let next = self.dist_or_accum_u32[node as usize];
                let k = Self::elev_key(self.filled_i32[node as usize]);
                self.bucket_push(k, node);
                node = next;
            }
        }
        debug_assert!(self.bucket_head[0] != I::EMPTY);
        *plain_head = self.bucket_head[0].into();
        *plain_tail = self.bucket_tail[0].into();
        self.bucket_head[0] = I::EMPTY;
        self.bucket_tail[0] = I::EMPTY;
        self.non_empty_mask &= !1u64;
        *plain_head != P8_EMPTY_U32
    }

    fn run(&mut self, terrain: &P8Terrain) -> u64 {
        self.flood::<false>(terrain)
    }

    // An edit session retains both distance and accumulation in the same word on a 128² page.
    // The ordinary path, including the larger 256² overflow test, still uses a full u32 per sum.
    fn flood<const RETAIN_DISTANCE: bool>(&mut self, terrain: &P8Terrain) -> u64 {
        let w = terrain.w;
        let h = terrain.h;
        let n = w * h;
        if RETAIN_DISTANCE {
            assert_eq!((w, h), (P8_W, P8_H));
        }
        assert_eq!(self.filled_i32.len(), n);
        let mut work = 0u64;
        self.bucket_head.fill(I::EMPTY);
        self.bucket_tail.fill(I::EMPTY);
        self.non_empty_mask = 0;
        self.last_min_key = 0;
        self.visited_bits.fill(0);
        self.outflow.fill(HydroOutflowPacked1::default());

        let mut plain_head = P8_EMPTY_U32;
        let mut plain_tail = P8_EMPTY_U32;
        let mut level_end = P8_EMPTY_U32;
        let mut cur_du = 0u32;

        // Seed border + protected authored lake outlets in canonical cell order
        for i in 0..n {
            if p8_is_outlet_dims(w, h, i, &terrain.lake_outlets) {
                let e = terrain.h_raw[i];
                self.filled_i32[i] = e;
                self.visited_bits[i >> 6] |= 1u64 << (i & 63);
                self.bucket_push(Self::elev_key(e), i as u32);
            }
        }

        // Phase 1: Single-pass O(1) 33-bucket LZCNT Monotone Radix Priority-Flood + level-tracked FIFO PlainQueue
        loop {
            if plain_head == P8_EMPTY_U32 {
                if !self.bucket_pop_all_min(&mut plain_head, &mut plain_tail, &mut work) {
                    break;
                }
                cur_du = 0;
                level_end = plain_tail;
            }
            let u_u32 = plain_head;
            let u = u_u32 as usize;
            let next = self.dist_or_accum_u32[u];
            plain_head = next;
            if plain_head == P8_EMPTY_U32 {
                plain_tail = P8_EMPTY_U32;
            }
            self.dist_or_accum_u32[u] = cur_du;
            work += 2; // O(1) pop

            let fu = self.filled_i32[u];
            let ux = (u % w) as isize;
            let uy = (u / w) as isize;

            for d in 0..8 {
                let nx = ux + P8_D8_DX[d];
                let ny = uy + P8_D8_DY[d];
                if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                    continue;
                }
                work += 1; // symmetric 8-neighbor inspection
                let nb = (ny as usize) * w + (nx as usize);
                let word = nb >> 6;
                let bit = 1u64 << (nb & 63);
                if (self.visited_bits[word] & bit) == 0 {
                    self.visited_bits[word] |= bit;
                    let raw = terrain.h_raw[nb];
                    if raw <= fu {
                        self.filled_i32[nb] = fu;
                        let nb_u32 = nb as u32;
                        self.dist_or_accum_u32[nb] = P8_EMPTY_U32;
                        if plain_tail == P8_EMPTY_U32 {
                            plain_head = nb_u32;
                        } else {
                            self.dist_or_accum_u32[plain_tail as usize] = nb_u32;
                        }
                        plain_tail = nb_u32;
                    } else {
                        self.filled_i32[nb] = raw;
                        self.bucket_push(Self::elev_key(raw), nb as u32);
                    }
                    work += 1; // O(1) push
                }
            }
            if u_u32 == level_end {
                cur_du += 1;
                level_end = plain_tail;
            }
        }

        // Phase 2a: Pack D8 direction + compute DAG indegree in 1 byte/cell
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if p8_is_outlet_dims(w, h, i, &terrain.lake_outlets) {
                    self.outflow[i].set_dir(8);
                    continue;
                }
                let mut best_f = self.filled_i32[i];
                let mut best_d = self.dist_or_accum_u32[i];
                let mut best_id = i;
                let mut best_dir = 8u8;
                for d in 0..8 {
                    let nx = (x as isize) + P8_D8_DX[d];
                    let ny = (y as isize) + P8_D8_DY[d];
                    if nx >= 0 && ny >= 0 && nx < w as isize && ny < h as isize {
                        work += 1; // symmetric 8-neighbor D8 inspection
                        let nb = (ny as usize) * w + (nx as usize);
                        let nf = self.filled_i32[nb];
                        let nd = self.dist_or_accum_u32[nb];
                        if (nf, nd, nb) < (best_f, best_d, best_id) {
                            best_f = nf;
                            best_d = nd;
                            best_id = nb;
                            best_dir = d as u8;
                        }
                    }
                }
                self.outflow[i].set_dir(best_dir);
                if best_dir < 8 {
                    self.outflow[best_id].inc_indeg();
                }
            }
        }

        // Phase 2b: Zero-queue in-place streaming Kahn topological u32 flow accumulation
        if RETAIN_DISTANCE {
            for word in &mut self.dist_or_accum_u32 {
                *word = (*word << hydrology::DIST_SHIFT) | 1;
            }
        } else {
            self.dist_or_accum_u32.fill(1);
        }
        self.visited_bits.fill(0);
        for i in 0..n {
            if self.outflow[i].indeg() == 0 && (self.visited_bits[i >> 6] & (1u64 << (i & 63))) == 0 {
                let mut u = i;
                loop {
                    self.visited_bits[u >> 6] |= 1u64 << (u & 63);
                    work += 1;
                    let d = self.outflow[u].dir();
                    if d >= 8 {
                        break;
                    }
                    let ux = (u % w) as isize;
                    let uy = (u / w) as isize;
                    let nb = ((uy + P8_D8_DY[d as usize]) as usize) * w
                        + ((ux + P8_D8_DX[d as usize]) as usize);
                    let flow = self.dist_or_accum_u32[u];
                    self.dist_or_accum_u32[nb] += if RETAIN_DISTANCE {
                        flow & hydrology::FLOW_MASK
                    } else {
                        flow
                    };
                    if self.outflow[nb].dec_indeg() == 0 {
                        u = nb;
                    } else {
                        break;
                    }
                }
            }
        }

        work
    }

    fn digest(&self) -> u64 {
        let mut h = Fnv1a64::new();
        for i in 0..self.filled_i32.len() {
            h.write_i32(self.filled_i32[i]);
            h.write_u32(self.dist_or_accum_u32[i]);
            h.write_u8(self.outflow[i].dir());
        }
        h.finish()
    }
}

#[path = "hydrology.rs"]
pub mod hydrology;

fn run_p8() -> KernelResult {
    let terrain = p8_build_terrain(0x5A99_0008_2008_0008);
    let mut base_buf = P8BaselineBuffers::new();
    let mut v2_buf = P8V2Buffers::new();

    let mut base_work = 0u64;
    let mut v2_work = 0u64;

    let (base_us, v2_us, _, _) = measure_pair_us(
        2,
        7,
        || {
            base_work = base_buf.run(&terrain);
            (base_buf.filled_i32[P8_LAKE_OUTLETS[0]] as u32 as u64)
                ^ (u64::from(base_buf.accum_u32[P8_LAKE_OUTLETS[0]]) << 32)
        },
        || {
            v2_work = v2_buf.run(&terrain);
            (v2_buf.filled_i32[P8_LAKE_OUTLETS[0]] as u32 as u64)
                ^ (u64::from(v2_buf.dist_or_accum_u32[P8_LAKE_OUTLETS[0]]) << 32)
        },
    );

    let parity = base_buf.mismatches(&v2_buf) == 0;
    let mut no_internal_sinks = true;
    let mut outlet_sum = 0u64;
    for i in 0..P8_N {
        if p8_is_outlet(i, &terrain.lake_outlets) {
            outlet_sum += u64::from(v2_buf.dist_or_accum_u32[i]);
            if v2_buf.outflow[i].dir() != 8 {
                no_internal_sinks = false;
            }
        } else if v2_buf.outflow[i].dir() >= 8 {
            no_internal_sinks = false;
        }
    }
    let lakes_intact = terrain
        .lake_outlets
        .iter()
        .all(|&lo| v2_buf.outflow[lo].dir() == 8 && v2_buf.dist_or_accum_u32[lo] > 1);
    let conservation_ok = outlet_sum == P8_N as u64;

    let base_bytes = base_buf.bytes();
    let v2_bytes = v2_buf.bytes();
    let digest = v2_buf.digest();

    KernelResult {
        id: "P8",
        name: "pcg_priority_flood_hydrology_v2",
        subsystem: "D15 BI8b",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok: parity && no_internal_sinks && conservation_ok && lakes_intact,
        notes: format!(
            "33bkt_i32_q16, level_d8_accum_parity={parity}, 0_sinks={no_internal_sinks}, outlet_sum={outlet_sum}/{P8_N}, lakes={lakes_intact}"
        ),
    }
}

// ============================================================================
// P9 — Paged Priority-Max Poisson-Disk & BI3a Morton Clusters (D15 BI8b/BI3a)
// ============================================================================

const P9_PAGE: usize = 64; // one page: 64x64 cells of 4.0 m = 256 m x 256 m
const P9_PAGE_CELLS: usize = P9_PAGE * P9_PAGE;
const P9_CELL_Q8: i32 = 1024; // 4.0 m
/// Rounds of the priority solve that the halo covers. A round carries a decision at most 2 cells
/// (`reach` of the scatter classes), so a page is solved together with `2 * P9_R_MAX` cells around it.
/// Cells at the rim of that window never accept, because their neighbours are unknown. A page with a
/// cell that is still undecided when nothing changes any more is refused, never guessed. Of 2,500
/// test pages 104 were refused at 3 rounds, 3 at 4 and none at 5; 8 leaves a margin.
const P9_R_MAX: usize = 8;
const P9_HALO: usize = 2 * P9_R_MAX;
const P9_PAD: usize = P9_PAGE + 2 * P9_HALO; // window side in cells
const P9_PAD_CELLS: usize = P9_PAD * P9_PAD;
const _: () = assert!(P9_PAD <= 128); // one u128 word per row
const P9_MASK_DIM: usize = 2 * P9_PAD; // 2.0 m mask samples over the window
const P9_TREES_CAP: usize = 1024;
const P9_CLUSTERS_CAP: usize = 256;
const P9_NON_TREES_CAP: usize = 1300;

const P9_CLASS_HERO_LANDMARK: u8 = 4; // r = 16.0m (4096 Q8); authored, never scattered
const P9_CLASS_TREE: u8 = 3; // r = 6.0m (1536 Q8)
const P9_CLASS_ROCK: u8 = 2; // r = 4.0m (1024 Q8)
const P9_CLASS_SHRUB: u8 = 1; // r = 3.0m (768 Q8)
#[cfg(test)]
const P9_STATE_EMPTY: u8 = 0;
const P9_STATE_UNDECIDED: u8 = 1;
const P9_STATE_ACCEPTED: u8 = 2;
const P9_STATE_REJECTED: u8 = 3;

const P9_FLAG_ROAD: u8 = 1 << 0;
const P9_FLAG_WATER: u8 = 1 << 1;
const P9_FLAG_CLIFF: u8 = 1 << 2;
const P9_FLAG_BI9_TOMB: u8 = 1 << 3;
const P9_FLAG_BLOCKED_MASK: u8 = P9_FLAG_ROAD | P9_FLAG_WATER | P9_FLAG_CLIFF | P9_FLAG_BI9_TOMB;

/// Exclusion radius that the placed objects keep, in Q8 metres.
#[inline]
fn p9_class_radius_q8(class_tier: u8) -> i64 {
    match class_tier {
        P9_CLASS_HERO_LANDMARK => 4096, // 16.0 m
        P9_CLASS_TREE => 1536,          // 6.0 m
        P9_CLASS_ROCK => 1024,          // 4.0 m
        _ => 768,                       // 3.0 m
    }
}

/// A packed tree lies up to 32 Q8 per axis (0.177 m) from its solved position.
const P9_PACK_SLACK_Q8: i64 = 46;
/// Radius used by the solver: the stated radius plus the packing error of both trees of a pair
/// (0.36 m), so that the stated radius still holds on decoded positions. A landmark is stored
/// exactly and adds the error of one tree.
const P9_SOLVER_RADIUS_Q8: [i64; 8] =
    [768, 768, 1024, 1536 + 2 * P9_PACK_SLACK_Q8, 4096 + P9_PACK_SLACK_Q8, 768, 768, 768];

#[inline]
fn p9_solver_radius_q8(class_tier: u8) -> i64 {
    P9_SOLVER_RADIUS_Q8[(class_tier & 7) as usize]
}

/// Cells per axis within which two candidates can conflict at radius `max_r_q8`.
#[inline]
fn p9_reach_cells(max_r_q8: i64) -> usize {
    ((max_r_q8 + i64::from(P9_CELL_Q8) - 1) / i64::from(P9_CELL_Q8)) as usize
}
const _: () = assert!(P9_SOLVER_RADIUS_Q8[P9_CLASS_TREE as usize] <= 2 * P9_CELL_Q8 as i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum P9Error {
    /// A chain of conflicts reaches past the halo: these page cells have no answer yet.
    HaloTooSmall { undecided: u32 },
    /// More objects than the page buffers hold.
    OutputFull,
    /// The tree clusters of this zone stay over the Mobile-Low limit after merging.
    ZoneOverBudget { zone: u32, bytes: u32 },
}

/// One placed object that is not a tree, at its exact page position.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct ScatterInstMl8 {
    x_q8: u16,
    y_q8: u16,
    class_yaw: u16,
    scale_var: u16,
}
const _: () = assert!(size_of::<ScatterInstMl8>() == 8);

/// Terrain mask at a global 2 m sample. Neighbouring pages read the same function, so they agree on
/// the halo.
fn p9_mask_at(mx: i32, my: i32) -> BiomeMask2 {
    let mut flags = 0u8;
    // Winding river / road corridor
    let river_center = 64 + ((my - 64) / 4);
    if (mx - river_center).abs() <= 4 {
        flags |= P9_FLAG_WATER;
    }
    if (my - 40).abs() <= 2 {
        flags |= P9_FLAG_ROAD;
    }
    // Steep cliff band every 1,024 m, on the west side of page 0
    if mx.rem_euclid(512) < 10 {
        flags |= P9_FLAG_CLIFF;
    }
    // BI9 deletion tombstones around village clearing
    let dx = mx - 96;
    let dy = my - 92;
    if i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy) <= 64 {
        flags |= P9_FLAG_BI9_TOMB;
    }
    let biome = ((mx + my) >> 5) as u8 & 0x0F;
    let slope = if (flags & P9_FLAG_CLIFF) != 0 { 14 } else { 3 };
    let moist = if (flags & P9_FLAG_WATER) != 0 { 15 } else { 7 };
    BiomeMask2 {
        slope_moist: (slope & 0x0F) | ((moist & 0x0F) << 4),
        flags_tomb: flags | (biome << 4),
    }
}

/// Mask samples of a square window that starts at global cell `(gx0, gy0)`.
fn p9_window_mask(gx0: i32, gy0: i32, cells: usize) -> Vec<BiomeMask2> {
    let dim = 2 * cells;
    let mut mask = Vec::with_capacity(dim * dim);
    for y in 0..dim as i32 {
        for x in 0..dim as i32 {
            mask.push(p9_mask_at(2 * gx0 + x, 2 * gy0 + y));
        }
    }
    mask
}

/// Candidate of the global cell `(gx, gy)`. `mask` holds the 2x2 mask samples of that cell.
/// The hash key is the global cell, so every page that sees this cell builds the same candidate.
#[inline]
fn p9_synth_cell_candidate(mask: [BiomeMask2; 4], gx: i32, gy: i32, key: [u32; 2]) -> HashGridCell8 {
    if mask.iter().any(|m| (m.flags_tomb & P9_FLAG_BLOCKED_MASK) != 0) {
        return HashGridCell8::default();
    }
    let rnd = philox4x32_10([gx as u32, gy as u32, 0x5CA7, 9], key);
    let class_pick = rnd[1] % 100;
    let class_tier = p9_pick_class(class_pick);
    // A tree keeps clear of the far cell edge, so that its packed position (nearest 0.25 m) stays in
    // the same unmasked cell and in the same page.
    let span = if class_tier == P9_CLASS_TREE { 992 } else { 1024 };
    HashGridCell8 {
        off_x_q8: (((rnd[0] & 0xFFFF) * span) >> 16) as u16,
        off_y_q8: (((rnd[0] >> 16) * span) >> 16) as u16,
        class_state: (class_tier & 0x0F) | (P9_STATE_UNDECIDED << 4),
        yaw_u8: (rnd[2] & 0xFF) as u8,
        prio_lo: (rnd[3] & 0xFFFF) as u16,
    }
}

#[inline]
fn p9_pick_class(class_pick: u32) -> u8 {
    if class_pick < 34 {
        P9_CLASS_TREE
    } else if class_pick < 60 {
        P9_CLASS_ROCK
    } else {
        P9_CLASS_SHRUB
    }
}

#[inline]
fn p9_cell_class(c: HashGridCell8) -> u8 {
    c.class_state & 0x0F
}

#[inline]
fn p9_cell_state(c: HashGridCell8) -> u8 {
    (c.class_state >> 4) & 0x03
}

/// Full 64-bit priority key:
/// `[class_tier:8 (56..63) | prio_lo:16 (40..55) | yaw_u8:8 (32..39) | cell_y:16 | cell_x:16]`.
/// Preserves strict multi-class dominance. The low 32 bits name the global cell, so two cells of a
/// world up to 65,536 cells (262 km) wide never tie.
#[inline]
fn p9_cell_prio(c: HashGridCell8, gx: i32, gy: i32) -> u64 {
    (u64::from(p9_cell_class(c)) << 56)
        | (u64::from(c.prio_lo) << 40)
        | (u64::from(c.yaw_u8) << 32)
        | (u64::from(gy as u16) << 16)
        | u64::from(gx as u16)
}

/// `delta` = cell of `b` minus cell of `a`.
#[inline]
fn p9_conflicts(a: HashGridCell8, b: HashGridCell8, delta: [i32; 2]) -> bool {
    let dx = i64::from(delta[0] * P9_CELL_Q8 + i32::from(b.off_x_q8) - i32::from(a.off_x_q8));
    let dy = i64::from(delta[1] * P9_CELL_Q8 + i32::from(b.off_y_q8) - i32::from(a.off_y_q8));
    let r = p9_solver_radius_q8(p9_cell_class(a)).max(p9_solver_radius_q8(p9_cell_class(b)));
    dx * dx + dy * dy < r * r
}

/// True when every pair keeps the larger of its two stated radii.
fn p9_radius_holds(pts: &[(u16, u16, u8)]) -> bool {
    pts.iter().enumerate().all(|(i, &(xi, yi, ci))| {
        pts[i + 1..].iter().all(|&(xj, yj, cj)| {
            let dx = i64::from(xi) - i64::from(xj);
            let dy = i64::from(yi) - i64::from(yj);
            let r = p9_class_radius_q8(ci).max(p9_class_radius_q8(cj));
            dx * dx + dy * dy >= r * r
        })
    })
}

/// True when no point of a page lies on a blocked mask sample.
fn p9_mask_holds(page: [i32; 2], pts: &[(u16, u16, u8)]) -> bool {
    pts.iter().all(|&(x, y, _)| {
        let mx = page[0] * 2 * P9_PAGE as i32 + i32::from(x >> 9);
        let my = page[1] * 2 * P9_PAGE as i32 + i32::from(y >> 9);
        (p9_mask_at(mx, my).flags_tomb & P9_FLAG_BLOCKED_MASK) == 0
    })
}

const P9_DARTS: u32 = 7_500;
const P9_BASE_CAP: usize = 1_536;
const P9_NIL: u16 = u16::MAX;

/// Dart throwing with a cell grid: a dart is tested against the accepted points of the 5x5 cells
/// around it. The result depends on the order of the darts and does not match across pages.
struct P9BaselineBuffers {
    mask: Vec<BiomeMask2>, // the page only, 128x128 samples of 2 m
    heads: Vec<u16>,       // newest accepted point of each 4 m cell
    next: Vec<u16>,
    accepted: Vec<ScatterInstMl8>,
}

impl P9BaselineBuffers {
    fn new(page: [i32; 2]) -> Self {
        let p = P9_PAGE as i32;
        Self {
            mask: p9_window_mask(page[0] * p, page[1] * p, P9_PAGE),
            heads: vec![P9_NIL; P9_PAGE_CELLS],
            next: Vec::with_capacity(P9_BASE_CAP),
            accepted: Vec::with_capacity(P9_BASE_CAP),
        }
    }

    fn bytes(&self) -> u64 {
        (self.mask.capacity() * size_of::<BiomeMask2>()
            + (self.heads.capacity() + self.next.capacity()) * size_of::<u16>()
            + self.accepted.capacity() * size_of::<ScatterInstMl8>()) as u64
    }

    fn run(&mut self, seed: u64) -> Result<u64, P9Error> {
        let key = [seed as u32, (seed >> 32) as u32];
        self.heads.fill(P9_NIL);
        self.next.clear();
        self.accepted.clear();
        let mut work = 0u64;
        for dart in 0..P9_DARTS {
            work += 1;
            let r = philox4x32_10([dart, 0xDA47, 0, 9], key);
            let x_q8 = (r[0] & 0xFFFF) as u16;
            let y_q8 = (r[1] & 0xFFFF) as u16;
            let at = usize::from(y_q8 >> 9) * 2 * P9_PAGE + usize::from(x_q8 >> 9);
            if (self.mask[at].flags_tomb & P9_FLAG_BLOCKED_MASK) != 0 {
                continue;
            }
            let class_tier = p9_pick_class(r[2] % 100);
            let rc = p9_class_radius_q8(class_tier);
            let (cx, cy) = (usize::from(x_q8 >> 10), usize::from(y_q8 >> 10));
            let mut ok = true;
            'cells: for ny in cy.saturating_sub(2)..=(cy + 2).min(P9_PAGE - 1) {
                for nx in cx.saturating_sub(2)..=(cx + 2).min(P9_PAGE - 1) {
                    let mut at = self.heads[ny * P9_PAGE + nx];
                    while at != P9_NIL {
                        work += 1;
                        let acc = self.accepted[usize::from(at)];
                        let dx = i64::from(x_q8) - i64::from(acc.x_q8);
                        let dy = i64::from(y_q8) - i64::from(acc.y_q8);
                        let rp = rc.max(p9_class_radius_q8((acc.class_yaw >> 8) as u8));
                        if dx * dx + dy * dy < rp * rp {
                            ok = false;
                            break 'cells;
                        }
                        at = self.next[usize::from(at)];
                    }
                }
            }
            if ok {
                if self.accepted.len() == P9_BASE_CAP {
                    return Err(P9Error::OutputFull);
                }
                let head = &mut self.heads[cy * P9_PAGE + cx];
                self.next.push(*head);
                *head = self.accepted.len() as u16;
                self.accepted.push(ScatterInstMl8 {
                    x_q8,
                    y_q8,
                    class_yaw: (u16::from(class_tier) << 8) | (r[3] & 0xFF) as u16,
                    scale_var: (r[3] >> 16) as u16,
                });
            }
        }
        Ok(work)
    }

    fn points(&self) -> Vec<(u16, u16, u8)> {
        self.accepted.iter().map(|a| (a.x_q8, a.y_q8, (a.class_yaw >> 8) as u8)).collect()
    }
}

struct P9V2Buffers {
    mask_v2: Vec<BiomeMask2>, // page and halo
    grid: Vec<HashGridCell8>, // page and halo
    /// Global cell of `grid[0]`.
    origin: [i32; 2],
    undecided_bits: [u128; P9_PAD],
    next_undecided_bits: [u128; P9_PAD],
    accept_bits: [u128; P9_PAD],
    accepted_bits: [u128; P9_PAD],
    output: P9Outputs,
    mis_rounds_used: usize,
}

impl P9V2Buffers {
    fn new() -> Self {
        Self {
            mask_v2: vec![BiomeMask2::default(); P9_MASK_DIM * P9_MASK_DIM],
            grid: vec![HashGridCell8::default(); P9_PAD_CELLS],
            origin: [0; 2],
            undecided_bits: [0; P9_PAD],
            next_undecided_bits: [0; P9_PAD],
            accept_bits: [0; P9_PAD],
            accepted_bits: [0; P9_PAD],
            output: P9Outputs::new(),
            mis_rounds_used: 0,
        }
    }

    /// Selects a page and reads its mask, halo included.
    fn load_page(&mut self, page: [i32; 2]) {
        self.origin = page.map(|p| p * P9_PAGE as i32 - P9_HALO as i32);
        for (y, row) in self.mask_v2.chunks_exact_mut(P9_MASK_DIM).enumerate() {
            for (x, mask) in row.iter_mut().enumerate() {
                *mask = p9_mask_at(2 * self.origin[0] + x as i32, 2 * self.origin[1] + y as i32);
            }
        }
    }

    fn bytes(&self) -> u64 {
        (self.mask_v2.capacity() * size_of::<BiomeMask2>()
            + self.grid.capacity() * size_of::<HashGridCell8>()
            + size_of_val(&self.origin)
            + size_of_val(&self.undecided_bits)
            + size_of_val(&self.next_undecided_bits)
            + size_of_val(&self.accept_bits)
            + size_of_val(&self.accepted_bits)
            + self.output.bytes()) as u64
    }

    /// Scatters the loaded page. On an error the outputs are not valid.
    fn run_page(&mut self, seed: u64) -> Result<u64, P9Error> {
        let key = [seed as u32, (seed >> 32) as u32];
        // Pass 1: Synthesize 1 jittered candidate per eligible 4m cell of the window
        for y in 0..P9_PAD {
            for x in 0..P9_PAD {
                let m = 2 * y * P9_MASK_DIM + 2 * x;
                let mask = [m, m + 1, m + P9_MASK_DIM, m + P9_MASK_DIM + 1].map(|i| self.mask_v2[i]);
                let (gx, gy) = (self.origin[0] + x as i32, self.origin[1] + y as i32);
                self.grid[y * P9_PAD + x] = p9_synth_cell_candidate(mask, gx, gy, key);
            }
        }
        let mut work = P9_PAD_CELLS as u64;
        work += self.solve_mis_to_closure(p9_solver_radius_q8(P9_CLASS_TREE));
        let undecided = self.undecided_in_page();
        if undecided != 0 {
            return Err(P9Error::HaloTooSmall { undecided });
        }
        Ok(work + self.output.pack_outputs(|idx| self.grid[idx])?)
    }

    fn undecided_in_page(&self) -> u32 {
        let page = u128::from(u64::MAX) << P9_HALO;
        self.undecided_bits[P9_HALO..P9_HALO + P9_PAGE].iter().map(|row| (row & page).count_ones()).sum()
    }

    /// Deterministic MIS closure over the window:
    /// row bitboards check `ACCEPTED` blockers first and `UNDECIDED` higher-priority blockers second
    /// (with priority pre-filter + early break). A round either settles a cell or is the last one.
    /// Cells that wait for a neighbour outside the window can stay undecided.
    fn solve_mis_to_closure(&mut self, max_r_q8: i64) -> u64 {
        let reach = p9_reach_cells(max_r_q8);
        let mut work = 0u64;
        self.mis_rounds_used = 0;
        for y in 0..P9_PAD {
            let (mut u_bits, mut a_bits) = (0u128, 0u128);
            for (x, &c) in self.grid[y * P9_PAD..(y + 1) * P9_PAD].iter().enumerate() {
                let st = p9_cell_state(c);
                u_bits |= u128::from(st == P9_STATE_UNDECIDED) << x;
                a_bits |= u128::from(st == P9_STATE_ACCEPTED) << x;
            }
            self.undecided_bits[y] = u_bits;
            self.accepted_bits[y] = a_bits;
        }

        loop {
            let mut changed_any = false;
            for y in 0..P9_PAD {
                let mut bits = self.undecided_bits[y];
                let y0 = y.saturating_sub(reach);
                let y1 = (y + reach).min(P9_PAD - 1);
                let row_known = y >= reach && y + reach < P9_PAD;
                let (mut next_u, mut next_a) = (0u128, 0u128);

                while bits != 0 {
                    let x = bits.trailing_zeros() as usize;
                    let x_bit = 1u128 << x;
                    bits &= bits - 1;
                    let c = self.grid[y * P9_PAD + x];
                    let x0 = x.saturating_sub(reach);
                    let x1 = (x + reach).min(P9_PAD - 1);
                    let x_mask = ((1u128 << (x1 - x0 + 1)) - 1) << x0;

                    // Phase A: an accepted neighbour in conflict rejects the cell
                    let mut rejected = false;
                    'accepted: for ny in y0..=y1 {
                        let mut row = self.accepted_bits[ny] & x_mask;
                        while row != 0 {
                            let nx = row.trailing_zeros() as usize;
                            row &= row - 1;
                            work += 1;
                            let delta = [nx as i32 - x as i32, ny as i32 - y as i32];
                            if p9_conflicts(c, self.grid[ny * P9_PAD + nx], delta) {
                                rejected = true;
                                break 'accepted;
                            }
                        }
                    }
                    if rejected {
                        continue;
                    }

                    // Phase B: a higher undecided neighbour in conflict, or an unknown one, blocks it
                    let mut blocked = !(row_known && x >= reach && x + reach < P9_PAD);
                    if !blocked {
                        let my_prio = p9_cell_prio(c, self.origin[0] + x as i32, self.origin[1] + y as i32);
                        'undecided: for ny in y0..=y1 {
                            let mut row = self.undecided_bits[ny] & x_mask;
                            if ny == y {
                                row &= !x_bit;
                            }
                            while row != 0 {
                                let nx = row.trailing_zeros() as usize;
                                row &= row - 1;
                                work += 1;
                                let nb = self.grid[ny * P9_PAD + nx];
                                let (gx, gy) = (self.origin[0] + nx as i32, self.origin[1] + ny as i32);
                                if p9_cell_prio(nb, gx, gy) <= my_prio {
                                    continue;
                                }
                                let delta = [nx as i32 - x as i32, ny as i32 - y as i32];
                                if p9_conflicts(c, nb, delta) {
                                    blocked = true;
                                    break 'undecided;
                                }
                            }
                        }
                    }
                    if blocked {
                        next_u |= x_bit;
                    } else {
                        next_a |= x_bit;
                    }
                }
                self.next_undecided_bits[y] = next_u;
                self.accept_bits[y] = next_a;
                changed_any |= next_u != self.undecided_bits[y];
            }
            if !changed_any {
                break;
            }
            self.mis_rounds_used += 1;

            // Apply only cells that exited UNDECIDED this round
            for y in 0..P9_PAD {
                let mut changed = self.undecided_bits[y] ^ self.next_undecided_bits[y];
                self.accepted_bits[y] |= self.accept_bits[y];
                while changed != 0 {
                    let x = changed.trailing_zeros() as usize;
                    changed &= changed - 1;
                    let accepted = ((self.accept_bits[y] >> x) & 1) != 0;
                    let new_st = if accepted { P9_STATE_ACCEPTED } else { P9_STATE_REJECTED };
                    let cell = &mut self.grid[y * P9_PAD + x];
                    cell.class_state = (cell.class_state & 0x0F) | (new_st << 4);
                }
                self.undecided_bits[y] = self.next_undecided_bits[y];
            }
        }
        work
    }

    /// True when every tree decodes within 32 Q8 (12.5 cm) per axis of its solved position.
    fn trees_decode_exactly(&self) -> bool {
        let mut solved = self.output.tree_sort_buf.iter().map(|&(_, idx)| P9Outputs::page_pos(idx as usize, self.grid[idx as usize]));
        let decoded_ok = self.output.clusters.iter().all(|cl| {
            (0..16).filter_map(|s| cl.unpack_slot_q8(s)).all(|(x, z, _, _)| {
                solved.next().is_some_and(|(sx, sz)| {
                    x.abs_diff(u32::from(sx)) <= 32 && z.abs_diff(u32::from(sz)) <= 32
                })
            })
        });
        decoded_ok && solved.next().is_none()
    }
}

#[path = "scatter.rs"]
pub mod scatter;
#[path = "scatter_cold.rs"]
pub mod scatter_cold;

// One Morton packer for the reference and the lower-memory cook worker.
struct P9Outputs {
    clusters: Vec<TreeClusterExact40>,
    non_trees: Vec<ScatterInstMl8>,
    tree_sort_buf: Vec<(u32, u16)>, // (morton, window cell)
}

impl P9Outputs {
    fn new() -> Self {
        Self {
            clusters: Vec::with_capacity(P9_CLUSTERS_CAP),
            non_trees: Vec::with_capacity(P9_NON_TREES_CAP),
            tree_sort_buf: Vec::with_capacity(P9_TREES_CAP),
        }
    }

    fn bytes(&self) -> usize {
        self.clusters.capacity() * size_of::<TreeClusterExact40>()
            + self.non_trees.capacity() * size_of::<ScatterInstMl8>()
            + self.tree_sort_buf.capacity() * size_of::<(u32, u16)>()
    }

    /// Position of a window cell inside the page, for cells of the page.
    fn page_pos(idx: usize, c: HashGridCell8) -> (u16, u16) {
        let x = (idx % P9_PAD - P9_HALO) as u16;
        let y = (idx / P9_PAD - P9_HALO) as u16;
        ((x << 10) + c.off_x_q8, (y << 10) + c.off_y_q8)
    }

    fn pack_outputs(&mut self, sample: impl Fn(usize) -> HashGridCell8) -> Result<u64, P9Error> {
        self.clusters.clear();
        self.non_trees.clear();
        self.tree_sort_buf.clear();
        let mut work = 0u64;

        for y in P9_HALO..P9_HALO + P9_PAGE {
            for x in P9_HALO..P9_HALO + P9_PAGE {
                let idx = y * P9_PAD + x;
                let c = sample(idx);
                if p9_cell_state(c) != P9_STATE_ACCEPTED {
                    continue;
                }
                let (px, py) = Self::page_pos(idx, c);
                if p9_cell_class(c) == P9_CLASS_TREE {
                    if self.tree_sort_buf.len() == P9_TREES_CAP {
                        return Err(P9Error::OutputFull);
                    }
                    self.tree_sort_buf.push((morton2_encode(px >> 4, py >> 4), idx as u16));
                } else {
                    if self.non_trees.len() == P9_NON_TREES_CAP {
                        return Err(P9Error::OutputFull);
                    }
                    self.non_trees.push(ScatterInstMl8 {
                        x_q8: px,
                        y_q8: py,
                        class_yaw: (u16::from(p9_cell_class(c)) << 8) | u16::from(c.yaw_u8),
                        scale_var: c.prio_lo,
                    });
                }
                work += 1;
            }
        }

        self.tree_sort_buf.sort_unstable();
        let total_trees = self.tree_sort_buf.len();
        work += (total_trees * (usize::BITS - total_trees.leading_zeros()) as usize) as u64; // n log n

        Self::pack_sorted(&mut self.clusters, total_trees, |k| {
            let idx = self.tree_sort_buf[k].1 as usize;
            let tc = sample(idx);
            (Self::page_pos(idx, tc), tc.yaw_u8, tc.prio_lo)
        })?;
        Ok(work + total_trees as u64)
    }

    // Both the reference sort and the implicit cell Morton traversal feed
    // this one wire encoder in exactly the same order.
    fn pack_sorted(
        clusters: &mut Vec<TreeClusterExact40>,
        total_trees: usize,
        tree: impl Fn(usize) -> ((u16, u16), u8, u16),
    ) -> Result<(), P9Error> {
        let mut i = 0usize;
        while i < total_trees {
            let ((first_x, first_z), _, tint) = tree(i);
            let (mut min_x, mut max_x, mut min_z, mut max_z) = (first_x, first_x, first_z, first_z);
            let mut end = i + 1;
            while end < total_trees && (end - i) < 16 {
                let ((nx, nz), _, _) = tree(end);
                let (cmin_x, cmax_x) = (min_x.min(nx), max_x.max(nx));
                let (cmin_z, cmax_z) = (min_z.min(nz), max_z.max(nz));
                if cmax_x - (cmin_x & !63) > 4064 || cmax_z - (cmin_z & !63) > 4064 {
                    break;
                }
                (min_x, max_x, min_z, max_z) = (cmin_x, cmax_x, cmin_z, cmax_z);
                end += 1;
            }
            if clusters.len() == P9_CLUSTERS_CAP {
                return Err(P9Error::OutputFull);
            }
            let mut cluster = TreeClusterExact40 {
                anchor_x_q2: min_x >> 6,
                anchor_z_q2: min_z >> 6,
                alive_mask: 0,
                species_id: P9_CLASS_TREE,
                tint_seed: (tint & 0xFF) as u8,
                slots: [0u16; 16],
            };
            for slot in 0..end - i {
                let ((tx, tz), yaw, scale) = tree(i + slot);
                let dx_u6 = ((tx - (min_x & !63) + 32) >> 6).min(63) as u8;
                let dz_u6 = ((tz - (min_z & !63) + 32) >> 6).min(63) as u8;
                let yaw_u2 = (yaw >> 6) & 3;
                let scale_u2 = ((scale >> 14) & 3) as u8;
                cluster.slots[slot] = TreeClusterExact40::pack_slot(dx_u6, dz_u6, yaw_u2, scale_u2);
                cluster.alive_mask |= 1u16 << slot;
            }
            clusters.push(cluster);
            i = end;
        }
        Ok(())
    }

    /// Every object of the page as the runtime reads it: trees decoded from their clusters.
    fn decoded_points(&self) -> Vec<(u16, u16, u8)> {
        let trees = self.clusters.iter().flat_map(|cl| {
            (0..16).filter_map(|s| cl.unpack_slot_q8(s)).map(|(x, z, _, _)| (x as u16, z as u16, P9_CLASS_TREE))
        });
        let others = self.non_trees.iter().map(|n| (n.x_q8, n.y_q8, (n.class_yaw >> 8) as u8));
        trees.chain(others).collect()
    }

    fn digest(&self) -> u64 {
        let mut h = Fnv1a64::new();
        for c in &self.clusters {
            h.write_u16(c.anchor_x_q2);
            h.write_u16(c.anchor_z_q2);
            h.write_u16(c.alive_mask);
            h.write_u8(c.species_id);
            h.write_u8(c.tint_seed);
            for &s in &c.slots {
                h.write_u16(s);
            }
        }
        for inst in &self.non_trees {
            h.write_u16(inst.x_q8);
            h.write_u16(inst.y_q8);
            h.write_u16(inst.class_yaw);
            h.write_u16(inst.scale_var);
        }
        h.finish()
    }
}

/// Mobile-Low limit for the tree clusters of one zone, and the cost of a tree outside a cluster.
const P9_ML_ZONE_BYTES: usize = 135_168;
const P9_OVERFLOW_TREE_BYTES: usize = 8;
/// 50,000 trees fit the limit only at 14.8 trees per cluster. A cluster below 15 counts as sparse.
const P9_SPARSE_FILL: u32 = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClusterFillReport {
    pub clusters: u32,
    pub trees: u32,
    pub overflow_trees: u32,
    /// Clusters that became canopy cards.
    pub carded: u32,
}

impl ClusterFillReport {
    pub fn mean_fill(&self) -> f64 {
        f64::from(self.trees) / f64::from(self.clusters.max(1))
    }
}

/// Cook gate for one zone on Mobile-Low: `40 * clusters + 8 * overflow_trees <= 135,168`.
/// A zone over the limit moves its sparse clusters into `cards`, farthest from `focus_q2` first,
/// until it fits. If it cannot fit, nothing changes and the error names the zone.
fn p9_fit_ml_zone(
    zone: u32,
    clusters: &mut Vec<TreeClusterExact40>,
    overflow_trees: usize,
    focus_q2: [u16; 2],
    cards: &mut Vec<TreeClusterExact40>,
) -> Result<ClusterFillReport, P9Error> {
    let bytes = |n: usize| n * size_of::<TreeClusterExact40>() + overflow_trees * P9_OVERFLOW_TREE_BYTES;
    let mut merged = Vec::new();
    if bytes(clusters.len()) > P9_ML_ZONE_BYTES {
        merged = (0..clusters.len())
            .filter(|&i| clusters[i].alive_mask.count_ones() < P9_SPARSE_FILL)
            .collect();
        merged.sort_by_key(|&i| {
            let dx = i64::from(clusters[i].anchor_x_q2) - i64::from(focus_q2[0]);
            let dz = i64::from(clusters[i].anchor_z_q2) - i64::from(focus_q2[1]);
            (std::cmp::Reverse(dx * dx + dz * dz), i)
        });
        let over = bytes(clusters.len()) - P9_ML_ZONE_BYTES;
        merged.truncate(over.div_ceil(size_of::<TreeClusterExact40>()));
        let left = bytes(clusters.len() - merged.len());
        if left > P9_ML_ZONE_BYTES {
            return Err(P9Error::ZoneOverBudget { zone, bytes: left as u32 });
        }
        merged.sort_unstable();
        cards.extend(merged.iter().map(|&i| clusters[i]));
        for &i in merged.iter().rev() {
            clusters.remove(i);
        }
    }
    Ok(ClusterFillReport {
        clusters: clusters.len() as u32,
        trees: clusters.iter().map(|c| c.alive_mask.count_ones()).sum(),
        overflow_trees: overflow_trees as u32,
        carded: merged.len() as u32,
    })
}

fn run_p9() -> KernelResult {
    let seed = 0x5A99_0009_3009_0009;
    let page = [0i32, 0];
    let mut base_buf = P9BaselineBuffers::new(page);
    let mut v2_buf = P9V2Buffers::new();
    v2_buf.load_page(page);

    let mut base_work = 0u64;
    let mut v2_work = 0u64;

    let (base_us, v2_us, _, _) = measure_pair_us(
        2,
        7,
        || {
            base_work = base_buf.run(seed).expect("the page holds fewer points");
            (base_buf.accepted.len() as u64) ^ u64::from(base_buf.accepted.first().map_or(0, |m| m.x_q8))
        },
        || {
            v2_work = v2_buf.run_page(seed).expect("the halo covers this page");
            (v2_buf.output.clusters.len() as u64)
                ^ ((v2_buf.output.non_trees.len() as u64) << 16)
                ^ u64::from(v2_buf.output.clusters.first().map_or(0, |c| c.anchor_x_q2))
        },
    );

    // Radius and mask are checked on what the runtime decodes, not on the solver positions.
    let pts = v2_buf.output.decoded_points();
    let radius_ok = !pts.is_empty() && p9_radius_holds(&pts);
    let mask_ok = p9_mask_holds(page, &pts);
    let exact_cluster_ok = v2_buf.trees_decode_exactly();
    let base_pts = base_buf.points();
    let base_ok = p9_radius_holds(&base_pts) && p9_mask_holds(page, &base_pts);
    let fill = p9_fit_ml_zone(0, &mut v2_buf.output.clusters.clone(), 0, [0, 0], &mut Vec::new());
    let mean_fill = fill.map_or(0.0, |r| r.mean_fill());

    let base_bytes = base_buf.bytes();
    let v2_bytes = v2_buf.bytes();
    let digest = v2_buf.output.digest();

    KernelResult {
        id: "P9",
        name: "pcg_poisson_morton_scatter_v2",
        subsystem: "D15 BI8b/BI3a",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok: radius_ok && mask_ok && exact_cluster_ok && base_ok && fill.is_ok(),
        notes: format!(
            "accepted={} (darts={}), clusters={}, mean_fill={mean_fill:.1}, halo={P9_HALO} cells, rounds={}, exact_12.5cm={exact_cluster_ok}, decoded radius_ok={radius_ok}, mask_ok={mask_ok}",
            pts.len(),
            base_pts.len(),
            v2_buf.output.clusters.len(),
            v2_buf.mis_rounds_used,
        ),
    }
}

// ============================================================================
// P10 — Bit-Parallel AC-4 + TZCNT MRV WFC & BT2-LW-BFS Solver (D36 BT2/D29 PL4)
// ============================================================================

const P10_W: usize = 16;
const P10_H: usize = 16;
const P10_N: usize = P10_W * P10_H; // 256 cells
const P10_T: usize = 48; // 48 tile prototypes fit inside one u64 register!
const P10_EMPTY_U16: u16 = u16::MAX;
const P10_FLOORS: usize = 8;

const P10_EXIT_N: u8 = 1 << 0;
const P10_EXIT_S: u8 = 1 << 1;
const P10_EXIT_E: u8 = 1 << 2;
const P10_EXIT_W: u8 = 1 << 3;

const P10_ROLE_ENTRANCE: u8 = 1 << 0;
const P10_ROLE_EXIT: u8 = 1 << 1;
const P10_ROLE_KEY: u8 = 1 << 2;
const P10_ROLE_LOCK: u8 = 1 << 3;
const P10_ROLE_ROOM: u8 = 1 << 4;

/// `WfcCellOut16::flags`. Bit 1 marks a cellar collar, which these floors do not have. The role bits
/// of the tile follow from bit 3 on.
const P10_CELL_CONNECTED: u8 = 1 << 0;
const P10_CELL_PINNED: u8 = 1 << 2;
const P10_CELL_ROLE_SHIFT: u32 = 3;
const _: () = assert!((P10_ROLE_ROOM as u32) << P10_CELL_ROLE_SHIFT == 0x80);

/// Retry policy of both arms.
const P10_NONCES: u32 = 8;
const P10_BACKTRACKS: u32 = 32;
const P10_STEPS: u32 = 1_024;

const P10_TILE_WALL: usize = 0;
const P10_TILE_ENTRANCE: usize = 44;
const P10_TILE_KEY: usize = 45;
const P10_TILE_LOCK: usize = 46;
const P10_TILE_EXIT: usize = 47;

/// Immutable ROM WFC ruleset (`compat` = 2,048 B L1D-resident).
struct WfcRulesetRom {
    protos: [WfcTileProto8; P10_T],
    sockets: [[u8; 4]; P10_T], // [N, S, E, W]
    compat: [[u64; 64]; 4],    // compat[dir][u_tile] = allowed v_tile bitmask
    all_normal_mask: u64,      // tiles 0..44 (excluding unique pinned ENTRANCE/KEY/LOCK/EXIT)
}

#[path = "wfc.rs"]
pub mod wfc;

fn p10_build_ruleset() -> WfcRulesetRom {
    let mut protos = [WfcTileProto8::default(); P10_T];
    let mut sockets = [[0u8; 4]; P10_T];

    // Helper: set sockets [N, S, E, W] where 0=wall, 1=corridor, 2=hall, 3=vault, 4=locked_gate
    let mut def_tile = |id: usize, s: [u8; 4], weight: u16, role: u8, key_lock: u8| {
        sockets[id] = s;
        let mut exits = 0u8;
        if s[0] != 0 {
            exits |= P10_EXIT_N;
        }
        if s[1] != 0 {
            exits |= P10_EXIT_S;
        }
        if s[2] != 0 {
            exits |= P10_EXIT_E;
        }
        if s[3] != 0 {
            exits |= P10_EXIT_W;
        }
        protos[id] = WfcTileProto8 {
            weight_u16: weight,
            exits_mask: exits,
            role_flags: role,
            key_or_lock_bit: key_lock,
            pad: [0; 3],
        };
    };

    // 0: Solid stone wall
    def_tile(0, [0, 0, 0, 0], 1, 0, 0);

    // 1..16: Corridor network (socket 1) — degree-3/4 weighted strongly for 100% single-component dungeons
    def_tile(1, [1, 1, 0, 0], 1, 0, 0); // straight NS
    def_tile(2, [0, 0, 1, 1], 1, 0, 0); // straight EW
    def_tile(3, [1, 0, 1, 0], 1, 0, 0); // corner NE
    def_tile(4, [1, 0, 0, 1], 1, 0, 0); // corner NW
    def_tile(5, [0, 1, 1, 0], 1, 0, 0); // corner SE
    def_tile(6, [0, 1, 0, 1], 1, 0, 0); // corner SW
    def_tile(7, [1, 1, 1, 0], 80, 0, 0); // T NSE
    def_tile(8, [1, 1, 0, 1], 80, 0, 0); // T NSW
    def_tile(9, [1, 0, 1, 1], 80, 0, 0); // T NEW
    def_tile(10, [0, 1, 1, 1], 80, 0, 0); // T SEW
    def_tile(11, [1, 1, 1, 1], 160, P10_ROLE_ROOM, 0); // Cross hall
    def_tile(12, [1, 1, 1, 1], 120, P10_ROLE_ROOM, 0); // Pillared cross
    def_tile(13, [1, 0, 0, 0], 1, 0, 0); // Dead-end N
    def_tile(14, [0, 1, 0, 0], 1, 0, 0); // Dead-end S
    def_tile(15, [0, 0, 1, 0], 1, 0, 0); // Dead-end E
    def_tile(16, [0, 0, 0, 1], 1, 0, 0); // Dead-end W

    // 17..32: Wide Hallway & Chamber tiles (socket 2 + 1<->2 transition arches)
    def_tile(17, [2, 2, 2, 2], 120, P10_ROLE_ROOM, 0);
    def_tile(18, [2, 2, 2, 0], 40, P10_ROLE_ROOM, 0);
    def_tile(19, [2, 2, 0, 2], 40, P10_ROLE_ROOM, 0);
    def_tile(20, [2, 0, 2, 2], 40, P10_ROLE_ROOM, 0);
    def_tile(21, [0, 2, 2, 2], 40, P10_ROLE_ROOM, 0);
    def_tile(22, [2, 0, 2, 0], 1, 0, 0);
    def_tile(23, [2, 0, 0, 2], 1, 0, 0);
    def_tile(24, [0, 2, 2, 0], 1, 0, 0);
    def_tile(25, [0, 2, 0, 2], 1, 0, 0);
    def_tile(26, [1, 2, 1, 2], 90, P10_ROLE_ROOM, 0);
    def_tile(27, [2, 1, 2, 1], 90, P10_ROLE_ROOM, 0);
    def_tile(28, [1, 2, 0, 0], 1, 0, 0);
    def_tile(29, [2, 1, 0, 0], 1, 0, 0);
    def_tile(30, [0, 0, 1, 2], 1, 0, 0);
    def_tile(31, [0, 0, 2, 1], 1, 0, 0);
    def_tile(32, [1, 1, 2, 2], 80, P10_ROLE_ROOM, 0);

    // 33..43: Vault / Crypt antechamber tiles (socket 3 + 2<->3 and 1<->3 doors)
    def_tile(33, [3, 3, 3, 3], 60, P10_ROLE_ROOM, 0);
    def_tile(34, [3, 2, 3, 2], 60, P10_ROLE_ROOM, 0);
    def_tile(35, [2, 3, 2, 3], 60, P10_ROLE_ROOM, 0);
    def_tile(36, [3, 1, 1, 1], 70, 0, 0);
    def_tile(37, [1, 3, 1, 1], 70, 0, 0);
    def_tile(38, [1, 1, 3, 1], 70, 0, 0);
    def_tile(39, [1, 1, 1, 3], 70, 0, 0);
    def_tile(40, [3, 0, 1, 1], 10, 0, 0);
    def_tile(41, [0, 3, 1, 1], 10, 0, 0);
    def_tile(42, [1, 1, 3, 0], 10, 0, 0);
    def_tile(43, [1, 1, 0, 3], 10, 0, 0);

    // 44..47: Unique pinned progression tiles (ENTRANCE, KEY, LOCK, EXIT)
    def_tile(P10_TILE_ENTRANCE, [0, 1, 1, 0], 1, P10_ROLE_ENTRANCE | P10_ROLE_ROOM, 0);
    def_tile(P10_TILE_KEY, [1, 1, 1, 1], 1, P10_ROLE_KEY | P10_ROLE_ROOM, 1);
    def_tile(P10_TILE_LOCK, [0, 0, 4, 1], 1, P10_ROLE_LOCK, 1);
    def_tile(P10_TILE_EXIT, [0, 0, 0, 4], 1, P10_ROLE_EXIT | P10_ROLE_ROOM, 0);

    let opp = [1usize, 0, 3, 2];
    let mut compat = [[0u64; 64]; 4];
    for d in 0..4 {
        let od = opp[d];
        for u in 0..P10_T {
            let mut mask = 0u64;
            for v in 0..P10_T {
                if sockets[u][d] == sockets[v][od] {
                    mask |= 1u64 << v;
                }
            }
            compat[d][u] = mask;
        }
    }

    let all_normal_mask = (1u64 << 44) - 1;

    WfcRulesetRom {
        protos,
        sockets,
        compat,
        all_normal_mask,
    }
}

#[inline]
fn p10_neighbor(cell: usize, dir: usize) -> Option<usize> {
    let x = cell % P10_W;
    let y = cell / P10_W;
    match dir {
        0 => if y > 0 { Some(cell - P10_W) } else { None },
        1 => if y + 1 < P10_H { Some(cell + P10_W) } else { None },
        2 => if x + 1 < P10_W { Some(cell + 1) } else { None },
        3 => if x > 0 { Some(cell - 1) } else { None },
        _ => None,
    }
}

/// Pinned cells of a floor: entrance, key, lock, exit.
fn p10_pins(seed: u64, floor_idx: u32) -> [usize; 4] {
    // Reduce before adding. Wrapping at the machine word changes the residue modulo 6.
    let floor = u64::from(floor_idx);
    let key_x = 4 + ((seed % 6 + 3 * floor) % 6) as usize;
    let key_y = 8 + (((seed >> 8) + 2 * floor) % 5) as usize;
    [P10_W + 1, key_y * P10_W + key_x, 13 * P10_W + 13, 13 * P10_W + 14]
}

fn p10_key(seed: u64, floor_idx: u32, nonce: u32) -> [u32; 2] {
    [(seed as u32) ^ floor_idx.wrapping_mul(0x9E37_79B9), (seed >> 32) as u32 ^ nonce]
}

/// Decoy of the adversarial floor: locally arc-consistent, tried first, and wrong.
const P10_DECOY_CELL: usize = 4 * P10_W + 7;
const P10_DECOY_TILE: usize = 27;

/// Tiles a cell may hold before the solve, and whether the floor itself constrains the cell.
fn p10_start_domain(
    rom: &WfcRulesetRom,
    seed: u64,
    floor_idx: u32,
    adversarial_pin: bool,
    cell: usize,
) -> (u64, bool) {
    let (x, y) = (cell % P10_W, cell / P10_W);
    if x == 0 || y == 0 || x + 1 == P10_W || y + 1 == P10_H {
        return (1u64 << P10_TILE_WALL, true);
    }
    let pin_tiles = [P10_TILE_ENTRANCE, P10_TILE_KEY, P10_TILE_LOCK, P10_TILE_EXIT];
    if let Some(i) = p10_pins(seed, floor_idx).iter().position(|&p| p == cell) {
        return (1u64 << pin_tiles[i], true);
    }
    // Textbook 2x2 AC-4 conflict square (A=(7,4), B=(8,4), C=(7,5), D=(8,5)):
    // All 4 cells have size-3 domains ({11,17,27} & {11,12,17}) and are 100% locally
    // arc-consistent at level 0 (both sockets 1 and 2 supported on every edge!).
    // Trying A=27 (E=2, S=1) forces B={17} (S=2) and C={11,12} (E=1), contradicting at D!
    if adversarial_pin {
        if cell == P10_DECOY_CELL {
            return ((1u64 << 11) | (1u64 << 17) | (1u64 << P10_DECOY_TILE), true);
        }
        if [P10_DECOY_CELL + 1, P10_DECOY_CELL + P10_W, P10_DECOY_CELL + P10_W + 1].contains(&cell) {
            return ((1u64 << 11) | (1u64 << 12) | (1u64 << 17), true);
        }
    }
    (rom.all_normal_mask, false)
}

/// Wire cell of a solved tile. The tiles are not rotated and a floor is one zone.
fn p10_out_cell(rom: &WfcRulesetRom, cell: usize, tile: usize, connected: bool, commit_tick_lo: u32) -> WfcCellOut16 {
    let p = rom.protos[tile];
    let mut flags = p.role_flags << P10_CELL_ROLE_SHIFT;
    if connected && p.exits_mask != 0 {
        flags |= P10_CELL_CONNECTED;
    }
    if tile >= P10_TILE_ENTRANCE {
        flags |= P10_CELL_PINNED;
    }
    WfcCellOut16 {
        cx: (cell % P10_W) as u16,
        cy: (cell / P10_W) as u16,
        cz: 0,
        tile_id: tile as u16,
        rot_q90: 0,
        flags,
        biome_or_zone: 0,
        commit_tick_lo,
    }
}

/// Lemire's exact unbiased bounded integer draw (`D36 §4.3`, zero modulo bias).
#[inline]
fn p10_unbiased_draw(
    total_w: u32,
    cell: u32,
    step: u32,
    floor_idx: u32,
    nonce: u32,
    key: [u32; 2],
) -> u32 {
    if total_w <= 1 {
        return 0;
    }
    let threshold = total_w.wrapping_neg() % total_w;
    let mut ctr = 0u32;
    loop {
        let r = philox4x32_10([cell, step, floor_idx | (ctr << 16), nonce], key)[0];
        let m = u64::from(r) * u64::from(total_w);
        let lo = m as u32;
        if lo >= threshold {
            return (m >> 32) as u32;
        }
        ctr = ctr.wrapping_add(1);
    }
}

/// Result of one floor. The floor is always playable: either solved or the fallback.
struct P10Floor {
    backtracks: u32,
    /// Seeds that gave no connected floor.
    restarts: u32,
    work: u64,
    used_fallback: bool,
}

enum P10PropErr {
    Conflict(usize, usize),
    TrailOverflow,
}

/// Exact `<= 16 KiB` transient off-step WFC scratch (`16,304 B = 15.92 KiB <= 16.0 KiB`, `0 B` steady Pool 5!).
#[repr(C)]
struct WfcOffStepScratch {
    domain: [u64; P10_N],              // 2,048 B
    mrv_non_empty: u64,                // 8 B (bit b set iff bucket b+2 non-empty)
    mrv_head: [u16; 65],               // 130 B
    mrv_pad: u16,                      // 2 B
    mrv_next: [u16; P10_N],            // 512 B
    mrv_prev: [u16; P10_N],            // 512 B
    trail: [WfcTrailEntry12; 952],     // 11,424 B (fail-closed per-(cell,level) undo trail)
    trail_mark: [u16; P10_N],          // 512 B
    conflict_level: [u8; P10_N],       // 256 B
    decision_cell: [u8; P10_N],        // 256 B
    decision_tile: [u8; P10_N],        // 256 B
    prop_queue: [u8; P10_N],           // 256 B
    in_prop: [u64; 4],                 // 32 B
    bt2_visited: [u64; 4],             // 32 B
    bt2_frontier: [u64; 4],            // 32 B
    bt2_next: [u64; 4],                // 32 B
}

// Hard M7 Pool-5 / Off-Step Scratch Cap Proof: strictly <= 16,384 B (16.0 KiB)!
const _: () = assert!(size_of::<WfcOffStepScratch>() <= 16_384);

impl WfcOffStepScratch {
    fn new_boxed() -> Box<Self> {
        Box::new(Self {
            domain: [0u64; P10_N],
            mrv_non_empty: 0,
            mrv_head: [P10_EMPTY_U16; 65],
            mrv_pad: 0,
            mrv_next: [P10_EMPTY_U16; P10_N],
            mrv_prev: [P10_EMPTY_U16; P10_N],
            trail: [WfcTrailEntry12::default(); 952],
            trail_mark: [0u16; P10_N],
            conflict_level: [0u8; P10_N],
            decision_cell: [0u8; P10_N],
            decision_tile: [0u8; P10_N],
            prop_queue: [0u8; P10_N],
            in_prop: [0u64; 4],
            bt2_visited: [0u64; 4],
            bt2_frontier: [0u64; 4],
            bt2_next: [0u64; 4],
        })
    }

    #[inline]
    fn mrv_remove(&mut self, cell: usize, count: usize) {
        if count < 2 {
            return;
        }
        let p = self.mrv_prev[cell];
        let n = self.mrv_next[cell];
        if p != P10_EMPTY_U16 {
            self.mrv_next[p as usize] = n;
        } else {
            self.mrv_head[count] = n;
        }
        if n != P10_EMPTY_U16 {
            self.mrv_prev[n as usize] = p;
        }
        self.mrv_prev[cell] = P10_EMPTY_U16;
        self.mrv_next[cell] = P10_EMPTY_U16;
        if self.mrv_head[count] == P10_EMPTY_U16 {
            self.mrv_non_empty &= !(1u64 << (count - 2));
        }
    }

    #[inline]
    fn mrv_insert(&mut self, cell: usize, count: usize) {
        if count < 2 {
            return;
        }
        let h = self.mrv_head[count];
        self.mrv_prev[cell] = P10_EMPTY_U16;
        self.mrv_next[cell] = h;
        if h != P10_EMPTY_U16 {
            self.mrv_prev[h as usize] = cell as u16;
        }
        self.mrv_head[count] = cell as u16;
        self.mrv_non_empty |= 1u64 << (count - 2);
    }

    #[inline]
    fn mrv_pop_min(&self) -> Option<usize> {
        if self.mrv_non_empty == 0 {
            return None;
        }
        let b = (self.mrv_non_empty.trailing_zeros() as usize) + 2;
        let c = self.mrv_head[b];
        if c == P10_EMPTY_U16 {
            None
        } else {
            Some(c as usize)
        }
    }

    #[inline]
    fn prop_push(&mut self, cell: usize, tail: &mut usize) {
        let w = cell >> 6;
        let bit = 1u64 << (cell & 63);
        if (self.in_prop[w] & bit) == 0 {
            self.in_prop[w] |= bit;
            self.prop_queue[*tail & 255] = cell as u8;
            *tail += 1;
        }
    }

    #[inline]
    fn set_domain(
        &mut self,
        cell: usize,
        new_dom: u64,
        level: u8,
        cause_level: u8,
        trail_len: &mut usize,
    ) -> Result<bool, ()> {
        let old_dom = self.domain[cell];
        if new_dom == old_dom {
            return Ok(true);
        }
        let prev_conflict = self.conflict_level[cell];
        if level > 0 && prev_conflict < level {
            // Per-(cell, level) trail deduplication: if prev_conflict == level, this cell's
            // pre-level domain and pre-level conflict_level are already recorded on the trail!
            if *trail_len >= self.trail.len() {
                return Err(());
            }
            self.trail[*trail_len] =
                WfcTrailEntry12::new(cell as u16, level, prev_conflict, old_dom);
            *trail_len += 1;
        }
        let old_cnt = old_dom.count_ones() as usize;
        let new_cnt = new_dom.count_ones() as usize;
        if old_cnt != new_cnt {
            self.mrv_remove(cell, old_cnt);
            self.mrv_insert(cell, new_cnt);
        }
        self.domain[cell] = new_dom;
        if level > 0 {
            self.conflict_level[cell] = prev_conflict.max(level).max(cause_level);
        }
        Ok(new_dom != 0)
    }

    fn unwind_to(&mut self, target_mark: usize, trail_len: &mut usize) {
        while *trail_len > target_mark {
            *trail_len -= 1;
            let entry = self.trail[*trail_len];
            let cell = entry.cell as usize;
            let old_dom = entry.prev_domain();
            let cur_cnt = self.domain[cell].count_ones() as usize;
            let old_cnt = old_dom.count_ones() as usize;
            if cur_cnt != old_cnt {
                self.mrv_remove(cell, cur_cnt);
                self.mrv_insert(cell, old_cnt);
            }
            self.domain[cell] = old_dom;
            self.conflict_level[cell] = entry.prev_conflict;
        }
    }

    /// Bit-parallel AC-4 propagation with O(1) collapsed fast path + conflict-level tracking.
    fn propagate<const GROUPED: bool>(
        &mut self,
        rom: &WfcRulesetRom,
        head: &mut usize,
        tail: &mut usize,
        level: u8,
        trail_len: &mut usize,
        work: &mut u64,
    ) -> Result<(), P10PropErr> {
        let opp = [1usize, 0, 3, 2];
        while *head < *tail {
            let u = self.prop_queue[*head & 255] as usize;
            *head += 1;
            self.in_prop[u >> 6] &= !(1u64 << (u & 63));
            let dom_u = self.domain[u];
            if dom_u == 0 {
                return Err(P10PropErr::Conflict(u, u));
            }
            let u_single = dom_u.count_ones() == 1;
            let t0 = dom_u.trailing_zeros() as usize;
            let u_conflict = self.conflict_level[u];

            for d in 0..4 {
                let Some(v) = p10_neighbor(u, d) else {
                    continue;
                };
                let dom_v = self.domain[v];
                let new_v = if u_single {
                    *work += 1;
                    dom_v & rom.compat[d][t0]
                } else if GROUPED {
                    *work += wfc::SOCKETS as u64;
                    dom_v & wfc::supports(rom, d, dom_u)
                } else {
                    // Sparse bit-parallel support check using reverse compat mask
                    let od = opp[d];
                    let mut kept = dom_v;
                    let mut rem = dom_v;
                    while rem != 0 {
                        let tv = rem.trailing_zeros() as usize;
                        rem &= rem - 1;
                        *work += 1;
                        if (dom_u & rom.compat[od][tv]) == 0 {
                            kept &= !(1u64 << tv);
                        }
                    }
                    kept
                };
                if new_v != dom_v {
                    match self.set_domain(v, new_v, level, u_conflict, trail_len) {
                        Ok(true) => self.prop_push(v, tail),
                        Ok(false) => return Err(P10PropErr::Conflict(u, v)),
                        Err(()) => return Err(P10PropErr::TrailOverflow),
                    }
                }
            }
        }
        Ok(())
    }

    /// Bit-parallel `BT2-LW-BFS` proof: ENTRANCE -> KEY (without passing LOCK),
    /// then unlocks LOCK -> EXIT + 100% walkable connectivity.
    fn verify_bt2_connectivity(
        &mut self,
        rom: &WfcRulesetRom,
        pins: [usize; 4],
        work: &mut u64,
    ) -> bool {
        let [entrance, key_cell, lock_cell, exit_cell] = pins;
        *work += P10_N as u64;
        let mut walkable = [0u64; 4];
        for c in 0..P10_N {
            let dom = self.domain[c];
            if dom.count_ones() != 1 {
                return false;
            }
            let t = dom.trailing_zeros() as usize;
            if rom.protos[t].exits_mask != 0 {
                walkable[c >> 6] |= 1u64 << (c & 63);
            }
        }

        let mut bfs_expand = |scratch: &mut WfcOffStepScratch, allow_lock: bool| {
            let exit_bits = [P10_EXIT_N, P10_EXIT_S, P10_EXIT_E, P10_EXIT_W];
            let opp_bits = [P10_EXIT_S, P10_EXIT_N, P10_EXIT_W, P10_EXIT_E];
            loop {
                scratch.bt2_next = [0u64; 4];
                let mut any = false;
                for w in 0..4 {
                    let mut f = scratch.bt2_frontier[w];
                    while f != 0 {
                        let b = f.trailing_zeros() as usize;
                        f &= f - 1;
                        let u = (w << 6) | b;
                        if !allow_lock && u == lock_cell {
                            continue;
                        }
                        *work += 4;
                        let tu = scratch.domain[u].trailing_zeros() as usize;
                        let eu = rom.protos[tu].exits_mask;
                        for d in 0..4 {
                            if (eu & exit_bits[d]) == 0 {
                                continue;
                            }
                            if let Some(v) = p10_neighbor(u, d) {
                                let vw = v >> 6;
                                let vb = 1u64 << (v & 63);
                                if (scratch.bt2_visited[vw] & vb) != 0 {
                                    continue;
                                }
                                let tv = scratch.domain[v].trailing_zeros() as usize;
                                if (rom.protos[tv].exits_mask & opp_bits[d]) != 0 {
                                    scratch.bt2_visited[vw] |= vb;
                                    scratch.bt2_next[vw] |= vb;
                                    any = true;
                                }
                            }
                        }
                    }
                }
                scratch.bt2_frontier = scratch.bt2_next;
                if !any {
                    break;
                }
            }
        };

        // Phase 1: From ENTRANCE without passing through LOCK
        self.bt2_visited = [0u64; 4];
        self.bt2_frontier = [0u64; 4];
        self.bt2_visited[entrance >> 6] |= 1u64 << (entrance & 63);
        self.bt2_frontier[entrance >> 6] |= 1u64 << (entrance & 63);
        bfs_expand(self, false);

        let key_reached = ((self.bt2_visited[key_cell >> 6] >> (key_cell & 63)) & 1) != 0;
        let lock_reached = ((self.bt2_visited[lock_cell >> 6] >> (lock_cell & 63)) & 1) != 0;
        let bypass = (self.bt2_visited[exit_cell >> 6] >> (exit_cell & 63)) & 1 != 0;
        if !key_reached || !lock_reached || bypass {
            return false;
        }

        // Phase 2: Unlock LOCK and expand into EXIT sanctum
        self.bt2_frontier = [0u64; 4];
        self.bt2_frontier[lock_cell >> 6] |= 1u64 << (lock_cell & 63);
        bfs_expand(self, true);

        let exit_reached = ((self.bt2_visited[exit_cell >> 6] >> (exit_cell & 63)) & 1) != 0;
        if !exit_reached {
            return false;
        }

        // Seal any isolated disconnected non-required corridor pocket to wall OR verify full reachability
        let mut all_connected = true;
        for w in 0..4 {
            if (walkable[w] & !self.bt2_visited[w]) != 0 {
                all_connected = false;
            }
        }
        all_connected
    }

    fn solve_floor(
        &mut self,
        rom: &WfcRulesetRom,
        seed: u64,
        floor_idx: u32,
        adversarial_pin: bool,
        out_cells: &mut [WfcCellOut16; P10_N],
        commit_tick_lo: u32,
    ) -> P10Floor {
        self.solve::<false>(rom, seed, floor_idx, adversarial_pin, out_cells, commit_tick_lo)
    }

    fn solve<const GROUPED: bool>(
        &mut self,
        rom: &WfcRulesetRom,
        seed: u64,
        floor_idx: u32,
        adversarial_pin: bool,
        out_cells: &mut [WfcCellOut16; P10_N],
        commit_tick_lo: u32,
    ) -> P10Floor {
        let pins = p10_pins(seed, floor_idx);
        let mut total_work = 0u64;
        let mut total_backtracks = 0u32;

        for nonce in 0..P10_NONCES {
            let key = p10_key(seed, floor_idx, nonce);
            self.mrv_non_empty = 0;
            self.mrv_head.fill(P10_EMPTY_U16);
            self.mrv_next.fill(P10_EMPTY_U16);
            self.mrv_prev.fill(P10_EMPTY_U16);
            self.conflict_level.fill(0);
            self.in_prop = [0u64; 4];

            let mut head = 0usize;
            let mut tail = 0usize;
            let mut trail_len = 0usize;

            // The MRV lists serve the newest cell of a size first: the decoy goes in last and leads.
            let last = if adversarial_pin { P10_DECOY_CELL } else { P10_N - 1 };
            for c in (0..P10_N).filter(|&c| c != last).chain([last]) {
                let (domain, constrained) = p10_start_domain(rom, seed, floor_idx, adversarial_pin, c);
                self.domain[c] = domain;
                self.mrv_insert(c, domain.count_ones() as usize);
                if constrained {
                    self.prop_push(c, &mut tail);
                }
            }
            total_work += P10_N as u64;

            if self
                .propagate::<GROUPED>(rom, &mut head, &mut tail, 0, &mut trail_len, &mut total_work)
                .is_err()
            {
                continue;
            }

            let mut level = 0usize;
            let mut solved = false;
            let mut backtracks_this_try = 0u32;

            for step in 0..P10_STEPS {
                let Some(cell) = self.mrv_pop_min() else {
                    solved = true;
                    break;
                };
                let dom = self.domain[cell];

                // Weighted integer draw (Lemire exact unbiased Philox4x32-10 draw over remaining domain bits)
                let chosen_tile = if adversarial_pin
                    && cell == P10_DECOY_CELL
                    && (dom & (1u64 << P10_DECOY_TILE)) != 0
                {
                    // Try the locally arc-consistent decoy tile first to trigger an AC-4 conflict and one backtrack.
                    P10_DECOY_TILE
                } else {
                    let mut total_w = 0u32;
                    let mut rem = dom;
                    while rem != 0 {
                        let t = rem.trailing_zeros() as usize;
                        rem &= rem - 1;
                        total_w += u32::from(rom.protos[t].weight_u16);
                    }
                    let target = p10_unbiased_draw(total_w, cell as u32, step, floor_idx, nonce, key);
                    total_work += 2 * u64::from(dom.count_ones()); // weight sum and pick
                    let mut acc = 0u32;
                    let mut picked = dom.trailing_zeros() as usize;
                    let mut rem2 = dom;
                    while rem2 != 0 {
                        let t = rem2.trailing_zeros() as usize;
                        rem2 &= rem2 - 1;
                        acc += u32::from(rom.protos[t].weight_u16);
                        if target < acc {
                            picked = t;
                            break;
                        }
                    }
                    picked
                };

                if level + 1 >= 255 {
                    break;
                }
                level += 1;
                self.decision_cell[level] = cell as u8;
                self.decision_tile[level] = chosen_tile as u8;
                self.trail_mark[level] = trail_len as u16;

                let mut ok = true;
                let mut prop_res = match self.set_domain(
                    cell,
                    1u64 << chosen_tile,
                    level as u8,
                    level as u8,
                    &mut trail_len,
                ) {
                    Ok(true) => {
                        head = 0;
                        tail = 0;
                        self.in_prop = [0u64; 4];
                        self.prop_push(cell, &mut tail);
                        self.propagate::<GROUPED>(
                            rom,
                            &mut head,
                            &mut tail,
                            level as u8,
                            &mut trail_len,
                            &mut total_work,
                        )
                    }
                    Ok(false) => Err(P10PropErr::Conflict(cell, cell)),
                    Err(()) => Err(P10PropErr::TrailOverflow),
                };

                // Chronological backtracking with an undo trail (fail-closed on trail overflow)
                while let Err(err) = prop_res {
                    let (cu, cv) = match err {
                        P10PropErr::Conflict(u, v) => (u, v),
                        P10PropErr::TrailOverflow => {
                            ok = false;
                            break;
                        }
                    };
                    if level == 0 || backtracks_this_try >= P10_BACKTRACKS {
                        ok = false;
                        break;
                    }
                    let jump_lvl = usize::from(self.conflict_level[cu].max(self.conflict_level[cv]))
                        .clamp(1, level);
                    backtracks_this_try += 1;
                    total_backtracks += 1;

                    let bad_cell = self.decision_cell[jump_lvl] as usize;
                    let bad_tile = self.decision_tile[jump_lvl] as usize;
                    let mark = self.trail_mark[jump_lvl] as usize;
                    total_work += (trail_len - mark) as u64;
                    self.unwind_to(mark, &mut trail_len);
                    level = jump_lvl - 1;

                    // Ban failed (bad_cell, bad_tile) at parent level
                    let reduced = self.domain[bad_cell] & !(1u64 << bad_tile);
                    head = 0;
                    tail = 0;
                    self.in_prop = [0u64; 4];
                    prop_res = match self.set_domain(
                        bad_cell,
                        reduced,
                        level as u8,
                        level as u8,
                        &mut trail_len,
                    ) {
                        Ok(true) => {
                            self.prop_push(bad_cell, &mut tail);
                            self.propagate::<GROUPED>(
                                rom,
                                &mut head,
                                &mut tail,
                                level as u8,
                                &mut trail_len,
                                &mut total_work,
                            )
                        }
                        Ok(false) => Err(P10PropErr::Conflict(bad_cell, bad_cell)),
                        Err(()) => Err(P10PropErr::TrailOverflow),
                    };
                }

                if !ok {
                    break;
                }
            }

            total_work += trail_len as u64;

            // Verify BT2 connectivity & lock-key progression; if disconnected pockets exist, retry the next nonce
            if solved && self.verify_bt2_connectivity(rom, pins, &mut total_work) {
                for c in 0..P10_N {
                    let tile = self.domain[c].trailing_zeros() as usize;
                    out_cells[c] = p10_out_cell(rom, c, tile, true, commit_tick_lo);
                }
                total_work += P10_N as u64;
                return P10Floor {
                    backtracks: total_backtracks,
                    restarts: nonce,
                    work: total_work,
                    used_fallback: false,
                };
            }
        }

        // Deterministic ROM floor fallback: legal and connected for every key cell, see its test
        self.write_rom_fallback_floor(rom, pins, out_cells, commit_tick_lo);
        P10Floor {
            backtracks: total_backtracks,
            restarts: P10_NONCES,
            work: total_work,
            used_fallback: true,
        }
    }

    fn write_rom_fallback_floor(
        &mut self,
        rom: &WfcRulesetRom,
        pins: [usize; 4],
        out_cells: &mut [WfcCellOut16; P10_N],
        commit_tick_lo: u32,
    ) {
        let [entrance, key_cell, lock_cell, exit_cell] = pins;
        // Construct guaranteed-legal connected corridor grid on interior (1..14, 1..14)
        for c in 0..P10_N {
            let x = c % P10_W;
            let y = c / P10_W;
            let t = if c == entrance {
                P10_TILE_ENTRANCE
            } else if c == key_cell {
                P10_TILE_KEY
            } else if c == lock_cell {
                P10_TILE_LOCK
            } else if c == exit_cell {
                P10_TILE_EXIT
            } else if x == 0 || y == 0 || x == 15 || y == 15 || x == 14 {
                P10_TILE_WALL
            } else {
                // Interior tile matching neighbor open masks
                let need_n = y > 1 && !(x == 13 && y - 1 == 13);
                let need_s = y < 14 && !(x == 13 && y + 1 == 13);
                let need_e = x < 13 && !(x + 1 == 13 && y == 13);
                let need_w = x > 1 && !(x - 1 == 13 && y == 13);
                // Ensure (12, 13) connects east into LOCK (13, 13)
                let need_e = need_e || (x == 12 && y == 13);
                let req = [u8::from(need_n), u8::from(need_s), u8::from(need_e), u8::from(need_w)];
                let mut found = P10_TILE_WALL;
                for tid in 0..17 {
                    if rom.sockets[tid] == req {
                        found = tid;
                        break;
                    }
                }
                found
            };
            self.domain[c] = 1u64 << t;
            out_cells[c] = p10_out_cell(rom, c, t, true, commit_tick_lo);
        }
    }
}

const P10_SNAPSHOTS: usize = 16;

/// WFC on plain arrays: `[bool; 48]` domains, AC-3 propagation, lowest-entropy cell from a cached
/// entropy per cell, and full copies of the grid for backtracking. Draw, connectivity check and retry
/// policy are those of v2. The entropy is the Gini form, which needs no logarithm.
struct WfcBaselineBuffers {
    possible: Vec<[bool; P10_T]>,
    options: [u8; P10_N],
    entropy: [f64; P10_N],
    snapshots: Vec<Vec<[bool; P10_T]>>, // ring of the newest 16 decisions
    decisions: [(u8, u8); P10_SNAPSHOTS],
    queue: [u8; P10_N], // ring; a cell waits at most once
    queued: [bool; P10_N],
    visited: [bool; P10_N],
    compat_dense: [[[bool; P10_T]; P10_T]; 4],
    protos: [WfcTileProto8; P10_T],
    out: [WfcCellOut16; P10_N],
}

impl WfcBaselineBuffers {
    fn new(rom: &WfcRulesetRom) -> Self {
        Self {
            possible: vec![[false; P10_T]; P10_N],
            options: [0; P10_N],
            entropy: [0.0; P10_N],
            snapshots: vec![vec![[false; P10_T]; P10_N]; P10_SNAPSHOTS],
            decisions: [(0, 0); P10_SNAPSHOTS],
            queue: [0; P10_N],
            queued: [false; P10_N],
            visited: [false; P10_N],
            compat_dense: std::array::from_fn(|d| {
                std::array::from_fn(|u| std::array::from_fn(|v| (rom.compat[d][u] >> v) & 1 != 0))
            }),
            protos: rom.protos,
            out: [WfcCellOut16::default(); P10_N],
        }
    }

    fn bytes(&self) -> u64 {
        let snapshot = self.snapshots.iter().map(|s| s.capacity()).sum::<usize>();
        ((self.possible.capacity() + snapshot) * size_of::<[bool; P10_T]>()
            + size_of_val(&self.options)
            + size_of_val(&self.entropy)
            + size_of_val(&self.decisions)
            + size_of_val(&self.queue)
            + size_of_val(&self.queued)
            + size_of_val(&self.visited)
            + size_of_val(&self.compat_dense)
            + size_of_val(&self.protos)
            + size_of_val(&self.out)) as u64
    }

    /// Refreshes the cached count and entropy of a cell.
    fn score(&mut self, cell: usize, work: &mut u64) {
        let (mut sum, mut sum2, mut n) = (0.0f64, 0.0f64, 0u8);
        for t in 0..P10_T {
            if self.possible[cell][t] {
                let w = f64::from(self.protos[t].weight_u16);
                sum += w;
                sum2 += w * w;
                n += 1;
            }
        }
        *work += P10_T as u64;
        self.options[cell] = n;
        self.entropy[cell] = if n > 1 { 1.0 - sum2 / (sum * sum) } else { 0.0 };
    }

    fn push(&mut self, cell: usize, tail: &mut usize) {
        if !self.queued[cell] {
            self.queued[cell] = true;
            self.queue[*tail % P10_N] = cell as u8;
            *tail += 1;
        }
    }

    /// AC-3 over the queue. Returns false when a cell loses its last tile.
    fn propagate(&mut self, tail: &mut usize, work: &mut u64) -> bool {
        let mut head = 0usize;
        while head < *tail {
            let u = usize::from(self.queue[head % P10_N]);
            head += 1;
            self.queued[u] = false;
            for d in 0..4 {
                let Some(v) = p10_neighbor(u, d) else {
                    continue;
                };
                let mut changed = false;
                for tv in 0..P10_T {
                    if !self.possible[v][tv] {
                        continue;
                    }
                    let mut supported = false;
                    for tu in 0..P10_T {
                        *work += 1;
                        if self.possible[u][tu] && self.compat_dense[d][tu][tv] {
                            supported = true;
                            break;
                        }
                    }
                    if !supported {
                        self.possible[v][tv] = false;
                        changed = true;
                    }
                }
                if changed {
                    self.score(v, work);
                    if self.options[v] == 0 {
                        return false;
                    }
                    self.push(v, tail);
                }
            }
        }
        true
    }

    /// Plain queue BFS over the exit masks of the solved tiles.
    fn flood(&mut self, start: usize, closed: Option<usize>, work: &mut u64) {
        let exit_bits = [P10_EXIT_N, P10_EXIT_S, P10_EXIT_E, P10_EXIT_W];
        let opp = [1usize, 0, 3, 2];
        self.visited[start] = true;
        self.queue[0] = start as u8;
        let (mut head, mut tail) = (0usize, 1usize);
        while head < tail {
            let u = usize::from(self.queue[head]);
            head += 1;
            if closed == Some(u) {
                continue;
            }
            *work += 4;
            for d in 0..4 {
                let Some(v) = p10_neighbor(u, d) else {
                    continue;
                };
                let open = (self.protos[usize::from(self.out[u].tile_id)].exits_mask & exit_bits[d]) != 0
                    && (self.protos[usize::from(self.out[v].tile_id)].exits_mask & exit_bits[opp[d]]) != 0;
                if open && !self.visited[v] {
                    self.visited[v] = true;
                    self.queue[tail] = v as u8;
                    tail += 1;
                }
            }
        }
    }

    /// Solves one floor into `out`. Returns (work, backtracks, restarts), or None after 8 seeds.
    fn run_floor(
        &mut self,
        rom: &WfcRulesetRom,
        seed: u64,
        floor_idx: u32,
        adversarial_pin: bool,
        commit_tick_lo: u32,
    ) -> Option<(u64, u32, u32)> {
        let [entrance, key_cell, lock_cell, exit_cell] = p10_pins(seed, floor_idx);
        let (mut work, mut backtracks) = (0u64, 0u32);
        for nonce in 0..P10_NONCES {
            let key = p10_key(seed, floor_idx, nonce);
            self.queued.fill(false);
            let mut tail = 0usize;
            for c in 0..P10_N {
                let (domain, constrained) = p10_start_domain(rom, seed, floor_idx, adversarial_pin, c);
                self.possible[c] = std::array::from_fn(|t| (domain >> t) & 1 != 0);
                self.score(c, &mut work);
                if constrained {
                    self.push(c, &mut tail);
                }
            }
            let mut depth = 0usize; // decisions taken
            let mut kept = 0usize; // snapshots still in the ring
            let mut tries = 0u32;
            let mut ok = self.propagate(&mut tail, &mut work);
            let mut solved = false;
            for step in 0..P10_STEPS {
                while !ok && kept > 0 && tries < P10_BACKTRACKS {
                    tries += 1;
                    depth -= 1;
                    kept -= 1;
                    let (cell, tile) = self.decisions[depth % P10_SNAPSHOTS];
                    self.possible.copy_from_slice(&self.snapshots[depth % P10_SNAPSHOTS]);
                    self.possible[usize::from(cell)][usize::from(tile)] = false;
                    work += P10_N as u64;
                    self.queued.fill(false);
                    tail = 0;
                    for c in 0..P10_N {
                        self.score(c, &mut work);
                    }
                    ok = self.options[usize::from(cell)] > 0;
                    if ok {
                        self.push(usize::from(cell), &mut tail);
                        ok = self.propagate(&mut tail, &mut work);
                    }
                }
                if !ok {
                    break;
                }
                let mut best: Option<usize> = None;
                for c in 0..P10_N {
                    if self.options[c] > 1 && best.is_none_or(|b| self.entropy[c] < self.entropy[b]) {
                        best = Some(c);
                    }
                }
                work += P10_N as u64;
                let Some(cell) = best else {
                    solved = true;
                    break;
                };
                let tile = if adversarial_pin && cell == P10_DECOY_CELL && self.possible[cell][P10_DECOY_TILE] {
                    P10_DECOY_TILE
                } else {
                    let weight = |t: usize| u32::from(self.protos[t].weight_u16);
                    let total = (0..P10_T).filter(|&t| self.possible[cell][t]).map(weight).sum();
                    let target = p10_unbiased_draw(total, cell as u32, step, floor_idx, nonce, key);
                    let mut acc = 0u32;
                    work += 2 * P10_T as u64;
                    (0..P10_T)
                        .filter(|&t| self.possible[cell][t])
                        .find(|&t| {
                            acc += weight(t);
                            target < acc
                        })
                        .expect("the draw is below the total weight")
                };
                self.snapshots[depth % P10_SNAPSHOTS].copy_from_slice(&self.possible);
                self.decisions[depth % P10_SNAPSHOTS] = (cell as u8, tile as u8);
                work += P10_N as u64;
                depth += 1;
                kept = (kept + 1).min(P10_SNAPSHOTS);
                self.possible[cell] = std::array::from_fn(|t| t == tile);
                self.score(cell, &mut work);
                self.queued.fill(false);
                tail = 0;
                self.push(cell, &mut tail);
                ok = self.propagate(&mut tail, &mut work);
            }
            backtracks += tries;
            if !solved {
                continue;
            }
            for c in 0..P10_N {
                let tile = (0..P10_T).find(|&t| self.possible[c][t]).expect("every cell is solved");
                self.out[c] = p10_out_cell(rom, c, tile, true, commit_tick_lo);
            }
            work += P10_N as u64;
            self.visited.fill(false);
            self.flood(entrance, Some(lock_cell), &mut work);
            let first = self.visited[key_cell] && self.visited[lock_cell] && !self.visited[exit_cell];
            self.flood(lock_cell, None, &mut work);
            let connected = first
                && self.visited[exit_cell]
                && (0..P10_N).all(|c| self.visited[c] || rom.protos[usize::from(self.out[c].tile_id)].exits_mask == 0);
            if connected {
                return Some((work, backtracks, nonce));
            }
        }
        None
    }
}

/// True when every pair of neighbours has equal sockets on the shared edge.
fn p10_legal(rom: &WfcRulesetRom, cells: &[WfcCellOut16; P10_N]) -> bool {
    (0..P10_N).all(|c| {
        (0..4).all(|d| {
            p10_neighbor(c, d).is_none_or(|nb| {
                (rom.compat[d][usize::from(cells[c].tile_id)] >> cells[nb].tile_id) & 1 != 0
            })
        })
    })
}

fn run_p10() -> KernelResult {
    let rom = p10_build_ruleset();
    let seed = 0x5A99_0010_4010_0010;
    let mut base_buf = WfcBaselineBuffers::new(&rom);
    let mut scratch = WfcOffStepScratch::new_boxed();
    let mut out_cells = [WfcCellOut16::default(); P10_N];

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut base_restarts = None;
    let mut v2_restarts = 0u32;
    let mut backtracks = 0u32;
    let mut fallback_count = 0u32;

    let (base_us, v2_us, _, _) = measure_pair_us(
        1,
        3,
        || {
            let mut acc = 0u64;
            base_work = 0;
            base_restarts = Some(0u32);
            for f in 0..P10_FLOORS as u32 {
                let solved = base_buf.run_floor(&rom, seed, f, f == 7, 100 + f);
                base_work += solved.map_or(0, |s| s.0);
                base_restarts = base_restarts.zip(solved).map(|(sum, s)| sum + s.2);
                acc ^= u64::from(base_buf.out[100].tile_id) << (8 * f);
            }
            acc
        },
        || {
            let mut acc = 0u64;
            (v2_work, v2_restarts, backtracks, fallback_count) = (0, 0, 0, 0);
            for f in 0..P10_FLOORS as u32 {
                let floor = scratch.solve_floor(&rom, seed, f, f == 7, &mut out_cells, 100 + f);
                v2_work += floor.work;
                v2_restarts += floor.restarts;
                backtracks += floor.backtracks;
                fallback_count += u32::from(floor.used_fallback);
                acc ^= u64::from(out_cells[100].tile_id) << (8 * f);
            }
            acc
        },
    );

    // Full post-timing legality & digest verification across all 8 floors
    let mut h_all = Fnv1a64::new();
    let mut all_legal = true;
    let mut all_bt2_ok = true;
    for f in 0..P10_FLOORS as u32 {
        scratch.solve_floor(&rom, seed, f, f == 7, &mut out_cells, 100 + f);
        all_bt2_ok &= scratch.verify_bt2_connectivity(&rom, p10_pins(seed, f), &mut 0);
        all_legal &= p10_legal(&rom, &out_cells);
        all_legal &= base_buf.run_floor(&rom, seed, f, f == 7, 100 + f).is_some() && p10_legal(&rom, &base_buf.out);
        for c in &out_cells {
            h_all.write_bytes(&c.to_le_bytes());
        }
    }
    let v2_digest = h_all.finish();

    let base_bytes = base_buf.bytes();
    let v2_bytes = (size_of::<WfcOffStepScratch>()
        + size_of_val(&rom.compat)
        + size_of_val(&rom.protos)
        + size_of_val(&out_cells)) as u64;

    KernelResult {
        id: "P10",
        name: "pcg_wfc_ac4_mrv_solver_v2",
        subsystem: "D36 BT2/D29",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest: v2_digest,
        invariant_ok: all_legal && all_bt2_ok && base_restarts.is_some() && backtracks >= 1 && fallback_count == 0,
        notes: format!(
            "scratch={}B<=16KiB, legal={all_legal}, bt2={all_bt2_ok}, backtracks={backtracks}, fallbacks={fallback_count}, restarts={v2_restarts} (baseline {})",
            size_of::<WfcOffStepScratch>(),
            base_restarts.unwrap_or(u32::MAX)
        ),
    }
}

// ============================================================================
// P11 — Stackless Hamilton CGA Split-Grammar + .mstamp + ZoneAccum8 (D29 PL4/D28 BS2)
// ============================================================================

const P11_BLOCKS: usize = 32;
const P11_TILES_W: usize = 16;
const P11_TILES_H: usize = 16;
const P11_TILES: usize = P11_TILES_W * P11_TILES_H; // 256 tiles
const P11_MSTAMPS: usize = 512;
const P11_EDITS: usize = 64;
const P11_MAX_SNAP_CHAIN_DEPTH: usize = 16;

const P11_OP_SUBDIV_X: u8 = 1;
const P11_OP_SUBDIV_Z: u8 = 2;
const P11_OP_TERMINAL_MSTAMP: u8 = 3;

/// `CompactMstamp16::yaw_flags` as `D29 §3` and `W13` have it: bits 0 to 11 yaw in 1/4096 turn, 12 alive, 13
/// chained, 14 exact root, 15 zero.
const P11_YAW_MASK: u16 = 0x0FFF;
const P11_FLAG_ALIVE: u16 = 1 << 12;
const P11_FLAG_SOCKET_CHAINED: u16 = 1 << 13;
/// The exact position of this root is in an `ExactRoot16` record; its row is rounded to 1 cm.
const P11_FLAG_EXACT_ROOT: u16 = 1 << 14;

const P11_M: i32 = 4096; // 1 m in Q12
const P11_TILE_Q12: i32 = 16 * P11_M;
/// The settlement is centred on its page: tile (0, 0) starts at -128 m.
const P11_SITE_ORIGIN_Q12: i32 = -(P11_TILES_W as i32) * P11_TILE_Q12 / 2;
/// Offsets reach 256 m to each side of the page centre, the edge included.
const P11_PAGE_HALF_Q12: i32 = 256 * P11_M;
const P11_PAGES: usize = 4;
/// Exact-root records of one Mobile page. Desktop provisions 1,024.
const P11_EXACT_ROOTS: usize = 128;
/// Transient worker lease of one settlement evaluation.
const P11_LEASE_BYTES: u64 = 20_480;

const P11_SLOT_EMPTY: u16 = u16::MAX;
const P11_SLOT_ROW_MASK: u16 = 0x0FFF; // row below, neighbour bits W, N, E, S above
const P11_NONE: u16 = u16::MAX;

const P11_SPLIT_X: [u8; 2] = [5, 7]; // no power of 2: exercises the Hamilton remainder
const P11_SPLIT_Z: [u8; 4] = [3, 5, 4, 7]; // sum 19

// Footprints and sockets belong to the module asset. Both arms read the same constants and neither
// bills them.
/// Width and depth of the eight ground modules in metres.
const P11_FOOTPRINT_M: [[i32; 2]; 8] =
    [[16, 14], [6, 6], [10, 8], [13, 13], [12, 6], [14, 10], [8, 8], [12, 10]];
/// Templates from here on are roof annexes of 3 m x 3 m.
const P11_ANNEX: u16 = 8;

/// Position and yaw. A socket is given in the frame of its module, a placement in that of its page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pose {
    pos_q12: [i32; 3],
    yaw: u16, // 1/4096 turn
}

const P11_SOCK_ROOF: u8 = 0;
const P11_SOCK_BASE: u8 = 1;
const P11_SOCKETS: [Pose; 6] = [
    Pose { pos_q12: [0, 8 * P11_M, 0], yaw: 0 }, // roof centre
    Pose { pos_q12: [0, 0, 0], yaw: 0 },         // base centre
    Pose { pos_q12: [P11_M, 8 * P11_M, P11_M], yaw: 0 },
    Pose { pos_q12: [5 * P11_M, 8 * P11_M, 2 * P11_M], yaw: 0 },
    Pose { pos_q12: [5_123, 12_289, -2_049], yaw: 512 }, // 45 degrees, off the centimetre grid
    Pose { pos_q12: [-7_001, 3, 1_111], yaw: 4_095 },
];

/// Exact position of a root that is not on the centimetre grid (`16 B`, align `4`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExactRoot16 {
    placement_id: u32,
    pos_q12: [i32; 3],
}
const _: () = assert!(size_of::<ExactRoot16>() == 16 && align_of::<ExactRoot16>() == 4);
const _: () = assert!(offset_of!(ExactRoot16, pos_q12) == 4);
const _: () = assert!(P11_EXACT_ROOTS == u128::BITS as usize);
const P11_ROOT_FREE: ExactRoot16 = ExactRoot16 { placement_id: u32::MAX, pos_q12: [0; 3] };

/// Nearest 1/4096 m of a centimetre value.
#[inline]
fn p11_cm_to_q12(cm: i16) -> i32 {
    (i32::from(cm) * 1024 + 12).div_euclid(25)
}

/// Nearest centimetre of a 1/4096 m value inside a page.
#[inline]
fn p11_q12_to_cm(q12: i32) -> i16 {
    (i64::from(q12) * 25 + 512).div_euclid(1024) as i16
}

/// Sine and cosine of `yaw / 4096` turn in Q30: an integer Taylor series over a quarter turn.
fn p11_turn_q30(yaw: u16) -> (i64, i64) {
    const ONE: i64 = 1 << 30;
    let x = (i64::from(yaw & 1023) * 1_727_108_826_179) >> 20; // pi / 2048 in Q50 -> radians in Q30
    let x2 = (x * x) >> 30;
    // Horner form of the series up to x^14.
    let mut s = ONE;
    let mut c = ONE;
    for k in (1..=7i64).rev() {
        s = ONE - ((x2 * s) >> 30) / (2 * k * (2 * k + 1));
        c = ONE - ((x2 * c) >> 30) / ((2 * k - 1) * 2 * k);
    }
    s = (s * x) >> 30;
    match (yaw >> 10) & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// Turns `v` about the vertical axis.
fn p11_rotate(v: [i32; 3], yaw: u16) -> [i32; 3] {
    let (s, c) = p11_turn_q30(yaw);
    let (x, z) = (i64::from(v[0]), i64::from(v[2]));
    let round = |q: i64| ((q + (1 << 29)) >> 30) as i32;
    [round(c * x + s * z), v[1], round(c * z - s * x)]
}

/// Pose of a module whose socket `child` sits on socket `parent_sock` of a module at `parent`.
fn p11_attach(parent: Pose, parent_sock: Pose, child: Pose) -> Pose {
    let yaw = parent.yaw.wrapping_add(parent_sock.yaw).wrapping_sub(child.yaw) & P11_YAW_MASK;
    let out = p11_rotate(parent_sock.pos_q12, parent.yaw);
    let back = p11_rotate(child.pos_q12, yaw);
    Pose {
        pos_q12: std::array::from_fn(|i| parent.pos_q12[i] + out[i] - back[i]),
        yaw,
    }
}

#[inline]
fn p11_in_page(pos_q12: [i32; 3]) -> bool {
    pos_q12.iter().all(|p| (-P11_PAGE_HALF_Q12..=P11_PAGE_HALF_Q12).contains(p))
}

/// Tile of the settlement grid under a position.
fn p11_tile_of(pos_q12: [i32; 3]) -> Option<usize> {
    let tx = (pos_q12[0] - P11_SITE_ORIGIN_Q12).div_euclid(P11_TILE_Q12);
    let ty = (pos_q12[2] - P11_SITE_ORIGIN_Q12).div_euclid(P11_TILE_Q12);
    let inside = (0..P11_TILES_W as i32).contains(&tx) && (0..P11_TILES_H as i32).contains(&ty);
    inside.then(|| ty as usize * P11_TILES_W + tx as usize)
}

fn p11_footprint_q12(template_id: u16) -> [i32; 2] {
    if template_id >= P11_ANNEX {
        [3 * P11_M; 2]
    } else {
        P11_FOOTPRINT_M[usize::from(template_id)].map(|m| m * P11_M)
    }
}

/// Offset of the lot centre on the centimetre grid, or `None` off the page. The pivot of a module is
/// its footprint centre.
fn p11_lot_offset_cm(origin_q12: [i32; 3], size_q12: [i32; 3]) -> Option<[i16; 3]> {
    let centre = [
        origin_q12[0].saturating_add(size_q12[0] / 2),
        origin_q12[1],
        origin_q12[2].saturating_add(size_q12[2] / 2),
    ];
    p11_in_page(centre).then(|| centre.map(p11_q12_to_cm))
}

fn p11_fits_lot(template_id: u16, pos_q12: [i32; 3], origin_q12: [i32; 3], size_q12: [i32; 3]) -> bool {
    let foot = p11_footprint_q12(template_id);
    [(0, foot[0]), (2, foot[1])].iter().all(|&(a, len)| {
        let lo = pos_q12[a] - len / 2;
        lo >= origin_q12[a] && lo + len <= origin_q12[a] + size_q12[a]
    })
}

/// First ground module from `start` on whose footprint fits the lot.
fn p11_pick_template(start: usize, pos_q12: [i32; 3], origin_q12: [i32; 3], size_q12: [i32; 3]) -> u16 {
    (0..8)
        .map(|i| ((start + i) & 7) as u16)
        .find(|&t| p11_fits_lot(t, pos_q12, origin_q12, size_q12))
        .expect("the watchtower fits every lot of the split")
}

/// Puts `row` into a tile, or clears it, and keeps the neighbour bits of all four sides true.
fn p11_set_slot(grid: &mut [u16; P11_TILES], tile: usize, row: Option<usize>) -> u64 {
    let (x, y) = (tile % P11_TILES_W, tile / P11_TILES_W);
    let sides = [
        (x > 0).then(|| tile - 1),
        (y > 0).then(|| tile - P11_TILES_W),
        (x + 1 < P11_TILES_W).then(|| tile + 1),
        (y + 1 < P11_TILES_H).then(|| tile + P11_TILES_W),
    ];
    let mut bits = 0u16;
    for (side, neighbour) in sides.into_iter().enumerate() {
        let Some(nb) = neighbour.filter(|&nb| grid[nb] != P11_SLOT_EMPTY) else {
            continue;
        };
        bits |= 1 << (12 + side);
        let back = 1u16 << (12 + (side ^ 2));
        grid[nb] = if row.is_some() { grid[nb] | back } else { grid[nb] & !back };
    }
    grid[tile] = row.map_or(P11_SLOT_EMPTY, |r| r as u16 | bits);
    5
}

/// Exact Hamilton integer apportionment: divides `total_q12` by `weights[0..k]` so
/// `sum(out[0..k]) == total_q12` with ZERO sub-millimeter gap or overlap.
#[inline]
fn hamilton_split_q12(total_q12: i32, weights: &[u8], out: &mut [i32]) {
    let k = weights.len();
    let w_sum: i64 = weights.iter().map(|&w| i64::from(w)).sum();
    let mut rem = [0i64; 8];
    let mut base_sum = 0i32;
    for i in 0..k {
        let num = (total_q12 as i64) * i64::from(weights[i]);
        out[i] = (num / w_sum) as i32;
        rem[i] = num % w_sum;
        base_sum += out[i];
    }
    let mut extra = total_q12 - base_sum;
    let mut used = [false; 8];
    while extra > 0 {
        let mut best_idx = 0usize;
        let mut best_rem = -1i64;
        for i in 0..k {
            if !used[i] && rem[i] > best_rem {
                best_rem = rem[i];
                best_idx = i;
            }
        }
        used[best_idx] = true;
        out[best_idx] += 1;
        extra -= 1;
    }
}

/// Trade access, civic safety, amenity and pollution that a module of each template adds.
const P11_EMISSIONS: [[i16; 4]; 8] = [
    [18, 6, 8, -2],  // Market hall
    [4, 22, 12, 0],  // Civic watchtower
    [12, 2, 4, 14],  // Artisan smithy
    [6, 8, 16, -4],  // Courtyard residence
    [10, 14, 6, 2],  // Gatehouse annex
    [14, 4, 2, 10],  // Granary / warehouse
    [2, 10, 18, -6], // Shrine / garden
    [8, 8, 8, 4],    // Mixed tenement
];
const _: () = assert!(p11_cook_emissions(&P11_EMISSIONS));

/// The cook's check of a template table; false refuses the table. A removal is never refused, and on a channel with
/// both signs it can raise a sum. So there all `P11_MSTAMPS` rows of one sign, at the largest weight 4, must fit in
/// `i16`: at most 15 up and 16 down. On a channel with one sign a removal only moves the sum towards 0.
const fn p11_cook_emissions(table: &[[i16; 4]]) -> bool {
    let mut k = 0;
    while k < 4 {
        let (mut lo, mut hi, mut i) = (0i32, 0i32, 0);
        while i < table.len() {
            let e = table[i][k] as i32;
            if e < lo { lo = e; }
            if e > hi { hi = e; }
            i += 1;
        }
        let most = 4 * P11_MSTAMPS as i32;
        if lo < 0 && hi > 0 && (hi * most > i16::MAX as i32 || lo * most < i16::MIN as i32) {
            return false;
        }
        k += 1;
    }
    true
}

#[inline]
fn p11_template_emission(template_id: u16) -> [i16; 4] {
    P11_EMISSIONS[usize::from(template_id & 7)]
}

/// Weight of a module at `(cx, cy)` on tile `(tx, ty)`: `4 - |dx| - |dz|` inside the 5x5 window, which is 0 at its corners.
#[inline]
fn p11_zone_weight(cx: usize, cy: usize, tx: usize, ty: usize) -> i32 {
    let (dx, dy) = (cx.abs_diff(tx), cy.abs_diff(ty));
    if dx > 2 || dy > 2 { 0 } else { 4 - (dx + dy) as i32 }
}

/// Checks a placement before anything changes: with `add` at its tile, and `gone` taken from the tile it replaces,
/// all sums stay inside `i16`. Returns the tiles read. Only a placement is refused. A removal or a fracture
/// cannot be. The stored sums are the true ones because `p11_cook_emissions` refuses every template table with which a
/// removal could leave `i16`. That holds for the `P11_MSTAMPS` rows of this kernel, which has no scars. A settlement
/// with a scar or more rows also needs the sum of each sign (D29, `p11_more_than_512_rows_need_the_sum_of_each_sign`).
fn p11_zone_check(
    accum: &[ZoneAccum8; P11_TILES],
    (tile, add): (Option<usize>, [i32; 4]),
    gone: Option<(usize, [i32; 4])>,
) -> Result<u64, &'static str> {
    let Some(tile) = tile else {
        return Ok(0);
    };
    let (cx, cy) = (tile % P11_TILES_W, tile / P11_TILES_W);
    let mut reads = 0u64;
    for ty in cy.saturating_sub(2)..=(cy + 2).min(P11_TILES_H - 1) {
        for tx in cx.saturating_sub(2)..=(cx + 2).min(P11_TILES_W - 1) {
            let w = p11_zone_weight(cx, cy, tx, ty);
            if w == 0 {
                continue;
            }
            let (gone_w, gone_emit) =
                gone.map_or((0, [0; 4]), |(t, e)| (p11_zone_weight(t % P11_TILES_W, t / P11_TILES_W, tx, ty), e));
            let a = accum[ty * P11_TILES_W + tx];
            let sums = [a.trade_access, a.civic_safety, a.amenity, a.pollution];
            for k in 0..4 {
                let sum = i32::from(sums[k]) + add[k] * w - gone_emit[k] * gone_w;
                i16::try_from(sum).map_err(|_| "a zone sum would leave i16")?;
            }
            reads += 1;
        }
    }
    Ok(reads)
}

#[inline]
fn p11_apply_zone_stamp(
    accum: &mut [ZoneAccum8; P11_TILES],
    tiles: &mut [ZoneTile4; P11_TILES],
    cx: usize,
    cy: usize,
    emit: [i16; 4],
    sign: i16,
) -> u64 {
    let mut ops = 0u64;
    let y0 = cy.saturating_sub(2);
    let y1 = (cy + 2).min(P11_TILES_H - 1);
    let x0 = cx.saturating_sub(2);
    let x1 = (cx + 2).min(P11_TILES_W - 1);
    for ty in y0..=y1 {
        let dy = (ty as isize - cy as isize).abs();
        for tx in x0..=x1 {
            let dx = (tx as isize - cx as isize).abs();
            let dist = dx + dy;
            if dist >= 4 {
                continue;
            }
            let w = ((4 - dist) as i16) * sign;
            let idx = ty * P11_TILES_W + tx;
            let a = &mut accum[idx];
            a.trade_access = a.trade_access.wrapping_add(emit[0] * w);
            a.civic_safety = a.civic_safety.wrapping_add(emit[1] * w);
            a.amenity = a.amenity.wrapping_add(emit[2] * w);
            a.pollution = a.pollution.wrapping_add(emit[3] * w);
            tiles[idx] = ZoneTile4 {
                trade_access_i8: a.trade_access.clamp(-127, 127) as i8,
                civic_safety_i8: a.civic_safety.clamp(-127, 127) as i8,
                amenity_i8: a.amenity.clamp(-127, 127) as i8,
                pollution_i8: a.pollution.clamp(-127, 127) as i8,
            };
            ops += 1;
        }
    }
    ops
}

/// One placement of the baseline, at its absolute position (`32 B`).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MstampBase32 {
    pos: [f32; 3],
    yaw: f32,
    template_id: u32,
    tile: u32,
    parent_id: u32,
    alive: u32,
}
const _: () = assert!(size_of::<MstampBase32>() == 32);

/// The same lots, modules and `5x5` stamps, but every edit rebuilds the zone map from all placements.
struct P11BaselineBuffers {
    mstamps: Vec<MstampBase32>,          // 512 * 32 = 16,384 B
    slot_grid: Box<[u16; P11_TILES]>,    // 512 B
    zone_f32: Vec<[f32; 4]>,             // 256 * 16 = 4,096 B
    bs2_collars: Box<[[i32; 4]; 64]>,    // 1,024 B
}

impl P11BaselineBuffers {
    fn new() -> Self {
        Self {
            mstamps: vec![MstampBase32::default(); P11_MSTAMPS],
            slot_grid: Box::new([P11_SLOT_EMPTY; P11_TILES]),
            zone_f32: vec![[0.0; 4]; P11_TILES],
            bs2_collars: Box::new([[0; 4]; 64]),
        }
    }

    fn bytes(&self) -> u64 {
        (self.mstamps.capacity() * size_of::<MstampBase32>()
            + size_of_val(&*self.slot_grid)
            + self.zone_f32.capacity() * size_of::<[f32; 4]>()
            + size_of_val(&*self.bs2_collars)) as u64
    }

    fn rebuild_zones(&mut self) -> u64 {
        self.zone_f32.fill([0.0; 4]);
        let mut work = P11_TILES as u64;
        for m in self.mstamps.iter().filter(|m| m.alive != 0) {
            let emit = p11_template_emission(m.template_id as u16);
            let (cx, cy) = (m.tile as usize % P11_TILES_W, m.tile as usize / P11_TILES_W);
            for ty in cy.saturating_sub(2)..=(cy + 2).min(P11_TILES_H - 1) {
                for tx in cx.saturating_sub(2)..=(cx + 2).min(P11_TILES_W - 1) {
                    let dist = cx.abs_diff(tx) + cy.abs_diff(ty);
                    if dist >= 4 {
                        continue;
                    }
                    let w = (4 - dist) as f32;
                    for (sum, e) in self.zone_f32[ty * P11_TILES_W + tx].iter_mut().zip(emit) {
                        *sum += f32::from(e) * w;
                    }
                    work += 1;
                }
            }
        }
        work
    }

    /// Returns (work with one rebuild per edit, work with one rebuild after all edits).
    fn run(&mut self, seed: u64) -> (u64, u64) {
        let mut setup = 0u64;
        let mut m_idx = 0usize;
        let mut collar_idx = 0usize;
        self.slot_grid.fill(P11_SLOT_EMPTY);
        let (mut lens_x, mut lens_z) = ([0i32; 2], [0i32; 4]);
        hamilton_split_q12(2 * P11_TILE_Q12, &P11_SPLIT_X, &mut lens_x);
        hamilton_split_q12(4 * P11_TILE_Q12, &P11_SPLIT_Z, &mut lens_z);
        for blk in 0..P11_BLOCKS {
            let mut x = P11_SITE_ORIGIN_Q12 + (blk as i32 % 8) * 2 * P11_TILE_Q12;
            for (sub_x, &size_x) in lens_x.iter().enumerate() {
                let mut z = P11_SITE_ORIGIN_Q12 + (blk as i32 / 8) * 4 * P11_TILE_Q12;
                for (sub_y, &size_z) in lens_z.iter().enumerate() {
                    let (origin, size) = ([x, 0, z], [size_x, P11_TILE_Q12, size_z]);
                    let offset_cm = p11_lot_offset_cm(origin, size).expect("lots lie on the page");
                    let pos = offset_cm.map(p11_cm_to_q12);
                    let tile = p11_tile_of(pos).expect("lots lie on the settlement grid");
                    let start = blk + sub_x * 3 + sub_y * 5 + (seed % 8) as usize;
                    let template_id = u32::from(p11_pick_template(start, pos, origin, size));
                    self.mstamps[m_idx] = MstampBase32 {
                        pos: pos.map(|q| q as f32 / P11_M as f32),
                        template_id,
                        tile: tile as u32,
                        parent_id: u32::MAX,
                        alive: 1,
                        ..Default::default()
                    };
                    setup += p11_set_slot(&mut self.slot_grid, tile, Some(m_idx));
                    if (tile & 3) == 0 && collar_idx < 64 {
                        self.bs2_collars[collar_idx] = [x, z, size_x, size_z];
                        collar_idx += 1;
                    }
                    let mut annex = self.mstamps[m_idx];
                    annex.pos[1] += 8.0;
                    annex.template_id = u32::from(P11_ANNEX) | ((template_id + 1) & 7);
                    annex.parent_id = m_idx as u32;
                    self.mstamps[m_idx + 1] = annex;
                    m_idx += 2;
                    setup += 2;
                    z += size_z;
                }
                x += size_x;
            }
        }

        let mut work = setup + self.rebuild_zones();
        let mut last = 0u64;
        for edit in 0..P11_EDITS {
            let target = (edit * 7) % P11_MSTAMPS;
            let m = &mut self.mstamps[target];
            if (edit & 1) == 0 {
                m.alive = 0;
                let tile = m.tile as usize;
                if usize::from(self.slot_grid[tile] & P11_SLOT_ROW_MASK) == target {
                    setup += p11_set_slot(&mut self.slot_grid, tile, None);
                    work += 5;
                }
            } else {
                m.template_id = (m.template_id & u32::from(P11_ANNEX)) | ((m.template_id + 1) & 7);
            }
            last = self.rebuild_zones();
            work += last;
        }
        (work, setup + last)
    }

    fn zone_tiles(&self) -> Vec<ZoneTile4> {
        let clamp = |v: f32| (v as i32).clamp(-127, 127) as i8;
        self.zone_f32
            .iter()
            .map(|z| ZoneTile4 {
                trade_access_i8: clamp(z[0]),
                civic_safety_i8: clamp(z[1]),
                amenity_i8: clamp(z[2]),
                pollution_i8: clamp(z[3]),
            })
            .collect()
    }
}

struct P11V2Buffers {
    rules: [CgaRule16; 64],              // 1,024 B
    scope_stack: [CgaScope32; 64],       // 2,048 B
    mstamps: [CompactMstamp16; P11_MSTAMPS], // 8,192 B
    first_child: [u16; P11_MSTAMPS],     // 1,024 B (O(1) direct child list for demolition re-anchor)
    next_sibling: [u16; P11_MSTAMPS],    // 1,024 B (the lists hold live children only)
    slot_grid: [u16; P11_TILES],         // 512 B
    zone_accum: [ZoneAccum8; P11_TILES], // 2,048 B
    zone_tile: [ZoneTile4; P11_TILES],   // 1,024 B
    bs2_collars: [[i32; 4]; 64],         // 1,024 B (exact 1/4096 m cellar collars)
    exact_roots: [ExactRoot16; P11_EXACT_ROOTS], // 2,048 B, saved with the page
    free_roots: u128,                    // 16 B, bit i = record i is free
    pages: [[i16; 3]; P11_PAGES],        // 24 B page dictionary, named by `page_ref`
    page_count: u16,
}

/// Work and split areas of one evaluation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct P11Run {
    work: u64,
    block_area_q24: i64,
    lot_area_q24: i64,
}

impl P11V2Buffers {
    fn new() -> Self {
        let mut rules = [CgaRule16::default(); 64];
        // Rule 0: SubdivX into 2 strips -> Rule 1
        rules[0] = CgaRule16 {
            param_q12: 0,
            socket_req_mask: 0x0F,
            rule_id: 0,
            child_off: 1,
            op: P11_OP_SUBDIV_X,
            axis_flags: 0,
            split_count: 2,
            weight_q8: 128,
        };
        // Rule 1: SubdivZ into 4 lots -> Rule 2
        rules[1] = CgaRule16 {
            param_q12: 0,
            socket_req_mask: 0x0F,
            rule_id: 1,
            child_off: 2,
            op: P11_OP_SUBDIV_Z,
            axis_flags: 1,
            split_count: 4,
            weight_q8: 128,
        };
        // Rule 2: Terminal .mstamp emitter
        rules[2] = CgaRule16 {
            param_q12: 0,
            socket_req_mask: 0x0F,
            rule_id: 2,
            child_off: 0,
            op: P11_OP_TERMINAL_MSTAMP,
            axis_flags: 0,
            split_count: 1,
            weight_q8: 255,
        };

        Self {
            rules,
            scope_stack: [CgaScope32::default(); 64],
            mstamps: [CompactMstamp16::default(); P11_MSTAMPS],
            first_child: [P11_NONE; P11_MSTAMPS],
            next_sibling: [P11_NONE; P11_MSTAMPS],
            slot_grid: [P11_SLOT_EMPTY; P11_TILES],
            zone_accum: [ZoneAccum8::default(); P11_TILES],
            zone_tile: [ZoneTile4::default(); P11_TILES],
            bs2_collars: [[0; 4]; 64],
            exact_roots: [P11_ROOT_FREE; P11_EXACT_ROOTS],
            free_roots: u128::MAX,
            pages: [[0; 3]; P11_PAGES],
            page_count: 1,
        }
    }

    /// Page state that outlives the evaluation: exact roots with their free bits and the page dictionary.
    fn side_bytes(&self) -> u64 {
        (size_of_val(&self.exact_roots)
            + size_of_val(&self.free_roots)
            + size_of_val(&self.pages)
            + size_of_val(&self.page_count)) as u64
    }

    fn bytes(&self) -> u64 {
        (size_of_val(&self.rules)
            + size_of_val(&self.scope_stack)
            + size_of_val(&self.mstamps)
            + size_of_val(&self.first_child)
            + size_of_val(&self.next_sibling)
            + size_of_val(&self.slot_grid)
            + size_of_val(&self.zone_accum)
            + size_of_val(&self.zone_tile)
            + size_of_val(&self.bs2_collars)) as u64
            + self.side_bytes()
    }

    #[inline]
    fn is_alive(&self, idx: usize) -> bool {
        (self.mstamps[idx].yaw_flags & P11_FLAG_ALIVE) != 0
    }

    /// Parent row, parent socket and child socket of a chained placement.
    #[inline]
    fn link_of(&self, idx: usize) -> Option<(usize, u8, u8)> {
        let m = self.mstamps[idx];
        let [lo, hi, socks] = m.offset_or_parent.map(|v| v as u16);
        ((m.yaw_flags & P11_FLAG_SOCKET_CHAINED) != 0)
            .then(|| ((u32::from(lo) | (u32::from(hi) << 16)) as usize, socks as u8, (socks >> 8) as u8))
    }

    fn link_child(&mut self, parent_idx: usize, child_idx: usize) {
        self.next_sibling[child_idx] = self.first_child[parent_idx];
        self.first_child[parent_idx] = child_idx as u16;
    }

    /// Validate the entire sibling list before changing either link. Charge
    /// every sibling read, including those after the child.
    fn unlink_child(&mut self, child_idx: usize) -> Result<u64, &'static str> {
        let Some((parent, _, _)) = self.link_of(child_idx) else {
            return Ok(0);
        };
        let mut passed = 0usize;
        let mut previous = P11_NONE;
        let mut predecessor = None;
        let mut at = self.first_child[parent];
        while at != P11_NONE {
            let i = usize::from(at);
            if passed >= P11_MSTAMPS || i >= P11_MSTAMPS || !self.is_alive(i)
                || self.link_of(i).map(|l| l.0) != Some(parent)
            {
                return Err("broken sibling list");
            }
            if i == child_idx {
                predecessor = Some(previous);
            }
            previous = at;
            at = self.next_sibling[i];
            passed += 1;
        }
        let previous = predecessor.ok_or("missing child link")?;
        let next = std::mem::replace(&mut self.next_sibling[child_idx], P11_NONE);
        if previous == P11_NONE {
            self.first_child[parent] = next;
        } else {
            self.next_sibling[usize::from(previous)] = next;
        }
        Ok((passed - 1) as u64)
    }

    /// Record of an exact root, found by a search that reads one record more than its number. Any
    /// other placement has none, which its flag tells without a search.
    fn exact_root(&self, idx: usize) -> Option<usize> {
        ((self.mstamps[idx].yaw_flags & P11_FLAG_EXACT_ROOT) != 0)
            .then(|| self.exact_roots.iter().position(|r| r.placement_id == idx as u32))
            .flatten()
    }

    fn free_exact_roots(&self) -> usize {
        self.free_roots.count_ones() as usize
    }

    /// Makes `idx` a root at `pose`. The caller has checked that a record is free.
    fn write_exact_root(&mut self, idx: usize, pose: Pose) {
        let slot = self.free_roots.trailing_zeros() as usize;
        self.free_roots &= self.free_roots - 1;
        self.exact_roots[slot] = ExactRoot16 {
            placement_id: idx as u32,
            pos_q12: pose.pos_q12,
        };
        let m = &mut self.mstamps[idx];
        m.offset_or_parent = pose.pos_q12.map(p11_q12_to_cm);
        m.yaw_flags = P11_FLAG_ALIVE | P11_FLAG_EXACT_ROOT | pose.yaw;
    }

    /// Pose of a placement about the centre of its page, and its chain depth. The chain is followed
    /// to its root and composed downwards in 1/4096 m. `None` for a cycle, more than
    /// `MAX_SNAP_CHAIN_DEPTH = 16` links, a dead ancestor, an unknown socket or a pose off the page.
    fn resolve(&self, idx: usize) -> Option<(Pose, usize)> {
        self.resolve_billed(idx).map(|(pose, depth, _)| (pose, depth))
    }

    /// `resolve` with its work: the rows of the chain and the exact-root records read.
    fn resolve_billed(&self, idx: usize) -> Option<(Pose, usize, u64)> {
        let page = self.mstamps.get(idx)?.page_ref;
        if page >= self.page_count || usize::from(self.page_count) > self.pages.len() {
            return None;
        }
        let mut chain = [0usize; P11_MAX_SNAP_CHAIN_DEPTH];
        let mut depth = 0usize;
        let mut cur = idx;
        while let Some((parent, _, _)) = self.link_of(cur) {
            if depth == P11_MAX_SNAP_CHAIN_DEPTH || parent >= P11_MSTAMPS || !self.is_alive(parent)
                || self.mstamps[parent].page_ref != page
            {
                return None;
            }
            chain[depth] = cur;
            depth += 1;
            cur = parent;
        }
        let root = self.mstamps[cur];
        let mut work = 1 + depth as u64;
        let mut pose = Pose {
            pos_q12: if (root.yaw_flags & P11_FLAG_EXACT_ROOT) != 0 {
                let slot = self.exact_root(cur)?;
                work += slot as u64 + 1;
                self.exact_roots[slot].pos_q12
            } else {
                root.offset_or_parent.map(p11_cm_to_q12)
            },
            yaw: root.yaw_flags & P11_YAW_MASK,
        };
        for &at in chain[..depth].iter().rev() {
            if !p11_in_page(pose.pos_q12) {
                return None;
            }
            let (_, parent_sock, child_sock) = self.link_of(at)?;
            let parent_sock = *P11_SOCKETS.get(usize::from(parent_sock))?;
            pose = p11_attach(pose, parent_sock, *P11_SOCKETS.get(usize::from(child_sock))?);
        }
        p11_in_page(pose.pos_q12).then_some((pose, depth, work))
    }

    /// Pose of a chained placement whose parent stands at `parent`. `None` as in `resolve`.
    fn child_pose(&self, parent: Pose, child_idx: usize) -> Option<Pose> {
        let (_, parent_sock, child_sock) = self.link_of(child_idx)?;
        let on_parent = *P11_SOCKETS.get(usize::from(parent_sock))?;
        let pose = p11_attach(parent, on_parent, *P11_SOCKETS.get(usize::from(child_sock))?);
        p11_in_page(pose.pos_q12).then_some(pose)
    }

    /// Settlement tile of a placement. Only page 0 carries the settlement.
    fn tile_of(&self, idx: usize, pose: Pose) -> Option<usize> {
        (self.mstamps[idx].page_ref == 0).then(|| p11_tile_of(pose.pos_q12)).flatten()
    }

    fn stamp(&mut self, tile: Option<usize>, template_id: u16, sign: i16) -> u64 {
        let Some(tile) = tile else {
            return 0;
        };
        let (cx, cy) = (tile % P11_TILES_W, tile / P11_TILES_W);
        let emit = p11_template_emission(template_id);
        p11_apply_zone_stamp(&mut self.zone_accum, &mut self.zone_tile, cx, cy, emit, sign)
    }

    /// Clears the slot of `tile` if it names `idx`.
    fn clear_slot(&mut self, idx: usize, tile: Option<usize>) -> u64 {
        let named = |&t: &usize| {
            self.slot_grid[t] != P11_SLOT_EMPTY && usize::from(self.slot_grid[t] & P11_SLOT_ROW_MASK) == idx
        };
        match tile.filter(named) {
            Some(t) => p11_set_slot(&mut self.slot_grid, t, None),
            None => 0,
        }
    }

    /// Removes a live placement from its zone tiles, slot, sibling list and exact-root record.
    fn retire(&mut self, idx: usize, pose: Pose) -> Result<u64, &'static str> {
        let mut ops = self.unlink_child(idx)?;
        let tile = self.tile_of(idx, pose);
        ops += self.stamp(tile, self.mstamps[idx].template_id, -1);
        ops += self.clear_slot(idx, tile);
        if let Some(slot) = self.exact_root(idx) {
            self.exact_roots[slot] = P11_ROOT_FREE;
            self.free_roots |= 1 << slot;
            ops += slot as u64 + 1;
        }
        self.mstamps[idx].yaw_flags &= !(P11_FLAG_ALIVE | P11_FLAG_EXACT_ROOT);
        Ok(ops)
    }

    /// Snaps `child_idx` to a socket of `parent_idx`; a live child is moved there. Past the edge of the
    /// 512 m page the child becomes an exact root of the next page (`D29 §3`), which must be in the page
    /// dictionary. Returns `Ok(true)` in that case. On an error nothing changes. A placement that
    /// carries children stays where it is.
    #[cfg(test)]
    fn snap_or_auto_reanchor(
        &mut self,
        child_idx: usize,
        parent_idx: usize,
        parent_sock: u8,
        child_sock: u8,
        template_id: u16,
    ) -> Result<bool, &'static str> {
        if child_idx == parent_idx || child_idx >= P11_MSTAMPS || parent_idx >= P11_MSTAMPS {
            return Err("invalid placement index or self-cycle");
        }
        if self.first_child[child_idx] != P11_NONE {
            return Err("placement carries snapped children");
        }
        if !self.is_alive(parent_idx) {
            return Err("parent is not alive");
        }
        let Some((parent, parent_depth)) = self.resolve(parent_idx) else {
            return Err("parent chain cycle or depth exceeded");
        };
        if parent_depth + 1 > P11_MAX_SNAP_CHAIN_DEPTH {
            return Err("MAX_SNAP_CHAIN_DEPTH=16 exceeded");
        }
        let sockets = (P11_SOCKETS.get(usize::from(parent_sock)), P11_SOCKETS.get(usize::from(child_sock)));
        let (Some(&on_parent), Some(&on_child)) = sockets else {
            return Err("unknown socket");
        };
        let mut pose = p11_attach(parent, on_parent, on_child);
        let mut page_ref = self.mstamps[parent_idx].page_ref;
        let crosses = !p11_in_page(pose.pos_q12);
        if crosses {
            let mut page = self.pages[usize::from(page_ref)];
            for (p, at) in page.iter_mut().zip(&mut pose.pos_q12) {
                if at.abs() > P11_PAGE_HALF_Q12 {
                    *p = p.checked_add(at.signum() as i16).ok_or("placement out of range")?;
                    *at -= at.signum() * 2 * P11_PAGE_HALF_Q12;
                }
            }
            let known = self.pages[..usize::from(self.page_count)].iter().position(|&p| p == page);
            page_ref = known.ok_or("placement out of range")? as u16;
            if self.free_exact_roots() + usize::from(self.exact_root(child_idx).is_some()) == 0 {
                return Err("no exact-root record is free");
            }
        }

        let old = match self.is_alive(child_idx) {
            true => Some(self.resolve(child_idx).ok_or("placement chain is broken")?.0),
            false => None,
        };
        let gone = old.and_then(|pose| self.tile_of(child_idx, pose));
        let gone = gone.map(|t| (t, p11_template_emission(self.mstamps[child_idx].template_id).map(i32::from)));
        let tile = (page_ref == 0).then(|| p11_tile_of(pose.pos_q12)).flatten();
        p11_zone_check(&self.zone_accum, (tile, p11_template_emission(template_id).map(i32::from)), gone)?;
        if let Some(old) = old {
            self.retire(child_idx, old)?;
        }
        self.mstamps[child_idx] = CompactMstamp16 {
            placement_id: child_idx as u32,
            template_id,
            page_ref,
            offset_or_parent: [
                parent_idx as u16 as i16,
                (parent_idx >> 16) as i16,
                u16::from_le_bytes([parent_sock, child_sock]) as i16,
            ],
            yaw_flags: P11_FLAG_ALIVE | P11_FLAG_SOCKET_CHAINED | pose.yaw,
        };
        if crosses {
            self.write_exact_root(child_idx, pose);
        } else {
            self.link_child(parent_idx, child_idx);
        }
        self.stamp(tile, template_id, 1);
        Ok(crosses)
    }

    /// Demolishes `target_idx`, subtracting its `5x5` Manhattan desirability stamp and promoting its
    /// direct children to exact roots: their 1/4096 m transforms do not move. The cost follows the
    /// chain above the target and its direct children; a chain that hangs from an exact root adds the
    /// search for its record, up to 128 reads. If a child cannot be resolved or no record is left for
    /// it, the edit is refused and nothing changes.
    fn demolish_with_reanchor(&mut self, target_idx: usize) -> Result<u64, &'static str> {
        if target_idx >= self.mstamps.len() {
            return Err("invalid placement index");
        }
        if !self.is_alive(target_idx) {
            return Ok(0);
        }
        let (pose, depth, mut ops) = self.resolve_billed(target_idx).ok_or("placement chain is broken")?;
        let mut children = 0usize;
        let mut child = self.first_child[target_idx];
        while child != P11_NONE {
            let c = usize::from(child);
            if children >= P11_MSTAMPS || c >= P11_MSTAMPS || !self.is_alive(c)
                || self.link_of(c).map(|l| l.0) != Some(target_idx)
                || self.mstamps[c].page_ref != self.mstamps[target_idx].page_ref
            {
                return Err("a child cannot be resolved");
            }
            self.child_pose(pose, c)
                .filter(|_| depth < P11_MAX_SNAP_CHAIN_DEPTH)
                .ok_or("a child cannot be resolved")?;
            children += 1;
            child = self.next_sibling[usize::from(child)];
        }
        if children > self.free_exact_roots() + usize::from(self.exact_root(target_idx).is_some()) {
            return Err("no exact-root record is free");
        }
        // The transforms are taken before the target goes; its own record is free for a child then.
        ops += self.retire(target_idx, pose)?;
        let mut child = std::mem::replace(&mut self.first_child[target_idx], P11_NONE);
        while child != P11_NONE {
            let c = usize::from(child);
            let at = self.child_pose(pose, c).expect("every child was checked above");
            self.write_exact_root(c, at);
            child = std::mem::replace(&mut self.next_sibling[c], P11_NONE);
            ops += 2; // checked and promoted
        }
        Ok(ops)
    }

    /// Gives a placement a new template, or builds a demolished one again. A demolished root returns
    /// on the centimetre grid. A chained placement needs its parent. A ground module that becomes an
    /// annex gives its slot back. On an error nothing changes.
    fn rebuild(&mut self, idx: usize, template_id: u16) -> Result<u64, &'static str> {
        let (pose, _, mut ops) = self.resolve_billed(idx).ok_or("the parent is gone")?;
        let old = self.mstamps[idx].template_id;
        let (was, now) = (p11_footprint_q12(old), p11_footprint_q12(template_id));
        if now[0] > was[0] || now[1] > was[1] {
            return Err("the new module is wider than the old one");
        }
        let tile = self.tile_of(idx, pose);
        let gone = tile.filter(|_| self.is_alive(idx)).map(|t| (t, p11_template_emission(old).map(i32::from)));
        ops += p11_zone_check(&self.zone_accum, (tile, p11_template_emission(template_id).map(i32::from)), gone)?;
        if self.is_alive(idx) {
            ops += self.stamp(tile, old, -1);
            if template_id >= P11_ANNEX {
                ops += self.clear_slot(idx, tile);
            }
        } else {
            let link = self.link_of(idx);
            if let Some((parent, _, _)) = link {
                self.link_child(parent, idx);
            }
            if let Some(t) = tile.filter(|_| link.is_none() && template_id < P11_ANNEX) {
                if self.slot_grid[t] != P11_SLOT_EMPTY {
                    return Err("the tile is taken");
                }
                ops += p11_set_slot(&mut self.slot_grid, t, Some(idx));
            }
            self.mstamps[idx].yaw_flags |= P11_FLAG_ALIVE;
        }
        self.mstamps[idx].template_id = template_id;
        Ok(ops + self.stamp(tile, template_id, 1))
    }

    fn run(&mut self, seed: u64) -> Result<P11Run, &'static str> {
        self.slot_grid.fill(P11_SLOT_EMPTY);
        self.first_child.fill(P11_NONE);
        self.next_sibling.fill(P11_NONE);
        self.zone_accum.fill(ZoneAccum8::default());
        self.zone_tile.fill(ZoneTile4::default());
        self.mstamps.fill(CompactMstamp16::default());
        self.exact_roots.fill(P11_ROOT_FREE);
        self.free_roots = u128::MAX;

        let mut out = P11Run::default();
        let mut m_idx = 0usize;
        let mut collar_idx = 0usize;

        // Stackless CGA evaluation across all 32 blocks (exact 1/4096 m Hamilton splits!)
        let block_size_q12 = [2 * P11_TILE_Q12, P11_TILE_Q12, 4 * P11_TILE_Q12]; // 32 m x 64 m
        for blk in 0..P11_BLOCKS {
            out.block_area_q24 += i64::from(block_size_q12[0]) * i64::from(block_size_q12[2]);
            let mut sp = 0usize;
            self.scope_stack[sp] = CgaScope32 {
                origin_q12: [
                    P11_SITE_ORIGIN_Q12 + (blk as i32 % 8) * block_size_q12[0],
                    0,
                    P11_SITE_ORIGIN_Q12 + (blk as i32 / 8) * block_size_q12[2],
                ],
                size_q12: block_size_q12,
                rule_yaw_depth: 0, // rule 0, depth 0
                lot_id: blk as u32,
            };
            sp += 1;

            while sp > 0 {
                sp -= 1;
                let sc = self.scope_stack[sp];
                let rule_id = (sc.rule_yaw_depth & 0x0FFF) as usize;
                let depth = (sc.rule_yaw_depth >> 24) & 0x0F;
                let rule = self.rules[rule_id];
                out.work += 1;

                let (axis, weights): (usize, &[u8]) = match rule.op {
                    P11_OP_SUBDIV_X => (0, &P11_SPLIT_X),
                    P11_OP_SUBDIV_Z => (2, &P11_SPLIT_Z),
                    _ => {
                        out.lot_area_q24 += i64::from(sc.size_q12[0]) * i64::from(sc.size_q12[2]);
                        self.emit_lot(sc, seed, &mut m_idx, &mut collar_idx, &mut out.work)?;
                        continue;
                    }
                };
                // Children go on the stack from last to first, so they are served in order.
                let mut lens = [0i32; 8];
                hamilton_split_q12(sc.size_q12[axis], weights, &mut lens[..weights.len()]);
                let mut end = sc.origin_q12[axis] + sc.size_q12[axis];
                for c in (0..weights.len()).rev() {
                    end -= lens[c];
                    let mut child = sc;
                    child.origin_q12[axis] = end;
                    child.size_q12[axis] = lens[c];
                    child.rule_yaw_depth = u32::from(rule.child_off) | ((depth + 1) << 24);
                    child.lot_id = (sc.lot_id << 2) | (c as u32);
                    self.scope_stack[sp] = child;
                    sp += 1;
                }
            }
        }

        // Apply 64 live construction & M9 siege demolition edits (<= 25 tile updates per zone stamp!)
        for edit in 0..P11_EDITS {
            let target = (edit * 7) % P11_MSTAMPS;
            out.work += if (edit & 1) == 0 {
                self.demolish_with_reanchor(target)?
            } else {
                let t = self.mstamps[target].template_id;
                self.rebuild(target, (t & P11_ANNEX) | ((t + 1) & 7))?
            };
        }
        Ok(out)
    }

    /// Puts a module on the lot centre and an annex on its roof. Nothing is written when either would
    /// lie off the page, the lot off the settlement grid or a zone sum outside `i16`.
    fn emit_lot(
        &mut self,
        sc: CgaScope32,
        seed: u64,
        m_idx: &mut usize,
        collar_idx: &mut usize,
        work: &mut u64,
    ) -> Result<(), &'static str> {
        const OFF_PAGE: &str = "placement out of range";
        let offset_cm = p11_lot_offset_cm(sc.origin_q12, sc.size_q12).ok_or(OFF_PAGE)?;
        let pos = offset_cm.map(p11_cm_to_q12);
        let [roof, base] = [P11_SOCK_ROOF, P11_SOCK_BASE].map(|s| P11_SOCKETS[usize::from(s)]);
        if !p11_in_page(p11_attach(Pose { pos_q12: pos, yaw: 0 }, roof, base).pos_q12) {
            return Err(OFF_PAGE);
        }
        let tile = p11_tile_of(pos).ok_or(OFF_PAGE)?;
        let (blk, sub_x, sub_y) = (sc.lot_id >> 4, (sc.lot_id >> 2) & 3, sc.lot_id & 3);
        // The ground-template cycle has eight entries, even when the seed is u64::MAX.
        let start = (blk + sub_x * 3 + sub_y * 5) as usize + (seed & 7) as usize;
        let tmpl = p11_pick_template(start, pos, sc.origin_q12, sc.size_q12);
        let annex_tmpl = P11_ANNEX | ((tmpl + 1) & 7);
        let (ground, upper) = (p11_template_emission(tmpl), p11_template_emission(annex_tmpl));
        let both = [0, 1, 2, 3].map(|k| i32::from(ground[k]) + i32::from(upper[k]));
        *work += p11_zone_check(&self.zone_accum, (Some(tile), both), None)?;
        let root_id = *m_idx;
        self.mstamps[root_id] = CompactMstamp16 {
            placement_id: root_id as u32,
            template_id: tmpl,
            page_ref: 0,
            offset_or_parent: offset_cm,
            yaw_flags: P11_FLAG_ALIVE,
        };
        *work += p11_set_slot(&mut self.slot_grid, tile, Some(root_id));
        *work += self.stamp(Some(tile), tmpl, 1);

        // Emit BS2 subterranean cellar collar on exact 1/4096 m grid for every 4th lot
        if (tile & 3) == 0 && *collar_idx < 64 {
            self.bs2_collars[*collar_idx] =
                [sc.origin_q12[0], sc.origin_q12[2], sc.size_q12[0], sc.size_q12[2]];
            *collar_idx += 1;
        }

        // Socket-chained annex on the roof of root_id, straight above it
        let annex_id = root_id + 1;
        self.mstamps[annex_id] = CompactMstamp16 {
            placement_id: annex_id as u32,
            template_id: annex_tmpl,
            page_ref: 0,
            offset_or_parent: [
                root_id as i16,
                0,
                u16::from_le_bytes([P11_SOCK_ROOF, P11_SOCK_BASE]) as i16,
            ],
            yaw_flags: P11_FLAG_ALIVE | P11_FLAG_SOCKET_CHAINED,
        };
        self.link_child(root_id, annex_id);
        *work += self.stamp(Some(tile), annex_tmpl, 1);
        *m_idx += 2;
        Ok(())
    }

    /// Checks the whole page: every live placement resolves, every exact root has its record, the zone
    /// map equals a rebuild, and every slot names a live ground module of its tile with true
    /// neighbour bits.
    fn is_consistent(&self) -> bool {
        let mut accum = [ZoneAccum8::default(); P11_TILES];
        let mut tiles = [ZoneTile4::default(); P11_TILES];
        let mut slots = [P11_SLOT_EMPTY; P11_TILES];
        let mut exact = 0usize;
        // A parent lookup alone cannot reveal an omitted, duplicated or
        // cyclic sibling list. Check both directions before accepting a page.
        let mut linked = [0u64; P11_MSTAMPS / 64];
        for parent in 0..P11_MSTAMPS {
            let mut child = self.first_child[parent];
            while child != P11_NONE {
                let i = usize::from(child);
                let bit = 1u64 << (i % 64);
                if i >= P11_MSTAMPS || !self.is_alive(parent) || !self.is_alive(i)
                    || (linked[i / 64] & bit) != 0 || self.link_of(i).map(|l| l.0) != Some(parent)
                {
                    return false;
                }
                linked[i / 64] |= bit;
                child = self.next_sibling[i];
            }
        }
        for (i, m) in self.mstamps.iter().enumerate().filter(|(i, _)| self.is_alive(*i)) {
            if (linked[i / 64] & (1 << (i % 64)) != 0) != self.link_of(i).is_some() {
                return false;
            }
            let Some((pose, _)) = self.resolve(i) else {
                return false;
            };
            if m.yaw_flags & P11_YAW_MASK != pose.yaw || m.yaw_flags >> 15 != 0 {
                return false;
            }
            exact += usize::from((m.yaw_flags & P11_FLAG_EXACT_ROOT) != 0);
            let Some(tile) = self.tile_of(i, pose) else {
                continue;
            };
            let (cx, cy) = (tile % P11_TILES_W, tile / P11_TILES_W);
            let emit = p11_template_emission(m.template_id);
            p11_apply_zone_stamp(&mut accum, &mut tiles, cx, cy, emit, 1);
            // A promoted upper module is an exact root and holds no slot.
            let on_grid = (m.yaw_flags & (P11_FLAG_SOCKET_CHAINED | P11_FLAG_EXACT_ROOT)) == 0;
            if m.template_id < P11_ANNEX && on_grid {
                p11_set_slot(&mut slots, tile, Some(i));
            }
        }
        let free_bits_true =
            (0..P11_EXACT_ROOTS).all(|i| ((self.free_roots >> i) & 1 != 0) == (self.exact_roots[i] == P11_ROOT_FREE));
        free_bits_true
            && exact + self.free_exact_roots() == P11_EXACT_ROOTS
            && accum == self.zone_accum
            && tiles == self.zone_tile
            && slots == self.slot_grid
    }

    fn digest(&self) -> u64 {
        let mut h = Fnv1a64::new();
        for z in &self.zone_tile {
            h.write_u8(z.trade_access_i8 as u8);
            h.write_u8(z.civic_safety_i8 as u8);
            h.write_u8(z.amenity_i8 as u8);
            h.write_u8(z.pollution_i8 as u8);
        }
        for m in &self.mstamps {
            h.write_u32(m.placement_id);
            h.write_u16(m.template_id);
            h.write_u16(m.page_ref);
            for v in m.offset_or_parent {
                h.write_u16(v as u16);
            }
            h.write_u16(m.yaw_flags);
        }
        for &s in &self.slot_grid {
            h.write_u16(s);
        }
        for r in &self.exact_roots {
            h.write_u32(r.placement_id);
            for v in r.pos_q12 {
                h.write_i32(v);
            }
        }
        for v in self.bs2_collars.iter().flatten() {
            h.write_i32(*v);
        }
        h.finish()
    }
}

/// True when both arms hold the same live modules within 1 cm of each other.
fn p11_same_placements(base: &P11BaselineBuffers, v2: &P11V2Buffers) -> bool {
    base.mstamps.iter().enumerate().all(|(i, b)| {
        let m = v2.mstamps[i];
        if (b.alive != 0) != v2.is_alive(i) || b.template_id != u32::from(m.template_id) {
            return false;
        }
        b.alive == 0
            || v2.resolve(i).is_some_and(|(pose, _)| {
                f32::from(pose.yaw) == b.yaw
                    && pose.pos_q12.iter().zip(b.pos).all(|(&q, p)| (q as f32 / P11_M as f32 - p).abs() <= 0.01)
            })
    })
}

fn run_p11() -> KernelResult {
    let seed = 0x5A99_0011_5011_0011;
    let mut base_buf = P11BaselineBuffers::new();
    let mut v2_buf = P11V2Buffers::new();

    let mut base_work = 0u64;
    let mut batch_work = 0u64;
    let mut run = P11Run::default();

    let (base_us, v2_us, _, _) = measure_pair_us(
        1,
        3,
        || {
            (base_work, batch_work) = base_buf.run(seed);
            base_buf.zone_f32.iter().fold(0u64, |h, z| h ^ u64::from(z[0].to_bits()))
        },
        || {
            run = v2_buf.run(seed).expect("the settlement and its edits fit the page");
            v2_buf.digest()
        },
    );

    let consistent = v2_buf.is_consistent();
    let cross_path_parity = base_buf.zone_tiles() == v2_buf.zone_tile
        && base_buf.slot_grid[..] == v2_buf.slot_grid[..]
        && base_buf.bs2_collars[..] == v2_buf.bs2_collars[..]
        && p11_same_placements(&base_buf, &v2_buf);
    let area_conserved = run.block_area_q24 == run.lot_area_q24 && run.block_area_q24 > 0;

    let v2_work = run.work;
    let base_bytes = base_buf.bytes();
    let v2_bytes = v2_buf.bytes();
    let digest = v2_buf.digest();

    KernelResult {
        id: "P11",
        name: "pcg_cga_mstamp_settlement_v2",
        subsystem: "D29 PL4/D28",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok: consistent && cross_path_parity && area_conserved && v2_bytes <= P11_LEASE_BYTES,
        notes: format!(
            "area_conserved={area_conserved}, consistent={consistent}, cross_path_parity={cross_path_parity}, edits on {P11_EDITS} ticks (one batch: baseline work {batch_work}), exact_roots={}/{P11_EXACT_ROOTS}, v2_bytes={}+{} side<=20KiB",
            P11_EXACT_ROOTS - v2_buf.free_exact_roots(),
            v2_bytes - v2_buf.side_bytes(),
            v2_buf.side_bytes()
        ),
    }
}

// ============================================================================
// P12 — Stackless L-System & Integer Bishop Spline Extruder (Stage/BI2/BI3)
// ============================================================================

const P12_TREES: usize = 16;
const P12_TREE_SEGS: usize = 60;
const P12_SPLINES: usize = 4;
const P12_SPLINE_SPANS: usize = 64;
const P12_SIDES: usize = 8;
const P12_TOTAL_SEGS: usize = P12_TREES * P12_TREE_SEGS + P12_SPLINES * P12_SPLINE_SPANS; // 1,216
const P12_TOTAL_TRIS: usize = P12_TOTAL_SEGS * P12_SIDES * 2; // 19,456
const P12_TOTAL_INDICES: usize = P12_TOTAL_TRIS * 3; // 58,368
/// Vertices of one ring: vertex 8 repeats the position and normal of vertex 0 with u = 65,535,
/// so a texture wraps around the tube without a mirrored strip.
const P12_RING_VERTS: usize = P12_SIDES + 1;
/// One start ring per mesh plus one ring per segment. Both arms share rings.
const P12_RINGS: usize = P12_TREES + P12_SPLINES + P12_TOTAL_SEGS; // 1,236
const P12_VERTS: usize = P12_RINGS * P12_RING_VERTS; // 11,124
const _: () = assert!(P12_VERTS == 11_124);

const P12_OP_END: u8 = 0;
const P12_OP_DRAW_BRANCH: u8 = 1;
const P12_OP_FORK_CHILD: u8 = 9;
const P12_FORK_FLAG_ROLL: u8 = 1;
const P12_FORK_FLAG_TAIL: u8 = 2;

/// Exact quarter-wave Q15 sine lookup (`65` entries covering `[0, pi/2]`) expanded into
/// `256`-entry `SIN_COS_Q15` ROM (`512 B`, `0` `libm`, `0` FMA).
const P12_SIN_Q15_QUARTER: [i16; 65] = [
    0, 804, 1608, 2410, 3212, 4011, 4808, 5602, 6393, 7179, 7962, 8739, 9512, 10278, 11039, 11793,
    12539, 13279, 14010, 14732, 15446, 16151, 16846, 17530, 18204, 18868, 19519, 20159, 20787,
    21403, 22005, 22594, 23170, 23731, 24279, 24811, 25329, 25832, 26319, 26790, 27245, 27683,
    28105, 28510, 28898, 29268, 29621, 29956, 30273, 30571, 30852, 31113, 31356, 31580, 31785,
    31971, 32137, 32285, 32412, 32521, 32609, 32678, 32728, 32757, 32767,
];

fn p12_build_sincos_rom() -> [i16; 256] {
    let mut lut = [0i16; 256];
    for i in 0..256usize {
        let val = if i <= 64 {
            P12_SIN_Q15_QUARTER[i]
        } else if i <= 128 {
            P12_SIN_Q15_QUARTER[128 - i]
        } else if i <= 192 {
            -P12_SIN_Q15_QUARTER[i - 128]
        } else {
            -P12_SIN_Q15_QUARTER[256 - i]
        };
        lut[i] = val;
    }
    lut
}

/// 8-sided ring cos/sin in Q15 (`0..8` = multiples of 45 deg).
#[cfg(test)]
const P12_RING8_COS_Q15: [i32; 8] = [32767, 23170, 0, -23170, -32767, -23170, 0, 23170];
#[cfg(test)]
const P12_RING8_SIN_Q15: [i32; 8] = [0, 23170, 32767, 23170, 0, -23170, -32767, -23170];

/// Zero-division pre-scaled `127 * Q23` reciprocal lookup for unit-normal L1 norms in `[32768, 65536)`
/// (256 entries, `512 B`): `lut[i] = round(127 * (1 << 23) / (32768 + i * 128 + 64))` -> direct `[-127, 127]`
/// octahedral projection in a single multiply+shift (< 0.19% error, zero extra `mul(127)`!).
const P12_RECIP_127_Q23: [u16; 256] = [
    32449, 32323, 32198, 32073, 31950, 31828, 31707, 31587, 31467, 31349, 31231, 31114, 30998, 30883, 30769, 30656,
    30543, 30432, 30321, 30211, 30102, 29993, 29885, 29778, 29672, 29567, 29462, 29358, 29255, 29153, 29051, 28950,
    28849, 28750, 28651, 28553, 28455, 28358, 28262, 28166, 28071, 27977, 27883, 27790, 27697, 27606, 27514, 27424,
    27334, 27244, 27155, 27067, 26979, 26892, 26805, 26719, 26634, 26549, 26464, 26381, 26297, 26214, 26132, 26050,
    25969, 25888, 25808, 25728, 25649, 25570, 25492, 25414, 25337, 25260, 25183, 25107, 25032, 24957, 24882, 24808,
    24734, 24661, 24588, 24516, 24444, 24372, 24301, 24230, 24160, 24090, 24020, 23951, 23883, 23814, 23746, 23679,
    23612, 23545, 23478, 23412, 23347, 23281, 23216, 23152, 23088, 23024, 22960, 22897, 22834, 22772, 22710, 22648,
    22586, 22525, 22464, 22404, 22344, 22284, 22224, 22165, 22106, 22048, 21990, 21932, 21874, 21817, 21760, 21703,
    21646, 21590, 21534, 21479, 21424, 21369, 21314, 21259, 21205, 21151, 21098, 21044, 20991, 20939, 20886, 20834,
    20782, 20730, 20678, 20627, 20576, 20525, 20475, 20425, 20375, 20325, 20275, 20226, 20177, 20128, 20080, 20031,
    19983, 19936, 19888, 19840, 19793, 19746, 19700, 19653, 19607, 19561, 19515, 19469, 19424, 19379, 19334, 19289,
    19244, 19200, 19156, 19112, 19068, 19024, 18981, 18938, 18895, 18852, 18809, 18767, 18725, 18683, 18641, 18599,
    18558, 18516, 18475, 18434, 18394, 18353, 18313, 18272, 18232, 18193, 18153, 18113, 18074, 18035, 17996, 17957,
    17918, 17880, 17842, 17803, 17765, 17728, 17690, 17652, 17615, 17578, 17541, 17504, 17467, 17431, 17394, 17358,
    17322, 17286, 17250, 17214, 17179, 17143, 17108, 17073, 17038, 17003, 16969, 16934, 16900, 16865, 16831, 16797,
    16763, 16730, 16696, 16663, 16630, 16596, 16563, 16530, 16498, 16465, 16433, 16400, 16368, 16336, 16304, 16272,
];

/// SIMD-vectorizable 8-sided ring stitch index offset & ring-select mask ROM (`192 B` total, billed!).
const P12_STITCH_OFF: [u16; 48] = [
    0, 1, 1, 0, 1, 0, 1, 2, 2, 1, 2, 1,
    2, 3, 3, 2, 3, 2, 3, 4, 4, 3, 4, 3,
    4, 5, 5, 4, 5, 4, 5, 6, 6, 5, 6, 5,
    6, 7, 7, 6, 7, 6, 7, 8, 8, 7, 8, 7,
];
const P12_STITCH_MASK: [u16; 48] = [
    0, 0, 0xFFFF, 0, 0xFFFF, 0xFFFF, 0, 0, 0xFFFF, 0, 0xFFFF, 0xFFFF,
    0, 0, 0xFFFF, 0, 0xFFFF, 0xFFFF, 0, 0, 0xFFFF, 0, 0xFFFF, 0xFFFF,
    0, 0, 0xFFFF, 0, 0xFFFF, 0xFFFF, 0, 0, 0xFFFF, 0, 0xFFFF, 0xFFFF,
    0, 0, 0xFFFF, 0, 0xFFFF, 0xFFFF, 0, 0, 0xFFFF, 0, 0xFFFF, 0xFFFF,
];

#[inline(always)]
fn p12_fast_recip_127_q23(l1: u32) -> i32 {
    let idx = ((l1.saturating_sub(32_768)) >> 7).min(255) as usize;
    i32::from(P12_RECIP_127_Q23[idx & 255])
}

/// Quantization box per mesh: `[-16 m, +16 m]` (`32 m` span -> `0.488 mm` step, truncated: up to `0.244 mm` from the Q12 position).
const P12_BOX_MIN_Q12: i32 = -16 * 4096;

#[inline]
fn p12_dequantize_pos_q12(pos_u16: [u16; 3]) -> [i32; 3] {
    [
        P12_BOX_MIN_Q12 + (i32::from(pos_u16[0]) << 1),
        P12_BOX_MIN_Q12 + (i32::from(pos_u16[1]) << 1),
        P12_BOX_MIN_Q12 + (i32::from(pos_u16[2]) << 1),
    ]
}

#[inline]
fn p12_normalize_q15(v: [i64; 3]) -> [i16; 3] {
    let len2 = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]) as u64;
    let len = det_isqrt_u64(len2).max(1) as i64;
    [
        ((v[0] * 32_767) / len).clamp(-32_767, 32_767) as i16,
        ((v[1] * 32_767) / len).clamp(-32_767, 32_767) as i16,
        ((v[2] * 32_767) / len).clamp(-32_767, 32_767) as i16,
    ]
}

#[inline]
fn p12_cross_q15(a: [i16; 3], b: [i16; 3]) -> [i64; 3] {
    let ax = i64::from(a[0]);
    let ay = i64::from(a[1]);
    let az = i64::from(a[2]);
    let bx = i64::from(b[0]);
    let by = i64::from(b[1]);
    let bz = i64::from(b[2]);
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

#[inline(always)]
fn p12_rotate_basis_pair(
    basis: &mut [i16; 9],
    idx_a: usize,
    idx_b: usize,
    angle_u8: u8,
    sincos: &[i16; 256],
) {
    // Exact Q15 Givens rotation of an orthonormal frame preserves unit length (< 1 LSB drift/step,
    // zero integer divisions / zero det_isqrt calls on the hot L-system branch path!).
    // All intermediates fit in i32 and output fits in [-32767, 32767] (i16).
    let s = i32::from(sincos[angle_u8 as usize]);
    let c = i32::from(sincos[(angle_u8.wrapping_add(64)) as usize]);
    let a0 = i32::from(basis[idx_a]);
    let a1 = i32::from(basis[idx_a + 1]);
    let a2 = i32::from(basis[idx_a + 2]);
    let b0 = i32::from(basis[idx_b]);
    let b1 = i32::from(basis[idx_b + 1]);
    let b2 = i32::from(basis[idx_b + 2]);
    basis[idx_a] = ((a0.wrapping_mul(c).wrapping_add(b0.wrapping_mul(s)).wrapping_add(16_384)) >> 15) as i16;
    basis[idx_a + 1] = ((a1.wrapping_mul(c).wrapping_add(b1.wrapping_mul(s)).wrapping_add(16_384)) >> 15) as i16;
    basis[idx_a + 2] = ((a2.wrapping_mul(c).wrapping_add(b2.wrapping_mul(s)).wrapping_add(16_384)) >> 15) as i16;
    basis[idx_b] = ((b0.wrapping_mul(c).wrapping_sub(a0.wrapping_mul(s)).wrapping_add(16_384)) >> 15) as i16;
    basis[idx_b + 1] = ((b1.wrapping_mul(c).wrapping_sub(a1.wrapping_mul(s)).wrapping_add(16_384)) >> 15) as i16;
    basis[idx_b + 2] = ((b2.wrapping_mul(c).wrapping_sub(a2.wrapping_mul(s)).wrapping_add(16_384)) >> 15) as i16;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct P12VertexF32x12 {
    pos: [f32; 3],
    nrm: [f32; 3],
    uv: [f32; 2],
    rgba: [f32; 4],
}
const _: () = assert!(size_of::<P12VertexF32x12>() == 48);

/// Pure-Rust zero-libm / zero-FMA polynomial sin/cos in f32 for honest baseline measurement.
#[inline]
fn p12_poly_sincos_f32(rad: f32) -> (f32, f32) {
    const TWO_PI: f32 = 6.283_185_5;
    const PI: f32 = 3.141_592_7;
    const HALF_PI: f32 = 1.570_796_4;
    let mut x = rad;
    while x > PI {
        x -= TWO_PI;
    }
    while x < -PI {
        x += TWO_PI;
    }
    let sign_cos = if x > HALF_PI || x < -HALF_PI {
        if x > 0.0 {
            x = PI - x;
        } else {
            x = -PI - x;
        }
        -1.0f32
    } else {
        1.0f32
    };
    let x2 = x * x;
    let s = x * (1.0 + x2 * (-0.166_666_67 + x2 * (0.008_333_334 - 0.000_198_412_7 * x2)));
    let c = sign_cos * (1.0 + x2 * (-0.5 + x2 * (0.041_666_668 - 0.001_388_889 * x2)));
    (s, c)
}

#[inline]
fn p12_det_inv_sqrt_f32(v: f32) -> f32 {
    if v <= 1e-12 {
        return 1.0;
    }
    let scaled = ((v as f64) * 4_294_967_296.0) as u64;
    let r = det_isqrt_u64(scaled).max(1) as f64;
    (65_536.0 / r) as f32
}

#[inline]
fn p12_mat4_mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        let c = col * 4;
        for row in 0..4 {
            out[c + row] = a[row] * b[c]
                + a[4 + row] * b[c + 1]
                + a[8 + row] * b[c + 2]
                + a[12 + row] * b[c + 3];
        }
    }
    out
}

#[inline]
fn p12_mat4_rot_y(ang: f32) -> [f32; 16] {
    let (s, c) = p12_poly_sincos_f32(ang);
    [
        c, 0.0, -s, 0.0,
        0.0, 1.0, 0.0, 0.0,
        s, 0.0, c, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
}

#[inline]
fn p12_mat4_rot_z(ang: f32) -> [f32; 16] {
    let (s, c) = p12_poly_sincos_f32(ang);
    [
        c, s, 0.0, 0.0,
        -s, c, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
}

struct P12BaselineBuffers {
    str_a: Vec<u8>,              // 4,096 B (matching binary L-system string buffer)
    str_b: Vec<u8>,              // 4,096 B
    verts: Vec<P12VertexF32x12>, // 11,124 * 48 = 533,952 B
    indices: Vec<u16>,           // 58,368 * 2  = 116,736 B
    turtle_stack: Vec<([f32; 16], f32, u16)>, // frame, radius, current ring
}

impl P12BaselineBuffers {
    fn new() -> Self {
        Self {
            str_a: Vec::with_capacity(4_096),
            str_b: Vec::with_capacity(4_096),
            verts: Vec::with_capacity(P12_VERTS),
            indices: Vec::with_capacity(P12_TOTAL_INDICES),
            turtle_stack: Vec::with_capacity(32),
        }
    }

    fn bytes(&self) -> u64 {
        (self.str_a.capacity()
            + self.str_b.capacity()
            + self.verts.capacity() * size_of::<P12VertexF32x12>()
            + self.indices.capacity() * size_of::<u16>()
            + self.turtle_stack.capacity() * size_of::<([f32; 16], f32, u16)>()) as u64
    }

    /// Appends one ring and returns its first vertex.
    fn ring(&mut self, m: &[f32; 16], rad: f32, v: f32, rgba: [f32; 4]) -> u16 {
        let base = self.verts.len() as u16;
        for k in 0..P12_RING_VERTS {
            let (s, c) = p12_poly_sincos_f32(((k & 7) as f32) * 0.785_398_2);
            let n = [m[0] * c + m[4] * s, m[1] * c + m[5] * s, m[2] * c + m[6] * s];
            let il = p12_det_inv_sqrt_f32(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
            let n = n.map(|x| x * il);
            self.verts.push(P12VertexF32x12 {
                pos: [m[12] + n[0] * rad, m[13] + n[1] * rad, m[14] + n[2] * rad],
                nrm: n,
                uv: [(k as f32) * 0.125, v],
                rgba,
            });
        }
        base
    }

    fn stitch(&mut self, a: u16, b: u16) {
        for k in 0..P12_SIDES as u16 {
            self.indices.extend_from_slice(&[a + k, a + k + 1, b + k + 1, a + k, b + k + 1, b + k]);
        }
    }

    fn run(&mut self) -> (u64, u64) {
        self.verts.clear();
        self.indices.clear();
        let mut work = 0u64;

        // 16 trees: string rewriting (A -> F[+A][-A]), then a 4x4 matrix turtle that emits shared
        // rings. 4 splines: Catmull-Rom frames that emit shared rings.
        for tree_i in 0..P12_TREES {
            self.str_a.clear();
            self.str_a.extend_from_slice(b"A");
            for _ in 0..6 {
                self.str_b.clear();
                for &ch in &self.str_a {
                    work += 1;
                    if ch == b'A' {
                        self.str_b.extend_from_slice(b"F[+A][-A]");
                    } else {
                        self.str_b.push(ch);
                    }
                }
                std::mem::swap(&mut self.str_a, &mut self.str_b);
            }

            self.turtle_stack.clear();
            let mut cur_m: [f32; 16] = [
                1.0, 0.0, 0.0, 0.0,
                0.0, 0.0, -1.0, 0.0,
                0.0, 1.0, 0.0, 0.0,
                0.0, 0.0, 0.0, 1.0,
            ];
            let mut rad = 0.45f32;
            let mut segs_emitted = 0usize;
            let yaw_base = 0.35 + (tree_i as f32) * 0.03;
            let bark = [0.45f32, 0.30, 0.18, 1.0];
            let mut cur_ring = self.ring(&cur_m, rad, 0.0, bark);

            for at in 0..self.str_a.len() {
                let ch = self.str_a[at];
                if segs_emitted >= P12_TREE_SEGS {
                    break;
                }
                work += 1;
                match ch {
                    b'[' => {
                        if self.turtle_stack.len() < 32 {
                            self.turtle_stack.push((cur_m, rad, cur_ring));
                        }
                        rad *= 0.82;
                    }
                    b']' => {
                        if let Some((m, r, ring)) = self.turtle_stack.pop() {
                            cur_ring = ring;
                            cur_m = m;
                            rad = r;
                        }
                    }
                    b'+' => {
                        cur_m = p12_mat4_mul(&cur_m, &p12_mat4_rot_z(yaw_base));
                        cur_m = p12_mat4_mul(&cur_m, &p12_mat4_rot_y(0.24));
                        work += 16;
                    }
                    b'-' => {
                        cur_m = p12_mat4_mul(&cur_m, &p12_mat4_rot_z(-yaw_base));
                        cur_m = p12_mat4_mul(&cur_m, &p12_mat4_rot_y(-0.24));
                        work += 16;
                    }
                    b'F' => {
                        let len = 1.1f32;
                        let r1 = (rad * 0.88).max(0.05);
                        cur_m[12] += cur_m[8] * len;
                        cur_m[13] += cur_m[9] * len;
                        cur_m[14] += cur_m[10] * len;
                        rad = r1;
                        segs_emitted += 1;
                        let next = self.ring(&cur_m, rad, segs_emitted as f32 / 64.0, bark);
                        self.stitch(cur_ring, next);
                        cur_ring = next;
                    }
                    _ => {}
                }
            }
        }

        for sp_i in 0..P12_SPLINES {
            let mut ctrl = [[0.0f32; 3]; 9];
            for k in 0..9 {
                let ang = (k as f32) * 0.785_398_2 + (sp_i as f32) * 0.466_3;
                let (sn, cs) = p12_poly_sincos_f32(ang);
                ctrl[k] = [
                    -12.0 + (k as f32) * 3.0,
                    (sp_i as f32) * 1.5 - 3.0 + sn * 2.0,
                    cs * 2.0,
                ];
            }
            let eval_cr_f32 = |seg: usize, t: f32| -> ([f32; 3], [f32; 3]) {
                let p0 = ctrl[seg.saturating_sub(1)];
                let p1 = ctrl[seg];
                let p2 = ctrl[seg + 1];
                let p3 = ctrl[(seg + 2).min(8)];
                let t2 = t * t;
                let t3 = t2 * t;
                let mut pos = [0.0f32; 3];
                let mut tan = [0.0f32; 3];
                for c in 0..3 {
                    let a = 2.0 * p1[c];
                    let b = p2[c] - p0[c];
                    let cc = 2.0 * p0[c] - 5.0 * p1[c] + 4.0 * p2[c] - p3[c];
                    let d = -p0[c] + 3.0 * p1[c] - 3.0 * p2[c] + p3[c];
                    pos[c] = 0.5 * (a + b * t + cc * t2 + d * t3);
                    tan[c] = 0.5 * (b + 2.0 * cc * t + 3.0 * d * t2);
                }
                (pos, tan)
            };
            let mut prev_ring = 0u16;
            for s in 0..=P12_SPLINE_SPANS {
                let seg = (s.saturating_sub(1) >> 3).min(7);
                let sub = (s - seg * 8) as f32 * 0.125;
                let (next_p, tan) = eval_cr_f32(seg, sub);
                let il = p12_det_inv_sqrt_f32(tan[0] * tan[0] + tan[1] * tan[1] + tan[2] * tan[2]);
                let fwd = [tan[0] * il, tan[1] * il, tan[2] * il];
                let ref_z = [0.0f32, 0.0, 1.0];
                let r_raw = [
                    fwd[1] * ref_z[2] - fwd[2] * ref_z[1],
                    fwd[2] * ref_z[0] - fwd[0] * ref_z[2],
                    fwd[0] * ref_z[1] - fwd[1] * ref_z[0],
                ];
                let ir = p12_det_inv_sqrt_f32(r_raw[0] * r_raw[0] + r_raw[1] * r_raw[1] + r_raw[2] * r_raw[2]);
                let right = [r_raw[0] * ir, r_raw[1] * ir, r_raw[2] * ir];
                let up = [
                    fwd[1] * right[2] - fwd[2] * right[1],
                    fwd[2] * right[0] - fwd[0] * right[2],
                    fwd[0] * right[1] - fwd[1] * right[0],
                ];
                let iu = p12_det_inv_sqrt_f32(up[0] * up[0] + up[1] * up[1] + up[2] * up[2]);
                let up = [up[0] * iu, up[1] * iu, up[2] * iu];
                let m = [
                    right[0], right[1], right[2], 0.0,
                    up[0], up[1], up[2], 0.0,
                    fwd[0], fwd[1], fwd[2], 0.0,
                    next_p[0], next_p[1], next_p[2], 1.0,
                ];
                let ring = self.ring(&m, 0.35, s as f32 / 64.0, [0.25, 0.55, 0.75, 1.0]);
                if s > 0 {
                    self.stitch(prev_ring, ring);
                }
                prev_ring = ring;
            }
        }
        work += (self.verts.len() + self.indices.len()) as u64;

        // Bounds pass over all vertices: AABB and 8 slab axes.
        let mut bmin = [f32::MAX; 3];
        let mut bmax = [f32::MIN; 3];
        let mut kmin = [f32::MAX; 8];
        let mut kmax = [f32::MIN; 8];
        for v in &self.verts {
            let p = v.pos;
            for k in 0..3 {
                if p[k] < bmin[k] { bmin[k] = p[k]; }
                if p[k] > bmax[k] { bmax[k] = p[k]; }
            }
            let projs = [
                p[0], p[1], p[2], p[0] + p[1], p[0] - p[1], p[0] + p[2], p[1] + p[2], p[0] + p[1] + p[2],
            ];
            for k in 0..8 {
                if projs[k] < kmin[k] { kmin[k] = projs[k]; }
                if projs[k] > kmax[k] { kmax[k] = projs[k]; }
            }
            work += 8;
        }

        let mut h = Fnv1a64::new();
        h.write_u32(self.verts.len() as u32);
        h.write_u32(self.indices.len() as u32);
        for k in 0..3 {
            h.write_u32(bmin[k].to_bits());
            h.write_u32(bmax[k].to_bits());
        }
        h.write_u32(kmin[7].to_bits());
        h.write_u32(kmax[7].to_bits());
        (work, h.finish())
    }
}

/// v2 work of one ring: 9 vertices written and 8 slab tests on the ring centre.
const P12_RING_WORK: u64 = (P12_RING_VERTS + 8) as u64;

struct P12V2Buffers {
    bytecode: [LsysRuleOp8; 64],           // 512 B
    sincos_rom: [i16; 256],                // 512 B
    call_stack: [u32; 16],                 // 64 B
    ring_base_stack: [u16; 32],            // 64 B
    turtle_stack: [TurtleState32; 32],     // 1,024 B
    verts: Vec<CoreVertexMl16>,            // 11,124 * 16 = 177,984 B
    indices: Vec<u16>,                     // 58,368 * 2  = 116,736 B
    verts_len: usize,
    indices_len: usize,
    hulls: [Kdop16Hull32; 20],             // 20 * 32     = 640 B
    mesh_aabbs: [[i32; 6]; 20],            // tracked during verification (in-register during emit)
    mesh_vtx_ranges: [(usize, usize); 20], // per-mesh vertex ranges for test verification
}

impl P12V2Buffers {
    fn new() -> Self {
        let mut bytecode = [LsysRuleOp8::default(); 64];
        // Compiled stackless L-system Rule 0 (3 fused super-ops + End):
        //   0: DrawBranch (leaf returns immediately when depth == 0)
        //   1: ForkChild (push turtle+ring, yaw+, pitch+, taper 28000/32768, call rule 0 @ depth-1)
        //   2: ForkChild [TAIL] (yaw-, roll+, taper 27000/32768, tail-jump rule 0 @ depth-1)
        //   3: End (pop caller frame + restore saved turtle/ring)
        let ops = [
            LsysRuleOp8 { param_q12: 4505, op: P12_OP_DRAW_BRANCH, rule_ref: 0, seg_sides: 8, flags: 0, pad: 0 },
            LsysRuleOp8 { param_q12: 18, op: P12_OP_FORK_CHILD, rule_ref: 0, seg_sides: 14, flags: 0, pad: 28000 },
            LsysRuleOp8 { param_q12: -22, op: P12_OP_FORK_CHILD, rule_ref: 0, seg_sides: 16, flags: P12_FORK_FLAG_ROLL | P12_FORK_FLAG_TAIL, pad: 27000 },
            LsysRuleOp8 { param_q12: 0, op: P12_OP_END, rule_ref: 0, seg_sides: 0, flags: 0, pad: 0 },
        ];
        for (i, &op) in ops.iter().enumerate() {
            bytecode[i] = op;
        }
        Self {
            bytecode,
            sincos_rom: p12_build_sincos_rom(),
            call_stack: [0u32; 16],
            ring_base_stack: [0u16; 32],
            turtle_stack: [TurtleState32::default(); 32],
            verts: vec![CoreVertexMl16::default(); P12_VERTS],
            indices: vec![0u16; P12_TOTAL_INDICES],
            verts_len: 0,
            indices_len: 0,
            hulls: [Kdop16Hull32::default(); 20],
            mesh_aabbs: [[0; 6]; 20],
            mesh_vtx_ranges: [(0, 0); 20],
        }
    }

    fn bytes(&self) -> u64 {
        (size_of_val(&self.bytecode)
            + size_of_val(&self.sincos_rom)
            + size_of_val(&P12_RECIP_127_Q23)
            + size_of_val(&P12_STITCH_OFF)
            + size_of_val(&P12_STITCH_MASK)
            + size_of_val(&self.call_stack)
            + size_of_val(&self.ring_base_stack)
            + size_of_val(&self.turtle_stack)
            + self.verts.capacity() * size_of::<CoreVertexMl16>()
            + self.indices.capacity() * size_of::<u16>()
            + size_of_val(&self.hulls)
            + size_of_val(&self.mesh_aabbs)
            + size_of_val(&self.mesh_vtx_ranges)) as u64
    }

    #[inline(always)]
    fn finalize_mesh_hull(hmin: &[i32; 8], hmax: &[i32; 8], max_r: i32) -> (Kdop16Hull32, [i32; 6]) {
        let e1 = max_r.wrapping_add(2);
        let e2 = ((max_r.wrapping_mul(46_341)) >> 15).wrapping_add(4);
        let e3 = ((max_r.wrapping_mul(56_756)) >> 15).wrapping_add(6);
        let ext = [e1, e1, e1, e2, e2, e2, e2, e3];
        let mut hull = Kdop16Hull32::default();
        for a in 0..8 {
            let lo = hmin[a].wrapping_sub(ext[a]);
            let hi = hmax[a].wrapping_add(ext[a]);
            hull.min_slab_q8[a] = ((lo >> 4).wrapping_sub(1)) as i16;
            hull.max_slab_q8[a] = ((hi.wrapping_add(15) >> 4).wrapping_add(1)) as i16;
        }
        let aabb = [
            hmin[0].wrapping_sub(e1),
            hmin[1].wrapping_sub(e1),
            hmin[2].wrapping_sub(e1),
            hmax[0].wrapping_add(e1),
            hmax[1].wrapping_add(e1),
            hmax[2].wrapping_add(e1),
        ];
        (hull, aabb)
    }

    /// Emits an 8-sided ring of 9 vertices into pre-sized `verts[v_len..v_len+9]` using 4-wide
    /// SoA SIMD-friendly arithmetic, antipodal symmetry, ring-guarded 1-shift `Q12->u16`
    /// quantization, branchless Q28 LUT `oct16`, and strictly conservative `0`-slack `hmin`/`hmax`.
    #[inline(always)]
    fn emit_ring(
        verts: &mut [CoreVertexMl16],
        v_len: &mut usize,
        hmin: &mut [i32; 8],
        hmax: &mut [i32; 8],
        pos_q12: [i32; 3],
        basis_q15: &[i16; 9],
        radius_q12: u16,
        v_uv: u16,
        rgba8: u32,
    ) -> u16 {
        #[inline(always)]
        fn abs_i32(v: i32) -> i32 {
            let m = v >> 31;
            (v ^ m).wrapping_sub(m)
        }

        let base = *v_len;
        *v_len = base.wrapping_add(P12_RING_VERTS);

        let r = i32::from(radius_q12);
        let rx = i32::from(basis_q15[0]);
        let ry = i32::from(basis_q15[1]);
        let rz = i32::from(basis_q15[2]);
        let ux = i32::from(basis_q15[3]);
        let uy = i32::from(basis_q15[4]);
        let uz = i32::from(basis_q15[5]);

        let px0 = pos_q12[0];
        let py0 = pos_q12[1];
        let pz0 = pos_q12[2];

        // 4-wide SoA half-ring normals (k = 0..4; antipodal k+4 = -n[k])
        let nx = [
            rx,
            (rx.wrapping_add(ux).wrapping_mul(23_170)) >> 15,
            ux,
            (ux.wrapping_sub(rx).wrapping_mul(23_170)) >> 15,
        ];
        let ny = [
            ry,
            (ry.wrapping_add(uy).wrapping_mul(23_170)) >> 15,
            uy,
            (uy.wrapping_sub(ry).wrapping_mul(23_170)) >> 15,
        ];
        let nz = [
            rz,
            (rz.wrapping_add(uz).wrapping_mul(23_170)) >> 15,
            uz,
            (uz.wrapping_sub(rz).wrapping_mul(23_170)) >> 15,
        ];

        // 4-wide L1 norm + Q28 reciprocal lookup
        let mut l1 = [0u32; 4];
        for k in 0..4 {
            l1[k] = (abs_i32(nx[k]).wrapping_add(abs_i32(ny[k])).wrapping_add(abs_i32(nz[k]))) as u32;
        }
        let inv = [
            p12_fast_recip_127_q23(l1[0]),
            p12_fast_recip_127_q23(l1[1]),
            p12_fast_recip_127_q23(l1[2]),
            p12_fast_recip_127_q23(l1[3]),
        ];

        let mut dx = [0i32; 4];
        let mut dy = [0i32; 4];
        let mut dz = [0i32; 4];
        let mut oct_p = [0u16; 4];
        let mut oct_m = [0u16; 4];
        for k in 0..4 {
            dx[k] = (nx[k].wrapping_mul(r)) >> 15;
            dy[k] = (ny[k].wrapping_mul(r)) >> 15;
            dz[k] = (nz[k].wrapping_mul(r)) >> 15;

            let u = ((nx[k].wrapping_mul(inv[k]).wrapping_add(1 << 22)) >> 23).clamp(-127, 127);
            let v = ((ny[k].wrapping_mul(inv[k]).wrapping_add(1 << 22)) >> 23).clamp(-127, 127);
            let su = (u >> 31) | 1;
            let sv = (v >> 31) | 1;
            let fu = (127i32.wrapping_sub(abs_i32(v))).wrapping_mul(su);
            let fv = (127i32.wrapping_sub(abs_i32(u))).wrapping_mul(sv);
            let neg = nz[k] >> 31;
            let qx_p = ((u & !neg) | (fu & neg)) as i8;
            let qy_p = ((v & !neg) | (fv & neg)) as i8;
            let qx_m = ((fu.wrapping_neg() & !neg) | (u.wrapping_neg() & neg)) as i8;
            let qy_m = ((fv.wrapping_neg() & !neg) | (v.wrapping_neg() & neg)) as i8;
            oct_p[k] = (qx_p as u8 as u16) | ((qy_p as u8 as u16) << 8);
            oct_m[k] = (qx_m as u8 as u16) | ((qy_m as u8 as u16) << 8);
        }

        let base_qx = px0.wrapping_sub(P12_BOX_MIN_Q12);
        let base_qy = py0.wrapping_sub(P12_BOX_MIN_Q12);
        let base_qz = pz0.wrapping_sub(P12_BOX_MIN_Q12);

        // Single ring-level unsigned range guard eliminates 24 per-vertex clamps on interior rings
        // while preserving exact [0, 131_070] clamping on boundary rings!
        let lim = 131_070i32.wrapping_sub(r.wrapping_add(r)) as u32;
        let in_bounds = ((base_qx.wrapping_sub(r) as u32) <= lim)
            & ((base_qy.wrapping_sub(r) as u32) <= lim)
            & ((base_qz.wrapping_sub(r) as u32) <= lim);
        let dst: &mut [CoreVertexMl16; P12_RING_VERTS] =
            (&mut verts[base..base + P12_RING_VERTS]).try_into().unwrap();
        if in_bounds {
            for k in 0..4 {
                dst[k] = CoreVertexMl16 {
                    pos_u16: [
                        ((base_qx.wrapping_add(dx[k]) as u32) >> 1) as u16,
                        ((base_qy.wrapping_add(dy[k]) as u32) >> 1) as u16,
                        ((base_qz.wrapping_add(dz[k]) as u32) >> 1) as u16,
                    ],
                    oct_nrm: oct_p[k],
                    uv_u16: [(k as u16) << 13, v_uv],
                    rgba8,
                };
            }
            for k in 0..4 {
                dst[k + 4] = CoreVertexMl16 {
                    pos_u16: [
                        ((base_qx.wrapping_sub(dx[k]) as u32) >> 1) as u16,
                        ((base_qy.wrapping_sub(dy[k]) as u32) >> 1) as u16,
                        ((base_qz.wrapping_sub(dz[k]) as u32) >> 1) as u16,
                    ],
                    oct_nrm: oct_m[k],
                    uv_u16: [((k + 4) as u16) << 13, v_uv],
                    rgba8,
                };
            }
        } else {
            for k in 0..4 {
                dst[k] = CoreVertexMl16 {
                    pos_u16: [
                        (base_qx.wrapping_add(dx[k]).clamp(0, 131_070) >> 1) as u16,
                        (base_qy.wrapping_add(dy[k]).clamp(0, 131_070) >> 1) as u16,
                        (base_qz.wrapping_add(dz[k]).clamp(0, 131_070) >> 1) as u16,
                    ],
                    oct_nrm: oct_p[k],
                    uv_u16: [(k as u16) << 13, v_uv],
                    rgba8,
                };
                dst[k + 4] = CoreVertexMl16 {
                    pos_u16: [
                        (base_qx.wrapping_sub(dx[k]).clamp(0, 131_070) >> 1) as u16,
                        (base_qy.wrapping_sub(dy[k]).clamp(0, 131_070) >> 1) as u16,
                        (base_qz.wrapping_sub(dz[k]).clamp(0, 131_070) >> 1) as u16,
                    ],
                    oct_nrm: oct_m[k],
                    uv_u16: [((k + 4) as u16) << 13, v_uv],
                    rgba8,
                };
            }
        }

        dst[8] = CoreVertexMl16 { uv_u16: [65_535, v_uv], ..dst[0] };

        // Vectorizable 8-axis center min/max (padded by max_r once in finalize_mesh_hull!)
        let pxy = px0.wrapping_add(py0);
        let c_proj = [
            px0,
            py0,
            pz0,
            pxy,
            px0.wrapping_sub(py0),
            px0.wrapping_add(pz0),
            py0.wrapping_add(pz0),
            pxy.wrapping_add(pz0),
        ];
        for a in 0..8 {
            hmin[a] = hmin[a].min(c_proj[a]);
            hmax[a] = hmax[a].max(c_proj[a]);
        }
        base as u16
    }

    #[inline(always)]
    fn stitch_rings(indices: &mut [u16], i_len: &mut usize, r0: u16, r1: u16) {
        let base = *i_len;
        *i_len = base.wrapping_add(48);
        let diff = r1.wrapping_sub(r0);
        let dst: &mut [u16; 48] = (&mut indices[base..base + 48]).try_into().unwrap();
        for j in 0..48 {
            dst[j] = r0
                .wrapping_add(P12_STITCH_OFF[j])
                .wrapping_add(diff & P12_STITCH_MASK[j]);
        }
    }

    fn run(&mut self) -> u64 {
        let mut v_len = 0usize;
        let mut i_len = 0usize;
        let mut work = 0u64;

        // 1. Extrude 16 stylized L-system trees (60 tapered ring-shared segments each = 960 segs)
        for tree_i in 0..P12_TREES {
            let v_start = v_len;
            let mut hmin = [i32::MAX; 8];
            let mut hmax = [i32::MIN; 8];

            let mut turtle = TurtleState32 {
                pos_q12: [0, 0, 0],
                basis_q15: [32_767, 0, 0, 0, 0, -32_767, 0, 32_767, 0], // right=+X, up=+Z, fwd=+Y
                radius_q12: 1843, // 0.45 m
            };
            let mut cur_ring = Self::emit_ring(
                &mut self.verts,
                &mut v_len,
                &mut hmin,
                &mut hmax,
                turtle.pos_q12,
                &turtle.basis_q15,
                turtle.radius_q12,
                0,
                0xFF2E_4C73,
            );
            work = work.wrapping_add(P12_RING_WORK);

            let mut tsp = 0usize;
            let mut csp = 0usize;
            let mut pc = 0usize;
            let mut depth = 5u16;
            let mut segs_emitted = 0usize;
            let yaw_tweak = (tree_i as i16).wrapping_mul(2);

            while segs_emitted < P12_TREE_SEGS {
                let op = self.bytecode[pc & 63];
                pc = pc.wrapping_add(1);
                work = work.wrapping_add(1);

                if op.op == P12_OP_DRAW_BRANCH {
                    let len = i32::from(op.param_q12);
                    turtle.pos_q12[0] = turtle.pos_q12[0].wrapping_add((i32::from(turtle.basis_q15[6]).wrapping_mul(len)) >> 15);
                    turtle.pos_q12[1] = turtle.pos_q12[1].wrapping_add((i32::from(turtle.basis_q15[7]).wrapping_mul(len)) >> 15);
                    turtle.pos_q12[2] = turtle.pos_q12[2].wrapping_add((i32::from(turtle.basis_q15[8]).wrapping_mul(len)) >> 15);
                    let next_r = ((i32::from(turtle.radius_q12).wrapping_mul(29_000)) >> 15).max(160) as u16;
                    turtle.radius_q12 = next_r;
                    let v_uv = ((segs_emitted.wrapping_add(1)) << 10).min(65_535) as u16;
                    let next_ring = Self::emit_ring(
                        &mut self.verts,
                        &mut v_len,
                        &mut hmin,
                        &mut hmax,
                        turtle.pos_q12,
                        &turtle.basis_q15,
                        turtle.radius_q12,
                        v_uv,
                        0xFF2E_4C73,
                    );
                    Self::stitch_rings(&mut self.indices, &mut i_len, cur_ring, next_ring);
                    cur_ring = next_ring;
                    segs_emitted = segs_emitted.wrapping_add(1);
                    work = work.wrapping_add(P12_RING_WORK + 48);
                    if depth == 0 {
                        if csp == 0 {
                            break;
                        }
                        csp = csp.wrapping_sub(1);
                        let frame = self.call_stack[csp];
                        pc = (frame & 0xFFFF) as usize;
                        depth = ((frame >> 16) & 0x7FFF) as u16;
                        if (frame & 0x8000_0000) != 0 && tsp > 0 {
                            tsp = tsp.wrapping_sub(1);
                            turtle = self.turtle_stack[tsp];
                            cur_ring = self.ring_base_stack[tsp];
                        }
                    }
                } else if op.op == P12_OP_FORK_CHILD {
                    if depth > 0 {
                        if (op.flags & P12_FORK_FLAG_TAIL) == 0 && tsp < 32 && csp < 16 {
                            self.turtle_stack[tsp] = turtle;
                            self.ring_base_stack[tsp] = cur_ring;
                            tsp = tsp.wrapping_add(1);
                            self.call_stack[csp] =
                                0x8000_0000u32 | ((depth as u32) << 16) | (pc as u32);
                            csp = csp.wrapping_add(1);
                        }
                        let ang = (op.param_q12.wrapping_add(yaw_tweak)) as u8;
                        p12_rotate_basis_pair(&mut turtle.basis_q15, 0, 6, ang, &self.sincos_rom);
                        if (op.flags & P12_FORK_FLAG_ROLL) == 0 {
                            p12_rotate_basis_pair(&mut turtle.basis_q15, 3, 6, op.seg_sides, &self.sincos_rom);
                        } else {
                            p12_rotate_basis_pair(&mut turtle.basis_q15, 0, 3, op.seg_sides, &self.sincos_rom);
                        }
                        turtle.radius_q12 = ((i32::from(turtle.radius_q12)
                            .wrapping_mul(i32::from(op.pad)))
                            >> 15)
                            .max(160) as u16;
                        pc = usize::from(op.rule_ref);
                        depth = depth.wrapping_sub(1);
                    }
                } else if op.op == P12_OP_END {
                    if csp == 0 {
                        break;
                    }
                    csp = csp.wrapping_sub(1);
                    let frame = self.call_stack[csp];
                    pc = (frame & 0xFFFF) as usize;
                    depth = ((frame >> 16) & 0x7FFF) as u16;
                    if (frame & 0x8000_0000) != 0 && tsp > 0 {
                        tsp = tsp.wrapping_sub(1);
                        turtle = self.turtle_stack[tsp];
                        cur_ring = self.ring_base_stack[tsp];
                    }
                }
            }

            while segs_emitted < P12_TREE_SEGS {
                turtle.pos_q12[1] = turtle.pos_q12[1].wrapping_add(2048);
                let next_ring = Self::emit_ring(
                    &mut self.verts,
                    &mut v_len,
                    &mut hmin,
                    &mut hmax,
                    turtle.pos_q12,
                    &turtle.basis_q15,
                    turtle.radius_q12,
                    65_535,
                    0xFF2E_4C73,
                );
                Self::stitch_rings(&mut self.indices, &mut i_len, cur_ring, next_ring);
                cur_ring = next_ring;
                segs_emitted = segs_emitted.wrapping_add(1);
                work = work.wrapping_add(P12_RING_WORK + 48);
            }

            let (hull, aabb) = Self::finalize_mesh_hull(&hmin, &hmax, 1843);
            self.hulls[tree_i] = hull;
            self.mesh_aabbs[tree_i] = aabb;
            self.mesh_vtx_ranges[tree_i] = (v_start, v_len);
        }

        // 2. Extrude 4 Q16.16 Catmull-Rom splines with twist-free Integer Bishop Parallel-Transport Frames
        for sp_i in 0..P12_SPLINES {
            let mesh_id = P12_TREES + sp_i;
            let v_start = v_len;
            let mut hmin = [i32::MAX; 8];
            let mut hmax = [i32::MIN; 8];

            let mut ctrl = [[0i32; 3]; 9];
            for k in 0..9 {
                let x = -12 * 4096 + (k as i32) * 3 * 4096;
                let ang = ((k * 32 + sp_i * 19) & 255) as usize;
                let y = ((sp_i as i32) * 6144 - 12_288) + (i32::from(self.sincos_rom[ang]) >> 2);
                let z = i32::from(self.sincos_rom[(ang + 64) & 255]) >> 2;
                ctrl[k] = [x, y, z];
            }

            let p0 = ctrl[0];
            let tan0 = [
                (ctrl[1][0] as i64).wrapping_sub(ctrl[0][0] as i64),
                (ctrl[1][1] as i64).wrapping_sub(ctrl[0][1] as i64),
                (ctrl[1][2] as i64).wrapping_sub(ctrl[0][2] as i64),
            ];
            let len0 = det_isqrt_u64((tan0[0] * tan0[0] + tan0[1] * tan0[1] + tan0[2] * tan0[2]) as u64).max(1) as i64;
            let mut inv_len_q30: i64 = (1i64 << 30) / len0;
            let mut fwd = [
                ((tan0[0].wrapping_mul(inv_len_q30)) >> 15).clamp(-32_767, 32_767) as i16,
                ((tan0[1].wrapping_mul(inv_len_q30)) >> 15).clamp(-32_767, 32_767) as i16,
                ((tan0[2].wrapping_mul(inv_len_q30)) >> 15).clamp(-32_767, 32_767) as i16,
            ];
            let mut normal = p12_normalize_q15(p12_cross_q15(fwd, [0, 0, 32_767]));
            let mut binorm = p12_normalize_q15(p12_cross_q15(fwd, normal));
            let mut basis = [
                normal[0], normal[1], normal[2], binorm[0], binorm[1], binorm[2], fwd[0], fwd[1],
                fwd[2],
            ];
            let rad_q12 = 1434u16; // 0.35 m
            let mut prev_ring = Self::emit_ring(
                &mut self.verts,
                &mut v_len,
                &mut hmin,
                &mut hmax,
                p0,
                &basis,
                rad_q12,
                0,
                0xFFBF_8C40,
            );
            work = work.wrapping_add(P12_RING_WORK);

            // Hoist Catmull-Rom cubic coefficients once per segment (8x fewer setups!)
            let mut step = 0usize;
            for seg in 0..8usize {
                let cp0 = ctrl[seg.saturating_sub(1)];
                let cp1 = ctrl[seg];
                let cp2 = ctrl[seg + 1];
                let cp3 = ctrl[(seg + 2).min(8)];
                let mut ca = [0i64; 3];
                let mut cb = [0i64; 3];
                let mut cc = [0i64; 3];
                let mut cd = [0i64; 3];
                for c in 0..3 {
                    let v0 = cp0[c] as i64;
                    let v1 = cp1[c] as i64;
                    let v2 = cp2[c] as i64;
                    let v3 = cp3[c] as i64;
                    ca[c] = (2 * v1) << 16;
                    cb[c] = v2.wrapping_sub(v0);
                    cc[c] = (2 * v0).wrapping_sub(5 * v1).wrapping_add(4 * v2).wrapping_sub(v3);
                    cd[c] = v0.wrapping_neg().wrapping_add(3 * v1).wrapping_sub(3 * v2).wrapping_add(v3);
                }

                for sub in 1..=8usize {
                    step = step.wrapping_add(1);
                    let t = (sub as i64) * 8192;
                    let t2 = (t.wrapping_mul(t)) >> 16;
                    let t3 = (t2.wrapping_mul(t)) >> 16;
                    let mut pos = [0i32; 3];
                    let mut tan = [0i64; 3];
                    for c in 0..3 {
                        pos[c] = (ca[c]
                            .wrapping_add(cb[c].wrapping_mul(t))
                            .wrapping_add(cc[c].wrapping_mul(t2))
                            .wrapping_add(cd[c].wrapping_mul(t3))
                            >> 17) as i32;
                        tan[c] = ((cb[c] << 16)
                            .wrapping_add((2 * cc[c]).wrapping_mul(t))
                            .wrapping_add((3 * cd[c]).wrapping_mul(t2)))
                            >> 16;
                    }
                    // Zero-division incremental Newton rsqrt update with full Q30 precision:
                    // prod_q30 = |tan|^2 * inv^2 (kept in 64-bit Q30 via split >> 15 shifts!)
                    let len2 = tan[0].wrapping_mul(tan[0])
                        .wrapping_add(tan[1].wrapping_mul(tan[1]))
                        .wrapping_add(tan[2].wrapping_mul(tan[2]));
                    let prod_q30 =
                        (((len2.wrapping_mul(inv_len_q30)) >> 15).wrapping_mul(inv_len_q30)) >> 15;
                    inv_len_q30 = (inv_len_q30.wrapping_mul((3i64 << 30).wrapping_sub(prod_q30))) >> 31;
                    let next_fwd = [
                        ((tan[0].wrapping_mul(inv_len_q30)) >> 15).clamp(-32_767, 32_767) as i16,
                        ((tan[1].wrapping_mul(inv_len_q30)) >> 15).clamp(-32_767, 32_767) as i16,
                        ((tan[2].wrapping_mul(inv_len_q30)) >> 15).clamp(-32_767, 32_767) as i16,
                    ];
                    let dot_q30 = i64::from(normal[0]).wrapping_mul(i64::from(next_fwd[0]))
                        .wrapping_add(i64::from(normal[1]).wrapping_mul(i64::from(next_fwd[1])))
                        .wrapping_add(i64::from(normal[2]).wrapping_mul(i64::from(next_fwd[2])));
                    let d_q15 = dot_q30 >> 15;
                    let pnx = i64::from(normal[0]).wrapping_sub((d_q15.wrapping_mul(i64::from(next_fwd[0]))) >> 15);
                    let pny = i64::from(normal[1]).wrapping_sub((d_q15.wrapping_mul(i64::from(next_fwd[1]))) >> 15);
                    let pnz = i64::from(normal[2]).wrapping_sub((d_q15.wrapping_mul(i64::from(next_fwd[2]))) >> 15);
                    let len2_q15 = (pnx.wrapping_mul(pnx).wrapping_add(pny.wrapping_mul(pny)).wrapping_add(pnz.wrapping_mul(pnz))) >> 15;
                    let scale_q15 = (98_304i64.wrapping_sub(len2_q15)) >> 1;
                    normal = [
                        ((pnx.wrapping_mul(scale_q15)) >> 15).clamp(-32_767, 32_767) as i16,
                        ((pny.wrapping_mul(scale_q15)) >> 15).clamp(-32_767, 32_767) as i16,
                        ((pnz.wrapping_mul(scale_q15)) >> 15).clamp(-32_767, 32_767) as i16,
                    ];
                    let cr = p12_cross_q15(next_fwd, normal);
                    binorm = [
                        (cr[0] >> 15).clamp(-32_767, 32_767) as i16,
                        (cr[1] >> 15).clamp(-32_767, 32_767) as i16,
                        (cr[2] >> 15).clamp(-32_767, 32_767) as i16,
                    ];
                    fwd = next_fwd;
                    basis = [
                        normal[0], normal[1], normal[2], binorm[0], binorm[1], binorm[2], fwd[0],
                        fwd[1], fwd[2],
                    ];
                    let v_uv = ((step << 10).min(65_535)) as u16;
                    let next_ring = Self::emit_ring(
                        &mut self.verts,
                        &mut v_len,
                        &mut hmin,
                        &mut hmax,
                        pos,
                        &basis,
                        rad_q12,
                        v_uv,
                        0xFFBF_8C40,
                    );
                    Self::stitch_rings(&mut self.indices, &mut i_len, prev_ring, next_ring);
                    prev_ring = next_ring;
                    work = work.wrapping_add(P12_RING_WORK + 48);
                }
            }

            let (hull, aabb) = Self::finalize_mesh_hull(&hmin, &hmax, i32::from(rad_q12));
            self.hulls[mesh_id] = hull;
            self.mesh_aabbs[mesh_id] = aabb;
            self.mesh_vtx_ranges[mesh_id] = (v_start, v_len);
        }

        self.verts_len = v_len;
        self.indices_len = i_len;
        work
    }

    fn digest(&self) -> u64 {
        let mut h = Fnv1a64::new();
        for v in &self.verts[..self.verts_len] {
            h.write_bytes(&v.to_le_bytes());
        }
        for &idx in &self.indices[..self.indices_len] {
            h.write_u16(idx);
        }
        for hull in &self.hulls {
            for &s in &hull.min_slab_q8 {
                h.write_u16(s as u16);
            }
            for &s in &hull.max_slab_q8 {
                h.write_u16(s as u16);
            }
        }
        h.finish()
    }
}

fn run_p12() -> KernelResult {
    let mut base_buf = P12BaselineBuffers::new();
    let mut v2_buf = P12V2Buffers::new();

    let mut base_work = 0u64;
    let mut v2_work = 0u64;

    let (base_us, v2_us, _, _) = measure_pair_us(
        2,
        7,
        || {
            let (w, d) = base_buf.run();
            base_work = w;
            d
        },
        || {
            v2_work = v2_buf.run();
            (v2_buf.verts_len as u64)
                ^ ((v2_buf.indices_len as u64) << 16)
                ^ (v2_buf.hulls[0].min_slab_q8[0] as u64)
        },
    );

    let topo_ok = base_buf.indices.len() == P12_TOTAL_INDICES
        && v2_buf.indices_len == P12_TOTAL_INDICES
        && v2_buf.indices[..v2_buf.indices_len]
            .iter()
            .all(|&i| (i as usize) < v2_buf.verts_len);

    // Verify strictly conservative 0-slack AABB + Kdop16 containment on all emitted vertices
    let mut hull_ok = true;
    for m in 0..20 {
        let (v0, v1) = v2_buf.mesh_vtx_ranges[m];
        let hull = v2_buf.hulls[m];
        let aabb = v2_buf.mesh_aabbs[m];
        for v in &v2_buf.verts[v0..v1] {
            let p = p12_dequantize_pos_q12(v.pos_u16);
            if p[0] < aabb[0] || p[0] > aabb[3]
                || p[1] < aabb[1] || p[1] > aabb[4]
                || p[2] < aabb[2] || p[2] > aabb[5]
            {
                hull_ok = false;
            }
            let projs = [
                p[0], p[1], p[2], p[0] + p[1], p[0] - p[1], p[0] + p[2], p[1] + p[2], p[0] + p[1] + p[2],
            ];
            for k in 0..8 {
                let lo = i32::from(hull.min_slab_q8[k]) * 16;
                let hi = i32::from(hull.max_slab_q8[k]) * 16;
                if projs[k] < lo || projs[k] > hi {
                    hull_ok = false;
                }
            }
        }
    }

    let base_bytes = base_buf.bytes();
    let v2_bytes = v2_buf.bytes();
    let digest = v2_buf.digest();

    KernelResult {
        id: "P12",
        name: "pcg_lsystem_spline_mesh_v2",
        subsystem: "Stage/BI2/BI3",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok: topo_ok && hull_ok,
        notes: format!(
            "tris={P12_TOTAL_TRIS}, v2_verts={} vs base_verts={}, topo_ok={topo_ok}, hull_ok={hull_ok}",
            v2_buf.verts_len,
            base_buf.verts.len()
        ),
    }
}

/// Id, name and entry point of each kernel.
pub const KERNELS: [(&str, &str, fn() -> KernelResult); 6] = [
    ("P7", "pcg_terrain_active_erosion_v2", run_p7),
    ("P8", "pcg_priority_flood_hydrology_v2", run_p8),
    ("P9", "pcg_poisson_morton_scatter_v2", run_p9),
    ("P10", "pcg_wfc_ac4_mrv_solver_v2", run_p10),
    ("P11", "pcg_cga_mstamp_settlement_v2", run_p11),
    ("P12", "pcg_lsystem_spline_mesh_v2", run_p12),
];

// ============================================================================
// Unit, Determinism, Conservation & Solvability Tests (P7–P12)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{oct16_decode_q16, oct16_encode_q16};
    use std::collections::BTreeMap;

    #[test]
    fn pcg_abi_layout_proofs() {
        check_abi_layouts();
    }

    // --- P7 Tests ---

    #[test]
    fn p7_zero_lsb_dense_parity() {
        let scene = p7_build_scene(0x5A99_0007_1007_0007);
        let (mut base, mut v2) = (P7Dense::new(), P7V2Buffers::new());
        // 48 steps are the scorecard run; the long run includes freezing and full quiescence.
        for steps in [48usize, 200, 900, 6_000] {
            base.run(&scene, steps).unwrap();
            v2.run_with_order(&scene, false, 1, steps).unwrap();
            for i in 0..P7_N {
                let want = (base.cur[0][i], base.cur[1][i], base.cur[2][i]);
                assert_eq!(v2.read_cell(i % P7_W, i / P7_W), want, "cell {i} after {steps} steps");
            }
            println!("steps {steps}: active {} frozen {}", v2.active_mask.count_ones(), v2.frozen.len());
        }
        assert_eq!(v2.active_mask.count_ones(), 0, "the terrain must fall asleep");
        assert!(!v2.frozen.is_empty(), "the road keeps its dry sediment");
    }

    #[test]
    fn p7_uniform_rain_uses_the_dense_solver_and_matches_it() {
        let mut scene = p7_build_scene(0x5A99_0007_1007_0007);
        scene.init_w.fill(2_048);
        let (mut base, mut v2) = (P7Dense::new(), P7V2Buffers::new());
        let err = v2.run_with_order(&scene, false, 1, 8);
        assert_eq!(err, Err(P7Error::DenseScratchNotAdmitted { active_tiles: 256 }));
        v2.dense = Some(Box::new(P7Dense::new()));
        // A storm that starts on 60 tiles spreads past 64 in mid-run.
        let mut storm = p7_build_scene(0x5A99_0007_1007_0007);
        for i in 0..P7_N {
            storm.init_w[i] = if i % P7_W < 40 && (64..112).contains(&(i / P7_W)) { 60_000 } else { 0 };
        }
        for sc in [&scene, &storm] {
            base.run(sc, 60).unwrap();
            v2.run_with_order(sc, false, 1, 60).unwrap();
            assert!(v2.in_dense);
            for i in 0..P7_N {
                let want = (base.cur[0][i], base.cur[1][i], base.cur[2][i]);
                assert_eq!(v2.read_cell(i % P7_W, i / P7_W), want, "cell {i}");
            }
        }
    }

    #[test]
    fn p7_exact_mass_conservation() {
        let mut scene = p7_build_scene(0x5A99_0007_1007_0007);
        let start_mass: i64 = scene
            .init_h
            .iter()
            .zip(scene.init_s.iter())
            .map(|(&h, &s)| i64::from(h) + i64::from(s))
            .sum();
        let mut v2 = P7V2Buffers::new();
        let _ = v2.run_with_order(&scene, false, 1, P7_STEPS).unwrap();
        assert_eq!(v2.total_mass_i64(), start_mass);

        // The old signed difference either wrapped to 1 or hit abs(MIN).
        // Put a cliff on a four-tile seam and compare every height and the total.
        scene.lock_bits.fill(0);
        scene.init_w.fill(0);
        scene.init_s.fill(0);
        let cell = 63 * P7_W + 63;
        let mut dense = P7Dense::new();
        for peak in [i32::MAX, 0] {
            scene.init_h.fill(i32::MIN);
            scene.init_h[cell] = peak;
            let expected_mass = scene.init_h.iter().map(|&h| i64::from(h)).sum::<i64>();
            dense.run(&scene, 8).unwrap();
            v2.run_with_order(&scene, true, 1, 8).unwrap();
            assert!(v2.h_q16[cell] < peak);
            assert_eq!(v2.h_q16, dense.cur[0]);
            assert_eq!(v2.total_mass_i64(), expected_mass);
        }

        // A one-unit deposit at MAX would destroy 2^32 units. Neither
        // candidate may be committed if any one of its cells overflows.
        scene.init_h.fill(i32::MAX);
        scene.init_s[cell] = 8;
        assert_eq!(dense.run(&scene, 1), Err(P7Error::Unrepresentable));
        assert_eq!(v2.run_with_order(&scene, false, 8, 1), Err(P7Error::Unrepresentable));
        assert_eq!(v2.read_cell(63, 63), (i32::MAX, 0, 8));
        assert_eq!(dense.cur[0][cell], i32::MAX);
        scene.init_s[cell] = -1;
        assert_eq!(dense.run(&scene, 1), Err(P7Error::InvalidInput));
        assert_eq!(v2.run_with_order(&scene, false, 8, 1), Err(P7Error::InvalidInput));
    }

    #[test]
    fn p7_bi9_lock_preservation() {
        let scene = p7_build_scene(0x5A99_0007_1007_0007);
        let mut v2 = P7V2Buffers::new();
        let _ = v2.run_with_order(&scene, false, 1, P7_STEPS).unwrap();
        let mut locked_count = 0usize;
        for i in 0..P7_N {
            if p7_is_locked(&scene.lock_bits, i) {
                locked_count += 1;
                assert_eq!(v2.h_q16[i], scene.init_h[i], "BI9 lock violated at cell {i}");
            }
        }
        assert_eq!(locked_count, 256);
    }

    #[test]
    fn p7_worker_count_order_invariance() {
        let scene = p7_build_scene(0x5A99_0007_1007_0007);
        let mut v2 = P7V2Buffers::new();
        let _ = v2.run_with_order(&scene, false, 1, P7_STEPS).unwrap();
        let d_fwd = v2.digest();
        let _ = v2.run_with_order(&scene, true, 1, P7_STEPS).unwrap();
        let d_rev = v2.digest();
        assert_eq!(d_fwd, d_rev, "forward vs reverse tile order diverged");
        for w in [2usize, 4, 8] {
            let _ = v2.run_with_order(&scene, false, w, P7_STEPS).unwrap();
            assert_eq!(d_fwd, v2.digest(), "W={w} sharded order diverged");
        }
    }

    // --- P8 Tests ---

    #[test]
    fn p8_zero_internal_sinks_and_dag() {
        let terrain = p8_build_terrain(0x5A99_0008_2008_0008);
        let mut v2 = P8V2Buffers::new();
        let _ = v2.run(&terrain);
        for i in 0..P8_N {
            if p8_is_outlet(i, &terrain.lake_outlets) {
                assert_eq!(v2.outflow[i].dir(), 8);
            } else {
                let d = v2.outflow[i].dir();
                assert!(d < 8, "internal sink at cell {i}");
                // Trace path strictly to an outlet within P8_N steps (proves cycle-free DAG!)
                let mut cur = i;
                let mut hops = 0usize;
                while !p8_is_outlet(cur, &terrain.lake_outlets) {
                    let cd = v2.outflow[cur].dir();
                    assert!(cd < 8);
                    let cx = (cur % P8_W) as isize + P8_D8_DX[cd as usize];
                    let cy = (cur / P8_W) as isize + P8_D8_DY[cd as usize];
                    let nxt = (cy as usize) * P8_W + (cx as usize);
                    assert!(v2.filled_i32[nxt] <= v2.filled_i32[cur]);
                    cur = nxt;
                    hops += 1;
                    assert!(hops <= P8_N, "cycle detected in D8 drainage");
                }
            }
        }
    }

    #[test]
    fn p8_exact_catchment_conservation() {
        let terrain = p8_build_terrain(0x5A99_0008_2008_0008);
        let mut v2 = P8V2Buffers::new();
        let _ = v2.run(&terrain);
        let outlet_sum: u64 = (0..P8_N)
            .filter(|&i| p8_is_outlet(i, &terrain.lake_outlets))
            .map(|i| u64::from(v2.dist_or_accum_u32[i]))
            .sum();
        assert_eq!(outlet_sum, P8_N as u64);
    }

    #[test]
    fn p8_filled_elevation_parity() {
        let terrain = p8_build_terrain(0x5A99_0008_2008_0008);
        let mut base = P8BaselineBuffers::new();
        let mut v2 = P8V2Buffers::new();
        let _ = base.run(&terrain);
        let _ = v2.run(&terrain);
        for i in 0..P8_N {
            assert_eq!(
                v2.filled_i32[i],
                base.filled_i32[i],
                "filled elevation mismatch at cell {i}"
            );
            assert_eq!(v2.outflow[i].dir(), base.d8[i], "outflow mismatch at cell {i}");
            assert_eq!(v2.dist_or_accum_u32[i], base.accum_u32[i], "accumulation mismatch at cell {i}");
            let sink = base.d8[i] == 8 && !p8_is_outlet(i, &terrain.lake_outlets);
            assert!(!sink, "the baseline left a sink at cell {i}");
        }
        assert_eq!(base.mismatches(&v2), 0);
    }

    #[test]
    fn p8_protected_lake_preservation() {
        let terrain = p8_build_terrain(0x5A99_0008_2008_0008);
        let mut v2 = P8V2Buffers::new();
        let _ = v2.run(&terrain);
        for &lo in &terrain.lake_outlets {
            assert_eq!(v2.outflow[lo].dir(), 8, "lake outlet {lo} was overwritten");
            assert_eq!(v2.filled_i32[lo], terrain.h_raw[lo], "lake elevation raised");
            assert!(v2.dist_or_accum_u32[lo] > 10, "lake {lo} did not collect basin drainage");
        }
    }

    #[test]
    fn p8_full_i32_q16_precision_no_12bit_truncation() {
        // Negative elevations, > 65,535 elevations, and fine low-12-bit steps (differing by 1 Q16.16 LSB!)
        // that would be destroyed by 4096-bucket 12-bit truncation.
        let w = 16usize;
        let h = 16usize;
        let lake = 8 * w + 8;
        let mut h_raw = vec![0i32; w * h];
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let dx = (x as i32 - 8).abs();
                let dy = (y as i32 - 8).abs();
                let r = dx.max(dy);
                h_raw[i] = if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                    500_000_000 // raised rim so all interior drains into central lake
                } else if r == 0 {
                    -500_000 // negative sub-sea-level sink
                } else {
                    1_048_576 + r // consecutive 1-LSB steps in low 12 bits!
                };
            }
        }
        let terrain = P8Terrain {
            w,
            h,
            h_raw,
            lake_outlets: [lake, lake],
        };
        let mut base = P8BaselineBuffers::with_dims(w, h);
        let mut v2 = P8V2Buffers::with_dims(w, h);
        let _ = base.run(&terrain);
        let _ = v2.run(&terrain);
        assert_eq!(base.mismatches(&v2), 0);
        // Every interior cell strictly 1 step closer to lake must have lower filled_i32 and flow inward
        assert_eq!(v2.filled_i32[lake], -500_000);
        assert_eq!(v2.dist_or_accum_u32[lake], 14 * 14);
    }

    #[test]
    fn p8_u32_kahn_flow_256x256_no_u16_overflow() {
        // Use 260x260 (> 256x256) so 258x258 = 66,564 interior cells (> u16::MAX = 65,535!) ALL drain into `lake2`.
        let w2 = 260usize;
        let h2 = 260usize;
        let lake2 = 130 * w2 + 130;
        let mut h_raw2 = vec![0i32; w2 * h2];
        for y in 0..h2 {
            for x in 0..w2 {
                let dist = (x as i32 - 130).abs().max((y as i32 - 130).abs());
                h_raw2[y * w2 + x] = dist * 65_536;
            }
        }
        let terrain = P8Terrain {
            w: w2,
            h: h2,
            h_raw: h_raw2,
            lake_outlets: [lake2, lake2],
        };
        let mut v2 = P8V2Buffers::with_dims(w2, h2);
        let _ = v2.run(&terrain);
        let lake_flow = v2.dist_or_accum_u32[lake2];
        assert!(
            lake_flow > u32::from(u16::MAX),
            "260x260 catchment flow {lake_flow} must exceed u16::MAX (65,535) without overflow!"
        );
        let outlet_sum: u64 = (0..(w2 * h2))
            .filter(|&i| p8_is_outlet_dims(w2, h2, i, &terrain.lake_outlets))
            .map(|i| u64::from(v2.dist_or_accum_u32[i]))
            .sum();
        assert_eq!(outlet_sum, (w2 * h2) as u64);
    }

    // --- P9 Tests ---

    const P9_SEED: u64 = 0x5A99_0009_3009_0009;

    fn p9_solved(page: [i32; 2]) -> P9V2Buffers {
        let mut v2 = P9V2Buffers::new();
        v2.load_page(page);
        v2.run_page(P9_SEED).unwrap();
        v2
    }

    fn p9_mask_of(gx: i32, gy: i32) -> [BiomeMask2; 4] {
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| p9_mask_at(2 * gx + dx, 2 * gy + dy))
    }

    /// Candidates of a global window in descending priority: the first one always wins.
    fn p9_joint_solve(x: std::ops::Range<i32>, y: std::ops::Range<i32>) -> BTreeMap<(i32, i32), HashGridCell8> {
        let key = [P9_SEED as u32, (P9_SEED >> 32) as u32];
        let mut cells = Vec::new();
        for gy in y {
            for gx in x.clone() {
                let c = p9_synth_cell_candidate(p9_mask_of(gx, gy), gx, gy, key);
                if p9_cell_state(c) == P9_STATE_UNDECIDED {
                    cells.push((std::cmp::Reverse(p9_cell_prio(c, gx, gy)), gx, gy, c));
                }
            }
        }
        cells.sort_by_key(|c| c.0);
        let mut out: BTreeMap<(i32, i32), HashGridCell8> = BTreeMap::new();
        for (_, gx, gy, c) in cells {
            let free = (-2..=2).all(|dy| {
                (-2..=2).all(|dx| out.get(&(gx + dx, gy + dy)).is_none_or(|&nb| !p9_conflicts(c, nb, [dx, dy])))
            });
            if free {
                out.insert((gx, gy), c);
            }
        }
        out
    }

    /// Accepted cells of the page in global cells.
    fn p9_accepted_cells(v2: &P9V2Buffers) -> BTreeMap<(i32, i32), HashGridCell8> {
        let mut out = BTreeMap::new();
        for y in P9_HALO..P9_HALO + P9_PAGE {
            for x in P9_HALO..P9_HALO + P9_PAGE {
                let c = v2.grid[y * P9_PAD + x];
                assert_ne!(p9_cell_state(c), P9_STATE_UNDECIDED, "undecided page cell ({x}, {y})");
                if p9_cell_state(c) == P9_STATE_ACCEPTED {
                    let open = HashGridCell8 {
                        class_state: p9_cell_class(c) | (P9_STATE_UNDECIDED << 4),
                        ..c
                    };
                    out.insert((v2.origin[0] + x as i32, v2.origin[1] + y as i32), open);
                }
            }
        }
        out
    }

    #[test]
    fn p9_exhaustive_min_radius_proof() {
        for page in [[0, 0], [1, 0], [-3, 7]] {
            let pts = p9_solved(page).output.decoded_points();
            assert!(pts.len() >= 400);
            assert!(p9_radius_holds(&pts), "a decoded pair of page {page:?} is too close");
        }
    }

    #[test]
    fn p9_mask_and_bi9_tombstone_exclusion() {
        for page in [[0, 0], [4, 0], [0, -1]] {
            let pts = p9_solved(page).output.decoded_points();
            assert!(p9_mask_holds(page, &pts), "a decoded object of page {page:?} is on a blocked sample");
        }
    }

    #[test]
    fn p9_multiclass_priority_dominance() {
        // A tree loses only against another tree.
        let v2 = p9_solved([0, 0]);
        let mut lost = 0;
        for y in P9_HALO..P9_HALO + P9_PAGE {
            for x in P9_HALO..P9_HALO + P9_PAGE {
                let c = v2.grid[y * P9_PAD + x];
                if p9_cell_class(c) != P9_CLASS_TREE || p9_cell_state(c) != P9_STATE_REJECTED {
                    continue;
                }
                lost += 1;
                let mut blockers = 0;
                for ny in y - 2..=y + 2 {
                    for nx in x - 2..=x + 2 {
                        let nb = v2.grid[ny * P9_PAD + nx];
                        let delta = [nx as i32 - x as i32, ny as i32 - y as i32];
                        if p9_cell_state(nb) == P9_STATE_ACCEPTED && p9_conflicts(c, nb, delta) {
                            blockers += usize::from(p9_cell_class(nb) == P9_CLASS_TREE);
                        }
                    }
                }
                assert!(blockers > 0, "a lower class displaced a tree");
            }
        }
        assert!(lost > 100);
    }

    #[test]
    fn p9_tiled_halo_worker_invariance() {
        // Each tile is solved alone on synchronous rounds with the exact light cone of `rounds` rounds.
        let full = p9_solved([0, 0]);
        let want = p9_accepted_cells(&full);
        let key = [P9_SEED as u32, (P9_SEED >> 32) as u32];
        let halo = 2 * full.mis_rounds_used as i32;
        for (tiles, reverse) in [(2i32, false), (2, true), (4, false), (4, true)] {
            let tile = P9_PAGE as i32 / tiles;
            let mut ids: Vec<(i32, i32)> = (0..tiles * tiles).map(|i| (i % tiles, i / tiles)).collect();
            if reverse {
                ids.reverse();
            }
            let mut got = BTreeMap::new();
            for (tx, ty) in ids {
                let w = tile + 2 * halo;
                let (gx0, gy0) = (tx * tile - halo, ty * tile - halo);
                let at = |x: i32, y: i32| (y * w + x) as usize;
                let mut cells: Vec<HashGridCell8> = (0..w * w)
                    .map(|i| (gx0 + i % w, gy0 + i / w))
                    .map(|(gx, gy)| p9_synth_cell_candidate(p9_mask_of(gx, gy), gx, gy, key))
                    .collect();
                for _ in 0..full.mis_rounds_used {
                    let old = cells.clone();
                    for y in 0..w {
                        for x in 0..w {
                            let c = old[at(x, y)];
                            if p9_cell_state(c) != P9_STATE_UNDECIDED {
                                continue;
                            }
                            let mut state = P9_STATE_ACCEPTED;
                            for (dx, dy) in (0..25).map(|i| (i % 5 - 2, i / 5 - 2)) {
                                let (nx, ny) = (x + dx, y + dy);
                                if (dx, dy) == (0, 0) || nx < 0 || ny < 0 || nx >= w || ny >= w {
                                    continue;
                                }
                                let nb = old[at(nx, ny)];
                                let st = p9_cell_state(nb);
                                if st == P9_STATE_EMPTY || st == P9_STATE_REJECTED || !p9_conflicts(c, nb, [dx, dy]) {
                                    continue;
                                }
                                if st == P9_STATE_ACCEPTED {
                                    state = P9_STATE_REJECTED;
                                    break;
                                }
                                let higher = p9_cell_prio(nb, gx0 + nx, gy0 + ny) > p9_cell_prio(c, gx0 + x, gy0 + y);
                                if higher {
                                    state = P9_STATE_UNDECIDED;
                                }
                            }
                            cells[at(x, y)].class_state = p9_cell_class(c) | (state << 4);
                        }
                    }
                }
                for y in halo..halo + tile {
                    for x in halo..halo + tile {
                        let c = cells[at(x, y)];
                        assert_ne!(p9_cell_state(c), P9_STATE_UNDECIDED);
                        if p9_cell_state(c) == P9_STATE_ACCEPTED {
                            let open = HashGridCell8 {
                                class_state: p9_cell_class(c) | (P9_STATE_UNDECIDED << 4),
                                ..c
                            };
                            got.insert((gx0 + x, gy0 + y), open);
                        }
                    }
                }
            }
            assert_eq!(got, want, "{tiles}x{tiles} tiles, reverse={reverse}");
        }
    }

    #[test]
    fn p9_adjacent_pages_match_one_joint_solve() {
        let pages = [[-1, -1], [0, -1], [1, -1], [-1, 0], [0, 0], [1, 0]];
        let p = P9_PAGE as i32;
        let joint = p9_joint_solve(-p - 48..2 * p + 48, -p - 48..p + 48);
        let mut decoded = Vec::new();
        for page in pages {
            let v2 = p9_solved(page);
            let (x0, y0) = (page[0] * p, page[1] * p);
            let want: BTreeMap<_, _> = joint
                .iter()
                .filter(|((x, y), _)| (x0..x0 + p).contains(x) && (y0..y0 + p).contains(y))
                .map(|(&k, &c)| (k, c))
                .collect();
            assert_eq!(p9_accepted_cells(&v2), want, "page {page:?}");
            for (x, y, class) in v2.output.decoded_points() {
                let wx = i64::from(page[0]) * 65_536 + i64::from(x);
                let wy = i64::from(page[1]) * 65_536 + i64::from(y);
                decoded.push((wx, wy, class));
            }
        }
        // The stated radius holds across every seam, on decoded positions.
        for (i, a) in decoded.iter().enumerate() {
            for b in &decoded[i + 1..] {
                let r = p9_class_radius_q8(a.2).max(p9_class_radius_q8(b.2));
                assert!((a.0 - b.0).pow(2) + (a.1 - b.1).pow(2) >= r * r, "{a:?} {b:?}");
            }
        }
    }

    fn p9_test_tree(prio_lo: u16) -> HashGridCell8 {
        HashGridCell8 {
            off_x_q8: 512,
            off_y_q8: 512,
            class_state: P9_CLASS_TREE | (P9_STATE_UNDECIDED << 4),
            yaw_u8: 0,
            prio_lo,
        }
    }

    #[test]
    fn p9_64bit_priority_zero_collision_and_zero_undecided_drops() {
        // 1. Cells of different pages, negative ones too, never tie.
        let cell = p9_test_tree(777);
        let ids = [(1, 0), (1 + 64, 0), (-63, 0), (1, 64), (1, -64), (0, 1)];
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                assert_ne!(p9_cell_prio(cell, a.0, a.1), p9_cell_prio(cell, b.0, b.1));
            }
        }

        // 2. A page leaves no undecided cell.
        let mut v2 = p9_solved([0, 0]);
        assert_eq!(v2.undecided_in_page(), 0);

        // 3. Adversarial 7-cell monotone conflict chain must accept 4 nodes (0,2,4,6).
        v2.grid.fill(HashGridCell8::default());
        let base = P9_HALO * P9_PAD + P9_HALO;
        for k in 0..7usize {
            // 4.0 m spacing < 6.0 m tree radius -> adjacent conflict; increasing: 6 > 5 > ... > 0
            v2.grid[base + k] = p9_test_tree((k as u16) * 100);
        }
        let _ = v2.solve_mis_to_closure(p9_solver_radius_q8(P9_CLASS_TREE));
        assert!(v2.mis_rounds_used >= 7, "7-node chain needs 7 rounds (got {})", v2.mis_rounds_used);
        for k in 0..7usize {
            let want = if (k & 1) == 0 { P9_STATE_ACCEPTED } else { P9_STATE_REJECTED };
            assert_eq!(p9_cell_state(v2.grid[base + k]), want, "node {k} wrong MIS resolution");
        }
    }

    #[test]
    fn p9_198_cell_chain_settles_completely() {
        // A serpentine of 198 cells with rising priority. A cap of 64 rounds left 136 cells undecided.
        let mut v2 = P9V2Buffers::new();
        let mut chain = Vec::new();
        let (left, right) = (4usize, P9_PAD - 5);
        let mut y = 4usize;
        let mut to_right = true;
        while chain.len() < 198 {
            let row: Vec<usize> = (left..=right).map(|x| y * P9_PAD + x).collect();
            chain.extend(if to_right { row } else { row.into_iter().rev().collect() });
            let turn = if to_right { right } else { left };
            chain.push((y + 1) * P9_PAD + turn);
            y += 2;
            to_right = !to_right;
        }
        chain.truncate(198);
        for (k, &idx) in chain.iter().enumerate() {
            v2.grid[idx] = p9_test_tree(k as u16);
        }
        let _ = v2.solve_mis_to_closure(p9_solver_radius_q8(P9_CLASS_TREE));
        assert!(v2.mis_rounds_used > 190, "rounds {}", v2.mis_rounds_used);
        assert!(v2.undecided_bits.iter().all(|&row| row == 0));
        // Highest first: a cell is accepted when no accepted cell is in conflict with it.
        let mut accepted: Vec<usize> = Vec::new();
        for &idx in chain.iter().rev() {
            let free = accepted.iter().all(|&a| {
                let delta = [(a % P9_PAD) as i32 - (idx % P9_PAD) as i32, (a / P9_PAD) as i32 - (idx / P9_PAD) as i32];
                !p9_conflicts(v2.grid[idx], v2.grid[a], delta)
            });
            let want = if free { P9_STATE_ACCEPTED } else { P9_STATE_REJECTED };
            assert_eq!(p9_cell_state(v2.grid[idx]), want);
            if free {
                accepted.push(idx);
            }
        }
    }

    #[test]
    fn p9_a_chain_past_the_halo_refuses_the_page() {
        // The chain starts outside the window: its answer depends on cells this page cannot see.
        let mut v2 = P9V2Buffers::new();
        let row = P9_HALO + 5;
        for x in 0..=P9_HALO + 3 {
            v2.grid[row * P9_PAD + x] = p9_test_tree(5_000 - x as u16);
        }
        let _ = v2.solve_mis_to_closure(p9_solver_radius_q8(P9_CLASS_TREE));
        assert_eq!(v2.undecided_in_page(), 4);
        // One cell less and the chain is complete.
        v2.grid[row * P9_PAD + 2] = HashGridCell8::default();
        let _ = v2.solve_mis_to_closure(p9_solver_radius_q8(P9_CLASS_TREE));
        assert_eq!(v2.undecided_in_page(), 0);
    }

    #[test]
    fn p9_halo_covers_a_wide_area() {
        // 121 pages around the origin: none is refused at P9_R_MAX.
        let mut v2 = P9V2Buffers::new();
        for i in 0..121 {
            let page = [i % 11 - 5, i / 11 - 5];
            v2.load_page(page);
            assert!(v2.run_page(P9_SEED).is_ok(), "page {page:?}");
        }
    }

    #[test]
    fn p9_exact_tree_cluster_exact40_precision_and_tombstone() {
        let v2 = p9_solved([0, 0]);
        assert!(v2.trees_decode_exactly());
        let trees: u32 = v2.output.clusters.iter().map(|c| c.alive_mask.count_ones()).sum();
        assert_eq!(trees as usize, v2.output.tree_sort_buf.len());

        // Verify alive_mask tombstone kills ONLY the targeted tree while keeping siblings intact
        let mut c0 = v2.output.clusters[0];
        let before_mask = c0.alive_mask;
        let first_slot = before_mask.trailing_zeros() as usize;
        assert!(c0.unpack_slot_q8(first_slot).is_some());
        c0.kill_slot(first_slot);
        assert!(c0.unpack_slot_q8(first_slot).is_none());
        assert_eq!(c0.alive_mask.count_ones() + 1, before_mask.count_ones());
    }

    #[test]
    fn p9_hero_landmark_gt_8m_exclusion_radius() {
        let mut v2 = P9V2Buffers::new();
        // Place a 16.0 m HeroLandmark and a Tree 12.0 m away (3 cells = 12 m > ±2 cells!)
        let lm_idx = (P9_PAD / 2) * P9_PAD + P9_PAD / 2;
        let tree_idx = lm_idx + 3; // 12 m east
        v2.grid[lm_idx] = HashGridCell8 {
            class_state: P9_CLASS_HERO_LANDMARK | (P9_STATE_UNDECIDED << 4),
            ..p9_test_tree(1)
        };
        v2.grid[tree_idx] = p9_test_tree(65_000);
        let _ = v2.solve_mis_to_closure(p9_solver_radius_q8(P9_CLASS_HERO_LANDMARK));
        assert_eq!(p9_cell_state(v2.grid[lm_idx]), P9_STATE_ACCEPTED);
        assert_eq!(
            p9_cell_state(v2.grid[tree_idx]),
            P9_STATE_REJECTED,
            "16 m HeroLandmark halo must reject tree at 12 m (> 8 m old ±2 limit!)"
        );
    }

    #[test]
    fn p9_grid_dart_baseline_is_valid_and_equals_the_full_scan() {
        let mut base = P9BaselineBuffers::new([0, 0]);
        base.run(P9_SEED).unwrap();
        let pts = base.points();
        assert!(p9_radius_holds(&pts) && p9_mask_holds([0, 0], &pts));
        // Every dart against every accepted point gives the same list: the grid drops no neighbour.
        let key = [P9_SEED as u32, (P9_SEED >> 32) as u32];
        let mut scan: Vec<(u16, u16, u8)> = Vec::new();
        for dart in 0..P9_DARTS {
            let r = philox4x32_10([dart, 0xDA47, 0, 9], key);
            let pt = ((r[0] & 0xFFFF) as u16, (r[1] & 0xFFFF) as u16, p9_pick_class(r[2] % 100));
            let free = scan.iter().all(|&q| p9_radius_holds(&[pt, q]));
            if p9_mask_holds([0, 0], &[pt]) && free {
                scan.push(pt);
            }
        }
        assert_eq!(pts, scan);
    }

    #[test]
    fn p9_ml_zone_gate_merges_or_refuses_a_sparse_forest() {
        let cluster = |i: usize, fill: u32| TreeClusterExact40 {
            anchor_x_q2: i as u16,
            alive_mask: ((1u32 << fill) - 1) as u16,
            ..Default::default()
        };
        let mut cards = Vec::new();
        // Full fill: 50,000 trees in 3,125 clusters = 125,000 B.
        let mut full: Vec<_> = (0..3_125).map(|i| cluster(i, 16)).collect();
        let report = p9_fit_ml_zone(1, &mut full, 0, [0, 0], &mut cards).unwrap();
        assert_eq!((report.clusters, report.trees, report.carded), (3_125, 50_000, 0));
        // The fill of this kernel, about 4 trees per cluster: the farthest clusters become cards.
        let mut sparse: Vec<_> = (0..12_500).map(|i| cluster(i, 4)).collect();
        let report = p9_fit_ml_zone(2, &mut sparse, 100, [0, 0], &mut cards).unwrap();
        assert_eq!((report.clusters, report.carded, cards.len()), (3_359, 9_141, 9_141));
        assert_eq!((report.mean_fill(), report.overflow_trees), (4.0, 100));
        assert!(40 * sparse.len() + 800 <= P9_ML_ZONE_BYTES);
        let nearest_card = cards.iter().map(|c| c.anchor_x_q2).min();
        assert!(nearest_card > sparse.iter().map(|c| c.anchor_x_q2).max());
        // Dense clusters are not merged: this zone fails, is named, and is left as it was.
        let mut dense: Vec<_> = (0..4_000).map(|i| cluster(i, if i < 100 { 3 } else { 15 })).collect();
        let before = dense.clone();
        let err = p9_fit_ml_zone(77, &mut dense, 0, [0, 0], &mut cards);
        assert_eq!(err, Err(P9Error::ZoneOverBudget { zone: 77, bytes: 156_000 }));
        assert!(dense == before && cards.len() == 9_141);
    }

    // --- P10 Tests ---

    const P10_SEED: u64 = 0x5A99_0010_4010_0010;

    #[test]
    fn p10_full_width_seeds_pin_the_mathematical_remainder() {
        for seed in [0, u64::from(u32::MAX), u64::MAX - 2, u64::MAX] {
            for f in [0, 1, 7, u32::MAX] {
                let x = 4 + ((u128::from(seed) + 3 * u128::from(f)) % 6) as usize;
                let y = 8 + ((u128::from(seed >> 8) + 2 * u128::from(f)) % 5) as usize;
                assert_eq!(p10_pins(seed, f)[1], y * P10_W + x);
            }
        }
        let rom = p10_build_ruleset();
        let mut scratch = WfcOffStepScratch::new_boxed();
        let mut out = [WfcCellOut16::default(); P10_N];
        for f in 0..P10_FLOORS as u32 {
            scratch.solve_floor(&rom, u64::MAX, f, f == 7, &mut out, u32::MAX);
            let pins = p10_pins(u64::MAX, f);
            assert!(p10_legal(&rom, &out) && scratch.verify_bt2_connectivity(&rom, pins, &mut 0));
            assert_eq!(out[pins[1]].tile_id as usize, P10_TILE_KEY);
            assert!(out.iter().all(|c| c.commit_tick_lo == u32::MAX));
        }
    }

    #[test]
    fn p10_wire_cell_follows_the_idl_row() {
        // luau_api_idl.toml, WfcCellOut16: cx, cy, cz, tile_id, rot_q90, flags, biome_or_zone, commit_tick_lo
        let cell = WfcCellOut16 {
            cx: 0x0201,
            cy: 0x0403,
            cz: 0x0605,
            tile_id: 0x0807,
            rot_q90: 0x09,
            flags: 0x0A,
            biome_or_zone: 0x0C0B,
            commit_tick_lo: 0x100F_0E0D,
        };
        assert_eq!(cell.to_le_bytes(), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        assert_eq!((size_of::<WfcCellOut16>(), align_of::<WfcCellOut16>()), (16, 16));

        let rom = p10_build_ruleset();
        let mut out = [WfcCellOut16::default(); P10_N];
        WfcOffStepScratch::new_boxed().solve_floor(&rom, P10_SEED, 2, false, &mut out, 77);
        let [entrance, key_cell, lock_cell, exit_cell] = p10_pins(P10_SEED, 2);
        for (c, cell) in out.iter().enumerate() {
            assert_eq!((usize::from(cell.cx), usize::from(cell.cy), cell.cz), (c % P10_W, c / P10_W, 0));
            assert_eq!(cell.commit_tick_lo, 77);
            let role = rom.protos[usize::from(cell.tile_id)].role_flags;
            assert_eq!(cell.flags >> P10_CELL_ROLE_SHIFT, role);
            let pinned = [entrance, key_cell, lock_cell, exit_cell].contains(&c);
            assert_eq!(cell.flags & P10_CELL_PINNED != 0, pinned);
            let open = rom.protos[usize::from(cell.tile_id)].exits_mask != 0;
            assert_eq!(cell.flags & P10_CELL_CONNECTED != 0, open);
        }
    }

    #[test]
    fn p10_directional_socket_legality() {
        let rom = p10_build_ruleset();
        let mut scratch = WfcOffStepScratch::new_boxed();
        let mut out = [WfcCellOut16::default(); P10_N];
        for f in 0..P10_FLOORS as u32 {
            let floor = scratch.solve_floor(&rom, P10_SEED, f, f == 7, &mut out, f);
            assert!(!floor.used_fallback, "floor {f} fell back to ROM template instead of WFC solve");
            for c in 0..P10_N {
                let tu = out[c].tile_id as usize;
                for d in 0..4 {
                    if let Some(nb) = p10_neighbor(c, d) {
                        let tv = out[nb].tile_id as usize;
                        assert_ne!(
                            rom.compat[d][tu] & (1u64 << tv),
                            0,
                            "illegal socket edge on floor {f} cell {c} dir {d}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn p10_bt2_solvability_and_connectivity() {
        let rom = p10_build_ruleset();
        let mut scratch = WfcOffStepScratch::new_boxed();
        let mut out = [WfcCellOut16::default(); P10_N];
        for f in 0..P10_FLOORS as u32 {
            let floor = scratch.solve_floor(&rom, P10_SEED, f, f == 7, &mut out, f);
            assert!(!floor.used_fallback, "floor {f} used ROM fallback instead of live WFC solve");
            assert!(
                scratch.verify_bt2_connectivity(&rom, p10_pins(P10_SEED, f), &mut 0),
                "BT2-LW-BFS failed on floor {f}"
            );
        }
    }

    #[test]
    fn p10_fallback_floor_is_legal_and_connected() {
        let rom = p10_build_ruleset();
        let mut scratch = WfcOffStepScratch::new_boxed();
        let mut out = [WfcCellOut16::default(); P10_N];
        for seed in 0..64u64 {
            let pins = p10_pins(seed * 0x0101, 0);
            scratch.write_rom_fallback_floor(&rom, pins, &mut out, 1);
            assert!(p10_legal(&rom, &out), "seed {seed}");
            assert!(scratch.verify_bt2_connectivity(&rom, pins, &mut 0), "seed {seed}");
        }
    }

    #[test]
    fn p10_baseline_solves_the_same_floors() {
        let rom = p10_build_ruleset();
        let mut base = WfcBaselineBuffers::new(&rom);
        let mut backtracks = 0;
        for f in 0..P10_FLOORS as u32 {
            let (work, tries, _) = base.run_floor(&rom, P10_SEED, f, f == 7, f).expect("a floor within 8 seeds");
            assert!(work > 0 && p10_legal(&rom, &base.out), "floor {f}");
            backtracks += tries;
            let pins = p10_pins(P10_SEED, f);
            let tiles = pins.map(|c| usize::from(base.out[c].tile_id));
            assert_eq!(tiles, [P10_TILE_ENTRANCE, P10_TILE_KEY, P10_TILE_LOCK, P10_TILE_EXIT]);
            // The bit-parallel check of v2 agrees with the plain search of the baseline.
            let mut scratch = WfcOffStepScratch::new_boxed();
            for c in 0..P10_N {
                scratch.domain[c] = 1u64 << base.out[c].tile_id;
            }
            assert!(scratch.verify_bt2_connectivity(&rom, pins, &mut 0));
        }
        assert!(backtracks >= 1, "the decoy tile must cost the baseline a backtrack as well");
    }

    #[test]
    fn p10_conflict_backtrack_verified() {
        let rom = p10_build_ruleset();
        let mut scratch = WfcOffStepScratch::new_boxed();
        let mut out = [WfcCellOut16::default(); P10_N];
        let floor = scratch.solve_floor(&rom, P10_SEED, 7, true, &mut out, 107);
        assert!(!floor.used_fallback, "adversarial floor 7 used ROM fallback");
        assert!(floor.backtracks >= 1, "expected >= 1 backtrack, got {}", floor.backtracks);
        assert_eq!(floor.restarts, 0, "expected 0 full restarts on adversarial seed");
    }

    #[test]
    fn p10_repeat_solve_determinism() {
        // The same (seed, floor, commit tick) in fresh scratch memory gives the same cells.
        let rom = p10_build_ruleset();
        let commit_tick = 10_240u32 + 4;
        let pinned_seed = 0x5A99_0010_C011_0010;
        let mut out = [[WfcCellOut16::default(); P10_N]; 2];
        for cells in &mut out {
            let mut scratch = WfcOffStepScratch::new_boxed();
            assert!(!scratch.solve_floor(&rom, pinned_seed, 3, false, cells, commit_tick).used_fallback);
        }
        assert_eq!(out[0], out[1], "a repeated solve diverged on WfcCellOut16");
        assert_eq!(out[0][0].commit_tick_lo, commit_tick);
    }

    // --- P11 Tests ---

    const P11_SEED: u64 = 0x5A99_0011_5011_0011;

    #[test]
    fn p11_full_width_seeds_preserve_the_eight_template_cycle() {
        let mut base = P11BaselineBuffers::new();
        let mut v2 = P11V2Buffers::new();
        for seed in u64::MAX - 7..=u64::MAX {
            base.run(seed);
            v2.run(seed).unwrap();
            assert!(p11_same_placements(&base, &v2) && v2.is_consistent());
            assert_eq!(v2.zone_tile.as_slice(), base.zone_tiles());
            let digest = v2.digest();
            v2.run(seed % 8).unwrap();
            assert_eq!(v2.digest(), digest);
        }
    }

    fn p11_root(v2: &mut P11V2Buffers, idx: usize, page_ref: u16, offset_cm: [i16; 3], yaw: u16) {
        v2.mstamps[idx] = CompactMstamp16 {
            placement_id: idx as u32,
            template_id: 0,
            page_ref,
            offset_or_parent: offset_cm,
            yaw_flags: P11_FLAG_ALIVE | yaw,
        };
        let pose = v2.resolve(idx).unwrap().0;
        let tile = v2.tile_of(idx, pose);
        v2.stamp(tile, 0, 1);
        if let Some(t) = tile {
            p11_set_slot(&mut v2.slot_grid, t, Some(idx));
        }
    }

    /// Tiles that the zone stamp of a placement touches.
    fn p11_stamp_work(v2: &P11V2Buffers, idx: usize) -> u64 {
        let tile = v2.tile_of(idx, v2.resolve(idx).unwrap().0).unwrap();
        let (x, y) = (tile % P11_TILES_W, tile / P11_TILES_W);
        (0..P11_TILES)
            .filter(|t| {
                let (dx, dy) = ((t % P11_TILES_W).abs_diff(x), (t / P11_TILES_W).abs_diff(y));
                dx <= 2 && dy <= 2 && dx + dy < 4
            })
            .count() as u64
    }

    #[test]
    fn p11_exact_lot_area_conservation() {
        let run = P11V2Buffers::new().run(P11_SEED).unwrap();
        assert!(run.block_area_q24 > 0);
        assert_eq!(run.lot_area_q24, run.block_area_q24, "Hamilton CGA split leaked sub-mm lot area");
    }

    #[test]
    fn p11_zone_tile4_parity_and_zero_drift() {
        let mut base = P11BaselineBuffers::new();
        let mut v2 = P11V2Buffers::new();
        let _ = base.run(P11_SEED);
        let _ = v2.run(P11_SEED).unwrap();
        // Exact cross-path ZoneTile4 parity vs full-rebuild f32 baseline across all 256 tiles!
        for (i, expected) in base.zone_tiles().iter().enumerate() {
            assert_eq!(v2.zone_tile[i], *expected, "cross-path ZoneTile4 mismatch at tile {i}");
        }
        let pre_acc = v2.zone_accum;
        let pre_tile = v2.zone_tile;

        // Saturate a dense city-center tile well above +127 by building 20 markets, then demolish all 20
        let market_emit = p11_template_emission(0);
        for _ in 0..20 {
            p11_apply_zone_stamp(&mut v2.zone_accum, &mut v2.zone_tile, 8, 8, market_emit, 1);
        }
        assert_eq!(v2.zone_tile[8 * P11_TILES_W + 8].trade_access_i8, 127);
        assert!(v2.zone_accum[8 * P11_TILES_W + 8].trade_access > 127);

        for _ in 0..20 {
            p11_apply_zone_stamp(&mut v2.zone_accum, &mut v2.zone_tile, 8, 8, market_emit, -1);
        }
        assert_eq!(v2.zone_accum, pre_acc, "ZoneAccum8 drifted after build+demolish");
        assert_eq!(v2.zone_tile, pre_tile, "ZoneTile4 drifted after saturated build+demolish");

        // 400 watchtowers on one tile leave the i16 range; removing them still restores every sum
        let mut acc = [ZoneAccum8::default(); P11_TILES];
        for sign in [1, -1] {
            for _ in 0..400 {
                p11_apply_zone_stamp(&mut acc, &mut v2.zone_tile, 8, 8, p11_template_emission(1), sign);
            }
        }
        assert_eq!(acc, [ZoneAccum8::default(); P11_TILES]);
    }

    /// Everything of a settlement that an edit can change.
    fn p11_state(v2: &P11V2Buffers) -> (u64, [ZoneAccum8; P11_TILES], Vec<u16>, u128) {
        (v2.digest(), v2.zone_accum, v2.first_child.iter().chain(v2.next_sibling.iter()).copied().collect(), v2.free_roots)
    }

    #[test]
    fn p11_a_placement_that_leaves_i16_is_refused() {
        const FULL: Result<bool, &str> = Err("a zone sum would leave i16");
        let (tower, shrine) = (P11_ANNEX | 1, P11_ANNEX | 6);
        let mut v2 = P11V2Buffers::new();
        // A watchtower (template kind 1) adds 88 civic safety to its own tile and the market under it 24. 372 watchtowers
        // give 32,760, and one more would leave i16.
        p11_root(&mut v2, 0, 0, [800, 0, 800], 0);
        let own = v2.tile_of(0, v2.resolve(0).unwrap().0).unwrap();
        let mut built = 0;
        let refused = loop {
            let next = built + 1;
            let before = p11_state(&v2);
            match v2.snap_or_auto_reanchor(next, 0, P11_SOCK_ROOF, P11_SOCK_BASE, tower) {
                Ok(crosses) => assert!(!crosses),
                Err(e) => {
                    assert_eq!(p11_state(&v2), before, "a refused placement changes nothing");
                    break Err(e);
                }
            }
            built = next;
        };
        assert_eq!((refused, built), (FULL, (32_767 - 24) / 88));
        let civic = |v2: &P11V2Buffers| v2.zone_accum[own].civic_safety;
        assert_eq!(i32::from(civic(&v2)), 24 + 88 * built as i32);
        assert!(v2.is_consistent());

        // A new template counts net of the old one, and a refused one changes nothing.
        let before = p11_state(&v2);
        assert!(v2.rebuild(1, tower).is_ok());
        assert_eq!(p11_state(&v2), before);
        assert!(v2.rebuild(1, shrine).is_ok()); // 22 becomes 10
        assert!(v2.snap_or_auto_reanchor(built + 1, 0, P11_SOCK_ROOF, P11_SOCK_BASE, shrine).is_ok());
        let before = p11_state(&v2);
        assert_eq!(v2.rebuild(1, tower).err(), refused.err());
        assert_eq!(p11_state(&v2), before);

        // A demolition is never refused, and it makes room again.
        assert!(v2.demolish_with_reanchor(built + 1).is_ok());
        assert!(v2.rebuild(1, tower).is_ok());
        for k in 1..=built {
            v2.demolish_with_reanchor(k).unwrap();
        }
        assert_eq!(civic(&v2), 24);
        assert!(v2.is_consistent());

        // The lower end of i16 is checked as well, and a moved placement leaves its old tile first.
        let mut low = [ZoneAccum8::default(); P11_TILES];
        low[own].pollution = i16::MIN + 8;
        let emit = p11_template_emission(0).map(i32::from); // -2 pollution, -8 on its own tile
        assert!(p11_zone_check(&low, (Some(own), emit), None).is_ok());
        low[own].pollution -= 1;
        assert!(p11_zone_check(&low, (Some(own), emit), None).is_err());
        assert!(p11_zone_check(&low, (Some(own), emit), Some((own, emit))).is_ok());
    }

    #[test]
    fn p11_the_cook_refuses_emissions_that_a_removal_could_wrap() {
        // Why: with +100 and -100 on one channel, taking the -100 away wraps the sum, and the check then lets more in.
        let (up, down) = ([100i16, 0, 0, 0], [-100i16, 0, 0, 0]);
        let mut acc = [ZoneAccum8::default(); P11_TILES];
        let mut tiles = [ZoneTile4::default(); P11_TILES];
        let own = 8 * P11_TILES_W + 8;
        let place = |acc: &[ZoneAccum8; P11_TILES], e: [i16; 4]| p11_zone_check(acc, (Some(own), e.map(i32::from)), None);
        assert!(place(&acc, down).is_ok());
        p11_apply_zone_stamp(&mut acc, &mut tiles, 8, 8, down, 1);
        let mut rows = 1;
        while place(&acc, up).is_ok() {
            p11_apply_zone_stamp(&mut acc, &mut tiles, 8, 8, up, 1);
            rows += 1;
        }
        assert_eq!((rows, acc[own].trade_access), (83, 32_400));
        p11_apply_zone_stamp(&mut acc, &mut tiles, 8, 8, down, -1);
        assert_eq!((acc[own].trade_access, tiles[own].trade_access_i8), (-32_736, -127));
        assert!(place(&acc, up).is_ok(), "the check cannot see it");
        // So the cook refuses such a table, on any channel.
        assert!(!p11_cook_emissions(&[up, down]));
        for k in 0..4 {
            let one = |v: i16| { let mut e = [0i16; 4]; e[k] = v; e };
            assert!(p11_cook_emissions(&[one(15), one(-16)]), "channel {k}");
            assert!(!p11_cook_emissions(&[one(16), one(-1)]) && !p11_cook_emissions(&[one(1), one(-17)]), "channel {k}");
            // One sign only: the check at the placement is enough.
            assert!(p11_cook_emissions(&[one(100), one(0)]) && p11_cook_emissions(&[one(-100)]), "channel {k}");
        }
        // All rows at both limits stay inside i16.
        assert_eq!((15 * 4 * P11_MSTAMPS as i32, -16 * 4 * P11_MSTAMPS as i32), (30_720, i32::from(i16::MIN)));
        assert!(p11_cook_emissions(&P11_EMISSIONS));
    }

    /// D29's rule for more than 512 live rows: with `add`, the positive emissions alone and the negative ones alone
    /// stay inside `i16` on every tile. Then every subset of the rows does, so no removal can wrap a sum.
    fn p11_each_sign_fits(rows: &[(usize, u16)], add: (usize, u16)) -> bool {
        (0..P11_TILES).all(|t| {
            let (mut up, mut down) = ([0i32; 4], [0i32; 4]);
            for &(tile, template) in rows.iter().chain([&add]) {
                let w = p11_zone_weight(tile % P11_TILES_W, tile / P11_TILES_W, t % P11_TILES_W, t / P11_TILES_W);
                for (k, e) in p11_template_emission(template).into_iter().enumerate() {
                    if e > 0 { up[k] += w * i32::from(e) } else { down[k] += w * i32::from(e) }
                }
            }
            up.iter().all(|&v| v <= i32::from(i16::MAX)) && down.iter().all(|&v| v >= i32::from(i16::MIN))
        })
    }

    #[test]
    fn p11_more_than_512_rows_need_the_sum_of_each_sign() {
        // The present templates on one tile of a settlement with 4,096 rows: 100 shrines (-6 pollution), then as many
        // smithies (+14) as go in. Then the shrines are demolished.
        let own = 8 * P11_TILES_W + 8;
        let run = |each_sign: bool| {
            let mut acc = [ZoneAccum8::default(); P11_TILES];
            let mut tiles = [ZoneTile4::default(); P11_TILES];
            let mut rows = vec![(own, 6u16); 100];
            for _ in 0..100 { p11_apply_zone_stamp(&mut acc, &mut tiles, 8, 8, p11_template_emission(6), 1); }
            let smithy = p11_template_emission(2);
            while p11_zone_check(&acc, (Some(own), smithy.map(i32::from)), None).is_ok()
                && (!each_sign || rows.len() < P11_MSTAMPS || p11_each_sign_fits(&rows, (own, 2)))
            {
                p11_apply_zone_stamp(&mut acc, &mut tiles, 8, 8, smithy, 1);
                rows.push((own, 2));
            }
            for _ in 0..100 { p11_apply_zone_stamp(&mut acc, &mut tiles, 8, 8, p11_template_emission(6), -1); }
            let smithies = rows.len() - 100;
            (smithies, i32::from(acc[own].pollution) == 56 * smithies as i32)
        };
        assert_eq!(run(false), (627, false), "the check of the stored sums alone");
        assert_eq!(run(true), (585, true));
    }

    #[test]
    fn p11_turns_are_exact_enough() {
        const ONE: i64 = 1 << 30;
        for yaw in 0..4096u16 {
            let (s, c) = p11_turn_q30(yaw);
            assert!((s * s + c * c - ONE * ONE).abs() < 32 * ONE, "yaw {yaw} is off the unit circle");
            let (s2, c2) = p11_turn_q30((yaw + 1024) & P11_YAW_MASK);
            assert_eq!((s2, c2), (c, -s));
        }
        assert_eq!(p11_turn_q30(0), (0, ONE));
        let (s, c) = p11_turn_q30(512);
        assert!((s - 759_250_125).abs() <= 8 && (c - 759_250_125).abs() <= 8); // sqrt(1/2)
    }

    #[test]
    fn p11_socket_chained_demolition_reanchor() {
        // Chain 0 -> 1 -> 2 -> 3 -> 4 on sockets off the centimetre grid, turned by 45 degrees.
        let mut v2 = P11V2Buffers::new();
        p11_root(&mut v2, 0, 0, [2_345, 17, -4_321], 512);
        for (d, (ps, cs)) in [(4u8, 5u8), (5, 4), (4, 1), (2, 5)].into_iter().enumerate() {
            assert_eq!(v2.snap_or_auto_reanchor(d + 1, d, ps, cs, d as u16), Ok(false));
        }
        let before: Vec<_> = (1..=4).map(|i| v2.resolve(i).expect("valid chain").0).collect();
        // The first child sits where neither a centimetre nor a right angle can describe it.
        assert_ne!(before[0].pos_q12.map(|q| p11_cm_to_q12(p11_q12_to_cm(q))), before[0].pos_q12);
        assert_eq!(before[0].yaw, 512 + 512 + 1);
        // Demolishing every parent in turn moves nothing by a single unit.
        for dead in 0..4usize {
            v2.demolish_with_reanchor(dead).unwrap();
            assert!(!v2.is_alive(dead));
            assert_eq!(v2.link_of(dead + 1), None);
            for i in dead + 1..=4 {
                assert_eq!(v2.resolve(i).unwrap().0, before[i - 1], "transform drift at placement {i}");
            }
            assert_eq!(v2.free_exact_roots(), P11_EXACT_ROOTS - 1, "the record of the parent is reused");
            assert!(v2.is_consistent());
        }
    }

    #[test]
    fn p11_placement_flags_have_the_bits_of_d29() {
        let mut v2 = P11V2Buffers::new();
        p11_root(&mut v2, 0, 0, [2_345, 17, -4_321], 512);
        v2.snap_or_auto_reanchor(1, 0, 4, 5, 9).unwrap();
        assert_eq!(v2.mstamps[0].yaw_flags, 0x1200, "yaw 512, alive");
        let yaw = v2.resolve(1).unwrap().0.yaw;
        assert_ne!(yaw, 0);
        assert_eq!(v2.mstamps[1].yaw_flags, 0x3000 | yaw, "alive and chained, with its yaw on the page");
        v2.demolish_with_reanchor(0).unwrap();
        assert_eq!(v2.mstamps[0].yaw_flags, 0x0200);
        assert_eq!(v2.mstamps[1].yaw_flags, 0x5000 | yaw, "alive, exact root");
    }

    #[test]
    fn p11_demolition_is_refused_when_no_exact_root_is_free() {
        let mut v2 = P11V2Buffers::new();
        p11_root(&mut v2, 0, 0, [0, 0, 0], 0);
        p11_root(&mut v2, 200, 0, [3_000, 0, 0], 0);
        for i in 1..=P11_EXACT_ROOTS {
            v2.snap_or_auto_reanchor(i, 0, 4, 5, 9).unwrap();
        }
        v2.snap_or_auto_reanchor(201, 200, 4, 5, 9).unwrap();
        assert!(v2.demolish_with_reanchor(0).is_ok());
        assert_eq!(v2.free_exact_roots(), 0);
        // Placement 201 would need record 129.
        let (rows, digest) = (v2.mstamps, v2.digest());
        assert_eq!(v2.demolish_with_reanchor(200), Err("no exact-root record is free"));
        assert!(v2.mstamps == rows && v2.digest() == digest && v2.is_consistent());
        // One exact root goes, and the edit is possible.
        v2.demolish_with_reanchor(7).unwrap();
        let at = v2.resolve(201).unwrap().0;
        v2.demolish_with_reanchor(200).unwrap();
        assert_eq!(v2.resolve(201).unwrap().0, at);
        assert!(v2.is_consistent());
    }

    #[test]
    fn p11_chain_depth16_cycle_and_cross_page_reanchor() {
        let mut v2 = P11V2Buffers::new();
        v2.pages[..2].copy_from_slice(&[[0, 0, 0], [1, 0, 0]]);
        v2.page_count = 2;
        // 1. Build exact depth-16 chain (0 root -> 1..=16): depth 16 MUST succeed, depth 17 MUST fail!
        p11_root(&mut v2, 0, 1, [1_000, 0, 1_000], 0);
        for d in 1..=P11_MAX_SNAP_CHAIN_DEPTH {
            let reanchored = v2
                .snap_or_auto_reanchor(d, d - 1, 2, P11_SOCK_BASE, (d & 7) as u16)
                .expect("depth <= 16 must succeed");
            assert!(!reanchored, "same-page snap should remain SOCKET_CHAINED");
        }
        let (top, depth) = v2.resolve(P11_MAX_SNAP_CHAIN_DEPTH).unwrap();
        assert_eq!(depth, P11_MAX_SNAP_CHAIN_DEPTH);
        assert_eq!(top.pos_q12, [26 * P11_M, 128 * P11_M, 26 * P11_M]);
        assert_eq!(
            v2.snap_or_auto_reanchor(17, P11_MAX_SNAP_CHAIN_DEPTH, 2, P11_SOCK_BASE, 0),
            Err("MAX_SNAP_CHAIN_DEPTH=16 exceeded")
        );
        // An ancestor cannot hang from its own descendant.
        assert!(v2.snap_or_auto_reanchor(3, 9, 2, P11_SOCK_BASE, 0).is_err());

        // 2. Cycle rejection: force 20 -> 21 -> 20 cycle and verify resolve returns None + snap rejects
        for (i, parent) in [(20usize, 21i16), (21, 20)] {
            v2.mstamps[i] = CompactMstamp16 {
                placement_id: i as u32,
                template_id: 1,
                page_ref: 1,
                offset_or_parent: [parent, 0, 0x0102],
                yaw_flags: P11_FLAG_ALIVE | P11_FLAG_SOCKET_CHAINED,
            };
        }
        assert_eq!(v2.resolve(20), None, "cycle must return None");
        assert!(v2.snap_or_auto_reanchor(22, 20, 2, P11_SOCK_BASE, 0).is_err());

        // 3. 512 m cross-page auto-re-anchor (D29 §3): parent 3 m before the east edge of page 0
        p11_root(&mut v2, 30, 0, [25_300, 0, 12_000], 0);
        assert_eq!(v2.snap_or_auto_reanchor(31, 30, 3, P11_SOCK_BASE, 3), Ok(true));
        assert_eq!(v2.link_of(31), None, "auto-re-anchored child must be root-anchored");
        assert_eq!(v2.mstamps[31].page_ref, 1);
        assert_eq!(v2.mstamps[31].offset_or_parent, [-25_400, 800, 12_200]);
        // Without rounding: 253 m + 5 m - 512 m on the next page.
        let want = [-254 * P11_M, 8 * P11_M, p11_cm_to_q12(12_000) + 2 * P11_M];
        assert_eq!(v2.resolve(31).unwrap().0.pos_q12, want);
    }

    #[test]
    fn p11_page_reference_of_a_stamped_root_is_its_page() {
        // A snap to a root that run() placed stays on the page: no part of page_ref is a tile.
        let mut v2 = P11V2Buffers::new();
        v2.run(P11_SEED).unwrap();
        assert!(v2.mstamps.iter().all(|m| m.page_ref == 0));
        let (root, child) = (2usize, 1usize); // child 1 was promoted by the demolition of 0
        assert!(v2.is_alive(root) && v2.link_of(child).is_none());
        assert_eq!(v2.snap_or_auto_reanchor(child, root, P11_SOCK_ROOF, P11_SOCK_BASE, 9), Ok(false));
        assert!(v2.is_consistent());
    }

    #[test]
    fn p11_out_of_range_placements_are_refused() {
        let mut v2 = P11V2Buffers::new();
        assert_eq!(v2.resolve(usize::MAX), None);
        assert!(v2.demolish_with_reanchor(usize::MAX).is_err());
        assert!(v2.rebuild(usize::MAX, 0).is_err());
        // The page edge itself is inside.
        p11_root(&mut v2, 0, 0, [25_600, 24_800, -25_600], 0);
        assert_eq!(v2.resolve(0).unwrap().0.pos_q12[0], P11_PAGE_HALF_Q12);
        assert_eq!(v2.snap_or_auto_reanchor(1, 0, P11_SOCK_ROOF, P11_SOCK_BASE, 0), Ok(false));
        assert!(v2.is_consistent());
        v2.mstamps[1].page_ref = u16::MAX;
        assert!(!v2.is_consistent());
        assert!(v2.demolish_with_reanchor(0).is_err());
        v2.mstamps[1].page_ref = 0;
        v2.next_sibling[1] = 1;
        assert!(!v2.is_consistent());
        let snapshot = p11_state(&v2);
        assert!(v2.demolish_with_reanchor(0).is_err());
        assert!(v2.demolish_with_reanchor(1).is_err());
        assert_eq!(p11_state(&v2), snapshot);
        v2.next_sibling[1] = P11_NONE;
        assert!(v2.is_consistent());
        // 8 m higher the pose leaves the page, and no page above is in the dictionary.
        let before = v2.digest();
        let got = v2.snap_or_auto_reanchor(2, 1, P11_SOCK_ROOF, P11_SOCK_BASE, 0);
        assert_eq!(got, Err("placement out of range"));
        assert_eq!(v2.digest(), before);
        // The same row written by hand does not wrap to the ground either.
        v2.mstamps[2] = CompactMstamp16 {
            placement_id: 2,
            offset_or_parent: [1, 0, 0x0100],
            yaw_flags: P11_FLAG_ALIVE | P11_FLAG_SOCKET_CHAINED,
            ..Default::default()
        };
        assert_eq!(v2.resolve(2), None);
        assert_eq!(v2.snap_or_auto_reanchor(3, 0, 99, P11_SOCK_BASE, 0), Err("unknown socket"));

        // A lot of 16 m x 16 m whose centre lies `at` metres from the page centre.
        let emit = |at: [i32; 3]| {
            let mut v2 = P11V2Buffers::new();
            let before = v2.digest();
            let lot = CgaScope32 {
                origin_q12: [(at[0] - 8) * P11_M, at[1] * P11_M, (at[2] - 8) * P11_M],
                size_q12: [P11_TILE_Q12; 3],
                ..Default::default()
            };
            let (mut rows, mut collars, mut work) = (0usize, 0usize, 0u64);
            let got = v2.emit_lot(lot, P11_SEED, &mut rows, &mut collars, &mut work);
            if got.is_err() {
                assert_eq!((v2.digest(), rows, collars, work), (before, 0, 0, 0), "a refused lot at {at:?} wrote");
            } else {
                assert_eq!(v2.resolve(0).unwrap().0.pos_q12, at.map(|m| m * P11_M));
                assert!(v2.resolve(1).is_some());
            }
            assert!(v2.is_consistent());
            got
        };
        // The annex stands 8 m above its module, so 248 m is the highest lot.
        for at in [[0, 0, 0], [120, 248, -120], [0, -256, 0]] {
            assert_eq!(emit(at), Ok(()), "lot at {at:?}");
        }
        for at in [
            [600, 0, 0], [0, 300, 0], [0, 700, 0], [0, 249, 0], [0, -257, 0], [0, 0, 655], [-655, 0, 0], [200, 0, 0],
            [300_000, 0, 0],
        ] {
            assert_eq!(emit(at), Err("placement out of range"), "lot at {at:?}");
        }
    }

    #[test]
    fn p11_resnapped_child_leaves_its_old_parent() {
        for new_parent in [0usize, 1] {
            let mut v2 = P11V2Buffers::new();
            p11_root(&mut v2, 0, 0, [0, 0, 0], 0);
            p11_root(&mut v2, 1, 0, [4_000, 0, 0], 0);
            for child in [2usize, 3] {
                v2.snap_or_auto_reanchor(child, 0, P11_SOCK_ROOF, P11_SOCK_BASE, 9).unwrap();
            }
            for child in [3usize, 2] {
                v2.snap_or_auto_reanchor(child, new_parent, 4, P11_SOCK_BASE, 10).unwrap();
                assert!(v2.is_consistent());
            }
            let before = [2, 3].map(|i| v2.resolve(i).unwrap().0);
            v2.demolish_with_reanchor(0).unwrap();
            assert!(v2.is_consistent(), "a child still hangs from the dead parent");
            assert_eq!([2, 3].map(|i| v2.link_of(i).is_none()), [new_parent == 0; 2]);
            assert_eq!([2, 3].map(|i| v2.resolve(i).unwrap().0), before);
        }
    }

    #[test]
    fn p11_every_module_stands_inside_its_lot() {
        let mut v2 = P11V2Buffers::new();
        v2.run(P11_SEED).unwrap();
        // The split computed on its own: 32 m by 5:7 and 64 m by 3:5:4:7, largest remainders first.
        let (xs, zs) = ([54_613, 76_459], [41_391, 68_985, 55_188, 96_580]);
        assert_eq!((xs.iter().sum::<i32>(), zs.iter().sum::<i32>()), (131_072, 262_144));
        let mut kinds = [0u32; 8];
        for root in (0..P11_MSTAMPS).step_by(2) {
            let (blk, sx, sz) = (root / 16, root / 8 % 2, root / 2 % 4);
            let x0 = -524_288 + (blk as i32 % 8) * 131_072 + xs[..sx].iter().sum::<i32>();
            let z0 = -524_288 + (blk as i32 / 8) * 262_144 + zs[..sz].iter().sum::<i32>();
            for id in [root, root + 1] {
                // A demolished root keeps its row.
                let m = v2.mstamps[id];
                let at = if v2.is_alive(id) {
                    v2.resolve(id).unwrap().0.pos_q12
                } else {
                    m.offset_or_parent.map(p11_cm_to_q12)
                };
                let [w, d] = p11_footprint_q12(m.template_id);
                assert!(at[0] - w / 2 >= x0 && at[0] + w / 2 <= x0 + xs[sx], "placement {id} in x");
                assert!(at[2] - d / 2 >= z0 && at[2] + d / 2 <= z0 + zs[sz], "placement {id} in z");
                if id == root {
                    kinds[usize::from(m.template_id)] += 1;
                }
            }
        }
        assert!(kinds.iter().filter(|&&n| n > 0).count() >= 6, "the lots get different modules: {kinds:?}");
    }

    #[test]
    fn p11_slot_grid_names_live_modules_only() {
        let mut v2 = P11V2Buffers::new();
        v2.run(P11_SEED).unwrap();
        assert!(v2.is_consistent());
        let empty = v2.slot_grid.iter().filter(|&&s| s == P11_SLOT_EMPTY).count();
        assert_eq!(empty, P11_EDITS / 2);
        // Neighbours no longer see the demolished module, and see it again after the rebuild.
        let tile = v2.slot_grid.iter().position(|&s| s == P11_SLOT_EMPTY).unwrap();
        let east = v2.slot_grid[tile + 1];
        assert!(east != P11_SLOT_EMPTY && (east >> 12) & 1 == 0);
        let dead = (0..P11_MSTAMPS)
            .find(|&i| {
                let pos = v2.mstamps[i].offset_or_parent.map(p11_cm_to_q12);
                !v2.is_alive(i) && p11_tile_of(pos) == Some(tile)
            })
            .unwrap();
        let template = v2.mstamps[dead].template_id;
        v2.rebuild(dead, template).unwrap();
        assert_eq!(usize::from(v2.slot_grid[tile] & P11_SLOT_ROW_MASK), dead);
        assert_eq!((v2.slot_grid[tile + 1] >> 12) & 1, 1);
        assert!(v2.is_consistent());
        // A chained module cannot return without its parent.
        let child = 3usize;
        assert_eq!(v2.link_of(child).map(|l| l.0), Some(2));
        v2.demolish_with_reanchor(child).unwrap();
        v2.demolish_with_reanchor(2).unwrap();
        assert_eq!(v2.rebuild(child, 9), Err("the parent is gone"));
        let parent_template = v2.mstamps[2].template_id;
        v2.rebuild(2, parent_template).unwrap();
        v2.rebuild(child, 9).unwrap();
        assert!(v2.is_consistent());
        assert_eq!(usize::from(v2.first_child[2]), child);
        // A live ground module that turns into an annex is no ground module: its slot is empty.
        let tile = v2.tile_of(2, v2.resolve(2).unwrap().0).unwrap();
        assert_eq!(usize::from(v2.slot_grid[tile] & P11_SLOT_ROW_MASK), 2);
        v2.rebuild(2, 9).unwrap();
        assert_eq!(v2.slot_grid[tile], P11_SLOT_EMPTY);
        assert!(v2.is_consistent());
    }

    #[test]
    fn p11_work_counts_the_records_read() {
        let mut v2 = P11V2Buffers::new();
        p11_root(&mut v2, 0, 0, [0, 0, 0], 0);
        for i in 1..=5 {
            v2.snap_or_auto_reanchor(i, 0, 4, 5, 9).unwrap();
        }
        assert_eq!(v2.resolve_billed(3).unwrap().2, 2, "two rows, no record");
        // Module 0: one row, its stamp and slot, five children checked and promoted.
        let stamp = p11_stamp_work(&v2, 0);
        assert_eq!(v2.demolish_with_reanchor(0), Ok(1 + stamp + 5 + 5 * 2));
        // Children are listed newest first, so placement 1 got the fifth record: five reads to
        // resolve it and five to free it.
        assert_eq!(v2.exact_root(1), Some(4));
        let stamp = p11_stamp_work(&v2, 1);
        assert_eq!(v2.demolish_with_reanchor(1), Ok(1 + 5 + stamp + 5));
        assert!(v2.is_consistent());
    }

    #[test]
    fn p11_bs2_collar_integer_parity() {
        let mut v2 = P11V2Buffers::new();
        v2.run(P11_SEED).unwrap();
        // Every fourth tile of a row is the west strip of an even block: x lots of 5/12 * 32 m.
        let zs = [41_391, 68_985, 55_188, 96_580];
        let mut want = Vec::new();
        for row in 0..4i32 {
            for col in [0i32, 2, 4, 6] {
                let mut z = -524_288 + row * 262_144;
                for dz in zs {
                    want.push([-524_288 + col * 131_072, z, 54_613, dz]);
                    z += dz;
                }
            }
        }
        assert_eq!(v2.bs2_collars[..], want[..]);
    }

    // --- P12 Tests ---

    #[test]
    fn p12_identical_triangle_topology() {
        let mut base = P12BaselineBuffers::new();
        let mut v2 = P12V2Buffers::new();
        let _ = base.run();
        let _ = v2.run();
        assert_eq!(base.indices.len(), P12_TOTAL_INDICES);
        assert_eq!(v2.indices_len, P12_TOTAL_INDICES);
        assert_eq!(v2.indices_len / 3, 19_456);
        for ring in v2.verts[..v2.verts_len].chunks_exact(P12_RING_VERTS) {
            assert_eq!((ring[8].pos_u16, ring[8].oct_nrm), (ring[0].pos_u16, ring[0].oct_nrm));
            assert_eq!((ring[0].uv_u16[0], ring[8].uv_u16[0]), (0, 65_535));
        }
        assert_eq!((v2.verts_len, base.verts.len()), (P12_VERTS, P12_VERTS));

        for tri in v2.indices[..v2.indices_len].chunks_exact(3) {
            let a = tri[0] as usize;
            let b = tri[1] as usize;
            let c = tri[2] as usize;
            assert!(a < v2.verts_len && b < v2.verts_len && c < v2.verts_len);
            assert!(a != b && b != c && a != c, "degenerate index triangle");
            let pa = p12_dequantize_pos_q12(v2.verts[a].pos_u16);
            let pb = p12_dequantize_pos_q12(v2.verts[b].pos_u16);
            let pc = p12_dequantize_pos_q12(v2.verts[c].pos_u16);
            let e1 = [(pb[0] - pa[0]) as i64, (pb[1] - pa[1]) as i64, (pb[2] - pa[2]) as i64];
            let e2 = [(pc[0] - pa[0]) as i64, (pc[1] - pa[1]) as i64, (pc[2] - pa[2]) as i64];
            let cx = e1[1] * e2[2] - e1[2] * e2[1];
            let cy = e1[2] * e2[0] - e1[0] * e2[2];
            let cz = e1[0] * e2[1] - e1[1] * e2[0];
            assert!(cx * cx + cy * cy + cz * cz > 0, "zero-area triangle detected");
            // Counter-clockwise from outside: the face looks the same way as its vertex normals.
            let mut facing = 0i64;
            for v in [a, b, c] {
                let n = oct16_decode_q16(v2.verts[v].oct_nrm);
                facing += cx * i64::from(n[0]) + cy * i64::from(n[1]) + cz * i64::from(n[2]);
            }
            assert!(facing > 0, "triangle {tri:?} is wound inward");
            // No triangle jumps across the texture: u spans one side of the ring.
            let u = [a, b, c].map(|v| i32::from(v2.verts[v].uv_u16[0]));
            let span = u.iter().max().unwrap() - u.iter().min().unwrap();
            assert!((8_191..=8_192).contains(&span), "u span {span}");
        }
    }

    #[test]
    fn p12_oct16_normal_and_pos_precision() {
        // 1. Verify live P12V2Buffers::emit_ring pos_u16 (<= 1.0 mm) AND oct_nrm (L2 <= 0.015) across tilted frames!
        let sincos = p12_build_sincos_rom();
        let mut ring_verts = [CoreVertexMl16::default(); P12_RING_VERTS];
        for a in (0..256usize).step_by(8) {
            let mut basis = [32_767i16, 0, 0, 0, 0, 32_767, 0, 32_767, 0];
            p12_rotate_basis_pair(&mut basis, 0, 6, a as u8, &sincos);
            p12_rotate_basis_pair(&mut basis, 3, 6, ((a / 2) & 255) as u8, &sincos);
            p12_rotate_basis_pair(&mut basis, 0, 3, ((a * 3) & 255) as u8, &sincos);
            let pos = [
                -10 * 4096 + (a as i32) * 300,
                -6 * 4096 + (a as i32) * 180,
                8 * 4096 - (a as i32) * 220,
            ];
            let radius_q12 = 1638u16;
            let mut v_len = 0usize;
            let mut hmin = [i32::MAX; 8];
            let mut hmax = [i32::MIN; 8];
            let _ = P12V2Buffers::emit_ring(
                &mut ring_verts,
                &mut v_len,
                &mut hmin,
                &mut hmax,
                pos,
                &basis,
                radius_q12,
                0,
                0xFF2E_4C73,
            );
            assert_eq!(v_len, P12_RING_VERTS);

            for k in 0..P12_SIDES {
                let ck = i64::from(P12_RING8_COS_Q15[k]);
                let sk = i64::from(P12_RING8_SIN_Q15[k]);
                let nx = (i64::from(basis[0]) * ck + i64::from(basis[3]) * sk) >> 15;
                let ny = (i64::from(basis[1]) * ck + i64::from(basis[4]) * sk) >> 15;
                let nz = (i64::from(basis[2]) * ck + i64::from(basis[5]) * sk) >> 15;
                let unit = p12_normalize_q15([nx, ny, nz]);

                // Verify live emitted pos_u16 precision <= 1.0 mm vs exact unquantized vertex position
                let exact_pos = [
                    pos[0] + ((nx * i64::from(radius_q12)) >> 15) as i32,
                    pos[1] + ((ny * i64::from(radius_q12)) >> 15) as i32,
                    pos[2] + ((nz * i64::from(radius_q12)) >> 15) as i32,
                ];
                let dec_pos = p12_dequantize_pos_q12(ring_verts[k].pos_u16);
                for c in 0..3 {
                    let err_mm = ((exact_pos[c] - dec_pos[c]).abs() as f64) * (1000.0 / 4096.0);
                    assert!(err_mm <= 0.5, "live emit_ring pos error {err_mm} mm > 0.5 mm");
                }

                // Verify live emitted oct_nrm precision L2 <= 0.015 (including exact +/-1 clamping!)
                let dec = oct16_decode_q16(ring_verts[k].oct_nrm);
                let dx = (dec[0] as f64 / 65_536.0) - (unit[0] as f64 / 32_767.0);
                let dy = (dec[1] as f64 / 65_536.0) - (unit[1] as f64 / 32_767.0);
                let dz = (dec[2] as f64 / 65_536.0) - (unit[2] as f64 / 32_767.0);
                let l2_sq = dx * dx + dy * dy + dz * dz;
                assert!(l2_sq <= 0.015 * 0.015, "live emit_ring oct16 normal L2^2={l2_sq} > 0.015^2");

                // Cross-check crate::oct16_encode_q16 parity as well
                let ref_oct = oct16_encode_q16(
                    i32::from(unit[0]) << 1,
                    i32::from(unit[1]) << 1,
                    i32::from(unit[2]) << 1,
                );
                let ref_dec = oct16_decode_q16(ref_oct);
                let rdx = (ref_dec[0] as f64 / 65_536.0) - (unit[0] as f64 / 32_767.0);
                let rdy = (ref_dec[1] as f64 / 65_536.0) - (unit[1] as f64 / 32_767.0);
                let rdz = (ref_dec[2] as f64 / 65_536.0) - (unit[2] as f64 / 32_767.0);
                assert!(rdx * rdx + rdy * rdy + rdz * rdz <= 0.015 * 0.015);
            }
        }

        // 2. Also verify full P12V2Buffers::run() emitted vertices all decode to unit-length normals
        let mut v2 = P12V2Buffers::new();
        let _ = v2.run();
        for v in &v2.verts[..v2.verts_len] {
            let dec = oct16_decode_q16(v.oct_nrm);
            let nx = dec[0] as f64 / 65_536.0;
            let ny = dec[1] as f64 / 65_536.0;
            let nz = dec[2] as f64 / 65_536.0;
            let len2 = nx * nx + ny * ny + nz * nz;
            assert!((0.97..=1.03).contains(&len2), "emitted vertex normal not unit length: len2={len2}");
        }
    }

    #[test]
    fn p12_conservative_aabb_and_kdop16() {
        let mut v2 = P12V2Buffers::new();
        let _ = v2.run();
        for m in 0..20 {
            let (v0, v1) = v2.mesh_vtx_ranges[m];
            let hull = v2.hulls[m];
            let aabb = v2.mesh_aabbs[m];
            assert!(v1 > v0);
            for v in &v2.verts[v0..v1] {
                let p = p12_dequantize_pos_q12(v.pos_u16);
                assert!(p[0] >= aabb[0] && p[0] <= aabb[3], "X escaped 0-slack AABB on mesh {m}");
                assert!(p[1] >= aabb[1] && p[1] <= aabb[4], "Y escaped 0-slack AABB on mesh {m}");
                assert!(p[2] >= aabb[2] && p[2] <= aabb[5], "Z escaped 0-slack AABB on mesh {m}");
                let projs = [
                    p[0], p[1], p[2], p[0] + p[1], p[0] - p[1], p[0] + p[2], p[1] + p[2], p[0] + p[1] + p[2],
                ];
                for k in 0..8 {
                    let lo = i32::from(hull.min_slab_q8[k]) * 16;
                    let hi = i32::from(hull.max_slab_q8[k]) * 16;
                    assert!(
                        projs[k] >= lo && projs[k] <= hi,
                        "vertex escaped 0-slack Kdop16 slab {k} on mesh {m}"
                    );
                }
            }
        }
    }

    #[test]
    fn p12_repeat_run_determinism() {
        let mut a = P12V2Buffers::new();
        let mut b = P12V2Buffers::new();
        let _ = a.run();
        let _ = b.run();
        assert_eq!(a.digest(), b.digest());
        assert_eq!(a.verts_len, b.verts_len);
        assert_eq!(a.indices_len, b.indices_len);
        assert_eq!(a.verts[..a.verts_len], b.verts[..b.verts_len]);
        assert_eq!(a.indices[..a.indices_len], b.indices[..b.indices_len]);
        assert_eq!(a.hulls, b.hulls);
    }
}
