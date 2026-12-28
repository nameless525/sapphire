// WorldSimCore v2 — Module 2: World-Scale, Rollback, Ambient Fields, Economy & Biosphere (W5–W9)
// Submodule of designs/tools/world_sim_core_v2.rs (safe Rust only, zero raw pointers).
// Zero external crates, zero FMA, zero libm, and no heap growth inside the timed loops of W5.

use crate::{
    black_box_u64, fnv1a64, measure_us, mix_u64, reduction_pct, KernelReport, SplitMix64,
};
use std::mem::size_of;

// ============================================================================
// Compile-Time ABI Proofs (W5–W9 Locked POD Layouts)
// ============================================================================

/// W5: 12 B intrusive doubly-linked Dijkstra node for CompactRadixHeapV2.
/// w[0..2] (lo 64b): [hops:12 (0..12) | dist:44 (12..56) | first_lo:8 (56..64)]
/// w[2]    (hi 32b): [first_hi:6 (0..6) | prev:13 (6..19) | next:13 (19..32)]
/// NULL sentinel = 0x1FFF (never collides with valid node 0!).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RadixNode12 {
    pub w: [u32; 3],
}
const _: () = assert!(size_of::<RadixNode12>() == 12);

/// W5: 57-bucket monotonic radix heap control (768 B).
/// Buckets 1..=56 are doubly linked lists. Bucket 0 is a node bitset: all its entries share
/// one (dist, hops) key, so the pop order inside it is the node index, in O(1).
/// Key K = (dist_u44 << 12) | hops_u12 (56-bit key -> buckets 0..=56).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct CompactRadixHeapV2 {
    pub non_empty: u64,
    pub last_min_key: u64,
    pub heads: [u16; 57],
    pub tails: [u16; 57],
    pub b0_sum: u64,
    pub b0: [u64; 64],
}
const _: () = assert!(size_of::<CompactRadixHeapV2>() == 768);

/// W5: Split PromoEvictOp12 entry (install_batch[12] + deferred_fifo[20]).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PromoEvictOp12 {
    pub incoming_id: u32,
    pub outgoing_id: u32,
    pub micro_slot_one_based: u32,
}
const _: () = assert!(size_of::<PromoEvictOp12>() == 12);

/// W6: Homomorphic 256-byte simulation state accumulator. One partition hash can be taken out and put back without the others.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LtHashSim256 {
    pub lanes: [u32; 64],
}
const _: () = assert!(size_of::<LtHashSim256>() == 256);

/// DirtyStripeTrackerV3, one layout for OpsStudio O13 and WorldSim W6.
/// Order: rb_exact_l0, coarse_save_8k, rb_l1_summary, high_rb_stripes, four flags, count, padding.
macro_rules! dirty_tracker {
    ($name:ident, $bytes:literal, $l0:literal, $save:literal, $sum:literal, $hi:literal, $pad:literal) => {
        #[repr(C, align(64))]
        #[derive(Clone, Copy, Debug)]
        pub struct $name {
            pub rb_exact_l0: [u64; $l0],      // one bit a 512 B stripe, this tick
            pub coarse_save_8k: [u64; $save], // one bit an 8 KiB page, since the last save cut
            pub rb_l1_summary: [u64; $sum],   // bit i = rb_exact_l0[i] != 0
            pub high_rb_stripes: [u16; $hi],  // stripe - L0 * 64, unsorted, unique
            pub high_rb_len: u8,
            pub high_rb_overflow: u8, // rollback cannot trust this tick: use lockstep
            pub consumer_mask: u8,    // bit 0 rollback (NW2), bit 1 presentation (PR2)
            pub save_overflow: u8,    // the next save must be full
            pub exact_mark_count: u32,
            pub _pad: [u8; $pad],
        }
        const _: () = assert!(std::mem::size_of::<$name>() == $bytes);
        const _: () = assert!(std::mem::offset_of!($name, coarse_save_8k) == $l0 * 8);
        const _: () = assert!(std::mem::offset_of!($name, rb_l1_summary) == ($l0 + $save) * 8);
        const _: () = assert!(std::mem::offset_of!($name, high_rb_len) == ($l0 + $save + $sum) * 8 + $hi * 2);

        impl $name {
            pub const L0_STRIPES: usize = $l0 * 64;
            pub const STRIPES: usize = $save * 64 * 16;

            pub fn new() -> Self {
                Self {
                    rb_exact_l0: [0; $l0],
                    coarse_save_8k: [0; $save],
                    rb_l1_summary: [0; $sum],
                    high_rb_stripes: [0; $hi],
                    high_rb_len: 0,
                    high_rb_overflow: 0,
                    consumer_mask: 0,
                    save_overflow: 0,
                    exact_mark_count: 0,
                    _pad: [0; $pad],
                }
            }

            #[inline]
            pub fn mark_stripe(&mut self, stripe: u32) {
                let s = stripe as usize;
                if s >= Self::STRIPES {
                    // Never fold it onto the last page: the page that was written would not be saved.
                    (self.high_rb_overflow, self.save_overflow) = (1, 1);
                    return;
                }
                let page = s >> 4;
                self.coarse_save_8k[page >> 6] |= 1 << (page & 63);
                if s < Self::L0_STRIPES {
                    let w = s >> 6;
                    let bit = 1u64 << (s & 63);
                    self.exact_mark_count += u32::from(self.rb_exact_l0[w] & bit == 0);
                    self.rb_exact_l0[w] |= bit;
                    self.rb_l1_summary[w >> 6] |= 1 << (w & 63);
                    return;
                }
                let off = (s - Self::L0_STRIPES) as u16;
                let len = self.high_rb_len as usize;
                if self.high_rb_stripes[..len].contains(&off) {
                    return;
                }
                if len == $hi {
                    self.high_rb_overflow = 1;
                    return;
                }
                self.high_rb_stripes[len] = off;
                self.high_rb_len += 1;
                self.exact_mark_count += 1;
            }

            /// After every consumer in `consumer_mask` has read the tick. Save state stays.
            pub fn clear_rollback_only(&mut self) -> u64 {
                let mut ops = 0;
                for g in 0..$sum {
                    let mut m = std::mem::take(&mut self.rb_l1_summary[g]);
                    while m != 0 {
                        self.rb_exact_l0[g << 6 | m.trailing_zeros() as usize] = 0;
                        m &= m - 1;
                        ops += 1;
                    }
                }
                (self.high_rb_len, self.high_rb_overflow, self.consumer_mask, self.exact_mark_count) = (0, 0, 0, 0);
                ops
            }

            /// At the save cut, with the snapshot: moves the dirty pages out. `full` = save everything.
            pub fn cut_save(&mut self, captured: &mut [u64; $save]) -> bool {
                *captured = std::mem::replace(&mut self.coarse_save_8k, [0; $save]);
                std::mem::take(&mut self.save_overflow) != 0
            }

            /// The save failed: its pages are dirty again. After an ACK the captured buffer is just dropped.
            pub fn restore_save(&mut self, captured: &[u64; $save], full: bool) {
                for (w, c) in self.coarse_save_8k.iter_mut().zip(captured) {
                    *w |= c;
                }
                self.save_overflow |= u8::from(full);
            }

            pub fn is_coarse_dirty(&self, stripe: u32) -> bool {
                let page = stripe as usize >> 4;
                page < $save * 64 && self.coarse_save_8k[page >> 6] >> (page & 63) & 1 != 0
            }

            pub fn count_save_dirty(&self) -> u32 {
                self.coarse_save_8k.iter().map(|w| w.count_ones()).sum()
            }

            pub fn count_exact_rb_stripes(&self) -> u32 {
                self.rb_exact_l0.iter().map(|w| w.count_ones()).sum::<u32>() + u32::from(self.high_rb_len)
            }

            pub fn clear_sparse(&mut self) {
                self.clear_rollback_only();
                self.coarse_save_8k = [0; $save];
                self.save_overflow = 0;
            }
        }
    };
}
dirty_tracker!(DirtyStripeTrackerV3Da, 4096, 432, 64, 7, 32, 0);
dirty_tracker!(DirtyStripeTrackerV3Ml, 1024, 104, 16, 2, 8, 24);

/// W7: FD1 multi-realm u16 tile descriptor (4 B).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fd1TileDesc4 {
    pub key_realm_ch_tile: u16,
    pub slot_or_const: u16,
}
const _: () = assert!(size_of::<Fd1TileDesc4>() == 4);

/// W7: FD1 8x8 cache-line-aligned tile (64 B).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fd1Tile64 {
    pub cells: [i8; 64],
}
const _: () = assert!(size_of::<Fd1Tile64>() == 64);

/// W7: Multi-anchor-safe 32-bit brick key: realm:4 | anchor_id:2 | dx:9 | dy:8 | dz:9, all deltas signed:
/// dx and dz in -256..=255 bricks, dy in -128..=127.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrickKey32V2(pub u32);
const _: () = assert!(size_of::<BrickKey32V2>() == 4);

impl BrickKey32V2 {
    #[inline(always)]
    pub const fn pack(realm: u8, anchor_id: u8, dx: i16, dy: i16, dz: i16) -> Self {
        debug_assert!(realm < 16 && anchor_id < 4 && dx >= -256 && dx <= 255 && dy >= -128 && dy <= 127 && dz >= -256 && dz <= 255);
        let r = (realm as u32 & 0xF) << 28;
        let a = (anchor_id as u32 & 0x3) << 26;
        let x = ((dx as u32) & 0x1FF) << 17;
        let y = ((dy as u32) & 0xFF) << 9;
        let z = (dz as u32) & 0x1FF;
        Self(r | a | x | y | z)
    }

    #[inline(always)]
    pub const fn anchor_id(self) -> u8 {
        ((self.0 >> 26) & 0x3) as u8
    }
}

/// W7: FD2 brick header (32 B).
#[repr(C, align(32))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fd2BrickHeader32V2 {
    pub key: BrickKey32V2,
    pub channel_id: u8,
    pub alpha_hi4_maxg_lo4: u8,
    pub aura_lo4_trig_hi4: u8,
    pub flags_gen: u8,
    pub active_mask: u64,
    pub dirty_mask: u64,
    pub layer_slot: [u16; 4],
}
const _: () = assert!(size_of::<Fd2BrickHeader32V2>() == 32);

/// W7: Planar 4x4 FD2 layer (48 B).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fd2Layer48 {
    pub mat_id: [u8; 16],
    pub gauge_q8: [u8; 16],
    pub icd_ticks: [u8; 16],
}
const _: () = assert!(size_of::<Fd2Layer48>() == 48);

/// W7: Coexisting multi-aura overlay (8 B).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoexistenceOverlay8 {
    pub brick_slot_u12_cell_u4: u16,
    pub cell_idx: u8,
    pub secondary_mat_id: u8,
    pub secondary_gauge_q8: u8,
    pub secondary_icd: u8,
    pub ttl_ticks: u16,
}
const _: () = assert!(size_of::<CoexistenceOverlay8>() == 8);

/// W8: Content-addressed deduplicated provenance origin (16 B).
/// `issuer_integrity_q16` stores the value minus one, so 65,535 means 1.0 (65,536). Zero or absent integrity
/// is the flag `ORIGIN_NO_INTEGRITY` with a stored 0. Use `set_integrity` and `integrity`.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OriginNode16 {
    pub creator_id: u32,
    pub mint_or_batch_id: u32,
    pub issuer_integrity_q16: u16,
    pub origin_flags: u16,
    pub ref_count: u32,
}
const _: () = assert!(size_of::<OriginNode16>() == 16);

/// `origin_flags`: the issuer has no integrity, or it is zero.
pub const ORIGIN_NO_INTEGRITY: u16 = 1;

impl OriginNode16 {
    /// Stores 0..=65,536. Returns false and changes nothing above that.
    pub fn set_integrity(&mut self, value: u32) -> bool {
        match value {
            0 => (self.issuer_integrity_q16, self.origin_flags) = (0, self.origin_flags | ORIGIN_NO_INTEGRITY),
            1..=65_536 => {
                (self.issuer_integrity_q16, self.origin_flags) = ((value - 1) as u16, self.origin_flags & !ORIGIN_NO_INTEGRITY)
            }
            _ => return false,
        }
        true
    }

    /// 0..=65,536, or `None` for a row that breaks the rule and must be refused.
    pub fn integrity(&self) -> Option<u32> {
        match (self.origin_flags & ORIGIN_NO_INTEGRITY != 0, self.issuer_integrity_q16) {
            (false, stored) => Some(stored as u32 + 1),
            (true, 0) => Some(0),
            (true, _) => None,
        }
    }
}

/// W8: Per-object mutable custody + full 48-bit FactId handle (12 B exact!).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CustodyEdge12 {
    pub origin_slot_u12_flags_u4: u16,
    pub witness_fact_id_hi: u16,
    pub legal_owner_id: u32,
    pub witness_fact_id_lo: u32,
}
const _: () = assert!(size_of::<CustodyEdge12>() == 12);

/// W8: Per-account Q16 ledger row with private Q32 fee remainder (16 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccountRow16 {
    pub balance_q16: i64,
    pub fee_carry_q16: u16,
    pub mint_id: u16,
    pub flags_and_nonce: u32,
}
const _: () = assert!(size_of::<AccountRow16>() == 16);

/// W8: 32-tick CLZ/TZCNT bitmask-ladder CDA order book (256 B exact).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct MicroCdaLadder256 {
    pub bid_qty: [u16; 32],    // 64 B
    pub ask_qty: [u16; 32],    // 64 B
    pub bid_orders: [u8; 32],  // 32 B
    pub ask_orders: [u8; 32],  // 32 B
    pub bid_mask: u32,         // 4 B
    pub ask_mask: u32,         // 4 B
    pub ref_price_q16: i32,    // 4 B
    pub cap_price_q16: i32,    // 4 B
    pub clear_price_q16: i32,  // 4 B
    pub clear_vol: u32,        // 4 B
    pub supply_q8: u32,        // 4 B
    pub demand_q8: u32,        // 4 B
    pub meta: [u32; 8],        // 32 B
}
const _: () = assert!(size_of::<MicroCdaLadder256>() == 256);

/// W9: Keyed 2x2x2 SDF micro-supernode (16 B exact, replaces overflowing 4x4x4 BrickSuperNode8).
/// Packs all 6 3D face links (+X,-X,+Y,-Y,+Z,-Z) as 6 x 10-bit indices (0x3FF = EMPTY / hash fallback)
/// across `face_links_lo` (+X:10 | -X:10 | +Y:10 | gen_lo:2) and `face_links_hi` (-Y:10 | +Z:10 | -Z:10 | gen_hi:2).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MicroSuperNode16 {
    pub key_packed: u32,    // 4 B: realm:4 | sx:10 | sy:8 | sz:10
    pub occ_2x2x2: u8,      // 1 B: 8-bit 2x2x2 child brick occupancy
    pub flags: u8,          // 1 B: active/dirty/cold flags
    pub child_base: u16,    // 2 B: base brick slot
    pub face_links_lo: u32, // 4 B: +X:10 (0..10) | -X:10 (10..20) | +Y:10 (20..30) | gen_lo:2
    pub face_links_hi: u32, // 4 B: -Y:10 (0..10) | +Z:10 (10..20) | -Z:10 (20..30) | gen_hi:2
}
const _: () = assert!(size_of::<MicroSuperNode16>() == 16);

const SUPERNODE_FACE_EMPTY: u16 = 0x3FF;

impl MicroSuperNode16 {
    pub const fn new_empty_faces(key_packed: u32, occ_2x2x2: u8, flags: u8, child_base: u16) -> Self {
        let all_empty = (SUPERNODE_FACE_EMPTY as u32)
            | ((SUPERNODE_FACE_EMPTY as u32) << 10)
            | ((SUPERNODE_FACE_EMPTY as u32) << 20);
        Self {
            key_packed,
            occ_2x2x2,
            flags,
            child_base,
            face_links_lo: all_empty,
            face_links_hi: all_empty,
        }
    }

    /// dir in 0..6: 0=+X, 1=-X, 2=+Y, 3=-Y, 4=+Z, 5=-Z. Returns 0x3FF when empty (triggering hash fallback).
    #[inline(always)]
    pub const fn face_link(&self, dir: usize) -> u16 {
        match dir {
            0 => (self.face_links_lo & 0x3FF) as u16,
            1 => ((self.face_links_lo >> 10) & 0x3FF) as u16,
            2 => ((self.face_links_lo >> 20) & 0x3FF) as u16,
            3 => (self.face_links_hi & 0x3FF) as u16,
            4 => ((self.face_links_hi >> 10) & 0x3FF) as u16,
            _ => ((self.face_links_hi >> 20) & 0x3FF) as u16,
        }
    }

    #[inline(always)]
    pub fn set_face_link(&mut self, dir: usize, idx: u16) {
        let v = (idx & 0x3FF) as u32;
        match dir {
            0 => self.face_links_lo = (self.face_links_lo & !0x3FF) | v,
            1 => self.face_links_lo = (self.face_links_lo & !(0x3FF << 10)) | (v << 10),
            2 => self.face_links_lo = (self.face_links_lo & !(0x3FF << 20)) | (v << 20),
            3 => self.face_links_hi = (self.face_links_hi & !0x3FF) | v,
            4 => self.face_links_hi = (self.face_links_hi & !(0x3FF << 10)) | (v << 10),
            _ => self.face_links_hi = (self.face_links_hi & !(0x3FF << 20)) | (v << 20),
        }
    }
}

// ============================================================================
// Public Entry Point
// ============================================================================

pub fn run_all() -> Vec<KernelReport> {
    vec![
        run_w5_worldscale_rmap_radix_sieve(),
        run_w6_rollback_delta_taint(),
        run_w7_fields_pyra_flux(),
        run_w8_econ_cda_leontief_iceberg(),
        run_w9_biosphere_lefkovitch_sdf(),
    ]
}

// ============================================================================
// W5 · worldscale_rmap_radix_sieve_v2 (D24 WS1 / WS2 / WS5)
// ============================================================================

const RMAP_MUL: u32 = 0x9E37_79B9;
const RMAP_M: usize = 30_208; // 4 * 7,552 (exact multiple of 16 & 64)
const RMAP_Q: usize = 4;
const RMAP_L: usize = RMAP_M / RMAP_Q; // 7,552 = 472 * 16
const RMAP_BYTES: usize = RMAP_M * 18 / 8; // 67,968 B (18-bit packed DA-grade format)
const RMAP_MASK: u32 = (1 << 17) - 1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NaiveHotRow16 {
    other: [u8; 12],
    id: u32,
}
const _: () = assert!(size_of::<NaiveHotRow16>() == 16);

#[inline(always)]
fn rmap_hash(id: u32) -> u32 {
    let x = id.wrapping_mul(RMAP_MUL);
    x ^ (x >> 16)
}

#[inline(always)]
fn rmap_home(h: u32) -> usize {
    ((h as u64 * RMAP_M as u64) >> 32) as usize
}

#[inline(always)]
fn rmap_code(slot: usize, h: u32) -> u32 {
    ((slot + 1) as u32) | ((h & 1) << 17)
}

#[inline(always)]
fn rmap_get18(buf: &[u8], i: usize) -> u32 {
    let p = (i * 18) >> 3;
    let shift = (i & 3) * 2;
    let raw = u32::from_le_bytes([buf[p], buf[p + 1], buf[p + 2], 0]);
    (raw >> shift) & 0x3_FFFF
}

#[inline(always)]
fn rmap_put18(buf: &mut [u8], i: usize, v: u32) {
    let p = (i * 18) >> 3;
    let shift = (i & 3) * 2;
    let raw = u32::from_le_bytes([buf[p], buf[p + 1], buf[p + 2], 0]);
    let next = (raw & !(0x3_FFFF << shift)) | ((v & 0x3_FFFF) << shift);
    let b = next.to_le_bytes();
    buf[p] = b[0];
    buf[p + 1] = b[1];
    buf[p + 2] = b[2];
}

/// Branchless 16 x 18-bit = 36 B (4 x u64 + 1 x u32) aligned word-merging store.
#[inline(always)]
fn rmap_pack16_into_36b(vals: &[u32; 16], dst: &mut [u8]) {
    // 16 values of 18 bits = 288 bits = 36 bytes:
    // w0: bits 0..64   (v0[0..18], v1[18..36], v2[36..54], v3_lo10[54..64])
    // w1: bits 64..128 (v3_hi8[0..8], v4[8..26], v5[26..44], v6[44..62], v7_lo2[62..64])
    // w2: bits 128..192(v7_hi16[0..16], v8[16..34], v9[34..52], v10_lo12[52..64])
    // w3: bits 192..256(v10_hi6[0..6], v11[6..24], v12[24..42], v13[42..60], v14_lo4[60..64])
    // w4: bits 256..288(v14_hi14[0..14], v15[14..32])
    let v = |k: usize| (vals[k] & 0x3_FFFF) as u64;
    let w0 = v(0) | (v(1) << 18) | (v(2) << 36) | (v(3) << 54);
    let w1 = (v(3) >> 10) | (v(4) << 8) | (v(5) << 26) | (v(6) << 44) | (v(7) << 62);
    let w2 = (v(7) >> 2) | (v(8) << 16) | (v(9) << 34) | (v(10) << 52);
    let w3 = (v(10) >> 12) | (v(11) << 6) | (v(12) << 24) | (v(13) << 42) | (v(14) << 60);
    let w4 = ((v(14) >> 4) | (v(15) << 14)) as u32;
    dst[0..8].copy_from_slice(&w0.to_le_bytes());
    dst[8..16].copy_from_slice(&w1.to_le_bytes());
    dst[16..24].copy_from_slice(&w2.to_le_bytes());
    dst[24..32].copy_from_slice(&w3.to_le_bytes());
    dst[32..36].copy_from_slice(&w4.to_le_bytes());
}

/// Fixed adaptive selector: checks strictly 0..live_count (fixing 50%-pop bug)
/// and runs unconditional 256-entry collision probe for all live_count >= 256 (fixing n<30% trap).
fn rmap_selector_v2(ids: &[u32], live_count: usize) -> (bool, usize) {
    let mut seq = live_count >= 16;
    if seq {
        let base = ids[0];
        if base == 0 {
            seq = false;
        } else {
            let checks = [
                1,
                live_count / 4,
                live_count / 2,
                (live_count * 3) / 4,
                live_count - 1,
            ];
            for &idx in &checks {
                if ids[idx] != base.wrapping_add(idx as u32) {
                    seq = false;
                    break;
                }
            }
        }
    }
    let mut collisions = 0usize;
    if live_count >= 256 {
        let mut seen = [u16::MAX; 256];
        for i in 0..256 {
            let id = ids[i];
            if id == 0 {
                continue;
            }
            let h = rmap_home(rmap_hash(id));
            let s = (h ^ (h >> 8)) & 0xFF;
            if seen[s] == (h as u16) {
                collisions += 1;
            } else {
                seen[s] = h as u16;
            }
        }
    }
    (seq, collisions)
}

/// The AoS reference starts from a prevalidated owner image and always
/// finishes. The bounded variant checks its ceiling before every probe.
fn rmap_scalar<const BITS: usize, const CHECK: bool>(
    len: usize, read: impl Fn(usize) -> u32, out: &mut [u8], cap: u64,
) -> Result<u64, &'static str> {
    out.fill(0);
    let mut probes = 0u64;
    for slot in 0..len {
        let mut id = read(slot);
        if id == 0 { continue; }
        if CHECK && id == u32::MAX { return Err("poison_id"); }
        let h = rmap_hash(id);
        let mut p = rmap_home(h);
        let mut dist = 0usize;
        let mut code = rmap_code(slot, h);
        loop {
            if CHECK && probes >= cap { return Err("map_liability"); }
            probes += 1;
            let other = rmap_read::<BITS>(out, p);
            if other == 0 {
                rmap_write::<BITS>(out, p, code);
                break;
            }
            let old_id = read((other & RMAP_MASK) as usize - 1);
            if CHECK && id == old_id { return Err("duplicate_id"); }
            let old_hash = rmap_hash(old_id);
            let old_home = rmap_home(old_hash);
            let old_dist = if p < old_home { p + RMAP_M - old_home } else { p - old_home };
            if dist > old_dist || (dist == old_dist && id < old_id) {
                rmap_write::<BITS>(out, p, code);
                dist = old_dist;
                code = other;
                id = old_id;
            }
            dist += 1;
            p = if p + 1 == RMAP_M { 0 } else { p + 1 };
        }
    }
    Ok(probes)
}

fn rmap_build_naive_aos(rows: &[NaiveHotRow16], out: &mut [u8]) -> u64 {
    rmap_scalar::<18, false>(rows.len(), |i| rows[i].id, out, u64::MAX).unwrap()
}

// The historical W5 comparison has MC bucket count and DA packing.
// Exercise the actual MC packing as well. This is a 25k owner algorithm.
#[inline(always)]
fn rmap_read<const BITS: usize>(out: &[u8], h: usize) -> u32 {
    if BITS == 16 {
        let word = u16::from_le_bytes([out[2 * h], out[2 * h + 1]]) as u32;
        (word & 0x7fff) | ((word & 0x8000) << 2)
    } else {
        rmap_get18(out, h)
    }
}

#[inline(always)]
fn rmap_owner<const BITS: usize>(out: &[u8], h: usize) -> u16 {
    (rmap_read::<BITS>(out, h) & RMAP_MASK) as u16
}

#[inline(always)]
fn rmap_write<const BITS: usize>(out: &mut [u8], h: usize, code: u32) {
    if BITS == 16 {
        let mc = (code as u16) | (((code >> 17) as u16) << 15);
        out[2 * h..2 * h + 2].copy_from_slice(&mc.to_le_bytes());
    } else {
        rmap_put18(out, h, code);
    }
}

/// Private cold restore for the W5 geometry. The owner image is frozen, with zero
/// denoting vacancies and a validated owner bijection. Only the declared prefix is read.
/// One u16 per owner is both a same-home link and, later, a FIFO link. A bit
/// marks four homes if any of them has a tie. No per-home cursor array.
const RMAP_CAP: usize = 25_000;
const RMAP_GROUP: usize = 4;
const RMAP_GROUP_WORDS: usize = RMAP_M / RMAP_GROUP / 64;
const _: () = assert!(RMAP_GROUP_WORDS * 64 * RMAP_GROUP == RMAP_M);

#[derive(Debug, PartialEq, Eq)]
struct MapBuild {
    probes: u64, // exact scalar liability, including first holes
    work: u64,   // visits, including any discarded attempt
    sorted: bool,
}

/// Use the very same slot bank if an unordered tie would require a long walk.
/// Sort by (home, unsigned id), solve the circular spill, then scatter directly.
/// N<M, so F(b)=max(F(0),b+N-M) has the unique fixed point F(0).
#[cold]
fn rmap_sort_fallback<const BITS: usize>(ids: &[u32], out: &mut [u8], slots: &mut [u16], mut work: u64) -> Result<MapBuild, &'static str> {
    let mut n = 0;
    for (s, &id) in ids.iter().enumerate() {
        work += 1;
        if id == u32::MAX { return Err("poison_id"); }
        if id != 0 {
            slots[n] = s as u16 + 1;
            n += 1;
        }
    }
    let key = |slot: u16| {
        let id = ids[slot as usize - 1];
        (rmap_home(rmap_hash(id)), id)
    };
    let slots = &mut slots[..n];
    slots.sort_unstable_by(|&a, &b| {
        work += 1;
        key(a).cmp(&key(b))
    });
    let mut end = 0;
    let mut last = 0;
    for &slot in slots.iter() {
        let (home, id) = key(slot);
        if last == id { return Err("duplicate_id"); }
        last = id;
        end = end.max(home) + 1;
    }
    end = end.saturating_sub(RMAP_M);
    out.fill(0);
    let mut probes = 0;
    for &slot in slots.iter() {
        let (home, id) = key(slot);
        let pos = end.max(home);
        probes += (pos + 1 - home) as u64;
        rmap_write::<BITS>(out, pos % RMAP_M, rmap_code(slot as usize - 1, rmap_hash(id)));
        end = pos + 1;
    }
    Ok(MapBuild { probes, work: work + (2 * n) as u64, sorted: true })
}

/// A low certified logical ceiling bounds direct work too. No speculative
/// prefix detection or abandoned probe walk: on real cap exhaustion the
/// caller must discard. Without such a ceiling use the sparse FIFO.
fn rmap_restore<const BITS: usize>(ids: &[u32], out: &mut [u8], links: &mut [u16], cap: u64) -> Result<MapBuild, &'static str> {
    if cap > 2 * ids.len() as u64 { return rmap_rebuild::<BITS>(ids, out, links, cap); }
    if ids.len() > RMAP_CAP || !matches!(BITS, 16 | 18) || out.len() != RMAP_M * BITS / 8 {
        return Err("map_extent");
    }
    let probes = rmap_scalar::<BITS, true>(ids.len(), |i| ids[i], out, cap)?;
    Ok(MapBuild { probes, work: probes + ids.len() as u64, sorted: false })
}

/// R=C. On any error discard the private output. The logical cap gates
/// publication only. Physical admission must also fund the fallback, zero
/// fills, stack and the scan of owner vacancies.
fn rmap_rebuild<const BITS: usize>(ids: &[u32], out: &mut [u8], links: &mut [u16], cap: u64) -> Result<MapBuild, &'static str> {
    if ids.len() > RMAP_CAP || !matches!(BITS, 16 | 18) || out.len() != RMAP_M * BITS / 8 || links.len() < ids.len() {
        return Err("map_extent");
    }
    let mut groups = [0u64; RMAP_GROUP_WORDS];
    let mut excess = 0;
    let mut work = 0;
    let mut probes = 0;
    out.fill(0);
    // Reverse slot order makes increasing ID streams constant-time prepends.
    // The cap below bounds comparisons even for a hostile order.
    for (slot, &id) in ids.iter().enumerate().rev() {
        if id == 0 { work += 1; continue; }
        if id == u32::MAX { return Err("poison_id"); }
        let hash = rmap_hash(id);
        let h = rmap_home(hash);
        let head = rmap_owner::<BITS>(out, h);
        probes += 1;
        work += 1;
        let mut prev = 0u16;
        let mut cur = head;
        if head != 0 {
            groups[h / (64 * RMAP_GROUP)] |= 1 << ((h / RMAP_GROUP) & 63);
            excess += 1;
            let mut budget = 16;
            while cur != 0 {
                if budget == 0 {
                    let b = rmap_sort_fallback::<BITS>(ids, out, links, work)?;
                    return if b.probes <= cap { Ok(b) } else { Err("map_liability") };
                }
                budget -= 1;
                work += 1;
                let at = cur as usize - 1;
                if ids[at] == id { return Err("duplicate_id"); }
                if ids[at] > id { break; }
                prev = cur;
                cur = links[at];
            }
        }
        links[slot] = cur;
        if prev == 0 {
            rmap_write::<BITS>(out, h, rmap_code(slot, hash));
        } else {
            links[prev as usize - 1] = slot as u16 + 1;
        }
    }
    if excess != 0 {
        // The maximum suffix sum of (arrivals - 1) is the carry into
        // bucket zero. At a maximizing boundary the incoming FIFO is empty:
        // an earlier positive carry would improve that maximum. Stop when
        // even ALL remaining excess arrivals cannot beat the best suffix.
        let (mut cut, mut best, mut extra, mut holes) = (RMAP_M, 0, 0, 0);
        for h in (0..RMAP_M).rev() {
            work += 1;
            let mut cur = rmap_owner::<BITS>(out, h);
            if cur == 0 {
                holes += 1;
            } else {
                while links[cur as usize - 1] != 0 {
                    work += 1;
                    extra += 1;
                    cur = links[cur as usize - 1];
                }
                if extra > best + holes {
                    best = extra - holes;
                    cut = h;
                }
            }
            if best + holes >= excess { break; }
        }

        // At h, first append all arrivals at h in ID order. A nonempty FIFO
        // always emits its oldest arrival. Add the remaining queue length
        // to scalar liability: each waiting owner advances exactly one slot.
        let (mut first, mut last, mut pending) = (0u16, 0u16, 0u64);
        for (start, end) in [(cut, RMAP_M), (0, cut)] {
            let mut h = start;
            let mut scan_until = start;
            while h < end {
                if first == 0 && h >= scan_until {
                    let g = h / RMAP_GROUP;
                    let word = g >> 6;
                    let todo = groups[word] & (!0u64 << (g & 63));
                    work += 1;
                    if todo == 0 {
                        h = (word + 1) * 64 * RMAP_GROUP;
                        continue;
                    }
                    h = h.max((word * 64 + todo.trailing_zeros() as usize) * RMAP_GROUP);
                    if h >= end { break; }
                    scan_until = (h / RMAP_GROUP + 1) * RMAP_GROUP;
                }
                work += 1;
                let head = rmap_owner::<BITS>(out, h);
                if head != 0 {
                    if first == 0 {
                        if links[head as usize - 1] == 0 { h += 1; continue; }
                        first = head;
                    } else {
                        links[last as usize - 1] = head;
                    }
                    pending += 1;
                    last = head;
                    while links[last as usize - 1] != 0 {
                        last = links[last as usize - 1];
                        pending += 1;
                        work += 1;
                    }
                }
                if first != 0 {
                    let slot = first as usize - 1;
                    rmap_write::<BITS>(out, h, rmap_code(slot, rmap_hash(ids[slot])));
                    first = links[slot];
                    pending -= 1;
                    probes += pending;
                }
                h += 1;
            }
        }
        assert_eq!(pending, 0);
    }
    if probes > cap { return Err("map_liability"); }
    Ok(MapBuild { probes, work, sorted: false })
}

// Historical dense quarter control, outside the measured restore.
struct RmapV2Scratch {
    counts: Vec<u16>,
    offsets: Vec<u32>,
    sorted_id: Vec<u32>,
    sorted_code: Vec<u32>,
}

impl RmapV2Scratch {
    fn new(max_n: usize) -> Self {
        Self {
            counts: vec![0; RMAP_M],
            offsets: vec![0; RMAP_M + 1],
            sorted_id: vec![0; max_n],
            sorted_code: vec![0; max_n],
        }
    }
}

/// Associative tropical-monoid SoA CompactReverseMap rebuild (supports workers in {1, 2, 4}).
/// Bit-exact memcmp == 0 with scalar Robin Hood on all inputs (incl. colliding & 50%-pop).
fn rmap_build_monoid_soa(
    ids: &[u32],
    out: &mut [u8],
    scratch: &mut RmapV2Scratch,
    workers: usize,
) -> u64 {
    scratch.counts.fill(0);
    let mut n = 0usize;
    for &id in ids {
        if id != 0 {
            let hm = rmap_home(rmap_hash(id));
            scratch.counts[hm] += 1;
            n += 1;
        }
    }
    if n == 0 {
        out.fill(0);
        return 0;
    }

    // Compute quarter tropical-monoid parameters F_q(x) = max(e_q, x + T_q - L)
    // and prefix sums simultaneously.
    let mut running = 0u32;
    let mut e_q = [0isize; RMAP_Q];
    let mut s_q = [0isize; RMAP_Q];
    let mut q_end_item = [0usize; RMAP_Q];
    for q in 0..RMAP_Q {
        let base = q * RMAP_L;
        let mut c = 0isize;
        let mut t_q = 0isize;
        for i in 0..RMAP_L {
            let b = base + i;
            let cnt = scratch.counts[b] as usize;
            scratch.offsets[b] = running;
            running += cnt as u32;
            t_q += cnt as isize;
            c = (c + cnt as isize - 1).max(0);
        }
        e_q[q] = c;
        s_q[q] = t_q - (RMAP_L as isize);
        q_end_item[q] = running as usize;
    }
    scratch.offsets[RMAP_M] = running;

    // Scatter (id, code) into home-ordered array.
    for (slot, &id) in ids.iter().enumerate() {
        if id != 0 {
            let h = rmap_hash(id);
            let hm = rmap_home(h);
            let pos = scratch.offsets[hm] as usize;
            scratch.offsets[hm] = (pos + 1) as u32;
            scratch.sorted_id[pos] = id;
            scratch.sorted_code[pos] = rmap_code(slot, h);
        }
    }

    // Restore bucket start offsets and inline insertion-sort tie runs (count >= 2) by ascending id.
    let mut work = n as u64;
    let mut cur = 0usize;
    for b in 0..RMAP_M {
        let cnt = scratch.counts[b] as usize;
        if cnt >= 2 {
            for i in (cur + 1)..(cur + cnt) {
                let key_id = scratch.sorted_id[i];
                let key_code = scratch.sorted_code[i];
                let mut j = i;
                while j > cur && scratch.sorted_id[j - 1] > key_id {
                    scratch.sorted_id[j] = scratch.sorted_id[j - 1];
                    scratch.sorted_code[j] = scratch.sorted_code[j - 1];
                    j -= 1;
                    work += 1;
                }
                scratch.sorted_id[j] = key_id;
                scratch.sorted_code[j] = key_code;
            }
        }
        cur += cnt;
    }

    // Exact circular wraparound fixed point c* = F_3(F_2(F_1(F_0(0)))).
    let mut c_star = 0isize;
    for q in 0..RMAP_Q {
        c_star = e_q[q].max(c_star + s_q[q]);
    }
    let mut in_q = [0usize; RMAP_Q];
    let mut carry = c_star;
    for q in 0..RMAP_Q {
        in_q[q] = carry as usize;
        carry = e_q[q].max(carry + s_q[q]);
    }

    // Quarter emission closure (zero shared mutable state across quarters!).
    let counts_ref = &scratch.counts[..];
    let codes_ref = &scratch.sorted_code[..n];
    let emit_quarter = |q: usize, q_out: &mut [u8]| {
        let base_b = q * RMAP_L;
        let prev_end = if q == 0 { q_end_item[RMAP_Q - 1] } else { q_end_item[q - 1] };
        let mut cursor = (prev_end + n - in_q[q]) % n;
        let mut backlog = in_q[q];
        let mut block = [0u32; 16];
        for blk in 0..(RMAP_L / 16) {
            let b0 = base_b + blk * 16;
            for k in 0..16 {
                backlog += counts_ref[b0 + k] as usize;
                if backlog > 0 {
                    block[k] = codes_ref[cursor];
                    cursor += 1;
                    if cursor == n {
                        cursor = 0;
                    }
                    backlog -= 1;
                } else {
                    block[k] = 0;
                }
            }
            rmap_pack16_into_36b(&block, &mut q_out[blk * 36..(blk + 1) * 36]);
        }
    };

    let q_bytes = RMAP_L * 18 / 8; // 16,992 B per quarter
    if workers <= 1 {
        for q in 0..RMAP_Q {
            emit_quarter(q, &mut out[q * q_bytes..(q + 1) * q_bytes]);
        }
    } else {
        let active_w = workers.min(RMAP_Q);
        let chunks_per_w = RMAP_Q / active_w;
        std::thread::scope(|s| {
            let mut rest = &mut out[..];
            for w in 0..active_w {
                let q_start = w * chunks_per_w;
                let q_end = if w + 1 == active_w { RMAP_Q } else { q_start + chunks_per_w };
                let (slice, next_rest) = rest.split_at_mut((q_end - q_start) * q_bytes);
                rest = next_rest;
                s.spawn(move || {
                    for q in q_start..q_end {
                        let off = (q - q_start) * q_bytes;
                        emit_quarter(q, &mut slice[off..off + q_bytes]);
                    }
                });
            }
        });
    }
    work
}

// --- W5 Component B: 57-Bucket Doubly-Linked CompactRadixHeapV2 + O(D+E) District Fold ---

const RADIX_NULL: u16 = 0x1FFF; // 13-bit NULL sentinel (never collides with node 0!)
const RADIX_UNREACH_DIST: u64 = (1u64 << 44) - 1;

impl RadixNode12 {
    #[inline(always)]
    fn lo(self) -> u64 {
        (self.w[0] as u64) | ((self.w[1] as u64) << 32)
    }

    #[inline(always)]
    fn new_unreachable() -> Self {
        let mut n = Self { w: [0; 3] };
        n.set_dist_hops_first(RADIX_UNREACH_DIST, 0xFFF, 0x3FFF);
        n.set_prev(RADIX_NULL);
        n.set_next(RADIX_NULL);
        n
    }

    #[inline(always)]
    fn dist(self) -> u64 {
        (self.lo() >> 12) & RADIX_UNREACH_DIST
    }

    #[inline(always)]
    fn hops(self) -> u16 {
        (self.lo() & 0xFFF) as u16
    }

    #[inline(always)]
    fn first_edge(self) -> u16 {
        (((self.lo() >> 56) & 0xFF) as u16) | (((self.w[2] & 0x3F) as u16) << 8)
    }

    #[inline(always)]
    fn key(self) -> u64 {
        self.lo() & ((1u64 << 56) - 1)
    }

    #[inline(always)]
    fn prev(self) -> u16 {
        ((self.w[2] >> 6) & 0x1FFF) as u16
    }

    #[inline(always)]
    fn next(self) -> u16 {
        ((self.w[2] >> 19) & 0x1FFF) as u16
    }

    #[inline(always)]
    fn set_dist_hops_first(&mut self, dist: u64, hops: u16, first: u16) {
        let d = dist & RADIX_UNREACH_DIST;
        let h = (hops as u64) & 0xFFF;
        let f_lo = (first as u64) & 0xFF;
        let f_hi = ((first >> 8) as u32) & 0x3F;
        let lo = h | (d << 12) | (f_lo << 56);
        self.w[0] = lo as u32;
        self.w[1] = (lo >> 32) as u32;
        self.w[2] = (self.w[2] & !0x3F) | f_hi;
    }

    #[inline(always)]
    fn set_prev(&mut self, p: u16) {
        self.w[2] = (self.w[2] & !(0x1FFF << 6)) | (((p & 0x1FFF) as u32) << 6);
    }

    #[inline(always)]
    fn set_next(&mut self, n: u16) {
        self.w[2] = (self.w[2] & !(0x1FFF << 19)) | (((n & 0x1FFF) as u32) << 19);
    }
}

impl CompactRadixHeapV2 {
    pub fn new() -> Self {
        Self {
            non_empty: 0,
            last_min_key: 0,
            heads: [RADIX_NULL; 57],
            tails: [RADIX_NULL; 57],
            b0_sum: 0,
            b0: [0; 64],
        }
    }

    #[inline(always)]
    pub fn reset(&mut self) {
        self.non_empty = 0;
        self.last_min_key = 0;
        self.heads.fill(RADIX_NULL);
        self.tails.fill(RADIX_NULL);
        self.b0_sum = 0;
        self.b0.fill(0);
    }

    /// Checked bucket lookup enforcing monotone radix-heap invariant `key >= last_min_key`
    /// and 56-bit span `(key ^ last_min_key) < (1 << 56)`. Returns `None` on non-monotone decrease.
    #[inline(always)]
    pub fn try_bucket_for(&self, key: u64) -> Option<usize> {
        if key < self.last_min_key {
            return None;
        }
        let x = key ^ self.last_min_key;
        if x == 0 {
            Some(0)
        } else {
            let b = (64 - x.leading_zeros()) as usize;
            if b < 57 { Some(b) } else { None }
        }
    }

    #[inline(always)]
    pub fn bucket_for(&self, key: u64) -> usize {
        self.try_bucket_for(key).expect(
            "CompactRadixHeapV2 monotonicity violation: key < last_min_key or >56-bit span",
        )
    }

    #[inline(always)]
    fn push_bucket(&mut self, nodes: &mut [RadixNode12], b: usize, u: u16) {
        if b == 0 {
            self.b0[(u >> 6) as usize] |= 1u64 << (u & 63);
            self.b0_sum |= 1u64 << (u >> 6);
            self.non_empty |= 1;
            return;
        }
        let old_tail = self.tails[b];
        nodes[u as usize].set_prev(old_tail);
        nodes[u as usize].set_next(RADIX_NULL);
        if old_tail == RADIX_NULL {
            self.heads[b] = u;
        } else {
            nodes[old_tail as usize].set_next(u);
        }
        self.tails[b] = u;
        self.non_empty |= 1u64 << b;
    }

    #[inline(always)]
    fn unlink_bucket(&mut self, nodes: &mut [RadixNode12], b: usize, u: u16) {
        if b == 0 {
            let w = (u >> 6) as usize;
            self.b0[w] &= !(1u64 << (u & 63));
            if self.b0[w] == 0 {
                self.b0_sum &= !(1u64 << w);
                if self.b0_sum == 0 {
                    self.non_empty &= !1;
                }
            }
            return;
        }
        let p = nodes[u as usize].prev();
        let n = nodes[u as usize].next();
        if p == RADIX_NULL {
            self.heads[b] = n;
        } else {
            nodes[p as usize].set_next(n);
        }
        if n == RADIX_NULL {
            self.tails[b] = p;
        } else {
            nodes[n as usize].set_prev(p);
        }
        nodes[u as usize].set_prev(RADIX_NULL);
        nodes[u as usize].set_next(RADIX_NULL);
        if self.heads[b] == RADIX_NULL {
            self.non_empty &= !(1u64 << b);
        }
    }

    /// Safe fallback when a non-monotone key decrease (`new_key < self.last_min_key`) arrives
    /// (e.g. A* heuristic overestimate, discounted portal, or D*-Lite reopening).
    /// Re-anchors `last_min_key = new_key` and re-buckets all resident elements with 0 heap allocs.
    fn rebucket_on_decrease(
        &mut self,
        nodes: &mut [RadixNode12],
        in_heap: &mut [u64],
        u: u16,
        old_key: u64,
        new_key: u64,
    ) {
        let w = (u as usize) >> 6;
        let bit = 1u64 << (u & 63);
        if (in_heap[w] & bit) != 0 {
            if let Some(old_b) = self.try_bucket_for(old_key) {
                self.unlink_bucket(nodes, old_b, u);
            } else {
                if ((self.b0[w] >> (u & 63)) & 1) != 0 {
                    self.unlink_bucket(nodes, 0, u);
                }
                for b in 1..57 {
                    let mut cur = self.heads[b];
                    let mut found = false;
                    while cur != RADIX_NULL {
                        if cur == u {
                            self.unlink_bucket(nodes, b, u);
                            found = true;
                            break;
                        }
                        cur = nodes[cur as usize].next();
                    }
                    if found {
                        break;
                    }
                }
            }
        } else {
            in_heap[w] |= bit;
        }

        let saved_heads = self.heads;
        let saved_b0 = self.b0;
        self.b0_sum = 0;
        self.b0.fill(0);
        let mut prev_non_empty = self.non_empty & !1;
        self.heads.fill(RADIX_NULL);
        self.tails.fill(RADIX_NULL);
        self.non_empty = 0;
        self.last_min_key = new_key;

        while prev_non_empty != 0 {
            let b = prev_non_empty.trailing_zeros() as usize;
            prev_non_empty &= prev_non_empty - 1;
            let mut cur = saved_heads[b];
            while cur != RADIX_NULL {
                let next = nodes[cur as usize].next();
                let nb = self.bucket_for(nodes[cur as usize].key());
                self.push_bucket(nodes, nb, cur);
                cur = next;
            }
        }

        for (i, mut m) in saved_b0.into_iter().enumerate() {
            while m != 0 {
                let v = ((i as u16) << 6) | m.trailing_zeros() as u16;
                m &= m - 1;
                let nb = self.bucket_for(nodes[v as usize].key());
                self.push_bucket(nodes, nb, v);
            }
        }
        // `new_key == self.last_min_key`, so `u` lands deterministically in bucket 0.
        self.push_bucket(nodes, 0, u);
    }

    /// Inserts `u` or updates its key to `new_key`, guarding `new_key >= last_min_key`.
    /// Returns `true` if `new_key < last_min_key` triggered safe non-monotone re-bucketing.
    #[inline(always)]
    pub fn insert_or_decrease_checked(
        &mut self,
        nodes: &mut [RadixNode12],
        in_heap: &mut [u64],
        u: u16,
        old_key: u64,
        new_key: u64,
    ) -> bool {
        assert!(
            (new_key >> 56) == 0,
            "CompactRadixHeapV2 key {new_key:#x} exceeds 56-bit key domain"
        );
        if new_key < self.last_min_key {
            self.rebucket_on_decrease(nodes, in_heap, u, old_key, new_key);
            return true;
        }
        let w = (u as usize) >> 6;
        let bit = 1u64 << (u & 63);
        let new_b = self.bucket_for(new_key);
        if (in_heap[w] & bit) != 0 {
            let old_b = self.bucket_for(old_key);
            if old_b != new_b {
                self.unlink_bucket(nodes, old_b, u);
                self.push_bucket(nodes, new_b, u);
            }
        } else {
            in_heap[w] |= bit;
            self.push_bucket(nodes, new_b, u);
        }
        false
    }

    #[inline(always)]
    pub fn insert_or_decrease(
        &mut self,
        nodes: &mut [RadixNode12],
        in_heap: &mut [u64],
        u: u16,
        old_key: u64,
        new_key: u64,
    ) {
        let _ = self.insert_or_decrease_checked(nodes, in_heap, u, old_key, new_key);
    }

    pub fn pop_min(
        &mut self,
        nodes: &mut [RadixNode12],
        in_heap: &mut [u64],
        ops: &mut u64,
    ) -> Option<u16> {
        if self.non_empty == 0 {
            return None;
        }
        if self.b0_sum == 0 {
            let b = self.non_empty.trailing_zeros() as usize;
            // The sole entry would move into bucket zero only to be
            // removed immediately. Its key and both link ends are known.
            if self.heads[b] == self.tails[b] {
                let u = self.heads[b];
                self.last_min_key = nodes[u as usize].key();
                self.heads[b] = RADIX_NULL;
                self.tails[b] = RADIX_NULL;
                self.non_empty &= !(1u64 << b);
                in_heap[(u as usize) >> 6] &= !(1u64 << (u & 63));
                *ops += 1;
                return Some(u);
            }
            // Find minimum key in bucket b.
            let mut cur = self.heads[b];
            let mut min_k = u64::MAX;
            while cur != RADIX_NULL {
                *ops += 1;
                let k = nodes[cur as usize].key();
                if k < min_k {
                    min_k = k;
                }
                cur = nodes[cur as usize].next();
            }
            self.last_min_key = min_k;
            // Redistribute bucket b into lower buckets (strictly < b).
            let mut node = self.heads[b];
            self.heads[b] = RADIX_NULL;
            self.tails[b] = RADIX_NULL;
            self.non_empty &= !(1u64 << b);
            while node != RADIX_NULL {
                *ops += 1;
                let next = nodes[node as usize].next();
                let nb = self.bucket_for(nodes[node as usize].key());
                self.push_bucket(nodes, nb, node);
                node = next;
            }
        }
        // All entries of bucket 0 share (dist, hops) and are final, because every arc raises the key.
        // The node index is therefore a canonical order, and it needs no sort.
        *ops += 1;
        let w = self.b0_sum.trailing_zeros();
        let best = ((w << 6) | self.b0[w as usize].trailing_zeros()) as u16;
        self.unlink_bucket(nodes, 0, best);
        in_heap[(best as usize) >> 6] &= !(1u64 << (best & 63));
        Some(best)
    }
}

#[derive(Clone, Copy)]
struct TransitEdge {
    to: u16,
    weight: u32,
}

/// A frozen directed graph. A closed edge keeps its CSR ordinal, including
/// when it is the first edge of a route. Zero through 16,383 are all valid
/// ordinals. Unreachable is distinguished by distance, never by first_edge.
#[derive(Clone, Copy)]
struct TransitCsr<'a> {
    rows: &'a [usize],
    edges: &'a [TransitEdge],
    closed: &'a [u64],
    revision: u64,
}

impl<'a> TransitCsr<'a> {
    fn bind(rows: &'a [usize], edges: &'a [TransitEdge], closed: &'a [u64], revision: u64) -> Result<Self, &'static str> {
        if !(2..=4097).contains(&rows.len()) || edges.len() > 16_384
            || rows[0] != 0 || rows.last() != Some(&edges.len())
            || rows.windows(2).any(|r| r[0] > r[1])
            || edges.iter().any(|e| e.to as usize >= rows.len() - 1)
            || (!closed.is_empty() && closed.len() != edges.len().div_ceil(64))
        {
            return Err("bad_csr");
        }
        Ok(Self { rows, edges, closed, revision })
    }
}

#[derive(Default, Copy, Clone, Debug)]
struct RouteSlice {
    pops: u32,
    inspections: u32,
    heap_ops: u64,
}

struct RadixRoute<'a> {
    graph: TransitCsr<'a>,
    src: u16,
    row: Option<(u16, u16)>,
    stale: bool,
    heap: &'a mut CompactRadixHeapV2,
    nodes: &'a mut [RadixNode12],
    queued: &'a mut [u64],
    settled: &'a mut [u64],
}

impl<'a> RadixRoute<'a> {
    fn start(graph: TransitCsr<'a>, src: u16, heap: &'a mut CompactRadixHeapV2,
             nodes: &'a mut [RadixNode12], queued: &'a mut [u64], settled: &'a mut [u64]) -> Result<Self, &'static str> {
        let n = graph.rows.len() - 1;
        if src as usize >= n || nodes.len() < n || queued.len() < n.div_ceil(64) || settled.len() < n.div_ceil(64) {
            return Err("bad_route_extent");
        }
        heap.reset();
        nodes[..n].fill(RadixNode12::new_unreachable());
        queued.fill(0);
        settled.fill(0);
        nodes[src as usize].set_dist_hops_first(0, 0, 0);
        heap.insert_or_decrease(nodes, queued, src, 0, 0);
        Ok(Self { graph, src, row: None, stale: false, heap, nodes: &mut nodes[..n], queued, settled })
    }

    fn complete(&self) -> bool { self.row.is_none() && self.heap.non_empty == 0 }

    fn publish(&self, revision: u64) -> Option<&[RadixNode12]> {
        (!self.stale && self.complete() && self.graph.revision == revision).then_some(self.nodes)
    }

    /// The revision is supplied by the authoritative cut. Every edit changes
    /// it. On mismatch drop the whole attempt, even if the target is settled.
    /// Charge blocked/settled arcs too. Resume the partial row before a pop.
    fn advance(&mut self, revision: u64) -> Result<RouteSlice, &'static str> {
        if self.stale || revision != self.graph.revision {
            self.stale = true;
            return Err("stale_route");
        }
        let mut s = RouteSlice::default();
        while s.inspections < 1_800 {
            let (u, start) = if let Some((u, next)) = self.row.take() {
                (u, next as usize)
            } else {
                if s.pops == 1_800 || s.heap_ops >= 53_744 { break; }
                let Some(u) = self.heap.pop_min(self.nodes, self.queued, &mut s.heap_ops) else { break };
                self.settled[(u as usize) >> 6] |= 1u64 << (u & 63);
                s.pops += 1;
                (u, self.graph.rows[u as usize])
            };
            let from = self.nodes[u as usize];
            let end = self.graph.rows[u as usize + 1];
            let stop = end.min(start + (1_800 - s.inspections) as usize);
            s.inspections += (stop - start) as u32;
            for i in start..stop {
                if !self.graph.closed.is_empty() && (self.graph.closed[i >> 6] >> (i & 63)) & 1 != 0 {
                    continue;
                }
                let e = self.graph.edges[i];
                let v = e.to as usize;
                if self.settled[v >> 6] & (1u64 << (v & 63)) != 0 { continue; }
                // Any improving path is simple. At most 4095 hops even
                // with zero-cost cycles, at most 4095 * u32::MAX cost.
                let dist = from.dist() + e.weight as u64;
                let hops = from.hops() + 1;
                let first = if u == self.src { i as u16 } else { from.first_edge() };
                let new = (dist << 12) | hops as u64;
                let old = self.nodes[v].key();
                if new < old {
                    self.nodes[v].set_dist_hops_first(dist, hops, first);
                    // Every strict improvement increases neither the bucket
                    // index nor the number of active copies of this node.
                    if old == (1 << 56) - 1 {
                        s.heap_ops += 1;
                    } else if self.heap.bucket_for(old) != self.heap.bucket_for(new) {
                        s.heap_ops += 2;
                    }
                    self.heap.insert_or_decrease(self.nodes, self.queued, e.to, old, new);
                } else if new == old && first < self.nodes[v].first_edge() {
                    // The packed heap key excludes first_edge. Every possible
                    // predecessor is earlier in (distance, hops).
                    self.nodes[v].set_dist_hops_first(dist, hops, first);
                }
            }
            if stop < end { self.row = Some((u, stop as u16)); }
        }
        assert!(s.heap_ops <= 65_535);
        Ok(s)
    }
}

fn route_to_completion(graph: TransitCsr<'_>, src: u16, heap: &mut CompactRadixHeapV2,
                       nodes: &mut [RadixNode12], in_heap: &mut [u64], settled: &mut [u64]) -> u64 {
    let mut route = RadixRoute::start(graph, src, heap, nodes, in_heap, settled).unwrap();
    let mut work = 1; // initial enqueue
    for _ in 0..20 {
        let s = route.advance(graph.revision).unwrap();
        work += s.inspections as u64 + s.heap_ops;
        if route.publish(graph.revision).is_some() { return work; }
    }
    panic!("route exceeded the D24 frozen-graph reservation")
}

#[cfg(test)]
fn dijkstra_radix_v2(
    n: usize,
    row_ptr: &[usize],
    edges: &[TransitEdge],
    src: u16,
    heap: &mut CompactRadixHeapV2,
    nodes: &mut [RadixNode12],
    in_heap: &mut [u64],
    settled: &mut [u64],
) -> u64 {
    assert_eq!(n + 1, row_ptr.len());
    let graph = TransitCsr::bind(row_ptr, edges, &[], 0).unwrap();
    route_to_completion(graph, src, heap, nodes, in_heap, settled)
}

/// Capacity of the reference router's queue. The W5 graph never makes it grow (asserted after the timed loops).
const W5_HEAP_CAP: usize = 1_024;

type RouterQueue = std::collections::BinaryHeap<std::cmp::Reverse<(u64, u16, u16)>>;

fn dijkstra_binary_heap(q: &mut RouterQueue, n: usize, row_ptr: &[usize], edges: &[TransitEdge], src: u16, dist: &mut [u64], hops: &mut [u16], first_edge: &mut [u16], settled: &mut [bool]) -> u64 {
    use std::cmp::Reverse;
    dist[..n].fill(RADIX_UNREACH_DIST); hops[..n].fill(0xFFF); first_edge[..n].fill(0x3FFF); settled[..n].fill(false);
    dist[src as usize] = 0; hops[src as usize] = 0; first_edge[src as usize] = 0;
    q.clear();
    q.push(Reverse((0, 0, src)));
    let mut ops = 1u64;
    while let Some(Reverse((k, fe, u))) = q.pop() {
        ops += 1;
        let u = u as usize;
        if settled[u] { continue; }
        let _ = (k, fe);
        settled[u] = true;
        for e_idx in row_ptr[u]..row_ptr[u + 1] {
            let e = edges[e_idx]; let v = e.to as usize; ops += 1;
            if settled[v] { continue; }
            let cd = dist[u] + e.weight as u64; let ch = hops[u] + 1;
            let cf = if u == src as usize { e_idx as u16 } else { first_edge[u] };
            let ck = (cd << 12) | ch as u64; let ok = (dist[v] << 12) | hops[v] as u64;
            if ck < ok || (ck == ok && cf < first_edge[v]) { dist[v] = cd; hops[v] = ch; first_edge[v] = cf; q.push(Reverse((ck, cf, v as u16))); ops += 1; }
        }
    }
    ops
}

// --- W5 Component C: Epoch-Stamped Lazy-Clear Ws5SieveV2 ---

const SIEVE_WORDS: usize = 1_563; // 100,000 citizens
const SIEVE_BLOCKS: usize = 25;   // ceil(1,563 / 64)

/// W5: Zero-wraparound, fixed-budget (448 B DA) lazy-clear SIEVE summary header.
/// Replaces unbudgeted word_epoch + wrapping u16 epoch with idempotent `pending_clear_mask: [u64; 25]`.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Ws5SieveSummary448 {
    summary_unvisited: [u64; SIEVE_BLOCKS],  // 200 B
    pending_clear_mask: [u64; SIEVE_BLOCKS], // 200 B: O(1) 1-word lazy block clear, 0 wraparound ever!
    hand_word: u32,                          // 4 B
    hand_bit: u32,                           // 4 B
    _pad: [u8; 40],                          // 40 B -> 448 B exact!
}
const _: () = assert!(size_of::<Ws5SieveSummary448>() == 448);

struct Ws5SieveV2 {
    /// Live words: 1,563 for the DA hot table, 391 for ML. The summary header holds up to 25 blocks.
    words: usize,
    evictable: Vec<u64>,
    visited: Vec<u64>,
    ctrl: Ws5SieveSummary448,
}

impl Ws5SieveV2 {
    fn new(evictable_init: &[u64], visited_init: &[u64]) -> Self {
        assert!(evictable_init.len() == visited_init.len() && (1..=SIEVE_BLOCKS * 64).contains(&evictable_init.len()));
        let mut s = Self {
            words: evictable_init.len(),
            evictable: evictable_init.to_vec(),
            visited: visited_init.to_vec(),
            ctrl: Ws5SieveSummary448 {
                summary_unvisited: [0u64; SIEVE_BLOCKS],
                pending_clear_mask: [0u64; SIEVE_BLOCKS],
                hand_word: 0,
                hand_bit: 0,
                _pad: [0u8; 40],
            },
        };
        s.rebuild_summary();
        s
    }

    fn reset_from_precomputed(
        &mut self,
        evictable_init: &[u64],
        visited_init: &[u64],
        ctrl_init: &Ws5SieveSummary448,
    ) {
        self.evictable.copy_from_slice(evictable_init);
        self.visited.copy_from_slice(visited_init);
        self.ctrl = *ctrl_init;
    }

    fn rebuild_summary(&mut self) {
        for w in 0..self.words {
            self.classify(w);
        }
    }

    /// Word state (summary, pending): (1,0) has an unvisited candidate; (1,1) a clear is pending, so every
    /// evictable slot is a candidate; (0,0) all evictable slots visited; (0,1) nothing evictable.
    #[inline(always)]
    fn classify(&mut self, w: usize) {
        let (blk, bit) = (w >> 6, 1u64 << (w & 63));
        self.ctrl.summary_unvisited[blk] &= !bit;
        self.ctrl.pending_clear_mask[blk] &= !bit;
        if self.evictable[w] == 0 {
            self.ctrl.pending_clear_mask[blk] |= bit;
        } else if (self.evictable[w] & !self.visited[w]) != 0 {
            self.ctrl.summary_unvisited[blk] |= bit;
        }
    }

    #[inline(always)]
    fn materialize_word(&mut self, w: usize) {
        let (blk, bit) = (w >> 6, 1u64 << (w & 63));
        if (self.ctrl.summary_unvisited[blk] & self.ctrl.pending_clear_mask[blk] & bit) != 0 {
            self.visited[w] &= !self.evictable[w];
            self.ctrl.pending_clear_mask[blk] &= !bit;
        }
    }

    /// The hand passes the words `r` of a block: clear their visited bits lazily, in O(1).
    #[inline(always)]
    fn pass_words(&mut self, blk: usize, r: u64) {
        let empty = self.ctrl.pending_clear_mask[blk] & !self.ctrl.summary_unvisited[blk] & r;
        self.ctrl.pending_clear_mask[blk] |= r;
        self.ctrl.summary_unvisited[blk] = (self.ctrl.summary_unvisited[blk] | r) & !empty;
    }

    #[inline(always)]
    fn mark_visited(&mut self, slot: usize) {
        let w = slot >> 6;
        self.materialize_word(w);
        self.visited[w] |= 1u64 << (slot & 63);
        self.classify(w);
    }

    /// A slot enters or leaves the evictable set. It enters unvisited.
    #[cfg(test)]
    fn set_evictable(&mut self, slot: usize, on: bool) {
        let (w, bit) = (slot >> 6, 1u64 << (slot & 63));
        self.materialize_word(w);
        self.visited[w] &= !bit;
        if on { self.evictable[w] |= bit } else { self.evictable[w] &= !bit }
        self.classify(w);
    }

    #[inline(always)]
    fn take(&mut self, w: usize, unvis: u64, reach: u64) -> usize {
        let b = unvis.trailing_zeros();
        self.visited[w] &= !(self.evictable[w] & ((1u64 << b) - 1) & reach);
        self.evictable[w] &= !(1u64 << b);
        self.classify(w);
        self.ctrl.hand_bit = (b + 1) & 63;
        self.ctrl.hand_word = if b < 63 { w as u32 } else if w + 1 == self.words { 0 } else { (w + 1) as u32 };
        (w << 6) + b as usize
    }

    /// Words read: at most 28 (DA) or 10 (ML) when every evictable slot is visited, else at most 52 or 16.
    /// `None` only when nothing is evictable; the hand and both masks then keep their values.
    fn evict_one(&mut self, words_touched: &mut u64) -> Option<usize> {
        let hand = (self.ctrl.hand_word, self.ctrl.hand_bit);
        let mut passed = 0usize;
        while passed <= 2 * self.words + 1 {
            if self.ctrl.hand_bit > 0 {
                let w = self.ctrl.hand_word as usize;
                *words_touched += 1;
                self.materialize_word(w);
                let reach = !0u64 << self.ctrl.hand_bit;
                let elig = self.evictable[w] & reach;
                let unvis = elig & !self.visited[w];
                if unvis != 0 {
                    return Some(self.take(w, unvis, reach));
                }
                self.visited[w] &= !elig;
                self.classify(w);
                self.ctrl.hand_word = if w + 1 == self.words { 0 } else { (w + 1) as u32 };
                self.ctrl.hand_bit = 0;
                passed += 1;
            }
            let hw = self.ctrl.hand_word as usize;
            let blk = hw >> 6;
            let end = ((blk + 1) << 6).min(self.words);
            let from_hand = (!0u64 << (hw & 63)) & (!0u64 >> (63 - ((end - 1) & 63)));
            *words_touched += 1;
            let cand = self.ctrl.summary_unvisited[blk] & from_hand;
            if cand == 0 {
                self.pass_words(blk, from_hand);
                passed += end - hw;
                self.ctrl.hand_word = if end == self.words { 0 } else { end as u32 };
                continue;
            }
            let t = cand.trailing_zeros();
            self.pass_words(blk, from_hand & ((1u64 << t) - 1));
            let w = (blk << 6) + t as usize;
            *words_touched += 1;
            self.materialize_word(w);
            let unvis = self.evictable[w] & !self.visited[w];
            debug_assert!(unvis != 0);
            return Some(self.take(w, unvis, !0));
        }
        (self.ctrl.hand_word, self.ctrl.hand_bit) = hand;
        None
    }
}

fn sieve_naive_evict(
    evictable: &mut [u64],
    visited: &mut [u64],
    hand: &mut usize,
    words_touched: &mut u64,
) -> Option<usize> {
    let n = evictable.len();
    let initial = *hand;
    for _ in 0..=(2 * n) {
        let w = *hand >> 6;
        let b = *hand & 63;
        *words_touched += 1;
        let hi = u64::MAX << b;
        let c = evictable[w] & !visited[w] & hi;
        if c != 0 {
            let t = c.trailing_zeros() as usize;
            visited[w] &= !(evictable[w] & hi & ((1u64 << t) - 1));
            evictable[w] &= !(1u64 << t);
            let s = (w << 6) + t;
            *hand = if s + 1 == n * 64 { 0 } else { s + 1 };
            return Some(s);
        }
        visited[w] &= !(evictable[w] & hi);
        *hand = if w + 1 == n { 0 } else { (w + 1) << 6 };
    }
    *hand = initial;
    None
}

fn build_w5_transit_graph(n: usize, seed: u64) -> (Vec<usize>, Vec<TransitEdge>) {
    let mut rng = SplitMix64::new(seed);
    let mut row_ptr = Vec::with_capacity(n + 1);
    let mut edges = Vec::with_capacity(n * 4);
    row_ptr.push(0);
    for u in 0..n {
        // Ring edge (include zero-cost arcs every 16th node to stress bucket-0 monotonicity!)
        let w0 = if (u & 15) == 0 {
            0
        } else if (u & 63) == 1 {
            // Large weight > 2^31 to prove u44 range (breaks legacy 32-bucket radix heap!)
            0x9000_0000
        } else {
            (rng.next_u32() & 0x3FFF) + 1
        };
        edges.push(TransitEdge {
            to: ((u + 1) % n) as u16,
            weight: w0,
        });
        for _ in 0..3 {
            let to = (rng.next_u32() as usize) % n;
            if to != u {
                let w = if (rng.next_u32() & 31) == 0 {
                    0
                } else {
                    (rng.next_u32() & 0x7FFF) + 1
                };
                edges.push(TransitEdge {
                    to: to as u16,
                    weight: w,
                });
            }
        }
        row_ptr.push(edges.len());
    }
    (row_ptr, edges)
}

pub fn run_w5_worldscale_rmap_radix_sieve() -> KernelReport {
    let mut rng = SplitMix64::new(0xD240_0005);

    // 1. Reverse Map setup: 7,200 live citizens (28.8% load, genuinely colliding/mixed unique IDs!)
    const RMAP_LIVE: usize = 7_200; // 28.8% of 25k
    let mut naive_rows = vec![NaiveHotRow16::default(); RMAP_LIVE];
    let mut soa_ids = vec![0u32; RMAP_LIVE];
    // Generate mixed colliding + scattered strictly unique IDs:
    // First 1,024 keys hash into the first 8 homes of each 1,024-home group,
    // remaining 6,176 keys span scattered unique IDs.
    let mut produced = 0usize;
    let mut cand = 1u32;
    while produced < 1_024 {
        let hm = rmap_home(rmap_hash(cand));
        if (hm & 0x3FF) < 8 {
            naive_rows[produced].id = cand;
            soa_ids[produced] = cand;
            produced += 1;
        }
        cand = cand.wrapping_add(1);
    }
    let mut scattered = cand.max(0x0010_0000);
    while produced < RMAP_LIVE {
        naive_rows[produced].id = scattered;
        soa_ids[produced] = scattered;
        scattered = scattered.wrapping_add(137);
        produced += 1;
    }

    let mut naive_rmap_buf = vec![0u8; RMAP_BYTES];
    let mut v2_rmap_buf = vec![0u8; RMAP_BYTES];
    let mut v2_rmap_buf_w4 = vec![0u8; RMAP_BYTES];
    let mut rmap_scratch = RmapV2Scratch::new(RMAP_LIVE);
    let mut links = vec![0u16; RMAP_LIVE];

    // 2. Transit Dijkstra setup: 1,024 nodes, ~4,096 edges + 256 districts x 368 cuts
    const GRAPH_N: usize = 1_024;
    let (row_ptr, edges) = build_w5_transit_graph(GRAPH_N, 0xD240_5757);
    let graph = TransitCsr::bind(&row_ptr, &edges, &[], 1).unwrap();
    let mut naive_dist = vec![0u64; GRAPH_N];
    let mut naive_hops = vec![0u16; GRAPH_N];
    let mut naive_fe = vec![0u16; GRAPH_N];
    let mut naive_settled = vec![false; GRAPH_N];
    let mut naive_queue = RouterQueue::with_capacity(W5_HEAP_CAP);

    let mut v2_heap = CompactRadixHeapV2::new();
    let mut v2_nodes = vec![RadixNode12::new_unreachable(); GRAPH_N];
    let mut v2_in_heap = vec![0u64; (GRAPH_N + 63) / 64];
    let mut v2_settled = vec![0u64; (GRAPH_N + 63) / 64];

    // Hourly district fold cuts (368 cuts across 256 districts)
    const DISTRICTS: usize = 256;
    const CUTS: usize = 368;
    let mut cut_district = [0u16; CUTS];
    let mut cut_val = [0u32; CUTS];
    for i in 0..CUTS {
        cut_district[i] = (rng.next_u32() as u16) & 0xFF;
        cut_val[i] = (rng.next_u32() & 0xFFFF) + 1;
    }
    let mut dist_sums_naive = [0u64; DISTRICTS];
    let mut dist_sums_v2 = [0u64; DISTRICTS];

    // 3. Ws5SieveV2. All evictable slots except one near the end are visited.
    let mut evict_init = vec![0u64; SIEVE_WORDS];
    let mut visit_init = vec![0u64; SIEVE_WORDS];
    for w in 0..SIEVE_WORDS {
        if (w % 17) == 0 {
            evict_init[w] = 0x0001_0001_0001_0001u64;
            visit_init[w] = 0x0001_0001_0001_0001u64;
        }
    }
    // Place one unvisited near end of table
    evict_init[SIEVE_WORDS - 3] |= 1u64 << 19;
    visit_init[SIEVE_WORDS - 3] &= !(1u64 << 19);

    let mut naive_evict = evict_init.clone();
    let mut naive_visit = visit_init.clone();
    let mut v2_sieve = Ws5SieveV2::new(&evict_init, &visit_init);
    let sieve_ctrl_init = v2_sieve.ctrl;

    // Pre-verify invariants before timing!
    let rmap_p = rmap_build_naive_aos(&naive_rows, &mut naive_rmap_buf);
    let _ = rmap_build_monoid_soa(&soa_ids[..RMAP_LIVE], &mut v2_rmap_buf, &mut rmap_scratch, 1);
    let _ = rmap_build_monoid_soa(&soa_ids[..RMAP_LIVE], &mut v2_rmap_buf_w4, &mut rmap_scratch, 4);
    let rmap_w1_exact = naive_rmap_buf == v2_rmap_buf;
    let rmap_w4_exact = v2_rmap_buf == v2_rmap_buf_w4;
    drop((rmap_scratch, v2_rmap_buf_w4));
    let (seq_ok, _) = rmap_selector_v2(&[100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 0, 0], 16);

    let _ = dijkstra_binary_heap(
        &mut naive_queue,
        GRAPH_N,
        &row_ptr,
        &edges,
        0,
        &mut naive_dist,
        &mut naive_hops,
        &mut naive_fe,
        &mut naive_settled,
    );
    let _ = route_to_completion(
        graph,
        0,
        &mut v2_heap,
        &mut v2_nodes,
        &mut v2_in_heap,
        &mut v2_settled,
    );
    let mut dijkstra_exact = true;
    for u in 0..GRAPH_N {
        if v2_nodes[u].dist() != naive_dist[u]
            || v2_nodes[u].hops() != naive_hops[u]
            || v2_nodes[u].first_edge() != naive_fe[u]
        {
            dijkstra_exact = false;
            break;
        }
    }

    // Verify SIEVE victim sequence parity over 16 evictions (including revisit stress!)
    let mut sieve_exact = true;
    naive_evict.copy_from_slice(&evict_init);
    naive_visit.copy_from_slice(&visit_init);
    v2_sieve.reset_from_precomputed(&evict_init, &visit_init, &sieve_ctrl_init);
    let mut n_hand = 0usize;
    let mut dummy_w = 0u64;
    for step in 0..16 {
        if step == 4 {
            let slot = (SIEVE_WORDS - 3) * 64 + 19;
            naive_visit[SIEVE_WORDS - 3] |= 1u64 << 19;
            v2_sieve.mark_visited(slot);
        }
        let a = sieve_naive_evict(&mut naive_evict, &mut naive_visit, &mut n_hand, &mut dummy_w);
        let b = v2_sieve.evict_one(&mut dummy_w);
        if a != b {
            sieve_exact = false;
            break;
        }
    }

    // The checks after the timed runs must not read what the checks above left behind.
    v2_rmap_buf.fill(0);
    v2_nodes.fill(RadixNode12::new_unreachable());

    // Timed baseline. Its buffers and its queue are allocated before.
    let mut base_work = 0u64;
    let mut final_hand = 0;
    let (base_us, base_observation) = measure_us(2, 5, || {
        let mut w = rmap_build_naive_aos(&naive_rows, &mut naive_rmap_buf);
        w += dijkstra_binary_heap(
            &mut naive_queue,
            GRAPH_N,
            &row_ptr,
            &edges,
            0,
            &mut naive_dist,
            &mut naive_hops,
            &mut naive_fe,
            &mut naive_settled,
        );
        // Direct district fold, one visit per cut
        dist_sums_naive.fill(0);
        for c in 0..CUTS { w += 1; dist_sums_naive[cut_district[c] as usize] += cut_val[c] as u64; }
        // Naive SIEVE 8 evictions
        naive_evict.copy_from_slice(&evict_init);
        naive_visit.copy_from_slice(&visit_init);
        let mut hand = 0usize;
        let mut acc = 0u64;
        for _ in 0..8 {
            if let Some(v) = sieve_naive_evict(&mut naive_evict, &mut naive_visit, &mut hand, &mut w) {
                acc = mix_u64(acc, v as u64);
            }
        }
        base_work = w;
        let h_rmap = fnv1a64(&naive_rmap_buf[..256]);
        final_hand = hand;
        let h_dijk = mix_u64(naive_dist[GRAPH_N - 1], naive_fe[GRAPH_N - 1] as u64);
        let h_dist = dist_sums_naive.iter().fold(0u64, |a, &x| mix_u64(a, x));
        black_box_u64(mix_u64(mix_u64(acc, h_rmap), mix_u64(h_dijk, h_dist)))
    });

    // Timed WorldSimCore v2. Its buffers are allocated before.
    let mut v2_work = 0u64;
    let (v2_us, v2_digest) = measure_us(2, 5, || {
        let map = rmap_restore::<18>(&soa_ids, &mut v2_rmap_buf, &mut links, 16 * RMAP_LIVE as u64).unwrap();
        assert_eq!(map.probes, rmap_p);
        let mut w = map.work;
        w += route_to_completion(
            graph,
            0,
            &mut v2_heap,
            &mut v2_nodes,
            &mut v2_in_heap,
            &mut v2_settled,
        );
        // This fixture asks for final sums only. Stable per-district
        // receipt order and the live hourly cursor are separate workloads.
        dist_sums_v2.fill(0);
        for c in 0..CUTS { w += 1; dist_sums_v2[cut_district[c] as usize] += cut_val[c] as u64; }
        // Ws5SieveV2 8 evictions
        v2_sieve.reset_from_precomputed(&evict_init, &visit_init, &sieve_ctrl_init);
        let mut acc = 0u64;
        for _ in 0..8 {
            if let Some(v) = v2_sieve.evict_one(&mut w) {
                acc = mix_u64(acc, v as u64);
            }
        }
        v2_work = w;
        let h_rmap = fnv1a64(&v2_rmap_buf[..256]);
        let h_dijk = mix_u64(v2_nodes[GRAPH_N - 1].dist(), v2_nodes[GRAPH_N - 1].first_edge() as u64);
        let h_dist = dist_sums_v2.iter().fold(0u64, |a, &x| mix_u64(a, x));
        black_box_u64(mix_u64(mix_u64(acc, h_rmap), mix_u64(h_dijk, h_dist)))
    });

    // The same comparison for the buffers of the last timed call.
    let rmap_w1_exact = rmap_w1_exact && naive_rmap_buf == v2_rmap_buf;
    let dijkstra_exact = dijkstra_exact
        && (0..GRAPH_N).all(|u| {
            let n = &v2_nodes[u];
            (n.dist(), n.hops(), n.first_edge()) == (naive_dist[u], naive_hops[u], naive_fe[u])
        });
    let dist_exact = dist_sums_naive == dist_sums_v2;
    for w in 0..SIEVE_WORDS { v2_sieve.materialize_word(w); }
    sieve_exact &= naive_evict == v2_sieve.evictable && naive_visit == v2_sieve.visited
        && final_hand == v2_sieve.ctrl.hand_word as usize * 64 + v2_sieve.ctrl.hand_bit as usize;
    let invariant_ok = rmap_w1_exact && rmap_w4_exact && seq_ok && dijkstra_exact && sieve_exact
        && dist_exact && base_observation == v2_digest;

    // Pin every logical output, including the hand and the unreachable
    // labels. Derived queue linkage and lazy-clear representations may vary.
    let mut digest = mix_u64(v2_digest, fnv1a64(&v2_rmap_buf));
    for n in &v2_nodes { digest = mix_u64(mix_u64(digest, n.key()), n.first_edge() as u64); }
    digest = mix_u64(digest, final_hand as u64);
    for (&a, &b) in v2_sieve.evictable.iter().zip(&v2_sieve.visited) { digest = mix_u64(mix_u64(digest, a), b); }

    assert_eq!(naive_queue.capacity(), W5_HEAP_CAP);

    // Payloads of the measured owner prefix, map, route, district sums and
    // mutable SIEVE. Exclude common graph/cut inputs, reset images, allocator
    // overhead, frames and independent verification controls. The full owner
    // keeps its other fields even when the map reads just the ID column.
    let base_bytes = (size_of_val(&naive_rows[..RMAP_LIVE])
        + size_of_val(&naive_rmap_buf[..])
        + naive_queue.capacity() * size_of::<std::cmp::Reverse<(u64, u16, u16)>>()
        + size_of_val(&naive_dist[..])
        + size_of_val(&naive_hops[..])
        + size_of_val(&naive_fe[..])
        + size_of_val(&naive_settled[..])
        + size_of_val(&dist_sums_naive)
        + size_of_val(&naive_evict[..])
        + size_of_val(&naive_visit[..])) as u64;
    let v2_bytes = (size_of_val(&soa_ids[..RMAP_LIVE])
        + size_of_val(&v2_rmap_buf[..])
        + size_of_val(&links[..]) + size_of::<[u64; RMAP_GROUP_WORDS]>()
        + size_of::<CompactRadixHeapV2>()
        + size_of::<RadixRoute>() + size_of::<RouteSlice>()
        + size_of_val(&v2_nodes[..])
        + size_of_val(&v2_in_heap[..])
        + size_of_val(&v2_settled[..])
        + size_of_val(&dist_sums_v2)
        + size_of_val(&v2_sieve.evictable[..])
        + size_of_val(&v2_sieve.visited[..])
        + size_of::<Ws5SieveSummary448>()) as u64;

    KernelReport {
        id: "W5",
        name: "worldscale_rmap_radix_sieve_v2",
        subsystem: "D24 WS1/WS2/WS5",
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
        invariant_ok,
        notes: format!(
            "fifo_probes={rmap_p} rmap_w1_w4_exact={} dijk_57bkt_exact={} sieve_exact={} dist_fold_exact={}",
            rmap_w1_exact && rmap_w4_exact,
            dijkstra_exact,
            sieve_exact,
            dist_exact
        ),
    }
}

// ============================================================================
// W6 · rollback_delta_taint_v2 (D25 NW2 / sapphire_delta512)
// ============================================================================

impl LtHashSim256 {
    pub const fn zero() -> Self {
        Self { lanes: [0u32; 64] }
    }

    #[inline(always)]
    pub fn mix_entry(tag: u64, val: u64) -> [u32; 4] {
        let h0 = mix_u64(tag, val);
        let h1 = mix_u64(h0 ^ 0x9E37_79B9_7F4A_7C15, val.wrapping_mul(0xBF58_476D_1CE4_E5B9));
        [
            h0 as u32,
            (h0 >> 32) as u32,
            h1 as u32,
            (h1 >> 32) as u32,
        ]
    }

    #[inline(always)]
    pub fn add_entry(&mut self, part: usize, val: u64) {
        let base = (part & 15) * 4;
        let h = Self::mix_entry(part as u64, val);
        for k in 0..4 {
            self.lanes[base + k] = self.lanes[base + k].wrapping_add(h[k]);
        }
    }

    #[inline(always)]
    pub fn sub_entry(&mut self, part: usize, val: u64) {
        let base = (part & 15) * 4;
        let h = Self::mix_entry(part as u64, val);
        for k in 0..4 {
            self.lanes[base + k] = self.lanes[base + k].wrapping_sub(h[k]);
        }
    }

    pub fn digest(&self) -> u64 {
        let mut acc = 0xCBF2_9CE4_8422_2325u64;
        for &l in &self.lanes {
            acc = mix_u64(acc, l as u64);
        }
        acc
    }
}


/// Mode 5 entry of SZV-512 v2.1 (D25): one +1 or -1 rebase of a whole age segment. 10 B header, then the
/// lanes that held 255 before the +1. `exceptions` holds their number, so there is no second count.
///   `stripe_id: u32 @0 | code: u16 @4 = 0xC000 | sub_op: u8 @6 = 5 | run_len: u8 @7 | exceptions: u16 @8`
struct Mode5Packet {
    header: [u8; 10],
    exceptions: [u32; 1_024],
}

impl Mode5Packet {
    const MAX_EXCEPTIONS: usize = 1_024;
    const MAX_BYTES: usize = 10 + 4 * Self::MAX_EXCEPTIONS;
    const CODE: u16 = 0xC000;
    const SUB_OP: u8 = 0x05;
    /// Bits 0 to 10 of `exceptions` are the count, bits 11 to 14 are zero, and bit 15 set means -1.
    const COUNT_BITS: u16 = 0x07FF;
    const MINUS_ONE: u16 = 0x8000;

    fn new() -> Self {
        Self { header: [0u8; 10], exceptions: [0; 1_024] }
    }

    fn field(&self) -> u16 {
        u16::from_le_bytes([self.header[8], self.header[9]])
    }

    /// Lanes of the segment: 512 for each stripe.
    fn lanes(&self) -> usize {
        self.header[7] as usize * 512
    }

    /// Preflight the frozen source before touching any destination. Count
    /// all saturated bytes for the lease, but list only occupied ones. On
    /// cap overflow the prefix alone already proves the raw lease is due.
    fn prepare_forward(
        &mut self,
        start_stripe: u32,
        run_len: u8,
        occupied: impl Fn(usize) -> bool,
        age_hi: &[u8],
    ) -> Result<usize, &'static str> {
        if run_len == 0 || age_hi.len() != run_len as usize * 512 {
            return Err("mode5_segment_length_mismatch");
        }
        if start_stripe.checked_add(run_len as u32 - 1).is_none() { return Err("mode5_stripe_overflow"); }
        self.header[7] = 0;
        let (mut count, mut saturated) = (0, 0);
        for (word, bytes) in age_hi.as_chunks::<8>().0.iter().enumerate() {
            // Low seven bits plus one cannot carry into the next byte.
            // The resulting high bit AND the original high bit means 255.
            let v = u64::from_le_bytes(*bytes);
            let mut mask = v & (v & 0x7f7f_7f7f_7f7f_7f7f).wrapping_add(0x0101_0101_0101_0101)
                & 0x8080_8080_8080_8080;
            while mask != 0 {
                let i = word * 8 + (mask.trailing_zeros() as usize >> 3);
                mask &= mask - 1;
                saturated += 1;
                if occupied(i) {
                    if count == Self::MAX_EXCEPTIONS {
                        return Err("mode5_exception_cap_exceeded_fallback");
                    }
                    self.exceptions[count] = i as u32;
                    count += 1;
                }
            }
        }
        self.header[0..4].copy_from_slice(&start_stripe.to_le_bytes());
        self.header[4..6].copy_from_slice(&Self::CODE.to_le_bytes());
        self.header[6] = Self::SUB_OP;
        self.header[7] = run_len;
        self.header[8..10].copy_from_slice(&(count as u16).to_le_bytes());
        Ok(saturated)
    }

    #[cfg(test)]
    /// Encodes a +1 rebase of the segment `age_hi` and applies it. An empty lane keeps its byte and a lane at
    /// 255 stays, so the packet always gives both images. An error leaves `age_hi` unchanged, and the caller
    /// writes Modes 0 to 4. Returns the length of the entry.
    fn encode_and_apply_forward(
        &mut self,
        start_stripe: u32,
        run_len: u8,
        occupied: impl Fn(usize) -> bool,
        age_hi: &mut [u8],
    ) -> Result<usize, &'static str> {
        self.prepare_forward(start_stripe, run_len, &occupied, age_hi)?;
        for (i, age) in age_hi.iter_mut().enumerate() {
            if *age < 255 && occupied(i) {
                *age += 1;
            }
        }
        Ok(10 + self.list().len() * 4)
    }

    fn list(&self) -> &[u32] {
        &self.exceptions[..(self.field() & Self::COUNT_BITS) as usize]
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.header);
        out.extend(self.list().iter().flat_map(|lane| lane.to_le_bytes()));
    }

    /// Reads the entry at the front of `bytes` for a registered segment of `run_len` stripes. Returns it and
    /// its length. The count is compared with its cap and with the bytes that remain before the list is read.
    fn read(bytes: &[u8], run_len: u8) -> Result<(Self, usize), &'static str> {
        let Some(&header) = bytes.first_chunk::<10>() else {
            return Err("mode5_header_cut");
        };
        let mut packet = Self { header, exceptions: [0; 1_024] };
        packet.check_header()?;
        if header[7] != run_len {
            return Err("mode5_segment_length_mismatch");
        }
        let len = 10 + 4 * (packet.field() & Self::COUNT_BITS) as usize;
        let Some(list) = bytes.get(10..len) else {
            return Err("mode5_exception_list_cut");
        };
        for (x, b) in packet.exceptions.iter_mut().zip(list.chunks_exact(4)) {
            *x = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        }
        packet.check_list()?;
        Ok((packet, len))
    }

    fn check_header(&self) -> Result<(), &'static str> {
        if self.header[4..6] != Self::CODE.to_le_bytes() || self.header[6] != Self::SUB_OP || self.header[7] == 0 {
            return Err("mode5_not_a_mode5_entry");
        }
        let start = u32::from_le_bytes(self.header[..4].try_into().unwrap());
        if start.checked_add(self.header[7] as u32 - 1).is_none() { return Err("mode5_stripe_overflow"); }
        let field = self.field();
        if field & !(Self::COUNT_BITS | Self::MINUS_ONE) != 0 {
            return Err("mode5_reserved_bits_set");
        }
        if (field & Self::COUNT_BITS) as usize > Self::MAX_EXCEPTIONS {
            return Err("mode5_exception_count_out_of_range");
        }
        Ok(())
    }

    fn check_list(&self) -> Result<(), &'static str> {
        let list = self.list();
        if list.windows(2).any(|w| w[0] >= w[1]) || list.last().is_some_and(|&i| i as usize >= self.lanes()) {
            return Err("mode5_exceptions_not_ascending_lanes");
        }
        Ok(())
    }

    /// Applies the entry in its own direction, or against it when a frame is undone. Everything is checked
    /// before the first write, so a refusal leaves `age_hi` unchanged and the caller drops the ring chain.
    fn apply(&self, undo: bool, occupied: impl Fn(usize) -> bool, age_hi: &mut [u8]) -> Result<(), &'static str> {
        self.check_header()?;
        self.check_list()?;
        if age_hi.len() != self.lanes() {
            return Err("mode5_segment_length_mismatch");
        }
        let plus = (self.field() & Self::MINUS_ONE == 0) != undo;
        // The value that a lane outside the list cannot hold: it would pass 255 or 0.
        let edge = if plus { 255 } else { 0 };
        let mut rest = self.list();
        for (i, &age) in age_hi.iter().enumerate() {
            if rest.first() == Some(&(i as u32)) {
                rest = &rest[1..];
                if age != 255 || !occupied(i) {
                    return Err("mode5_listed_lane_is_not_at_255");
                }
            } else if age == edge && occupied(i) {
                return Err("mode5_age_out_of_range");
            }
        }
        let mut rest = self.list();
        for (i, age) in age_hi.iter_mut().enumerate() {
            if rest.first() == Some(&(i as u32)) {
                rest = &rest[1..]; // 255 before and after
            } else if occupied(i) {
                *age = if plus { *age + 1 } else { *age - 1 };
            }
        }
        Ok(())
    }
}

/// Occupancy of the segments whose lanes are resident rows. The 150-stripe segment of MobileHigh100k holds
/// nonresident citizens and has its own rule.
fn resident(ids: &[u32]) -> impl Fn(usize) -> bool + Copy + '_ {
    |lane| ids.get(lane).is_some_and(|&id| id != 0)
}

/// Right-sized ColumnarReceiptRingV2 (96 KiB MC / 128 KiB DA -> 0 overflow over 4 peak ticks).
struct ColumnarReceiptRingV2 {
    cue_cap: usize,
    combat_cap: usize,
    foley_cap: usize,
    meta_cap: usize,
    cue_used: usize,
    combat_used: usize,
    foley_used: usize,
    meta_used: usize,
}

impl ColumnarReceiptRingV2 {
    const fn new_mc_96k() -> Self {
        Self {
            cue_cap: 65_536,   // 64 KiB
            combat_cap: 4_096, // 4 KiB
            foley_cap: 4_096,  // 4 KiB
            meta_cap: 22_528,  // 22 KiB (+ 2 KiB hdr = 96 KiB exact!)
            cue_used: 0,
            combat_used: 0,
            foley_used: 0,
            meta_used: 0,
        }
    }

    const fn new_da_128k() -> Self {
        Self {
            cue_cap: 65_536,    // 64 KiB
            combat_cap: 32_768, // 32 KiB
            foley_cap: 8_192,   // 8 KiB
            meta_cap: 22_528,   // 22 KiB (+ 2 KiB hdr = 128 KiB exact!)
            cue_used: 0,
            combat_used: 0,
            foley_used: 0,
            meta_used: 0,
        }
    }

    const fn new_legacy_mc_33k() -> Self {
        Self {
            cue_cap: 16_384,
            combat_cap: 4_096,
            foley_cap: 4_096,
            meta_cap: 8_192,
            cue_used: 0,
            combat_used: 0,
            foley_used: 0,
            meta_used: 0,
        }
    }

    const fn new_legacy_da_98k() -> Self {
        Self {
            cue_cap: 49_152,
            combat_cap: 16_384,
            foley_cap: 8_192,
            meta_cap: 24_576,
            cue_used: 0,
            combat_used: 0,
            foley_used: 0,
            meta_used: 0,
        }
    }

    fn try_push_peak_tick(&mut self, cue: usize, combat: usize, foley: usize, meta: usize) -> bool {
        if cue > self.cue_cap - self.cue_used
            || combat > self.combat_cap - self.combat_used
            || foley > self.foley_cap - self.foley_used
            || meta > self.meta_cap - self.meta_used
        {
            return false;
        }
        self.cue_used += cue;
        self.combat_used += combat;
        self.foley_used += foley;
        self.meta_used += meta;
        true
    }
}

const W6_PARTS: usize = 64;
const W6_CELLS_PER_PART: usize = 256;
const W6_TICKS: usize = 8;

/// Private dense resident age fixture. Only a registered whole MC/DA
/// segment is eligible here. Nonresident occupancy has a distinct owner.
/// Each emitted stripe has at least 124 changed words, so the private raw
/// escape is allowed. Require enough changes for even a 1,024-exception
/// Mode 5 to beat the nonzero XOR bytes in Modes 0..4. Sparse segments need the general
/// codec and are refused. This is an entry exercise, not frame validation.
struct DenseAge<'a> {
    first: u32,
    stripes: u8,
    changed: [u64; 4],
    raw_bytes: usize,
    ids: &'a [u32],
    base: &'a [u8],
}

impl<'a> DenseAge<'a> {
    fn bind(first: u32, ids: &'a [u32], base: &'a [u8]) -> Result<Self, &'static str> {
        if !matches!(base.len(), 25_600 | 102_400) || base.len() != ids.len()
            || first.checked_add((base.len() / 512 - 1) as u32).is_none()
        {
            return Err("age_target");
        }
        // The owner view is zero-extended to the physical age extent.
        let capacity = if base.len() == 25_600 { 25_000 } else { 100_000 };
        if ids[capacity..].iter().any(|&id| id != 0) || base[capacity..].iter().any(|&age| age != 0) {
            return Err("age_padding");
        }
        let mut changed = [0u64; 4];
        let (mut words, mut raw_bytes) = (0, 0);
        for (s, (a, owners)) in base.chunks_exact(512).zip(ids.chunks_exact(512)).enumerate() {
            let n = a.chunks_exact(4).zip(owners.chunks_exact(4))
                .filter(|(v, id)| v.iter().zip(id.iter()).any(|(&age, &slot)| slot != 0 && age < 255)).count();
            if n == 0 { continue; }
            if n < 124 { return Err("age_needs_general_codec"); }
            changed[s >> 6] |= 1 << (s & 63);
            words += n;
            raw_bytes += 518;
        }
        if words <= Mode5Packet::MAX_BYTES { return Err("age_needs_general_codec"); }
        Ok(Self { first, stripes: (base.len() / 512) as u8, changed, raw_bytes, ids, base })
    }

    /// Reserve against the frozen input, before any private mutation. Even
    /// counting unoccupied saturated lanes, the small lease suffices when
    /// the bound holds. Otherwise reserve the full raw escape as well.
    fn reserve(&self, try_mode5: bool) -> usize {
        if !try_mode5 { return self.raw_bytes; }
        self.lease(self.base.iter().filter(|&&x| x == 255).count())
    }

    fn lease(&self, saturated: usize) -> usize {
        if saturated <= Mode5Packet::MAX_EXCEPTIONS { Mode5Packet::MAX_BYTES } else { self.raw_bytes }
    }

    fn encode(&self, try_mode5: bool, work: &mut [u8], entries: &mut Vec<u8>)
        -> Result<u64, &'static str>
    {
        if work.len() != self.base.len() { return Err("age_capacity"); }
        let mut visits = work.len() as u64; // copy or fused copy-and-advance
        if try_mode5 {
            let mut packet = Mode5Packet::new();
            visits += Mode5Packet::MAX_EXCEPTIONS as u64; // private slot initialization
            visits += work.len() as u64; // whole preflight even if abandoned
            match packet.prepare_forward(self.first, self.stripes, resident(self.ids), self.base) {
                Ok(saturated) => {
                    if entries.capacity() < self.lease(saturated) { return Err("age_capacity"); }
                    entries.clear();
                    packet.write(entries);
                    for ((v, &age), &id) in work.iter_mut().zip(self.base).zip(self.ids) {
                        *v = age.saturating_add(u8::from(id != 0));
                    }
                    return Ok(visits + entries.len() as u64);
                }
                Err("mode5_exception_cap_exceeded_fallback") => {}
                Err(e) => return Err(e),
            }
        }
        if entries.capacity() < self.raw_bytes { return Err("age_capacity"); }
        entries.clear();
        work.copy_from_slice(self.base);
        for (s, (bytes, owners)) in work.chunks_exact_mut(512).zip(self.ids.chunks_exact(512)).enumerate() {
            visits += 1;
            if self.changed[s >> 6] & (1 << (s & 63)) == 0 { continue; }
            visits += 512;
            entries.extend_from_slice(&(self.first + s as u32).to_le_bytes());
            entries.extend_from_slice(&512u16.to_le_bytes());
            let start = entries.len();
            entries.resize(start + 512, 0);
            for ((v, &id), delta) in bytes.iter_mut().zip(owners).zip(&mut entries[start..]) {
                let old = *v;
                *v = old.saturating_add(u8::from(id != 0));
                *delta = old ^ *v;
            }
        }
        Ok(visits + entries.len() as u64)
    }

    fn undo_mode5(&self, entry: &[u8], work: &mut [u8]) -> Result<(), &'static str> {
        let (p, n) = Mode5Packet::read(entry, self.stripes)?;
        if p.header[..4] != self.first.to_le_bytes() || n != entry.len() || p.field() & Mode5Packet::MINUS_ONE != 0 {
            return Err("age_target");
        }
        p.apply(true, resident(self.ids), work)
    }
}

const W6_WORDS: usize = W6_PARTS * W6_CELLS_PER_PART;
type Leaders = [u32; W6_PARTS];

/// Frozen directed reads and at most one conditional contact per tick. An
/// active contact supplies one more read of the source leader (set union).
/// The switch can observe any source cell. Only lane zero is projectable.
#[derive(Clone, Copy, Debug)]
struct Crossing {
    src: u8,
    dst: u8,
    lane: u8,
    threshold: u32,
}

struct ReplayGraph {
    reads: [[u64; W6_PARTS]; W6_TICKS],
    gates: [Option<Crossing>; W6_TICKS],
}

impl Default for ReplayGraph {
    fn default() -> Self {
        Self { reads: [[0; W6_PARTS]; W6_TICKS], gates: [None; W6_TICKS] }
    }
}

#[derive(Default, Clone, Copy)]
struct Correction {
    tick: usize,
    parts: u64,
    delta: u32,
}

impl Correction {
    fn at(self, t: usize, p: usize) -> u32 {
        if self.tick == t && self.parts & (1 << p) != 0 { self.delta } else { 0 }
    }
}

#[inline]
fn leaf_hash(row: &[u32]) -> u64 {
    row.iter().fold(0, |h, &v| mix_u64(h, v as u64))
}

// Four independent dependency chains. Keep the exact sequence within
// each leaf and use the same implementation on full and selected folds.
struct FoldGroup {
    parts: [usize; 4],
    hashes: [u64; 4],
}

fn add_leaves(root: &mut LtHashSim256, world: &[u32], mut mask: u64) {
    let rows = world.as_chunks::<W6_CELLS_PER_PART>().0;
    while mask.count_ones() >= 4 {
        let mut group = FoldGroup { parts: [0; 4], hashes: [0; 4] };
        for p in &mut group.parts {
            *p = mask.trailing_zeros() as usize;
            mask &= mask - 1;
        }
        let selected = group.parts.map(|p| &rows[p]);
        for i in 0..W6_CELLS_PER_PART {
            for (h, row) in group.hashes.iter_mut().zip(selected) {
                *h = mix_u64(*h, u64::from(row[i]));
            }
        }
        for (p, h) in group.parts.into_iter().zip(group.hashes) {
            root.add_entry(p, h);
        }
    }
    while mask != 0 {
        let p = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        root.add_entry(p, leaf_hash(&rows[p]));
    }
}

fn full_fold(world: &[u32]) -> LtHashSim256 {
    let mut root = LtHashSim256::zero();
    add_leaves(&mut root, world, u64::MAX);
    root
}

/// Full synchronous reference. Compute all inputs before the first row
/// update, so a single private destination and 256 B of sums suffice.
fn replay_every_row(graph: &ReplayGraph, base: &[u32], late: Correction, dst: &mut [u32]) -> u64 {
    dst.copy_from_slice(base);
    let mut work = W6_WORDS as u64;
    for t in 0..W6_TICKS {
        let crossing = graph.gates[t].filter(|g| {
            work += 1;
            dst[g.src as usize * W6_CELLS_PER_PART + g.lane as usize] >= g.threshold
        });
        let mut sums = [0u32; W6_PARTS];
        for (p, sum) in sums.iter_mut().enumerate() {
            let mut inputs = graph.reads[t][p];
            if let Some(g) = crossing.filter(|g| g.dst as usize == p) { inputs |= 1 << g.src; }
            while inputs != 0 {
                let i = inputs.trailing_zeros() as usize * W6_CELLS_PER_PART;
                inputs &= inputs - 1;
                *sum = sum.wrapping_add(dst[i]);
                work += 1;
            }
        }
        for (p, row) in dst.chunks_exact_mut(W6_CELLS_PER_PART).enumerate() {
            let extra = late.at(t, p);
            for cell in row {
                *cell = cell.wrapping_mul(1_664_525).wrapping_add(1_013_904_223)
                    .wrapping_add(sums[p]).wrapping_add(extra)
                    ^ (t as u32).wrapping_mul(0x9E37_79B9);
            }
        }
        work += W6_WORDS as u64;
    }
    work
}

/// The only state that can affect another row is its first word. For each
/// version compute that closed subsystem exactly. Save the corrected addend
/// for each row and tick. A row whose leader history agrees throughout has
/// identical addends (XOR and modular translation are bijections), so induction
/// from the common base proves equality of ALL cells at ALL boundaries.
struct ReplayProjection {
    add: [Leaders; W6_TICKS],
    before: Leaders,
    after: Leaders,
    old_add: Leaders,
    contacts: [u64; W6_TICKS],
}

impl Default for ReplayProjection {
    fn default() -> Self {
        Self {
            add: [[0; W6_PARTS]; W6_TICKS],
            before: [0; W6_PARTS], after: [0; W6_PARTS],
            old_add: [0; W6_PARTS],
            contacts: [0; W6_TICKS],
        }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct ReplayStats {
    work: u64,
    affected: u64,
    changed_gates: u8,
    full: bool,
}

/// Immutably borrows one sealed speculative timeline. The caller supplies
/// disjoint scratch for every correction. No rollback result is published here.
struct ReplayEpoch<'a> {
    graph: &'a ReplayGraph,
    base: &'a [u32],
    predicted: &'a [u32],
    leaves: [u64; W6_PARTS],
    root: LtHashSim256,
}

impl<'a> ReplayEpoch<'a> {
    fn record(graph: &'a ReplayGraph, base: &'a [u32], predicted: &'a mut [u32]) -> Result<Self, &'static str> {
        if base.len() != W6_WORDS || predicted.len() != W6_WORDS ||
            graph.gates.iter().flatten().any(|g| g.src as usize >= W6_PARTS || g.dst as usize >= W6_PARTS)
        {
            return Err("replay_shape");
        }
        replay_every_row(graph, base, Correction::default(), predicted);
        let mut root = LtHashSim256::zero();
        let leaves = std::array::from_fn(|p| {
            let i = p * W6_CELLS_PER_PART;
            let h = leaf_hash(&predicted[i..i + W6_CELLS_PER_PART]);
            root.add_entry(p, h);
            h
        });
        Ok(Self { graph, base, predicted, leaves, root })
    }

    fn project(&self, late: Correction, a: &mut ReplayProjection, s: &mut ReplayStats) {
        for p in 0..W6_PARTS {
            a.before[p] = self.base[p * W6_CELLS_PER_PART];
        }
        a.after = a.before;
        s.work += 2 * W6_PARTS as u64;
        for t in 0..W6_TICKS {
            a.contacts[t] = 0;
            let gate = self.graph.gates[t].map(|g| {
                let bit = 1u64 << g.src;
                let old = a.before[g.src as usize] >= g.threshold;
                let new = a.after[g.src as usize] >= g.threshold;
                if old || new { a.contacts[t] = bit | (1 << g.dst); }
                if old != new { s.changed_gates |= 1 << t; }
                s.work += 2;
                (g.dst as usize, if old { bit } else { 0 }, if new { bit } else { 0 })
            });
            let tick_mix = (t as u32).wrapping_mul(0x9E37_79B9);
            for p in 0..W6_PARTS {
                let mut common = self.graph.reads[t][p];
                let (mut old, mut new) = (1_013_904_223u32, 1_013_904_223u32.wrapping_add(late.at(t, p)));
                if let Some((_, u, v)) = gate.filter(|g| g.0 == p) {
                    if u & !common != 0 { old = old.wrapping_add(a.before[u.trailing_zeros() as usize]); }
                    if v & !common != 0 { new = new.wrapping_add(a.after[v.trailing_zeros() as usize]); }
                    s.work += ((u & !common).count_ones() + (v & !common).count_ones()) as u64;
                }
                while common != 0 {
                    let i = common.trailing_zeros() as usize;
                    common &= common - 1;
                    old = old.wrapping_add(a.before[i]);
                    new = new.wrapping_add(a.after[i]);
                    s.work += 2;
                }
                a.old_add[p] = old;
                a.add[t][p] = new;
            }
            // All cross-row reads precede either write. Retain only one
            // tick of speculative addends and advance both streams in place.
            for p in 0..W6_PARTS {
                a.before[p] = a.before[p].wrapping_mul(1_664_525).wrapping_add(a.old_add[p]) ^ tick_mix;
                a.after[p] = a.after[p].wrapping_mul(1_664_525).wrapping_add(a.add[t][p]) ^ tick_mix;
                if a.before[p] != a.after[p] { s.affected |= 1 << p; }
            }
            s.work += 2 * W6_PARTS as u64;
        }
        // Conservative union-contact closure, including a vanished or newly
        // appearing edge. At most eight strict expansions and one final pass.
        loop {
            let previous = s.affected;
            for &edge in &a.contacts {
                if s.affected & edge != 0 { s.affected |= edge; }
                s.work += 1;
            }
            if previous == s.affected { break; }
        }
    }

    fn correct(&self, late: Correction, private: &mut [u32], a: &mut ReplayProjection)
        -> Result<(LtHashSim256, ReplayStats), &'static str>
    {
        if late.tick >= W6_TICKS || private.len() != W6_WORDS { return Err("replay_shape"); }
        let mut s = ReplayStats::default();
        // At the correction boundary a nonzero add changes every selected
        // leader before any new cross-row reads. Skip an already dense pilot.
        let projectable = (late.delta == 0 || late.parts.count_ones() <= 32)
            && self.graph.gates.iter().flatten().all(|g| g.lane == 0);
        if projectable { self.project(late, a, &mut s); }
        // A non-leader contact needs a wider state. Dense corrections can
        // also go directly to the same funded complete private replay.
        if !projectable || s.affected.count_ones() > 32 {
            s.affected = u64::MAX;
            s.full = true;
            s.work += replay_every_row(self.graph, self.base, late, private) + W6_WORDS as u64;
            return Ok((full_fold(private), s));
        }
        let mut root = self.root;
        private.copy_from_slice(self.predicted);
        s.work += W6_WORDS as u64;
        let mut mask = s.affected;
        while mask != 0 {
            let p = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let i = p * W6_CELLS_PER_PART;
            let row = &mut private[i..i + W6_CELLS_PER_PART];
            let src = &self.base[i..i + W6_CELLS_PER_PART];
            // No scatter or cross-row load inside the cell loop. Each lane
            // traverses the entire correction window before one final store.
            for (v, &initial) in row.iter_mut().zip(src) {
                let mut x = initial;
                for t in 0..W6_TICKS {
                    x = x.wrapping_mul(1_664_525).wrapping_add(a.add[t][p])
                        ^ (t as u32).wrapping_mul(0x9E37_79B9);
                }
                *v = x;
            }
            root.sub_entry(p, self.leaves[p]);
            s.work += (W6_CELLS_PER_PART * (W6_TICKS + 1)) as u64;
        }
        add_leaves(&mut root, private, s.affected);
        Ok((root, s))
    }
}

/// 256 u32s are two 512-byte stripes. Marks describe the final replacement
/// relative to the sealed predicted image, not the private intermediate writes.
fn mark_replacement(tracker: &mut DirtyStripeTrackerV3Da, predicted: &[u32], replacement: &[u32]) -> u64 {
    mark_rows(tracker, predicted, replacement, u64::MAX)
}

fn mark_rows(
    tracker: &mut DirtyStripeTrackerV3Da, predicted: &[u32], replacement: &[u32], mut mask: u64,
) -> u64 {
    tracker.clear_rollback_only();
    let mut work = 0;
    while mask != 0 {
        let stripe = mask.trailing_zeros() as usize * 2;
        mask &= mask - 1;
        for s in [stripe, stripe + 1] {
            let r = s * 128..(s + 1) * 128;
            if predicted[r.clone()] != replacement[r] { tracker.mark_stripe(s as u32); }
            work += 1;
        }
    }
    work
}

pub fn run_w6_rollback_delta_taint() -> KernelReport {
    let mut rng = SplitMix64::new(0xD250_0006);
    let init_world: Vec<u32> = (0..W6_WORDS).map(|_| rng.next_u32()).collect();
    let late = Correction { tick: 0, parts: 1, delta: 0xDEAD_BEEF };
    let mut graph = ReplayGraph::default();
    for (t, reads) in graph.reads.iter_mut().enumerate() {
        for (p, row) in reads.iter_mut().enumerate() { *row = 1 << p; }
        let bg = 10 + t * 5;
        reads[bg + 1] |= 1 << bg;
    }
    // Input arrives at the END of tick zero. The old tick-zero gate could
    // not possibly observe it. At tick one the threshold separates the two
    // leaders. Gates at 3, 5 and 7 propagate the real change to rows 2..4.
    let old = init_world[0].wrapping_mul(1_664_526).wrapping_add(1_013_904_223);
    let threshold = old.max(old.wrapping_add(late.delta));
    for p in 0..4 {
        graph.gates[2*p+1] = Some(Crossing {
            src: p as u8, dst: p as u8 + 1, lane: 0, threshold: if p == 0 { threshold } else { 0 },
        });
    }
    let mut predicted = vec![0; W6_WORDS];
    let epoch = ReplayEpoch::record(&graph, &init_world, &mut predicted).unwrap();

    // The published MC resident extent is 50 stripes. Both arms advance
    // the same lanes and emit reversible entries with real stripe IDs.
    const AGE_LANES: usize = 25_600;
    const AGE_RESERVE: usize = 48 * 518;
    let mut age_ids = vec![0u32; AGE_LANES];
    let mut age_init = vec![0u8; AGE_LANES];
    // The final two stripes are empty, including all 600 padded lanes.
    // Stay below the 128 MC overflow-owner limit even after new promotions.
    for i in 0..48 * 512 {
        if i % 5 != 0 {
            age_ids[i] = i as u32 + 1;
            age_init[i] = match i % 257 { 0 => 255, 1 if i % 2 == 0 => 254, v => (v & 127) as u8 };
        }
    }
    let ages = DenseAge::bind(128, &age_ids, &age_init).unwrap();

    // 3. Verify DirtyStripeTrackerV3Da covers 32 MiB (stripe 65,535), tracks high-range rollback & clears cleanly
    let mut tracker = DirtyStripeTrackerV3Da::new();
    tracker.mark_stripe(0);
    tracker.mark_stripe(17);
    tracker.mark_stripe(65_535); // Last stripe of 32 MiB!
    let dirty_32m_set = tracker.is_coarse_dirty(65_535) && tracker.count_exact_rb_stripes() == 3;
    tracker.clear_sparse();
    let tracker_32m_ok = dirty_32m_set && !tracker.is_coarse_dirty(65_535) && tracker.count_exact_rb_stripes() == 0;

    // 4. Symmetric ColumnarReceiptRingV2 test: identical 4-tick MC & DA peak workloads for legacy vs v2!
    let mut ring_legacy_mc = ColumnarReceiptRingV2::new_legacy_mc_33k();
    let mut legacy_mc_ok_all4 = true;
    for _ in 0..4 {
        if !ring_legacy_mc.try_push_peak_tick(13_856, 576, 512, 5_120) {
            legacy_mc_ok_all4 = false;
        }
    }
    let mut ring_v2_mc = ColumnarReceiptRingV2::new_mc_96k();
    let mut v2_mc_ok = true;
    for _ in 0..4 {
        if !ring_v2_mc.try_push_peak_tick(13_856, 576, 512, 5_120) {
            v2_mc_ok = false;
        }
    }
    let mut ring_legacy_da = ColumnarReceiptRingV2::new_legacy_da_98k();
    let mut legacy_da_ok_all4 = true;
    for _ in 0..4 {
        if !ring_legacy_da.try_push_peak_tick(13_856, 4_608, 512, 5_120) {
            legacy_da_ok_all4 = false;
        }
    }
    let mut ring_v2_da = ColumnarReceiptRingV2::new_da_128k();
    let mut v2_da_ok = true;
    for _ in 0..4 {
        if !ring_v2_da.try_push_peak_tick(13_856, 4_608, 512, 5_120) {
            v2_da_ok = false;
        }
    }
    let legacy_overflows = !legacy_mc_ok_all4 && !legacy_da_ok_all4;
    let v2_ring_ok = v2_mc_ok && v2_da_ok;

    let mut naive_world = vec![0; W6_WORDS];
    let mut v2_world = vec![0; W6_WORDS];
    let mut naive_age = vec![0; AGE_LANES];
    let mut v2_age = vec![0; AGE_LANES];
    let mut naive_entries = Vec::with_capacity(AGE_RESERVE);
    let mut v2_entries = Vec::with_capacity(ages.reserve(true));
    let mut scratch = ReplayProjection::default();
    let mut naive_marks = DirtyStripeTrackerV3Da::new();
    let mut full = LtHashSim256::zero();
    let mut incremental = LtHashSim256::zero();
    let mut stats = ReplayStats::default();

    let mut base_work = 0;
    let (base_us, baseline_digest) = measure_us(3, 15, || {
        let mut w = ages.encode(false, &mut naive_age, &mut naive_entries).unwrap();
        w += replay_every_row(&graph, &init_world, late, &mut naive_world);
        w += mark_replacement(&mut naive_marks, epoch.predicted, &naive_world);
        full = full_fold(&naive_world);
        base_work = w + W6_WORDS as u64;
        std::hint::black_box((&naive_entries, &naive_age, &naive_marks));
        full.digest()
    });

    let mut v2_work = 0;
    let (v2_us, observed) = measure_us(3, 15, || {
        let mut w = ages.encode(true, &mut v2_age, &mut v2_entries).unwrap();
        (incremental, stats) = epoch.correct(late, &mut v2_world, &mut scratch).unwrap();
        w += mark_rows(&mut tracker, epoch.predicted, &v2_world, stats.affected);
        v2_work = w + stats.work;
        std::hint::black_box((&v2_entries, &v2_age, &tracker));
        incremental.digest()
    });

    // Compare logical outputs, not just the digest. The raw control reverses
    // by XOR and never calls the Mode 5 decoder.
    let age_exact = naive_age == v2_age && v2_age.iter().enumerate().all(|(i, &age)| {
        age == age_init[i].saturating_add(u8::from(age_ids[i] != 0))
    });
    let mut digest = mix_u64(observed, fnv1a64(&v2_age));
    digest = mix_u64(digest, fnv1a64(&v2_entries));
    let mut raw_exact = naive_entries.len() == AGE_RESERVE;
    for (s, entry) in naive_entries.chunks_exact(518).enumerate() {
        raw_exact &= entry[..4] == (ages.first + s as u32).to_le_bytes() && entry[4..6] == 512u16.to_le_bytes();
        for (v, &x) in naive_age[s*512..].iter_mut().zip(&entry[6..]) { *v ^= x; }
    }
    raw_exact &= naive_age == age_init;
    let mode5_rev = ages.undo_mode5(&v2_entries, &mut v2_age).is_ok() && v2_age == age_init;
    let marks_exact = tracker.rb_exact_l0 == naive_marks.rb_exact_l0 && tracker.coarse_save_8k == naive_marks.coarse_save_8k
        && tracker.rb_l1_summary == naive_marks.rb_l1_summary && tracker.exact_mark_count == naive_marks.exact_mark_count;
    let mut changed = 0u64;
    for (p, (old, new)) in epoch.predicted.chunks_exact(256).zip(naive_world.chunks_exact(256)).enumerate() {
        if old != new { changed |= 1 << p; }
    }
    let causal_exact = v2_world == naive_world && changed == 31 && stats.affected == changed
        && stats.changed_gates == 2 && !stats.full && marks_exact && tracker.count_exact_rb_stripes() == 10;
    let lthash_exact = incremental == full && observed == baseline_digest;
    let invariant_ok = age_exact && raw_exact && mode5_rev && tracker_32m_ok && legacy_overflows
        && v2_ring_ok && causal_exact && lthash_exact;

    // The same private row and age workspaces, bound-specific entry leases,
    // replacement tracker and final root. Both arms have the immutable
    // initial + predicted worlds, graph, age image and owner IDs in common.
    // v2 additionally pays for both pilot streams, the cached root and leaves,
    // packet scratch, and the dense fallback sums. No 9-world history.
    let common = size_of_val(&naive_world[..]) + AGE_LANES + size_of::<DenseAge>()
        + size_of::<DirtyStripeTrackerV3Da>() + size_of::<LtHashSim256>();
    // The full-replay sums expire before folding starts. Charge the
    // larger independent scratch payload, excluding call-frame overhead.
    let fold_bytes = size_of::<FoldGroup>() + size_of::<[&[u32; W6_CELLS_PER_PART]; 4]>();
    let common = common + size_of::<Leaders>().max(fold_bytes);
    let base_bytes = (common + naive_entries.capacity()) as u64;
    let v2_bytes = (common + v2_entries.capacity() + size_of::<ReplayProjection>() + size_of::<ReplayStats>()
        + size_of::<ReplayEpoch>() + size_of::<Mode5Packet>()) as u64;

    KernelReport {
        id: "W6",
        name: "rollback_delta_taint_v2",
        subsystem: "D25 NW2 / delta512",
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
        invariant_ok,
        notes: format!(
            "tainted={}/64 changed={}/64 crossings={} causal_bit_exact={} lthash_exact={} mode5_rev={} age_bytes={}->{} age_lease={} 32MiB={} ring96k={}",
            stats.affected.count_ones(), changed.count_ones(), stats.changed_gates.count_ones(),
            causal_exact, lthash_exact, age_exact && raw_exact && mode5_rev,
            naive_entries.len(), v2_entries.len(), v2_entries.capacity(), tracker_32m_ok, v2_ring_ok
        ),
    }
}

// ============================================================================
// W7 · fields_pyra_flux_v2 (D26 FD1 + FD2)
// ============================================================================

const FD1_REALMS: usize = 2;
const FD1_CH: usize = 8;
#[cfg(test)]
const FD1_DIM: usize = 32;
const FD1_TILES_PER_PLANE: usize = 16; // 4x4 grid of 8x8 tiles
const FD1_PLANES: usize = FD1_REALMS * FD1_CH; // 16 planes (32 x 32 cells each)
#[cfg(test)]
const FD1_TOTAL_CELLS: usize = FD1_PLANES * FD1_DIM * FD1_DIM;

/// Negative control: the retired round-half-up gather, which creates mass from +127 and destroys -127.
#[cfg(test)]
fn fd1_step_naive_round_half_up(src: &[i8], dst: &mut [i8], vx: i8, vy: i8) -> u64 {
    let mut ops = 0u64;
    let tx = (vx.abs() as i32).min(64);
    let ty = (vy.abs() as i32).min(64);
    let sx: isize = if vx >= 0 { -1 } else { 1 };
    let sy: isize = if vy >= 0 { -1 } else { 1 };
    for p in 0..FD1_PLANES {
        let base = p * 1024;
        for y in 0..FD1_DIM {
            let yn = ((y as isize + sy).rem_euclid(FD1_DIM as isize)) as usize;
            for x in 0..FD1_DIM {
                let xn = ((x as isize + sx).rem_euclid(FD1_DIM as isize)) as usize;
                let c00 = src[base + y * 32 + x] as i32 + 128;
                let c10 = src[base + y * 32 + xn] as i32 + 128;
                let c01 = src[base + yn * 32 + x] as i32 + 128;
                let c11 = src[base + yn * 32 + xn] as i32 + 128;
                let mx0 = (c00 * (128 - tx) + c10 * tx + 64) >> 7;
                let mx1 = (c01 * (128 - tx) + c11 * tx + 64) >> 7;
                let my = (mx0 * (128 - ty) + mx1 * ty + 64) >> 7;
                dst[base + y * 32 + x] = (my - 128).clamp(-127, 127) as i8;
                ops += 3;
            }
        }
    }
    ops
}

/// Face speeds of a plane in 1/128 cell per step, signed towards the higher index. Cell `y * 32 + x` owns
/// its east and its south face; both axes wrap. Every speed is limited to 64.
trait Fd1Wind {
    /// A donor can feed more than two faces, so its total outflow needs the limit.
    const SPLIT: bool;
    fn east(&self, plane: usize, cell: usize) -> i16;
    fn south(&self, plane: usize, cell: usize) -> i16;

    /// Opposite faces balance when east speed is constant along each row and
    /// south speed along each column. Every donor then feeds at most two faces.
    fn balanced_axes(&self, plane: usize) -> bool {
        (0..32).all(|y| {
            let row = y * 32;
            let east = self.east(plane, row);
            (0..32).all(|x| self.east(plane, row + x) == east && self.south(plane, row + x) == self.south(plane, x))
        })
    }
}

/// One wind for the whole field: a donor feeds at most one face per axis, so it never gives more than it has.
struct UniformWind(i16, i16);

impl Fd1Wind for UniformWind {
    const SPLIT: bool = false;
    fn balanced_axes(&self, _: usize) -> bool {
        true
    }
    #[inline(always)]
    fn east(&self, _: usize, _: usize) -> i16 {
        self.0
    }
    #[inline(always)]
    fn south(&self, _: usize, _: usize) -> i16 {
        self.1
    }
}

/// One speed for each face.
#[cfg(test)]
struct FaceWind {
    east: Vec<i8>,
    south: Vec<i8>,
}

#[cfg(test)]
impl Fd1Wind for FaceWind {
    const SPLIT: bool = true;
    fn east(&self, plane: usize, cell: usize) -> i16 {
        (self.east[plane * 1024 + cell] as i16).clamp(-64, 64)
    }
    fn south(&self, plane: usize, cell: usize) -> i16 {
        (self.south[plane * 1024 + cell] as i16).clamp(-64, 64)
    }
}

/// Flux of `q` from cell `u` to cell `v` through a face with speed `s`.
/// The donor gives `m = |q| * |s| >> 7`, scaled down when its faces together ask for more than `|q|`.
/// The receiver takes at most a quarter of its headroom per face, so four faces never pass +-127.
#[inline(always)]
fn fd1_flux<W: Fd1Wind>(wind: &W, plane: usize, u: usize, v: usize, s: i16, qu: i16, qv: i16) -> i16 {
    let (donor, up, down) = if s >= 0 { (u, qu, qv) } else { (v, qv, qu) };
    let q = up.unsigned_abs() as u32;
    let mut m = (q * s.unsigned_abs() as u32) >> 7;
    if W::SPLIT {
        let west = (donor & !31) | ((donor + 31) & 31);
        let north = (donor + 992) & 1023;
        let faces = [wind.east(plane, donor), -wind.east(plane, west), wind.south(plane, donor), -wind.south(plane, north)];
        let out: u32 = faces.iter().map(|&o| (q * o.max(0) as u32) >> 7).sum();
        if out > q {
            m = m * q / out;
        }
    }
    let room = (if up >= 0 { 127 - down } else { 127 + down }) as u32 >> 2;
    let mag = m.min(room) as i16;
    if (up >= 0) == (s >= 0) { mag } else { -mag }
}

/// Baseline: the same flux over every face of one plane, one flux per face.
fn fd1_step_dense_plane<W: Fd1Wind>(wind: &W, plane: usize, cells: &mut [i8], delta: &mut [i16; 1024]) -> u64 {
    delta.fill(0);
    for u in 0..1024 {
        let q = cells[u] as i16;
        for (v, s) in [((u & !31) | ((u + 1) & 31), wind.east(plane, u)), ((u + 32) & 1023, wind.south(plane, u))] {
            let f = fd1_flux(wind, plane, u, v, s, q, cells[v] as i16);
            delta[u] -= f;
            delta[v] += f;
        }
    }
    for (c, d) in cells.iter_mut().zip(delta.iter()) {
        *c = (*c as i16 + d) as i8;
    }
    2_048
}

/// The opening and all wakes do not fit together. No field state has changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fd1PoolFull;

/// Cell `c` of tile `t` as a plane cell.
#[inline(always)]
const fn fd1_plane_cell(t: usize, c: usize) -> usize {
    (((t >> 2) * 8 + (c >> 3)) << 5) | ((t & 3) * 8 + (c & 7))
}

/// Neighbour of tile `t`. `dir`: 0 east, 1 west, 2 south, 3 north.
#[inline(always)]
const fn fd1_neighbor(t: usize, dir: usize) -> usize {
    let (x, y) = (t & 3, t >> 2);
    match dir {
        0 => (y << 2) | ((x + 1) & 3),
        1 => (y << 2) | ((x + 3) & 3),
        2 => (((y + 1) & 3) << 2) | x,
        _ => (((y + 3) & 3) << 2) | x,
    }
}

/// The same 2 KiB stages the wake masks and then the flux deltas for one plane at a time.
type Fd1StepScratch = [[i16; 64]; FD1_TILES_PER_PLANE];
const _: () = assert!(size_of::<Fd1StepScratch>() == 2_048);

/// Sparse PyraTileField (3-level pyramid: plane_mask -> tile_mask -> 8x8 tile).
/// Tile states: 0 all zero, 1 one constant, 2 a slot in `tiles`. Adjacent constants can differ.
#[cfg_attr(test, derive(Clone, Debug, PartialEq, Eq))]
struct PyraTileField {
    plane_active_mask: u16,
    tile_active_mask: [u16; FD1_PLANES],
    descs: [Fd1TileDesc4; FD1_PLANES * FD1_TILES_PER_PLANE],
    tiles: Vec<Fd1Tile64>,
    free: [u64; 4], // free slots; the lowest one is used first
    used: usize,
    peak: usize,
}

impl PyraTileField {
    fn new(max_tiles: usize) -> Self {
        assert!(max_tiles <= 256);
        let mut s = Self {
            plane_active_mask: 0,
            tile_active_mask: [0u16; FD1_PLANES],
            descs: [Fd1TileDesc4::default(); FD1_PLANES * FD1_TILES_PER_PLANE],
            tiles: vec![Fd1Tile64 { cells: [0i8; 64] }; max_tiles],
            free: [0; 4],
            used: 0,
            peak: 0,
        };
        s.clear();
        s
    }

    fn clear(&mut self) {
        self.plane_active_mask = 0;
        self.tile_active_mask.fill(0);
        for (i, d) in self.descs.iter_mut().enumerate() {
            *d = Fd1TileDesc4 { key_realm_ch_tile: (i as u16) << 6, slot_or_const: 0 };
        }
        let n = self.tiles.len();
        self.free = std::array::from_fn(|w| match n.saturating_sub(w * 64) {
            0 => 0,
            k if k >= 64 => !0,
            k => (1 << k) - 1,
        });
        (self.used, self.peak) = (0, 0);
    }

    fn set_desc(&mut self, plane: usize, tile: usize, state: u16, slot_or_const: u16) {
        self.descs[plane * 16 + tile] =
            Fd1TileDesc4 { key_realm_ch_tile: ((plane as u16) << 10) | ((tile as u16) << 6) | (state << 4), slot_or_const };
    }

    fn init_sparse(&mut self, active_tiles_cfg: &[(usize, usize, i8)]) {
        self.clear();
        // Mark half of planes as uniform non-zero weather (state=1 -> 0 B tile RAM!)
        for p in 4..12 {
            for t in 0..FD1_TILES_PER_PLANE {
                self.set_desc(p, t, 1, 12); // uniform +12 temp/rain
            }
        }
        for &(plane, tile, peak) in active_tiles_cfg {
            let slot = self.ensure_tile_active(plane, tile).expect("the pool holds the seeds");
            let peak = peak.max(-127);
            // Localized plume in center of 8x8 tile
            self.tiles[slot].cells[3 * 8 + 3] = peak;
            self.tiles[slot].cells[3 * 8 + 4] = peak / 2;
            self.tiles[slot].cells[4 * 8 + 3] = peak / 2;
            self.tiles[slot].cells[4 * 8 + 4] = peak / 4;
        }
    }

    /// The value of a tile without a slot.
    #[inline(always)]
    fn constant(&self, plane: usize, tile: usize) -> i16 {
        self.descs[plane * 16 + tile].slot_or_const as u8 as i8 as i16
    }

    #[inline(always)]
    fn cell_value(&self, plane: usize, tile: usize, cell_idx: usize) -> i16 {
        let d = self.descs[plane * 16 + tile];
        if d.key_realm_ch_tile >> 4 & 3 == 2 {
            self.tiles[d.slot_or_const as usize].cells[cell_idx] as i16
        } else {
            self.constant(plane, tile)
        }
    }

    fn ensure_tile_active(&mut self, plane: usize, tile: usize) -> Result<usize, Fd1PoolFull> {
        let d = self.descs[plane * 16 + tile];
        if d.key_realm_ch_tile >> 4 & 3 == 2 {
            return Ok(d.slot_or_const as usize);
        }
        let w = self.free.iter().position(|&w| w != 0).ok_or(Fd1PoolFull)?;
        let slot = (w << 6) + self.free[w].trailing_zeros() as usize;
        self.free[w] &= self.free[w] - 1;
        self.used += 1;
        self.peak = self.peak.max(self.used);
        self.tiles[slot] = Fd1Tile64 { cells: [self.constant(plane, tile) as i8; 64] };
        self.set_desc(plane, tile, 2, slot as u16);
        self.plane_active_mask |= 1u16 << plane;
        self.tile_active_mask[plane] |= 1u16 << tile;
        Ok(slot)
    }

    /// Every uniform result fits inline. The next preflight also checks seams between unlike constants.
    fn release(&mut self, plane: usize, tile: usize, c: i8) {
        let slot = self.descs[plane * 16 + tile].slot_or_const as usize;
        self.free[slot >> 6] |= 1 << (slot & 63);
        self.used -= 1;
        self.set_desc(plane, tile, (c != 0) as u16, c as u8 as u16);
        self.tile_active_mask[plane] &= !(1 << tile);
        if self.tile_active_mask[plane] == 0 {
            self.plane_active_mask &= !(1 << plane);
        }
    }

    fn total_plane_mass(&self, plane: usize) -> i64 {
        (0..FD1_TILES_PER_PLANE).map(|t| (0..64).map(|i| self.cell_value(plane, t, i) as i64).sum::<i64>()).sum()
    }

    fn total_active_mass(&self) -> i64 {
        (0..FD1_PLANES).filter(|p| self.plane_active_mask >> p & 1 == 1).map(|p| self.total_plane_mass(p)).sum()
    }

    fn step_conservative(&mut self, vx: i8, vy: i8) -> Result<u64, Fd1PoolFull> {
        self.step(&UniformWind((vx as i16).clamp(-64, 64), (vy as i16).clamp(-64, 64)))
    }

    /// Flux through seam cell `k` on side `dir` of `tile`: (own cell, neighbour cell, flux into the own cell).
    #[inline(always)]
    fn seam<W: Fd1Wind>(&self, wind: &W, p: usize, tile: usize, dir: usize, k: usize, other: Option<i16>) -> (usize, usize, i16) {
        let n = fd1_neighbor(tile, dir);
        let (own, far) = match dir {
            0 => (k * 8 + 7, k * 8),
            1 => (k * 8, k * 8 + 7),
            2 => (56 + k, k),
            _ => (k, 56 + k),
        };
        let (a, b) = (fd1_plane_cell(tile, own), fd1_plane_cell(n, far));
        let q = other.unwrap_or_else(|| self.cell_value(p, tile, own));
        let r = self.cell_value(p, n, far);
        let f = match dir {
            0 => -fd1_flux(wind, p, a, b, wind.east(p, a), q, r),
            1 => fd1_flux(wind, p, b, a, wind.east(p, b), r, q),
            2 => -fd1_flux(wind, p, a, b, wind.south(p, a), q, r),
            _ => fd1_flux(wind, p, b, a, wind.south(p, b), r, q),
        };
        (own, far, f)
    }

    /// With the interior balanced, only seams can disturb a constant.
    /// Compare each incoming flux with the one the sleeper's interior balances.
    fn seam_wakes<W: Fd1Wind>(&self, wind: &W, p: usize, same: bool, ops: &mut u64) -> u16 {
        let active = self.tile_active_mask[p];
        let mut wake = 0;
        let mut tm = if same { active } else { u16::MAX };
        while tm != 0 {
            let t = tm.trailing_zeros() as usize;
            tm &= tm - 1;
            for dir in 0..4 {
                let n = fd1_neighbor(t, dir);
                if (active | wake) >> n & 1 != 0 {
                    continue;
                }
                let c = self.constant(p, n);
                if active >> t & 1 == 0 && self.constant(p, t) == c {
                    continue;
                }
                let unbalanced = (0..8).any(|k| {
                    *ops += 2;
                    let excess = self.seam(wind, p, t, dir, k, None).2 - self.seam(wind, p, t, dir, k, Some(c)).2;
                    if excess == 0 || (k != 0 && k != 7) {
                        return excess != 0;
                    }
                    // At a corner the other axis can cancel this correction exactly.
                    let side = ((dir & 2) ^ 2) | (k == 0) as usize;
                    let other = fd1_neighbor(n, side);
                    if active >> other & 1 == 0 && self.constant(p, other) == c {
                        return true;
                    }
                    let j = (dir & 1) * 7;
                    *ops += 2;
                    excess + self.seam(wind, p, other, side ^ 1, j, None).2
                        != self.seam(wind, p, other, side ^ 1, j, Some(c)).2
                });
                if unbalanced {
                    wake |= 1 << n;
                }
            }
        }
        wake
    }

    /// Pull the four signed fluxes for a cell in a sleeping tile without materialising it.
    /// Only the preflight and a changed inline result need this probe. Charge all four faces.
    fn probe<W: Fd1Wind>(&self, wind: &W, p: usize, t: usize, u: usize, ops: &mut u64) -> i16 {
        let c = self.constant(p, t);
        let a = fd1_plane_cell(t, u);
        let (x, y) = (u & 7, u >> 3);
        let west = if x == 0 { self.seam(wind, p, t, 1, y, None).2 }
            else { fd1_flux(wind, p, a - 1, a, wind.east(p, a - 1), c, c) };
        let east = if x == 7 { self.seam(wind, p, t, 0, y, None).2 }
            else { -fd1_flux(wind, p, a, a + 1, wind.east(p, a), c, c) };
        let north = if y == 0 { self.seam(wind, p, t, 3, x, None).2 }
            else { fd1_flux(wind, p, a - 32, a, wind.south(p, a - 32), c, c) };
        let south = if y == 7 { self.seam(wind, p, t, 2, x, None).2 }
            else { -fd1_flux(wind, p, a, a + 32, wind.south(p, a), c, c) };
        *ops += 4;
        c + west + east + north + south
    }

    /// Return the exact mask of sleepers requiring payloads and whether an inline value changes.
    fn preflight<W: Fd1Wind>(&self, wind: &W, p: usize, ops: &mut u64) -> (u16, bool) {
        let mut asleep = !self.tile_active_mask[p];
        if asleep == 0 {
            return (0, false);
        }
        let c = self.constant(p, asleep.trailing_zeros() as usize);
        let descs = &self.descs[p * 16..p * 16 + 16];
        let same = !descs.iter().fold(false, |different, d| {
            different | ((d.key_realm_ch_tile >> 4 & 3 != 2) & (d.slot_or_const as u8 as i8 as i16 != c))
        });
        // At speed <= 64 a unit donor moves nothing. Below four units of
        // receiver headroom, even the largest same-sign request moves nothing.
        let blocked = c.abs() < 2 || 127 - c.abs() < 4;
        if (same && blocked) || wind.balanced_axes(p) {
            return (self.seam_wakes(wind, p, same, ops), false);
        }
        // A nonzero constant in varying wind can change even in its interior. Stop at
        // the first differing result. All 64 may also agree on a new constant.
        let (mut wake, mut shifted) = (0, false);
        while asleep != 0 {
            let t = asleep.trailing_zeros() as usize;
            asleep &= asleep - 1;
            if self.constant(p, t) == 0 && (0..4).all(|dir| {
                let n = fd1_neighbor(t, dir);
                self.tile_active_mask[p] >> n & 1 == 0 && self.constant(p, n) == 0
            }) {
                continue;
            }
            let next = self.probe(wind, p, t, 0, ops);
            if (1..64).any(|u| self.probe(wind, p, t, u, ops) != next) {
                wake |= 1 << t;
            } else {
                shifted |= next != self.constant(p, t);
            }
        }
        (wake, shifted)
    }

    fn step<W: Fd1Wind>(&mut self, wind: &W) -> Result<u64, Fd1PoolFull> {
        let mut ops = 0u64;
        let mut delta: Fd1StepScratch = [[0; 64]; FD1_TILES_PER_PLANE];
        let mut shifted = 0u16;
        // The opening stays readable through every flux. A slot released in this step can
        // only fund the next one. Refusal leaves descriptors, masks, slots and peak intact.
        let mut required = self.used;
        for p in 0..FD1_PLANES {
            let (wake, changes) = self.preflight(wind, p, &mut ops);
            required += wake.count_ones() as usize;
            if required > self.tiles.len() {
                return Err(Fd1PoolFull);
            }
            delta[0][p] = wake as i16;
            shifted |= (changes as u16) << p;
        }
        for p in 0..FD1_PLANES {
            let mut wake = delta[0][p] as u16;
            while wake != 0 {
                let t = wake.trailing_zeros() as usize;
                wake &= wake - 1;
                self.ensure_tile_active(p, t).expect("all wake slots preflighted");
            }
        }
        for p in 0..FD1_PLANES {
            let active = self.tile_active_mask[p];
            let mut tm = active;
            while tm != 0 {
                let t = tm.trailing_zeros() as usize;
                tm &= tm - 1;
                let cells = &self.tiles[self.descs[p * 16 + t].slot_or_const as usize].cells;
                let row = &mut delta[t];
                // Each line carries the previous face into the next cell. X
                // initializes all 64 deltas, so no separate clear is needed.
                for y in 0..8 {
                    let mut incoming = 0;
                    for x in 0..7 {
                        let u = y * 8 + x;
                        let a = fd1_plane_cell(t, u);
                        let f = fd1_flux(wind, p, a, a + 1, wind.east(p, a), cells[u] as i16, cells[u + 1] as i16);
                        row[u] = incoming - f;
                        incoming = f;
                    }
                    row[y * 8 + 7] = incoming;
                }
                for x in 0..8 {
                    let mut incoming = 0;
                    for y in 0..7 {
                        let u = y * 8 + x;
                        let a = fd1_plane_cell(t, u);
                        let f = fd1_flux(wind, p, a, a + 32, wind.south(p, a), cells[u] as i16, cells[u + 8] as i16);
                        row[u] += incoming - f;
                        incoming = f;
                    }
                    row[56 + x] += incoming;
                }
                ops += 112;
            }
            // All interiors must be initialized before a seam credits its neighbour.
            tm = active;
            while tm != 0 {
                let t = tm.trailing_zeros() as usize;
                tm &= tm - 1;
                // The west or north tile owns a shared seam. For a sleeping neighbour
                // the preflight has already proved the result can be stored inline.
                for dir in 0..4 {
                    let n = fd1_neighbor(t, dir);
                    let shared = active >> n & 1 == 1;
                    if shared && dir & 1 == 1 {
                        continue;
                    }
                    for k in 0..8 {
                        let (own, far, f) = self.seam(wind, p, t, dir, k, None);
                        delta[t][own] += f;
                        if shared {
                            delta[n][far] -= f;
                        }
                    }
                    ops += 8;
                }
            }
            // Every seam has read its opening value. A single interior cell gives the
            // verified uniform result without reading a neighbour that may have changed.
            if shifted >> p & 1 != 0 {
                let mut asleep = !active;
                while asleep != 0 {
                    let t = asleep.trailing_zeros() as usize;
                    asleep &= asleep - 1;
                    let next = self.probe(wind, p, t, 9, &mut ops);
                    self.set_desc(p, t, (next != 0) as u16, next as u8 as u16);
                }
            }
            tm = active;
            while tm != 0 {
                let t = tm.trailing_zeros() as usize;
                tm &= tm - 1;
                let cells = &mut self.tiles[self.descs[p * 16 + t].slot_or_const as usize].cells;
                let (mut lo, mut hi) = (i16::MAX, i16::MIN);
                for (c, d) in cells.iter_mut().zip(&delta[t]) {
                    let next = *c as i16 + d;
                    (lo, hi) = (lo.min(next), hi.max(next));
                    *c = next as i8;
                }
                debug_assert!(lo >= -127 && hi <= 127);
                if lo == hi {
                    self.release(p, t, lo as i8);
                }
            }
        }
        Ok(ops)
    }
}

// --- W7 Component B: FD2 Planar SoA Face-Flux Diffusion ---

const FD2_BRICKS: usize = 248;
const FD2_DIRTY_BRICKS: usize = 24; // ~9.7% active reaction bricks

const FD2_POOL_LAYERS: usize = 448; // ML layer pool (D26 Tier-B)
const FD2_NONE: u16 = u16::MAX;
/// Largest cooked diffusion rate: six faces never drain a cell below 0 or lift it above 255.
const FD2_ALPHA_MAX: u16 = 5_461;

/// Per-material ROM. Index 0 is "no material" and must be all zero.
#[derive(Clone, Copy)]
struct Fd2Rom {
    evap: [u8; 256],
    alpha_q15: [u16; 256],
}

/// Six neighbours of every brick, order `+x, -x, +z, -z, +y, -y` (`y` is the layer axis).
/// Derived from the brick keys; `FD2_NONE` = no brick there, which is a closed wall.
type Fd2Links = Vec<[u16; 6]>;

/// Cell `y * 16 + z * 4 + x` of a brick. Returns the neighbour `(brick, cell)` across face `dir`.
#[inline(always)]
fn fd2_neighbor(links: &[[u16; 6]], b: usize, c: usize, dir: usize) -> Option<(usize, usize)> {
    const STRIDE: [usize; 3] = [1, 4, 16];
    let axis = dir >> 1;
    let st = STRIDE[axis];
    let pos = (c / st) & 3;
    if dir & 1 == 0 {
        if pos < 3 {
            return Some((b, c + st));
        }
        let n = links[b][dir];
        (n != FD2_NONE).then(|| (n as usize, c - 3 * st))
    } else {
        if pos > 0 {
            return Some((b, c - st));
        }
        let n = links[b][dir];
        (n != FD2_NONE).then(|| (n as usize, c + 3 * st))
    }
}

/// The material a cell takes part with in this step: its own if it holds film, otherwise the
/// material of its fullest neighbour (equal gauges: lowest `mat_id`), or 0 if all are empty.
#[inline(always)]
fn fd2_effective_mat(
    links: &[[u16; 6]],
    b: usize,
    c: usize,
    cell: &impl Fn(usize, usize) -> (u8, u8),
) -> u8 {
    let (m, g) = cell(b, c);
    if g > 0 {
        return m;
    }
    let (mut bm, mut bg) = (0u8, 0u8);
    for dir in 0..6 {
        if let Some((nb, nc)) = fd2_neighbor(links, b, c, dir) {
            let (nm, ng) = cell(nb, nc);
            if ng > bg || (ng == bg && ng > 0 && nm < bm) {
                (bm, bg) = (nm, ng);
            }
        }
    }
    bm
}

/// Signed flux from `u` to `v`. Zero unless both sides take part with the same material.
#[inline(always)]
fn fd2_face_flux(rom: &Fd2Rom, mu: u8, gu: u8, mv: u8, gv: u8) -> i16 {
    if mu != mv {
        return 0;
    }
    let d = gu as i32 - gv as i32;
    let f = ((d.unsigned_abs() * rom.alpha_q15[mu as usize] as u32) >> 15) as i16;
    if d >= 0 { f } else { -f }
}

/// Oracle: every cell of every brick pulls its six faces, `[mat_id, gauge_q8, icd]` array of structs, same rule.
fn fd2_step_naive_dense_aos(
    links: &[[u16; 6]],
    aos: &[[u8; 3]],
    out: &mut [[u8; 3]],
    eff: &mut [u8],
    rom: &Fd2Rom,
    sink: &mut u64,
) -> u64 {
    let cell = |b: usize, c: usize| (aos[b * 64 + c][0], aos[b * 64 + c][1]);
    for b in 0..links.len() {
        for c in 0..64 {
            eff[b * 64 + c] = fd2_effective_mat(links, b, c, &cell);
        }
    }
    for b in 0..links.len() {
        for c in 0..64 {
            let i = b * 64 + c;
            let mut g = aos[i][1] as i16;
            for dir in 0..6 {
                if let Some((nb, nc)) = fd2_neighbor(links, b, c, dir) {
                    let j = nb * 64 + nc;
                    g -= fd2_face_flux(rom, eff[i], aos[i][1], eff[j], aos[j][1]);
                }
            }
            let g = g as u8;
            let ev = g.min(rom.evap[eff[i] as usize]);
            *sink += ev as u64;
            let left = g - ev;
            out[i] = [if left > 0 { eff[i] } else { 0 }, left, aos[i][2]];
        }
    }
    links.len() as u64 * 64 * 6
}

/// Scratch and wet flags of the dense baseline.
struct Fd2Dense {
    eff: Vec<u8>,
    delta: Vec<i16>,
    wet: Vec<bool>,
    active: Vec<bool>,
}

/// Baseline: dense array-of-structs bricks with the same rule. It steps every cell of each brick that is wet
/// or has a wet neighbour, and evaluates each face once.
fn fd2_step_dense(links: &[[u16; 6]], aos: &mut [[u8; 3]], s: &mut Fd2Dense, rom: &Fd2Rom, sink: &mut u64) -> u64 {
    let mut ops = 0u64;
    let n = links.len();
    for b in 0..n {
        s.active[b] = s.wet[b] || links[b].iter().any(|&l| l != FD2_NONE && s.wet[l as usize]);
    }
    let cell = |b: usize, c: usize| (aos[b * 64 + c][0], aos[b * 64 + c][1]);
    for b in (0..n).filter(|&b| s.active[b]) {
        for c in 0..64 {
            s.eff[b * 64 + c] = fd2_effective_mat(links, b, c, &cell);
        }
        s.delta[b * 64..b * 64 + 64].fill(0);
    }
    for b in (0..n).filter(|&b| s.active[b]) {
        for c in 0..64 {
            for dir in [0, 2, 4] {
                if let Some((nb, nc)) = fd2_neighbor(links, b, c, dir) {
                    if !s.active[nb] {
                        continue; // both bricks are dry
                    }
                    let (i, j) = (b * 64 + c, nb * 64 + nc);
                    let f = fd2_face_flux(rom, s.eff[i], aos[i][1], s.eff[j], aos[j][1]);
                    s.delta[i] -= f;
                    s.delta[j] += f;
                    ops += 1;
                }
            }
        }
    }
    for b in (0..n).filter(|&b| s.active[b]) {
        s.wet[b] = false;
        for i in b * 64..b * 64 + 64 {
            let g = (aos[i][1] as i16 + s.delta[i]) as u8;
            let ev = g.min(rom.evap[s.eff[i] as usize]);
            *sink += ev as u64;
            aos[i][1] = g - ev;
            aos[i][0] = if g > ev { s.eff[i] } else { 0 };
            s.wet[b] |= g > ev;
        }
    }
    ops
}

/// Sparse FD2 store: headers, links and a bounded layer pool.
#[derive(Clone)]
struct Fd2Sparse {
    headers: Vec<Fd2BrickHeader32V2>,
    links: Fd2Links,
    layers: Vec<Fd2Layer48>,
    free: Vec<u16>, // free layer slots, lowest slot on top
    dirty: [u64; 4],
    delta: Vec<[i16; 64]>,   // scratch, one row per touched brick
    eff: Vec<[u8; 64]>,      // scratch, effective material of touched bricks
    row_of: Vec<u16>,        // brick -> scratch row, FD2_NONE = untouched
    touched: Vec<u16>,
    denied: u64, // layer openings refused because the pool was full
}

impl Fd2Sparse {
    fn new(headers: Vec<Fd2BrickHeader32V2>, links: Fd2Links, pool: usize) -> Self {
        let n = headers.len();
        assert!(n <= 256 && links.len() == n);
        Self {
            headers,
            links,
            layers: vec![Fd2Layer48::default(); pool],
            free: (0..pool as u16).rev().collect(),
            dirty: [0; 4],
            delta: Vec::new(),
            eff: Vec::new(),
            row_of: vec![FD2_NONE; n],
            touched: Vec::with_capacity(n),
            denied: 0,
        }
    }

    fn mark_dirty(&mut self, b: usize) {
        self.dirty[b >> 6] |= 1 << (b & 63);
    }

    fn is_dirty(&self, b: usize) -> bool {
        (self.dirty[b >> 6] >> (b & 63)) & 1 == 1
    }

    #[inline(always)]
    fn cell(&self, b: usize, c: usize) -> (u8, u8) {
        let s = self.headers[b].layer_slot[c >> 4];
        if s == FD2_NONE {
            (0, 0)
        } else {
            let l = &self.layers[s as usize];
            (l.mat_id[c & 15], l.gauge_q8[c & 15])
        }
    }

    fn write_cell(&mut self, b: usize, c: usize, mat: u8, gauge: u8) {
        if self.headers[b].layer_slot[c >> 4] == FD2_NONE {
            self.headers[b].layer_slot[c >> 4] = self.free.pop().expect("layer pool");
        }
        let l = &mut self.layers[self.headers[b].layer_slot[c >> 4] as usize];
        l.mat_id[c & 15] = mat;
        l.gauge_q8[c & 15] = gauge;
        self.mark_dirty(b);
        // An edit can change the winning material in a dry neighbour. Its other
        // faces must run too if a clean donor could send film through them.
        // During initial seeding every nonempty donor is already dirty.
        for dir in 0..6 {
            let Some((n, k)) = fd2_neighbor(&self.links, b, c, dir) else { continue };
            if n == b || self.is_dirty(n) || self.cell(n, k).1 != 0 {
                continue;
            }
            if (0..6).any(|side| fd2_neighbor(&self.links, n, k, side)
                .is_some_and(|(m, j)| !self.is_dirty(m) && self.cell(m, j).1 != 0)) {
                self.mark_dirty(n);
            }
        }
    }

    fn row(&mut self, b: usize) -> usize {
        if self.row_of[b] == FD2_NONE {
            self.row_of[b] = self.touched.len() as u16;
            if self.delta.len() == self.touched.len() {
                self.delta.push([0; 64]);
                self.eff.push([0; 64]);
            }
            self.delta[self.touched.len()] = [0; 64];
            self.touched.push(b as u16);
        }
        self.row_of[b] as usize
    }

    /// Layers `[own - 1, own + 1]` around a resident layer can exchange film.
    #[inline(always)]
    fn layer_live(&self, b: usize, y: usize) -> bool {
        let h = &self.headers[b];
        h.layer_slot[y] != FD2_NONE
    }

    /// Cache the seven layers a 4x4 gather can touch. Rank a neighbour by gauge,
    /// then inverse ID so equal gauges prefer the lower material. An empty cell
    /// with ID 0 beats every other zero gauge, including stale material bytes.
    fn effective_row(&self, b: usize) -> [u8; 64] {
        const DRY: Fd2Layer48 = Fd2Layer48 { mat_id: [0; 16], gauge_q8: [0; 16], icd_ticks: [0; 16] };
        let slot = |n: u16, y: usize| {
            if n == FD2_NONE { FD2_NONE } else { self.headers[n as usize].layer_slot[y] }
        };
        let layer = |s: u16| if s == FD2_NONE { &DRY } else { &self.layers[s as usize] };
        let rank = |a: &Fd2Layer48, k: usize| u16::from_be_bytes([a.gauge_q8[k], !a.mat_id[k]]);
        let [xp, xm, zp, zm, yp, ym] = self.links[b];
        let mut eff = [0; 64];
        for y in 0..4 {
            let mid = slot(b as u16, y);
            let up = if y == 3 { slot(yp, 0) } else { slot(b as u16, y + 1) };
            let down = if y == 0 { slot(ym, 3) } else { slot(b as u16, y - 1) };
            let (east, west) = (slot(xp, y), slot(xm, y));
            let (south, north) = (slot(zp, y), slot(zm, y));
            // FD2_NONE is all ones. Only seven absent layers can give an all-ones AND.
            if mid & up & down & east & west & south & north == FD2_NONE {
                continue;
            }
            let (mid, up, down) = (layer(mid), layer(up), layer(down));
            let (east, west) = (layer(east), layer(west));
            let (south, north) = (layer(south), layer(north));
            for k in 0..16 {
                if mid.gauge_q8[k] > 0 {
                    eff[16 * y + k] = mid.mat_id[k];
                    continue;
                }
                let e = if k & 3 == 3 { rank(east, k - 3) } else { rank(mid, k + 1) };
                let w = if k & 3 == 0 { rank(west, k + 3) } else { rank(mid, k - 1) };
                let s = if k >= 12 { rank(south, k - 12) } else { rank(mid, k + 4) };
                let n = if k < 4 { rank(north, k + 12) } else { rank(mid, k - 4) };
                let best = e.max(w).max(s.max(n)).max(rank(up, k).max(rank(down, k))).max(255);
                eff[16 * y + k] = !(best as u8);
            }
        }
        eff
    }

    /// One service step over the dirty bricks. All gauges read are the pre-step values.
    /// Each face is evaluated once and credits both cells. Bricks that receive film, or change a
    /// cell next to a face, are dirty in the next step.
    fn step(&mut self, rom: &Fd2Rom, sink: &mut u64) -> u64 {
        debug_assert!(rom.alpha_q15.iter().all(|&a| a <= FD2_ALPHA_MAX) && rom.alpha_q15[0] == 0 && rom.evap[0] == 0);
        let mut ops = 0u64;
        self.touched.clear();
        self.row_of.fill(FD2_NONE);
        let mut next = [0u64; 4];
        for w in 0..4 {
            let mut m = self.dirty[w];
            while m != 0 {
                let b = (w << 6) + m.trailing_zeros() as usize;
                m &= m - 1;
                let row = self.row(b);
                let live: [bool; 4] = std::array::from_fn(|y| self.layer_live(b, y));
                let eff = self.effective_row(b);
                self.eff[row] = eff;
                // Internal faces: 12 + 12 per layer, 16 per layer boundary.
                for y in 0..4 {
                    if live[y] {
                        ops += 24;
                        for i in 0..16 {
                            let c = y * 16 + i;
                            if i & 3 < 3 {
                                self.face(rom, row, c, eff[c], row, c + 1, eff[c + 1], b, b);
                            }
                            if i < 12 {
                                self.face(rom, row, c, eff[c], row, c + 4, eff[c + 4], b, b);
                            }
                        }
                    }
                    if y < 3 && (live[y] || live[y + 1]) {
                        ops += 16;
                        for c in y * 16..y * 16 + 16 {
                            self.face(rom, row, c, eff[c], row, c + 16, eff[c + 16], b, b);
                        }
                    }
                }
                // Cross-brick faces: owned by the brick on the negative side while it is dirty.
                for dir in 0..6 {
                    let n = self.links[b][dir];
                    if n == FD2_NONE || (dir & 1 == 1 && self.is_dirty(n as usize)) {
                        continue;
                    }
                    let n = n as usize;
                    for k in 0..16 {
                        let c = match dir {
                            0 => k * 4 + 3,
                            1 => k * 4,
                            2 => (k >> 2) * 16 + 12 + (k & 3),
                            3 => (k >> 2) * 16 + (k & 3),
                            4 => 48 + k,
                            _ => k,
                        };
                        // The face coordinate is 0 or 3. Flip just its two
                        // bits to address the reciprocal face in the linked brick.
                        let nc = c ^ (3 << (dir & !1));
                        debug_assert_eq!(fd2_neighbor(&self.links, b, c, dir), Some((n, nc)));
                        let (gu, gv) = (self.cell(b, c).1, self.cell(n, nc).1);
                        if gu == gv {
                            continue;
                        }
                        let en = {
                            let get = |bb: usize, cc: usize| self.cell(bb, cc);
                            fd2_effective_mat(&self.links, n, nc, &get)
                        };
                        let f = fd2_face_flux(rom, eff[c], gu, en, gv);
                        if f != 0 {
                            // Equal inflow and outflow can hide a nonzero transfer. Both
                            // endpoints must keep evaluating their balancing faces.
                            next[b >> 6] |= 1 << (b & 63);
                            next[n >> 6] |= 1 << (n & 63);
                            let r2 = self.row(n);
                            self.delta[row][c] -= f;
                            self.delta[r2][nc] += f;
                        }
                    }
                    ops += 16;
                }
            }
        }
        self.commit(rom, sink, &mut next);
        self.dirty = next;
        ops
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn face(&mut self, rom: &Fd2Rom, ru: usize, cu: usize, mu: u8, rv: usize, cv: usize, mv: u8, bu: usize, bv: usize) {
        if mu != mv || mu == 0 {
            return;
        }
        let f = fd2_face_flux(rom, mu, self.cell(bu, cu).1, mv, self.cell(bv, cv).1);
        self.delta[ru][cu] -= f;
        self.delta[rv][cv] += f;
    }

    fn commit(&mut self, rom: &Fd2Rom, sink: &mut u64, next: &mut [u64; 4]) {
        // Layers that would receive film open in (brick, layer) order while the pool has room.
        // A refused layer returns the flux to its donors, so no mass is lost.
        self.touched.sort_unstable();
        let touched = std::mem::take(&mut self.touched);
        for &b in &touched {
            let b = b as usize;
            let row = self.row_of[b] as usize;
            // Dirty bricks already have their opening materials. Complete clean receivers
            // in the same scratch before writing any gauge. New layers are still empty.
            if !self.is_dirty(b) {
                self.eff[row] = self.effective_row(b);
            }
            for y in 0..4 {
                if self.layer_live(b, y) || self.delta[row][y * 16..y * 16 + 16].iter().all(|&d| d == 0) {
                    continue;
                }
                if let Some(slot) = self.free.pop() {
                    self.layers[slot as usize] = Fd2Layer48::default();
                    self.headers[b].layer_slot[y] = slot;
                } else {
                    self.denied += 1;
                    self.refuse_layer(b, y, rom);
                    // Not settled: the brick and its neighbours try again next step.
                    next[b >> 6] |= 1 << (b & 63);
                    for n in self.links[b] {
                        if n != FD2_NONE {
                            next[n as usize >> 6] |= 1 << (n & 63);
                        }
                    }
                }
            }
        }
        let free_before_release = self.free.len();
        for &b in &touched {
            let b = b as usize;
            let row = self.row_of[b] as usize;
            let mats = &self.eff[row];
            let mut changed = 0u64;
            for y in 0..4 {
                let slot = self.headers[b].layer_slot[y];
                if slot == FD2_NONE {
                    continue;
                }
                let l = &mut self.layers[slot as usize];
                let mut any = 0u8;
                for k in 0..16 {
                    let c = y * 16 + k;
                    let old = l.gauge_q8[k];
                    let g = (old as i16 + self.delta[row][c]) as u8;
                    let ev = g.min(rom.evap[mats[c] as usize]);
                    *sink += ev as u64;
                    let left = g - ev;
                    l.gauge_q8[k] = left;
                    l.mat_id[k] = if left > 0 { mats[c] } else { 0 };
                    any |= left | l.icd_ticks[k];
                    changed |= ((left != old) as u64) << c;
                }
                if any == 0 {
                    self.headers[b].layer_slot[y] = FD2_NONE;
                    self.free.push(slot);
                }
            }
            if changed != 0 {
                next[b >> 6] |= 1 << (b & 63);
                const FACE: [u64; 6] = [
                    0x8888_8888_8888_8888,
                    0x1111_1111_1111_1111,
                    0xF000_F000_F000_F000,
                    0x000F_000F_000F_000F,
                    0xFFFF_0000_0000_0000,
                    0x0000_0000_0000_FFFF,
                ];
                for dir in 0..6 {
                    let n = self.links[b][dir];
                    if n != FD2_NONE && changed & FACE[dir] != 0 {
                        next[n as usize >> 6] |= 1 << (n & 63);
                    }
                }
            }
        }
        if self.free.len() != free_before_release {
            self.free.sort_unstable_by(|a, b| b.cmp(a));
        }
        self.touched = touched;
    }

    /// Pool full: undo every face into layer `y` of `b`, giving each donor its flux back.
    fn refuse_layer(&mut self, b: usize, y: usize, rom: &Fd2Rom) {
        for c in y * 16..y * 16 + 16 {
            let get = |bb: usize, cc: usize| self.cell(bb, cc);
            let m = fd2_effective_mat(&self.links, b, c, &get);
            for dir in 0..6 {
                if let Some((nb, nc)) = fd2_neighbor(&self.links, b, c, dir) {
                    let (nm, ng) = self.cell(nb, nc);
                    let f = if ng > 0 { fd2_face_flux(rom, nm, ng, m, 0) } else { 0 };
                    if f != 0 {
                        let r = self.row_of[nb] as usize;
                        self.delta[r][nc] += f;
                    }
                }
            }
            let row = self.row_of[b] as usize;
            self.delta[row][c] = 0;
        }
    }
}

/// Links of bricks on a `w x h` grid (`dx`, `dz`), one layer brick high.
fn fd2_grid_links(w: usize, h: usize) -> Fd2Links {
    (0..w * h)
        .map(|b| {
            let (x, z) = (b % w, b / w);
            let at = |ok: bool, i: usize| if ok { i as u16 } else { FD2_NONE };
            [
                at(x + 1 < w, b + 1),
                at(x > 0, b.wrapping_sub(1)),
                at(z + 1 < h, b + w),
                at(z > 0, b.wrapping_sub(w)),
                FD2_NONE,
                FD2_NONE,
            ]
        })
        .collect()
}

pub fn run_w7_fields_pyra_flux() -> KernelReport {
    // 1. FD1 setup: 2 realms x 8 ch x 32^2 = 16,384 cells; 18 active tiles
    let active_cfg: [(usize, usize, i8); 18] = [
        (0, 0, 120), (0, 5, -120), (1, 2, 96), (1, 10, -84),
        (2, 3, 112), (2, 7, 64), (3, 1, -100), (3, 9, 88),
        (12, 4, 104), (12, 11, -72), (13, 6, 80), (13, 14, -92),
        (14, 0, 116), (14, 15, -60), (15, 2, 76), (15, 8, -108),
        (0, 12, 68), (1, 13, -68),
    ];
    let mut pyra = PyraTileField::new(128);
    pyra.init_sparse(&active_cfg);
    let fd1_mass_t0 = pyra.total_active_mass();
    // The baseline keeps the eight planes that hold plumes; the eight uniform planes cost neither arm work.
    let fd1_planes: Vec<usize> = (0..FD1_PLANES).filter(|p| pyra.plane_active_mask >> p & 1 == 1).collect();
    let mut fd1_dense_init = vec![0i8; fd1_planes.len() * 1024];
    let mut fd1_delta = [0i16; 1024];
    let same_cells = |pyra: &PyraTileField, dense: &[i8]| {
        (4..12).all(|p| pyra.tile_active_mask[p] == 0 && (0..16).all(|t| {
            let d = pyra.descs[p * 16 + t];
            d.key_realm_ch_tile >> 4 & 3 == 1 && d.slot_or_const == 12
        })) && fd1_planes.iter().enumerate().all(|(k, &p)| {
            (0..1024).all(|i| pyra.cell_value(p, i >> 6, i & 63) == dense[k * 1024 + fd1_plane_cell(i >> 6, i & 63)] as i16)
        })
    };
    for (k, &p) in fd1_planes.iter().enumerate() {
        for i in 0..1024 {
            fd1_dense_init[k * 1024 + fd1_plane_cell(i >> 6, i & 63)] = pyra.cell_value(p, i >> 6, i & 63) as i8;
        }
    }
    let mut fd1_dense = fd1_dense_init.clone();
    let wind = UniformWind(48, 36);
    let mut fd1_parity = same_cells(&pyra, &fd1_dense);
    for _ in 0..16 {
        pyra.step_conservative(48, 36).expect("tile pool");
        for (k, &p) in fd1_planes.iter().enumerate() {
            fd1_step_dense_plane(&wind, p, &mut fd1_dense[k * 1024..(k + 1) * 1024], &mut fd1_delta);
        }
        fd1_parity &= same_cells(&pyra, &fd1_dense);
    }
    let fd1_mass_t16: i64 = fd1_planes.iter().map(|&p| pyra.total_plane_mass(p)).sum();
    let fd1_zero_drift = fd1_mass_t0 == fd1_mass_t16;

    // Anti-symmetry proof: step(-g) == -step(g) exact across tile seams!
    let mut pyra_pos = PyraTileField::new(16);
    let mut pyra_neg = PyraTileField::new(16);
    pyra_pos.init_sparse(&[(0, 0, 112)]);
    pyra_neg.init_sparse(&[(0, 0, -112)]);
    for _ in 0..8 {
        pyra_pos.step_conservative(52, -40).expect("tile pool");
        pyra_neg.step_conservative(52, -40).expect("tile pool");
    }
    let mut fd1_antisym_ok = pyra_pos.tile_active_mask[0] == pyra_neg.tile_active_mask[0];
    for t in 0..FD1_TILES_PER_PLANE {
        for i in 0..64 {
            if pyra_pos.cell_value(0, t, i) != -pyra_neg.cell_value(0, t, i) {
                fd1_antisym_ok = false;
                break;
            }
        }
    }

    // Prove multi-anchor BrickKey32V2 separates ground (anchor 0) vs sky island (anchor 1)
    let k_ground = BrickKey32V2::pack(0, 0, 0, 10, 0);
    let k_sky = BrickKey32V2::pack(0, 1, 0, 10, 0);
    let multi_anchor_ok = k_ground != k_sky && k_ground.anchor_id() == 0 && k_sky.anchor_id() == 1;

    // 2. FD2 setup: a 31 x 8 brick floor with 24 wet bricks (two layers each). Oil (mat 1) never
    // evaporates, water (mat 2) loses 1 per step. Every fourth puddle touches a brick edge, and
    // six of those meet the other material in the next brick.
    let mut rom = Fd2Rom { evap: [0; 256], alpha_q15: [0; 256] };
    rom.evap[2] = 1;
    rom.alpha_q15[1] = 1_024;
    rom.alpha_q15[2] = 2_048;
    let links = fd2_grid_links(31, 8);
    let mut headers = vec![Fd2BrickHeader32V2::default(); FD2_BRICKS];
    for (b, h) in headers.iter_mut().enumerate() {
        h.key = BrickKey32V2::pack(0, 0, (b % 31) as i16, 0, (b / 31) as i16);
        h.layer_slot = [FD2_NONE; 4];
    }
    let mut fd2_init = Fd2Sparse::new(headers, links.clone(), FD2_POOL_LAYERS);
    let mut fd2_aos_init = vec![[0u8; 3]; FD2_BRICKS * 64];
    for d in 0..FD2_DIRTY_BRICKS {
        let b = (d >> 2) * 41 + [0, 2, 4, 5][d & 3];
        let mat = 1 + (d & 1) as u8;
        for y in 0..2usize {
            for z in 1..3usize {
                for x in 1..3usize {
                    let edge = if d & 3 == 2 { 1 } else { 0 }; // reaches x = 3
                    let far = if d & 3 == 3 { 1 } else { 0 }; // reaches x = 0
                    let c = y * 16 + z * 4 + x + edge - far;
                    let g = 180u8 >> y;
                    fd2_init.write_cell(b, c, mat, g);
                    fd2_aos_init[b * 64 + c] = [mat, g, 0];
                }
            }
        }
    }
    let mass_of = |aos: &[[u8; 3]], m: u8| aos.iter().filter(|c| c[0] == m).map(|c| c[1] as u64).sum::<u64>();
    let (oil_init, water_init) = (mass_of(&fd2_aos_init, 1), mass_of(&fd2_aos_init, 2));

    // 64 steps against the dense oracle: same cells, same sink, oil exact, water + sink exact.
    let mut eff = vec![0u8; FD2_BRICKS * 64];
    let wet_init: Vec<bool> = fd2_aos_init.chunks(64).map(|b| b.iter().any(|c| c[1] > 0)).collect();
    let mut scratch = Fd2Dense {
        eff: vec![0; FD2_BRICKS * 64],
        delta: vec![0; FD2_BRICKS * 64],
        wet: wet_init.clone(),
        active: vec![false; FD2_BRICKS],
    };
    let mut fd2_parity = true;
    let (mut fd2_oil_exact, mut fd2_water_exact) = (true, true);
    {
        let mut v2 = fd2_init.clone();
        let (mut a, mut b) = (fd2_aos_init.clone(), fd2_aos_init.clone());
        let mut dense = fd2_aos_init.clone();
        let (mut s0, mut s1, mut s2) = (0u64, 0u64, 0u64);
        for _ in 0..64 {
            fd2_step_dense(&links, &mut dense, &mut scratch, &rom, &mut s2);
            fd2_step_naive_dense_aos(&links, &a, &mut b, &mut eff, &rom, &mut s0);
            std::mem::swap(&mut a, &mut b);
            v2.step(&rom, &mut s1);
            fd2_parity &= s0 == s1 && s0 == s2 && a == dense
                && (0..FD2_BRICKS * 64).all(|i| (a[i][0], a[i][1]) == v2.cell(i >> 6, i & 63));
            fd2_oil_exact &= mass_of(&a, 1) == oil_init;
            fd2_water_exact &= mass_of(&a, 2) + s0 == water_init;
        }
        fd2_parity &= v2.denied == 0;
    }
    let mut fd2_aos_a = fd2_aos_init.clone();
    let mut fd2 = fd2_init.clone();

    // Timed Baseline: 4 ticks dense FD1 + 4 ticks dense FD2 AoS, same rules and same start as v2
    let mut base_work = 0u64;
    let (base_us, _) = measure_us(2, 8, || {
        let mut w = 0u64;
        let mut sink = 0u64;
        fd2_aos_a.copy_from_slice(&fd2_aos_init);
        scratch.wet.copy_from_slice(&wet_init);
        fd1_dense.copy_from_slice(&fd1_dense_init);
        for _ in 0..4 {
            for (k, &p) in fd1_planes.iter().enumerate() {
                w += fd1_step_dense_plane(&wind, p, &mut fd1_dense[k * 1024..(k + 1) * 1024], &mut fd1_delta);
            }
            w += fd2_step_dense(&links, &mut fd2_aos_a, &mut scratch, &rom, &mut sink);
        }
        base_work = w;
        let mut chk = 0u64;
        for plane in fd1_dense.chunks(1024) {
            chk = chk.wrapping_add(plane[0] as u64);
        }
        for c in &fd2_aos_a {
            chk = chk.wrapping_add(c[1] as u64);
        }
        chk = chk.wrapping_add(sink);
        black_box_u64(chk)
    });

    // Timed WorldSimCore v2: 4 ticks sparse PyraTileField + 4 ticks sparse planar FD2 face-flux
    let mut v2_work = 0u64;
    let (v2_us, v2_digest) = measure_us(2, 8, || {
        pyra.init_sparse(&active_cfg);
        fd2.headers.copy_from_slice(&fd2_init.headers);
        fd2.layers.copy_from_slice(&fd2_init.layers);
        fd2.free.clone_from(&fd2_init.free);
        fd2.dirty = fd2_init.dirty;
        let mut sink = 0u64;
        let mut w = 0u64;
        for _ in 0..4 {
            w += pyra.step_conservative(48, 36).expect("tile pool");
            w += fd2.step(&rom, &mut sink);
        }
        v2_work = w;
        let mut h = sink;
        for s in 0..active_cfg.len() {
            h = mix_u64(h, pyra.tiles[s].cells[27] as u64);
        }
        for hdr in &fd2.headers {
            for &slot in &hdr.layer_slot {
                if slot != FD2_NONE {
                    let l = &fd2.layers[slot as usize];
                    h = mix_u64(h, u128::from_le_bytes(l.gauge_q8) as u64);
                    h = mix_u64(h, (u128::from_le_bytes(l.gauge_q8) >> 64) as u64);
                    h = mix_u64(h, u128::from_le_bytes(l.mat_id) as u64 ^ (u128::from_le_bytes(l.mat_id) >> 64) as u64);
                }
            }
        }
        black_box_u64(h)
    });

    fd1_parity &= same_cells(&pyra, &fd1_dense);
    fd2_parity &= fd2.denied == 0 && fd2_aos_a.iter().enumerate().all(|(i, c)| {
        fd2.cell(i >> 6, i & 63) == (c[0], c[1])
    });
    let invariant_ok = fd1_zero_drift && fd1_parity && fd1_antisym_ok && multi_anchor_ok && fd2_parity && fd2_oil_exact && fd2_water_exact;

    // Both arms: the cells they keep, the flux scratch and the wet or free bookkeeping. The links are in both.
    // v2 is billed at the most tiles it held at once, and at its whole layer pool.
    let links_bytes = size_of_val(&links[..]);
    let base_bytes = (size_of_val(&fd1_dense[..])
        + size_of_val(&fd1_delta)
        + size_of_val(&fd2_aos_a[..])
        + size_of_val(&scratch.eff[..])
        + size_of_val(&scratch.delta[..])
        + size_of_val(&scratch.wet[..])
        + size_of_val(&scratch.active[..])
        + links_bytes) as u64;
    let v2_bytes = (size_of_val(&pyra.descs)
        + size_of_val(&pyra.tile_active_mask)
        + size_of_val(&pyra.free)
        + size_of::<Fd1StepScratch>()
        + pyra.peak * size_of::<Fd1Tile64>()
        + FD2_BRICKS * size_of::<Fd2BrickHeader32V2>()
        + size_of_val(&fd2.row_of[..])
        + size_of_val(&fd2.dirty)
        + FD2_POOL_LAYERS * (size_of::<Fd2Layer48>() + 2)
        + fd2.delta.len() * (128 + 64 + 2)
        + links_bytes) as u64;

    KernelReport {
        id: "W7",
        name: "fields_pyra_flux_v2",
        subsystem: "D26 FD1/FD2",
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
        invariant_ok,
        notes: format!(
            "fd1_dense_exact={} fd1_drift=0({}) antisym={} oil_drift=0({}) water_cons={} multi_anchor={}",
            fd1_parity, fd1_zero_drift, fd1_antisym_ok, fd2_oil_exact, fd2_water_exact, multi_anchor_ok
        ),
    }
}

// ============================================================================
// W8 · econ_cda_leontief_iceberg_v2 (D27 OB1 + OB4)
// ============================================================================

const ICE_FG: usize = 512; // ML frontyard groups (8,192 slots)
const ICE_BG: usize = 32;  // ML backyard groups (512 slots; total 8,704 -> 8,192 keys = 94.12% load!)
const ICE_SLOTS: usize = 16;

#[inline(always)]
fn ice_hash(key: u64) -> (usize, usize, usize, usize, u8) {
    let h1 = mix_u64(key, 0x9E37_79B9_7F4A_7C15);
    let h2 = mix_u64(h1, 0xBF58_476D_1CE4_E5B9);
    let g1 = (h1 as usize) & (ICE_FG - 1);
    let mut g2 = ((h1 >> 16) as usize) & (ICE_FG - 1);
    if g2 == g1 {
        g2 = (g1 + 1) & (ICE_FG - 1);
    }
    let bg1 = (h2 as usize) & (ICE_BG - 1);
    let mut bg2 = ((h2 >> 16) as usize) & (ICE_BG - 1);
    if bg2 == bg1 {
        bg2 = (bg1 + 1) & (ICE_BG - 1);
    }
    let tag = (((h2 >> 32) as u8) & 0x7F) | 0x80; // bit 7 = occupied (never 0)
    (g1, g2, bg1, bg2, tag)
}

/// W8 ML index. Keys here are full u64 controls, not OB1's packed map.
/// The unrescued comparison reserves extra space to measure excess spill.
type Iceberg16V2 = Iceberg16<64>;

#[derive(Debug, PartialEq, Eq)]
enum IcebergError { BadId, Duplicate, StashFull }

#[derive(Clone, Debug, PartialEq, Eq)]
struct Iceberg16<const STASH: usize> {
    fg_tags: Vec<[u8; ICE_SLOTS]>,
    fg_keys: Vec<[u64; ICE_SLOTS]>,
    fg_cnt: Vec<u8>,
    bg_tags: Vec<[u8; ICE_SLOTS]>,
    bg_keys: Vec<[u64; ICE_SLOTS]>,
    bg_cnt: Vec<u8>,
    ovf_cnt_nibble: [u8; ICE_FG / 2], // 256 B packed 4-bit saturating overflow counts!
    stash: Vec<u64>,
    max_stash: usize,
}

impl<const STASH: usize> Iceberg16<STASH> {
    fn new() -> Self {
        Self {
            fg_tags: vec![[0u8; ICE_SLOTS]; ICE_FG],
            fg_keys: vec![[0u64; ICE_SLOTS]; ICE_FG],
            fg_cnt: vec![0u8; ICE_FG],
            bg_tags: vec![[0u8; ICE_SLOTS]; ICE_BG],
            bg_keys: vec![[0u64; ICE_SLOTS]; ICE_BG],
            bg_cnt: vec![0u8; ICE_BG],
            ovf_cnt_nibble: [0u8; ICE_FG / 2],
            stash: Vec::with_capacity(STASH),
            max_stash: 0,
        }
    }

    #[inline(always)]
    fn get_ovf(&self, g: usize) -> u8 {
        let byte = self.ovf_cnt_nibble[g >> 1];
        if (g & 1) == 0 { byte & 0xF } else { byte >> 4 }
    }

    #[inline(always)]
    fn inc_ovf(&mut self, g: usize) {
        let cur = self.get_ovf(g).min(14) + 1;
        let slot = &mut self.ovf_cnt_nibble[g >> 1];
        if (g & 1) == 0 {
            *slot = (*slot & 0xF0) | cur;
        } else {
            *slot = (*slot & 0x0F) | (cur << 4);
        }
    }

    #[inline(always)]
    fn dec_ovf(&mut self, g: usize) {
        let cur = self.get_ovf(g);
        if cur > 0 && cur < 15 {
            let next = cur - 1;
            let slot = &mut self.ovf_cnt_nibble[g >> 1];
            if (g & 1) == 0 {
                *slot = (*slot & 0xF0) | next;
            } else {
                *slot = (*slot & 0x0F) | (next << 4);
            }
        }
    }

    fn insert(&mut self, key: u64, rescue_enabled: bool) -> Result<(), IcebergError> {
        if !(1..1 << 48).contains(&key) { return Err(IcebergError::BadId); }
        if self.contains(key, &mut 0) { return Err(IcebergError::Duplicate); }
        let (g1, g2, bg1, bg2, tag) = ice_hash(key);
        // 2-choice frontyard (pick lighter group)
        let target = if self.fg_cnt[g1] <= self.fg_cnt[g2] { g1 } else { g2 };
        if (self.fg_cnt[target] as usize) < ICE_SLOTS {
            for s in 0..ICE_SLOTS {
                if self.fg_tags[target][s] == 0 {
                    self.fg_tags[target][s] = tag;
                    self.fg_keys[target][s] = key;
                    self.fg_cnt[target] += 1;
                    return Ok(());
                }
            }
        }
        // Bounded 1-hop frontyard rescue (<= 1 move, 0 cycles, O(1) work!)
        if rescue_enabled {
            for &g in &[g1, g2] {
                for s in 0..ICE_SLOTS {
                    let rk = self.fg_keys[g][s];
                    let (rg1, rg2, _, _, rtag) = ice_hash(rk);
                    let alt = if rg1 == g { rg2 } else { rg1 };
                    if (self.fg_cnt[alt] as usize) < ICE_SLOTS {
                        for ds in 0..ICE_SLOTS {
                            if self.fg_tags[alt][ds] == 0 {
                                self.fg_tags[alt][ds] = rtag;
                                self.fg_keys[alt][ds] = rk;
                                self.fg_cnt[alt] += 1;
                                // Place new key in vacated slot
                                self.fg_tags[g][s] = tag;
                                self.fg_keys[g][s] = key;
                                return Ok(());
                            }
                        }
                    }
                }
            }
        }
        // Spill to backyard (2-choice)
        let b_target = if self.bg_cnt[bg1] <= self.bg_cnt[bg2] { bg1 } else { bg2 };
        if (self.bg_cnt[b_target] as usize) < ICE_SLOTS {
            for s in 0..ICE_SLOTS {
                if self.bg_tags[b_target][s] == 0 {
                    self.bg_tags[b_target][s] = tag;
                    self.bg_keys[b_target][s] = key;
                    self.bg_cnt[b_target] += 1;
                    self.inc_ovf(g1);
                    self.inc_ovf(g2);
                    return Ok(());
                }
            }
        }
        // Rescue mutates only on success. No changes have been made on
        // this path. Bound both allocation and shifts before committing.
        if self.stash.len() == STASH { return Err(IcebergError::StashFull); }
        let pos = self.stash.partition_point(|&k| k < key);
        self.stash.insert(pos, key);
        self.inc_ovf(g1);
        self.inc_ovf(g2);
        self.max_stash = self.max_stash.max(self.stash.len());
        Ok(())
    }

    fn remove(&mut self, key: u64, decrement_ovf: bool) -> bool {
        let (g1, g2, bg1, bg2, tag) = ice_hash(key);
        for &g in &[g1, g2] {
            for s in 0..ICE_SLOTS {
                if self.fg_tags[g][s] == tag && self.fg_keys[g][s] == key {
                    self.fg_tags[g][s] = 0;
                    self.fg_keys[g][s] = 0;
                    self.fg_cnt[g] -= 1;
                    return true;
                }
            }
        }
        for &bg in &[bg1, bg2] {
            for s in 0..ICE_SLOTS {
                if self.bg_tags[bg][s] == tag && self.bg_keys[bg][s] == key {
                    self.bg_tags[bg][s] = 0;
                    self.bg_keys[bg][s] = 0;
                    self.bg_cnt[bg] -= 1;
                    if decrement_ovf {
                        self.dec_ovf(g1);
                        self.dec_ovf(g2);
                    }
                    return true;
                }
            }
        }
        if let Ok(pos) = self.stash.binary_search(&key) {
            self.stash.remove(pos);
            if decrement_ovf {
                self.dec_ovf(g1);
                self.dec_ovf(g2);
            }
            return true;
        }
        false
    }

    #[inline(always)]
    fn contains(&self, key: u64, probes: &mut u64) -> bool {
        let (g1, g2, bg1, bg2, tag) = ice_hash(key);
        for &g in &[g1, g2] {
            *probes += 1;
            for s in 0..ICE_SLOTS {
                if self.fg_tags[g][s] == tag && self.fg_keys[g][s] == key {
                    return true;
                }
            }
        }
        if self.get_ovf(g1) == 0 && self.get_ovf(g2) == 0 && self.stash.is_empty() {
            return false;
        }
        for &bg in &[bg1, bg2] {
            *probes += 1;
            for s in 0..ICE_SLOTS {
                if self.bg_tags[bg][s] == tag && self.bg_keys[bg][s] == key {
                    return true;
                }
            }
        }
        self.stash.binary_search_by(|k| {
            *probes += 1;
            k.cmp(&key)
        }).is_ok()
    }
}

/// Identity of a market: district, commodity and mint.
const fn market_key(district: u8, commodity: u8, mint: u8) -> u32 {
    (district as u32) << 16 | (commodity as u32) << 8 | mint as u32
}

/// `MarketSoaV2.meta` from bit 0: last_step_rel:16 | last_gen_rel:16 | dist:8 | comm:8 | mint:8 | flags:8.
const fn market_meta(district: u8, commodity: u8, mint: u8) -> u64 {
    (district as u64) << 32 | (commodity as u64) << 40 | (mint as u64) << 48
}

const fn market_key_of_meta(meta: u64) -> u32 {
    market_key((meta >> 32) as u8, (meta >> 40) as u8, (meta >> 48) as u8)
}

#[inline(always)]
fn market_home(key: u32) -> usize {
    (key.wrapping_mul(0x9E37_79B1) >> 23) as usize
}

fn market_dir_insert(hash_dir: &mut [u16; 512], meta: &[u64], row: u16) -> Option<()> {
    if meta.len() > hash_dir.len() / 2 { return None; }
    let key = market_key_of_meta(*meta.get(row as usize)?);
    let mut idx = market_home(key);
    for _ in 0..hash_dir.len() {
        let old = hash_dir[idx];
        if old == u16::MAX {
            hash_dir[idx] = row;
            return Some(());
        }
        if market_key_of_meta(*meta.get(old as usize)?) == key { return None; }
        idx = (idx + 1) & 511;
    }
    None
}

/// `hash_dir` lookup. The directory is at most half full, so an absent key ends at an empty entry.
fn market_hash_lookup(meta: &[u64], hash_dir: &[u16; 512], key: u32) -> Option<usize> {
    let mut idx = market_home(key);
    for _ in 0..512 {
        let slot = hash_dir[idx];
        if slot == u16::MAX {
            return None;
        }
        if market_key_of_meta(*meta.get(slot as usize)?) == key {
            return Some(slot as usize);
        }
        idx = (idx + 1) & 511;
    }
    None
}

#[derive(Clone, Copy)]
struct MarketOrder {
    id: u16, // breaks ties at the clearing tick; unique in a book
    account: u16,
    price_tick: u8, // 0..31 relative tick
    qty: u16,
    is_bid: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OrderRefused {
    Invalid,
    TickFull,
}

/// Last occupied bins reached by the crossing and their unfilled amounts.
/// At least one bin emptied in the last crossing, so at most one can
/// require a Hamilton split. This transient result is not a saved field.
#[derive(Default, Clone, Copy, Debug)]
struct Cross {
    bid: u8,
    ask: u8,
    bid_left: u16,
    ask_left: u16,
}

impl MicroCdaLadder256 {
    fn new(ref_price_q16: i32, cap_price_q16: i32) -> Self {
        Self {
            bid_qty: [0u16; 32],
            ask_qty: [0u16; 32],
            bid_orders: [0u8; 32],
            ask_orders: [0u8; 32],
            bid_mask: 0,
            ask_mask: 0,
            ref_price_q16,
            cap_price_q16,
            clear_price_q16: ref_price_q16,
            clear_vol: 0,
            supply_q8: 0,
            demand_q8: 0,
            meta: [0u32; 8],
        }
    }

    #[inline(always)]
    fn reset_book(&mut self) {
        self.bid_qty.fill(0);
        self.ask_qty.fill(0);
        self.bid_orders.fill(0);
        self.ask_orders.fill(0);
        self.bid_mask = 0;
        self.ask_mask = 0;
    }

    /// Refuses a zero quantity, a tick outside 0..=31, and any order that would overflow its tick. A refused
    /// order leaves the book as it was; the caller clears the book and submits the order again.
    #[inline(always)]
    fn submit(&mut self, o: MarketOrder) -> Result<(), OrderRefused> {
        let t = o.price_tick as usize;
        if o.qty == 0 || t > 31 {
            return Err(OrderRefused::Invalid);
        }
        let (qty, orders, mask) = if o.is_bid {
            (&mut self.bid_qty[t], &mut self.bid_orders[t], &mut self.bid_mask)
        } else {
            (&mut self.ask_qty[t], &mut self.ask_orders[t], &mut self.ask_mask)
        };
        let (Some(q), Some(n)) = (qty.checked_add(o.qty), orders.checked_add(1)) else {
            return Err(OrderRefused::TickFull);
        };
        (*qty, *orders) = (q, n);
        *mask |= 1u32 << t;
        Ok(())
    }

    /// Match the highest outstanding bid to the lowest outstanding ask
    /// while some paid, legal tick exists between them. Every successful
    /// iteration empties at least one bin. At termination the matched
    /// ranks are feasible together, and the next ranks cannot trade.
    /// The last pair bounds exactly the maximizing interval of ticks:
    /// below it supply is short, above it demand is short. Clamp 16
    /// into that interval for the canonical nearest-reference tie.
    fn clear_bitmask_cda(&mut self, work: &mut u64) -> ((i32, u32, u8), Cross) {
        self.clear_price_q16 = self.ref_price_q16;
        self.clear_vol = 0;
        let mut cross = Cross::default();
        let empty = ((self.ref_price_q16, 0, 16), cross);
        if self.ref_price_q16 <= 0 || self.cap_price_q16 <= 0 { return empty; }
        let reference = i64::from(self.ref_price_q16);
        // 1 <= floor(ref * (16+t) / 32) <= cap. Only the clearance
        // tick is constrained: higher bids can still buy at a lower price.
        let min_tick = (31 / reference + 1 - 16).max(0);
        let max_tick = ((32 * (i64::from(self.cap_price_q16) + 1) - 1) / reference - 16).min(31);
        if min_tick > max_tick { return empty; }
        let (mut bids, mut asks) = (self.bid_mask, self.ask_mask);
        let (mut b, mut a) = (0, 0);
        while bids != 0 && asks != 0 {
            let bid = (31 - bids.leading_zeros()) as u8;
            let ask = asks.trailing_zeros() as u8;
            *work += 2; // two bit selections, including a failed crossing
            if bid < ask || i64::from(bid) < min_tick || i64::from(ask) > max_tick { break; }
            if b == 0 { b = self.bid_qty[bid as usize]; }
            if a == 0 { a = self.ask_qty[ask as usize]; }
            let qty = b.min(a);
            self.clear_vol += u32::from(qty);
            b -= qty;
            a -= qty;
            if b == 0 { bids ^= 1 << bid; }
            if a == 0 { asks &= asks - 1; }
            cross = Cross { bid, ask, bid_left: b, ask_left: a };
        }
        if self.clear_vol == 0 { return empty; }
        let lo = min_tick.max(i64::from(cross.ask));
        let hi = max_tick.min(i64::from(cross.bid));
        let tick = 16_i64.clamp(lo, hi);
        self.clear_price_q16 = (reference * (16 + tick) / 32) as i32;
        ((self.clear_price_q16, self.clear_vol, tick as u8), cross)
    }

    /// Dispatch once over the complete admitted book. Caller supplies
    /// one u16 index per order in the largest partial bin (<=255), plus
    /// one u16 per fill. Refuse short scratch before any writes.
    fn fill_orders(
        &self, cross: Cross, orders: &[MarketOrder], fills: &mut [u16],
        marg: &mut [u16], work: &mut u64,
    ) -> Option<()> {
        if fills.len() != orders.len() { return None; }
        if self.clear_vol == 0 {
            fills.fill(0);
            *work += fills.len() as u64;
            return Some(());
        }
        let bid = cross.bid as usize;
        let ask = cross.ask as usize;
        let (count, tot, left) = if cross.bid_left > 0 {
            (self.bid_orders[bid], self.bid_qty[bid], cross.bid_left)
        } else if cross.ask_left > 0 {
            (self.ask_orders[ask], self.ask_qty[ask], cross.ask_left)
        } else {
            (0, 0, 0)
        };
        if marg.len() < count as usize { return None; }
        let mut n = 0;
        *work += orders.len() as u64;
        for (i, o) in orders.iter().enumerate() {
            let (better, equal, partial) = if o.is_bid {
                (o.price_tick > cross.bid, o.price_tick == cross.bid, cross.bid_left != 0)
            } else {
                (o.price_tick < cross.ask, o.price_tick == cross.ask, cross.ask_left != 0)
            };
            if equal && partial {
                marg[n] = i as u16; // at most 2 × 32 × 255 orders
                n += 1;
            }
            fills[i] = if better || equal { o.qty } else { 0 };
        }
        debug_assert_eq!(n, count as usize);
        if n == 0 { return Some(()); }
        let amount = u32::from(tot - left);
        let total = u32::from(tot);
        let product = |i: u16| amount * u32::from(orders[i as usize].qty);
        let mut spare = amount;
        *work += n as u64;
        for &index in &marg[..n] {
            let filled = product(index) / total;
            fills[index as usize] = filled as u16;
            spare -= filled;
        }
        if spare != 0 {
            marg[..n].sort_unstable_by(|&a, &b| {
                *work += 1;
                let key = |i| (std::cmp::Reverse(product(i) % total), orders[i as usize].id);
                key(a).cmp(&key(b))
            });
            *work += u64::from(spare);
            for &i in &marg[..spare as usize] { fills[i as usize] += 1; }
        }
        Some(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostingError {
    Party,
    Mint,
    Terms,
    Funds,
    Overflow,
}

/// The per-account Q16 fixture permits a positive raw Q16 quantum.
/// Free consideration must be explicit, never inferred from a cap.
/// The separate legacy whole-minor stream has a different price floor.
#[derive(Clone, Copy)]
pub enum Consideration {
    Paid { unit_q16: i32, fee_rate_q16: u32 },
    Free,
}

/// Atomic financial posting for an already authorized order. Authority,
/// exact stock, idempotency and receipt installation belong to the owner.
#[inline]
pub fn settle_trade_v2(
    accounts: &mut [AccountRow16],
    buyer: usize,
    seller: usize,
    treasury: usize,
    qty: u32,
    terms: Consideration,
) -> Result<(), PostingError> {
    if buyer.max(seller).max(treasury) >= accounts.len()
        || buyer == seller || buyer == treasury || seller == treasury
    {
        return Err(PostingError::Party);
    }
    let b = accounts[buyer];
    let s = accounts[seller];
    let t = accounts[treasury];
    if b.mint_id != s.mint_id || b.mint_id != t.mint_id { return Err(PostingError::Mint); }
    if qty == 0 { return Err(PostingError::Terms); }
    let Consideration::Paid { unit_q16, fee_rate_q16 } = terms else { return Ok(()); };
    if unit_q16 <= 0 || fee_rate_q16 > 65_536 { return Err(PostingError::Terms); }

    // Products fit u63 and u79 respectively. No mutation until every
    // conversion, debit, credit and mint check has succeeded.
    let goods = u128::from(qty) * unit_q16 as u128;
    let raw = u128::from(b.fee_carry_q16) + goods * u128::from(fee_rate_q16);
    let fee = raw >> 16;
    let debit = i64::try_from(goods + fee).map_err(|_| PostingError::Overflow)?;
    if debit > b.balance_q16 { return Err(PostingError::Funds); }
    let seller_after = s.balance_q16.checked_add(goods as i64).ok_or(PostingError::Overflow)?;
    let treasury_after = t.balance_q16.checked_add(fee as i64).ok_or(PostingError::Overflow)?;
    accounts[buyer].balance_q16 = b.balance_q16 - debit;
    accounts[buyer].fee_carry_q16 = raw as u16;
    accounts[seller].balance_q16 = seller_after;
    accounts[treasury].balance_q16 = treasury_after;
    Ok(())
}

/// Production of an object in stasis. The exact remainder is the only carry, so one long step equals the
/// same time in single ticks. `period <= 2^56`. Returns the finished units.
fn stasis_carry(rem: &mut u64, elapsed: u64, rate_num: u64, period: u64) -> u128 {
    debug_assert!(period > 0 && period <= 1 << 56 && *rem < period);
    let acc = *rem as u128 + elapsed as u128 * rate_num as u128;
    *rem = (acc % period as u128) as u64;
    acc / period as u128
}

/// Scalar reference for the 64-bid + 64-ask book. Sort order slots and
/// sweep price boundaries from low to high, then prorate the marginal
/// group on each side. Do not use the ladder or its bin counters.
fn sorted_cda_128(
    orders: &[MarketOrder], reference: i32, cap: i32, fills: &mut [u16; 128], work: &mut u64,
) -> (i32, u32, u8) {
    let mut bids: [u8; 64] = std::array::from_fn(|i| i as u8);
    let mut asks: [u8; 64] = std::array::from_fn(|i| i as u8 + 64);
    fills.fill(0);
    for side in [&mut bids, &mut asks] {
        side.sort_unstable_by(|&i, &j| {
            *work += 1;
            let key = |x: u8| (orders[x as usize].price_tick, orders[x as usize].id);
            key(i).cmp(&key(j))
        });
    }
    let mut demand = orders[..64].iter().map(|o| u32::from(o.qty)).sum::<u32>();
    *work += 64;
    let (mut supply, mut b, mut a) = (0, 0, 0);
    let mut best = (reference, 0, 16u8);
    for tick in 0..32u8 {
        let price = (i64::from(reference) * (16 + i64::from(tick))) / 32;
        if price > i64::from(cap) { break; }
        while a < 64 && orders[asks[a] as usize].price_tick <= tick {
            supply += u32::from(orders[asks[a] as usize].qty);
            a += 1;
        }
        while b < 64 && orders[bids[b] as usize].price_tick < tick {
            demand -= u32::from(orders[bids[b] as usize].qty);
            b += 1;
        }
        *work += 1;
        let volume = supply.min(demand);
        if price > 0 && (volume > best.1 || volume == best.1 && tick.abs_diff(16) < best.2.abs_diff(16)) {
            best = (price as i32, volume, tick);
        }
    }
    *work += (a + b) as u64;
    bids.reverse();
    for side in [&mut bids, &mut asks] {
        let mut remaining = best.1;
        let mut lo = 0;
        while remaining > 0 {
            let tick = orders[side[lo] as usize].price_tick;
            let mut hi = lo;
            let mut sum = 0;
            while hi < 64 && orders[side[hi] as usize].price_tick == tick {
                sum += u32::from(orders[side[hi] as usize].qty);
                hi += 1;
            }
            *work += 2 * (hi - lo) as u64;
            let group = &mut side[lo..hi];
            if remaining >= sum {
                for &i in group.iter() { fills[i as usize] = orders[i as usize].qty; }
                remaining -= sum;
            } else {
                let amount = u64::from(remaining);
                let product = |i: u8| amount * u64::from(orders[i as usize].qty);
                for &i in group.iter() {
                    fills[i as usize] = (product(i) / u64::from(sum)) as u16;
                    remaining -= u32::from(fills[i as usize]);
                }
                group.sort_unstable_by(|&i, &j| {
                    *work += 1;
                    let key = |x: u8| (u64::from(sum) - product(x) % u64::from(sum), orders[x as usize].id);
                    key(i).cmp(&key(j))
                });
                for &i in &group[..remaining as usize] { fills[i as usize] += 1; }
                *work += u64::from(remaining);
                remaining = 0;
            }
            lo = hi;
        }
    }
    best
}

/// Both arms resolve a fully funded benchmark book in the same ticket order.
fn post_book(
    accounts: &mut [AccountRow16], orders: &[MarketOrder], fills: &mut [u16; 128],
    price: i32, work: &mut u64,
) {
    let (mut b, mut a) = (0usize, 64usize);
    while b < 64 && a < 128 {
        *work += 1;
        if fills[b] == 0 { b += 1; continue; }
        if fills[a] == 0 { a += 1; continue; }
        let fill = fills[b].min(fills[a]);
        let buyer = orders[b].account as usize & 127;
        let seller = (orders[a].account as usize & 127) + 128;
        let terms = Consideration::Paid { unit_q16: price, fee_rate_q16: 2_048 };
        settle_trade_v2(accounts, buyer, seller, 257, u32::from(fill), terms).expect("prefunded fill");
        fills[b] -= fill;
        fills[a] -= fill;
        b += usize::from(fills[b] == 0);
        a += usize::from(fills[a] == 0);
    }
    debug_assert!(fills.iter().all(|&f| f == 0));
}

pub fn run_w8_econ_cda_leontief_iceberg() -> KernelReport {
    let mut rng = SplitMix64::new(0xD270_0008);

    // 1. Iceberg-16 v2 observed peak at FULL 94.12% load (8,192 / 8,704) over 16,384 churn ops
    // Build matching legacy unrescued Iceberg-16 on the exact same key set for apples-to-apples lookup benchmarking!
    const FULL_KEYS: usize = 8_192;
    let mut live_keys = Vec::with_capacity(FULL_KEYS);
    let mut ice_v2 = Iceberg16V2::new();
    let mut ice_legacy = Iceberg16::<FULL_KEYS>::new();
    let mut next_key = 1u64;
    for _ in 0..FULL_KEYS {
        live_keys.push(next_key);
        ice_v2.insert(next_key, true).unwrap();
        ice_legacy.insert(next_key, false).unwrap();
        next_key += 1;
    }
    for _ in 0..16_384 {
        let idx = (rng.next_u32() as usize) % FULL_KEYS;
        let old = live_keys[idx];
        let removed_v2 = ice_v2.remove(old, true);
        let removed_leg = ice_legacy.remove(old, false);
        debug_assert!(removed_v2 && removed_leg);
        let nk = next_key;
        next_key += 1;
        live_keys[idx] = nk;
        ice_v2.insert(nk, true).unwrap();
        ice_legacy.insert(nk, false).unwrap();
    }
    let iceberg_zero_spill = ice_v2.max_stash == 0;

    // 2. MarketSoaV2: 256 (district, commodity, mint) rows in a half-full directory, two mints per pair
    let mut m_meta = [0u64; 256];
    let mut hash_dir = [u16::MAX; 512];
    for i in 0..256 {
        let (district, commodity, mint) = ((i >> 5) as u8, (i >> 1 & 15) as u8, (i & 1) as u8 + 1);
        m_meta[i] = market_meta(district, commodity, mint);
        market_dir_insert(&mut hash_dir, &m_meta, i as u16).expect("unique funded market");
    }
    let hash_dir_ok = (0..256).all(|i| market_hash_lookup(&m_meta, &hash_dir, market_key_of_meta(m_meta[i])) == Some(i))
        && (3..=255).all(|mint| market_hash_lookup(&m_meta, &hash_dir, market_key(0, 0, mint)).is_none());

    // 3. Per-account fee-carry zero-leak & M2 double-entry conservation proof
    let mut solo_accts = [AccountRow16 { balance_q16: 100_000_000, fee_carry_q16: 0, mint_id: 1, flags_and_nonce: 0 }; 4];
    let mut inter_accts = solo_accts;
    let fee_rate = 21_845u32; // ~33.33%
    for _ in 0..10 {
        settle_trade_v2(&mut solo_accts, 0, 2, 3, 1, Consideration::Paid { unit_q16: 100, fee_rate_q16: fee_rate }).unwrap();
    }
    for _ in 0..10 {
        settle_trade_v2(&mut inter_accts, 0, 2, 3, 1, Consideration::Paid { unit_q16: 100, fee_rate_q16: fee_rate }).unwrap();
        settle_trade_v2(&mut inter_accts, 1, 2, 3, 1, Consideration::Paid { unit_q16: 100, fee_rate_q16: fee_rate }).unwrap();
    }
    let solo_fee_exact = solo_accts[0].balance_q16 == inter_accts[0].balance_q16
        && solo_accts[0].fee_carry_q16 == inter_accts[0].fee_carry_q16;
    let m2_before: i64 = 4 * 100_000_000;
    let m2_after: i64 = inter_accts.iter().map(|a| a.balance_q16).sum();
    let m2_zero_drift = m2_before == m2_after;

    // 4. Stasis: 7 units per 1,000,003 ticks for a day at 60 Hz, in one step and in single ticks
    const DAY: u64 = 86_400 * 60;
    let (mut one, mut many) = (0u64, 0u64);
    let units = stasis_carry(&mut one, DAY, 7, 1_000_003);
    let stasis_ok = (0..DAY).map(|_| stasis_carry(&mut many, 1, 7, 1_000_003)).sum::<u128>() == units && one == many;

    // 5. Economy Clearing Benchmark setup: 256 markets (32 dirty), 128 orders/dirty market, 64-commodity Leontief BOM
    const DIRTY_MARKETS: usize = 32;
    const ORDERS_PER_MKT: usize = 128; // 64 bids + 64 asks
    const COMMODITIES: usize = 64;

    let mut orders = vec![MarketOrder { id: 0, account: 0, price_tick: 16, qty: 1, is_bid: true }; DIRTY_MARKETS * ORDERS_PER_MKT];
    for m in 0..DIRTY_MARKETS {
        for k in 0..ORDERS_PER_MKT {
            let is_bid = k < 64;
            let tick = if is_bid {
                12 + (rng.next_u32() & 15) as u8 // 12..27
            } else {
                8 + (rng.next_u32() & 15) as u8  // 8..23
            };
            orders[m * ORDERS_PER_MKT + k] = MarketOrder {
                id: k as u16,
                account: ((rng.next_u32() & 0xFF) as u16).max(1),
                price_tick: tick,
                qty: ((rng.next_u32() & 7) as u16) + 1,
                is_bid,
            };
        }
    }

    // Sparse CSR Leontief BOM (64 commodities, 2 inputs each = 128 edges vs 4,096 dense matrix)
    let mut bom_row_ptr = [0usize; COMMODITIES + 1];
    let mut bom_col = [0u8; COMMODITIES * 2];
    let mut bom_coeff_q8 = [0u16; COMMODITIES * 2];
    for c in 0..COMMODITIES {
        bom_row_ptr[c] = c * 2;
        let in0 = (c + 1) & 63;
        let in1 = (c + 7) & 63;
        bom_col[c * 2] = in0 as u8;
        bom_col[c * 2 + 1] = in1 as u8;
        bom_coeff_q8[c * 2] = 64;
        bom_coeff_q8[c * 2 + 1] = 32;
    }
    bom_row_ptr[COMMODITIES] = COMMODITIES * 2;

    let mut prices_in = [65_536i32; COMMODITIES];
    let mut prices_out_naive = [0i32; COMMODITIES];
    let mut prices_out_v2 = [0i32; COMMODITIES];
    for c in 0..COMMODITIES {
        prices_in[c] = 32_768 + ((c as i32) * 1_024);
    }

    let reference = |m: usize| 65_536 + (m as i32) * 512;
    let mut ladder = MicroCdaLadder256::new(reference(0), 1_048_576);
    let mut naive_price = [0i32; DIRTY_MARKETS];
    let mut accounts_bench = vec![
        AccountRow16 {
            balance_q16: 100_000_000_000,
            fee_carry_q16: 0,
            mint_id: 1,
            flags_and_nonce: 0,
        };
        258
    ];
    let mut naive_accounts = accounts_bench.clone();
    let mut naive_vol = [0u32; DIRTY_MARKETS];
    let mut v2_vol = [0u32; DIRTY_MARKETS];
    let mut v2_price = [0i32; DIRTY_MARKETS];
    let mut dirty_mkt_mask = [0u64; 4];
    for m in 0..DIRTY_MARKETS {
        let idx = m * 8;
        dirty_mkt_mask[idx >> 6] |= 1u64 << (idx & 63);
    }

    // Lookup query keys (512 queries)
    let mut query_keys = [0u64; 512];
    for i in 0..512 {
        query_keys[i] = live_keys[(i * 13) % FULL_KEYS];
    }

    // Sort both sides, sweep once, settle each fill; sparse BOM; unrescued Iceberg-16 lookups
    let mut base_work = 0u64;
    let (base_us, base_digest) = measure_us(2, 6, || {
        let mut w = 0u64;
        let mut acc = 0u64;
        for a in naive_accounts.iter_mut() {
            a.balance_q16 = 100_000_000_000;
            a.fee_carry_q16 = 0;
        }
        for m in 0..DIRTY_MARKETS {
            let slice = &orders[m * ORDERS_PER_MKT..(m + 1) * ORDERS_PER_MKT];
            let mut fills = [0u16; 128];
            let (price, vol, _) = sorted_cda_128(slice, reference(m), 1_048_576, &mut fills, &mut w);
            if vol != 0 {
                post_book(&mut naive_accounts, slice, &mut fills, price, &mut w);
            }
            naive_price[m] = price;
            naive_vol[m] = vol;
            acc = mix_u64(acc, ((price as u64) << 16) ^ u64::from(vol));
        }
        // The same sparse BOM pass as v2
        for c in 0..COMMODITIES {
            let mut sum = 0i64;
            for e in bom_row_ptr[c]..bom_row_ptr[c + 1] {
                w += 1;
                sum += ((bom_coeff_q8[e] as i64) * (prices_in[bom_col[e] as usize] as i64)) >> 8;
            }
            prices_out_naive[c] = sum as i32;
        }
        // Apples-to-apples 512 lookups against unrescued legacy Iceberg-16 (94.12% load + sticky ovf + stash!)
        for &qk in &query_keys {
            if ice_legacy.contains(qk, &mut w) {
                acc ^= qk;
            }
        }
        base_work = w;
        black_box_u64(mix_u64(acc, prices_out_naive[0] as u64))
    });

    // WorldSimCore v2: TZCNT dirty skip + MicroCdaLadder256 CLZ/TZCNT + multi-order settlement + sparse CSR Leontief + Iceberg-16 v2
    let mut v2_work = 0u64;
    let (v2_us, v2_digest) = measure_us(2, 6, || {
        let mut w = 0u64;
        let mut acc = 0u64;
        for a in accounts_bench.iter_mut() {
            a.balance_q16 = 100_000_000_000;
            a.fee_carry_q16 = 0;
        }
        // Bitmask dirty-market dispatch
        for mw in 0..4 {
            let mut m = dirty_mkt_mask[mw];
            while m != 0 {
                let market_id = mw * 64 + m.trailing_zeros() as usize;
                m &= m - 1;
                let dm_idx = market_id / 8; // every eighth market has a book in this fixture
                ladder.ref_price_q16 = reference(dm_idx);
                ladder.reset_book();
                let slice = &orders[dm_idx * ORDERS_PER_MKT..(dm_idx + 1) * ORDERS_PER_MKT];
                for &o in slice {
                    ladder.submit(o).expect("128 orders of at most 8 fit every tick");
                    w += 1;
                }
                let ((p_star, vol, _), cross) = ladder.clear_bitmask_cda(&mut w);
                v2_vol[dm_idx] = vol;
                v2_price[dm_idx] = p_star;
                // Real multi-order clearing settlement across participating buyers & sellers up to `vol`!
                if vol > 0 {
                    let mut fills = [0u16; 128];
                    ladder.fill_orders(cross, slice, &mut fills, &mut [0; 64], &mut w)
                        .expect("at most 64 orders per side");
                    post_book(&mut accounts_bench, slice, &mut fills, p_star, &mut w);
                }
                acc = mix_u64(acc, ((p_star as u64) << 16) ^ (vol as u64));
            }
        }
        // Sparse CSR Leontief BOM pass (the same 128 entries as the baseline)
        for c in 0..COMMODITIES {
            let mut sum = 0i64;
            for e in bom_row_ptr[c]..bom_row_ptr[c + 1] {
                w += 1;
                sum += ((bom_coeff_q8[e] as i64) * (prices_in[bom_col[e] as usize] as i64)) >> 8;
            }
            prices_out_v2[c] = sum as i32;
        }
        // Iceberg-16 v2 lookups
        for &qk in &query_keys {
            if ice_v2.contains(qk, &mut w) {
                acc ^= qk;
            }
        }
        v2_work = w;
        black_box_u64(mix_u64(acc, prices_out_v2[0] as u64))
    });

    let leontief_exact = prices_out_naive == prices_out_v2;
    let m2_bench_after: i64 = accounts_bench.iter().map(|a| a.balance_q16).sum();
    let m2_bench_exact = m2_bench_after == (258i64 * 100_000_000_000i64);
    // The sellers (rows 128 to 255) got the clearing price of each market for its whole volume.
    let sellers_got: i64 = accounts_bench[128..256].iter().map(|a| a.balance_q16 - 100_000_000_000).sum();
    let settled_exact = sellers_got == (0..DIRTY_MARKETS).map(|m| v2_price[m] as i64 * v2_vol[m] as i64).sum::<i64>();
    let mut digest = v2_digest;
    for a in &accounts_bench {
        digest = mix_u64(mix_u64(digest, a.balance_q16 as u64), a.fee_carry_q16 as u64);
    }
    for &p in &prices_out_v2 {
        digest = mix_u64(digest, p as u64);
    }

    let invariant_ok = iceberg_zero_spill
        && hash_dir_ok
        && solo_fee_exact
        && m2_zero_drift
        && m2_bench_exact
        && settled_exact
        && stasis_ok
        && leontief_exact
        && naive_vol == v2_vol && naive_price == v2_price
        && base_digest == v2_digest && naive_accounts == accounts_bench;

    // Clearing scratch only: both arms reuse one book at a time and
    // carry a 128-entry u16 fill buffer. Each side has 64 orders.
    let base_bytes = (size_of::<[u16; 128]>() + 2 * size_of::<[u8; 64]>()) as u64;
    let v2_bytes = (size_of::<MicroCdaLadder256>() + size_of::<[u16; 128]>()
        + size_of::<[u16; 64]>() + size_of::<Cross>()) as u64;

    KernelReport {
        id: "W8",
        name: "econ_cda_leontief_iceberg_v2",
        subsystem: "D27 OB1/OB4",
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
        invariant_ok,
        notes: format!(
            "iceberg_stash={}/64 m2_drift=0({}) fee_leak=0({}) leontief={} hash_dir={} stasis_exact={}",
            ice_v2.max_stash,
            m2_zero_drift && m2_bench_exact,
            solo_fee_exact,
            leontief_exact,
            hash_dir_ok,
            stasis_ok
        ),
    }
}

// ============================================================================
// W9 · biosphere_lefkovitch_sdf_v2 (D28 BS1 + BS2)
// ============================================================================

const Q16: u64 = 65_536;
const ECO_HABITATS: usize = 256;
const ECO_GUILDS: usize = 4;

/// Cooked rates of one guild row. Cook bounds: `mat_rate_q16 <= 65,536` (1.0), or `juv_surv - matured` underflows;
/// the other fields `<= 1 << 20`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct EcoRates {
    r_birth: u32,
    m_base: u32,
    crowd_coeff: u32,
    mat_rate_q16: u32,
}

impl EcoRates {
    pub(super) fn cook(r_birth: u32, m_base: u32, crowd_coeff: u32, mat_rate_q16: u32) -> Option<Self> {
        let peak = r_birth.max(m_base);
        let fits = peak.max(crowd_coeff) <= 1 << 20 && mat_rate_q16 <= Q16 as u32;
        let neutral = peak == 0 && crowd_coeff == 0;
        (fits && (neutral || crowd_coeff >= peak.max(Q16 as u32 / 8)))
            .then_some(Self { r_birth, m_base, crowd_coeff, mat_rate_q16 })
    }

    /// Read-only cooked coefficients for the bounded D31 projection.
    pub(super) fn coefficients(self) -> [u32; 4] {
        [self.r_birth, self.m_base, self.crowd_coeff, self.mat_rate_q16]
    }

    /// A zero-rate guild may pin a drought coefficient in advance. Inside
    /// capacity it contributes zero crowding, preserving a neutral census.
    /// A still row with no such coefficient cannot handle a capacity cut.
    fn at_occupancy(mut self, x: u64, cap: u32) -> Option<Self> {
        if self.r_birth == 0 && self.m_base == 0 {
            if x <= u64::from(cap) {
                self.crowd_coeff = 0;
            } else if self.crowd_coeff == 0 {
                return None;
            }
        }
        Some(self)
    }
}

/// D44 authored orchard bloom v1. One all-adult lane at the growth boundary,
/// after harvest and pollination, with no interactions or migration. The
/// caller owns the stage partition and subsequent paid stocking. Only this
/// authored recipe uses signed rates. Never select a growth law by LOD.
pub fn orchard_bloom_v1(x: u32, k: u32, rate_q16: i32) -> Option<u32> {
    const CAP: u32 = 8 * Q16 as u32;
    if k != CAP || x > CAP { return None; }
    let x = u64::from(x);
    let occ = x / 8;
    // Move integral x inside the floor to eliminate signed rounding for
    // negative rates. All products fit u64 on the admitted domain.
    let next = match rate_q16 {
        -65_536 => x * occ / Q16,
        0 => x,
        65_536 => (x + x * (Q16 - occ) / Q16).min(u64::from(k)),
        _ => return None,
    };
    Some(next as u32)
}

/// D28 BS1 semi-implicit Beverton-Holt stage step. Every division is an exact floor division of
/// `u64` operands; there is no reciprocal table. `pred_gain` and `pred_loss` are `<= 1 << 31`.
/// Mortality applies before maturation and `adult_next + juv_next <= k_i` always holds.
#[inline(always)]
fn beverton_holt_stage_step(
    adult: u32,
    juv: u32,
    k_i: u32,
    rates: &EcoRates,
    pred_gain: u64,
    pred_loss: u64,
) -> (u32, u32) {
    let (a, j, k) = (adult as u64, juv as u64, k_i as u64);
    let occ_q16 = ((a + j) << 16) / k.max(1);
    let crowd = ((rates.crowd_coeff as u128 * occ_q16 as u128) >> 16) as u64;
    let den = Q16 + rates.m_base as u64 + pred_loss + crowd;
    let adult_surv = ((a << 16) / den).min(k);
    let juv_surv = (j << 16) / den;
    let matured = (juv_surv * rates.mat_rate_q16 as u64) >> 16;
    let births_juv = a * (rates.r_birth as u64 + pred_gain) / den;
    let adult_next = (adult_surv + matured).min(k);
    let juv_next = ((juv_surv - matured) + births_juv).min(k - adult_next);
    (adult_next as u32, juv_next as u32)
}

/// The exact four-guild trophic transition shared by W9 and W14.
/// Read all predator and prey values from the same opening adults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HabitatStage {
    pub adult: [u32; ECO_GUILDS],
    pub juvenile: [u32; ECO_GUILDS],
}

impl HabitatStage {
    #[inline]
    pub(super) fn advance(
        mut self, cap: [u32; ECO_GUILDS], rates: &[EcoRates; ECO_GUILDS], shift: u32,
    ) -> Option<Self> {
        if !(1..=62).contains(&shift) { return None; }
        let p = self.adult.map(u64::from);
        let gain = [0, p[0] >> shift, p[1] >> shift, p[2] >> (shift + 1)];
        let loss = [p[1] >> shift, p[2] >> shift, p[3] >> (shift + 1), 0];
        for g in 0..ECO_GUILDS {
            let opening = p[g] + u64::from(self.juvenile[g]);
            let row = rates[g].at_occupancy(opening, cap[g])?;
            (self.adult[g], self.juvenile[g]) = beverton_holt_stage_step(
                self.adult[g], self.juvenile[g], cap[g], &row, gain[g], loss[g],
            );
        }
        Some(self)
    }
}

#[derive(Clone, Copy)]
struct MigEdge {
    src: u16,
    dst: u16,
    proposed: u32,
}

const MIG_MAX_DEG: usize = 64;

/// Hamilton largest-remainder apportionment of `budget` across `weights`. Order
/// `(-remainder, (index - step) mod n)`: `step` is the committed census generation, so equal
/// weights on all routes share ties equally over n steps. A tied subset
/// among unequal weights can receive different totals. Keep stable route
/// ordinals, even for zero-weight entries, for replay compatibility.
fn hamilton_apportion(budget: u32, weights: &mut [u32], step: u32) {
    let n = weights.len();
    let total: u64 = weights.iter().copied().map(u64::from).sum();
    if u64::from(budget) >= total { return; }
    if budget == 0 {
        weights.fill(0);
        return;
    }

    // sum <= 64 * (2^32 - 1) < 2^38. Pack increasing loss of
    // remainder and the unique rotated ordinal into a 44-bit key.
    let first = step as usize % n;
    let mut keys = [0u64; MIG_MAX_DEG];
    let mut spare = budget;
    for (i, amount) in weights.iter_mut().enumerate() {
        let num = u64::from(*amount) * u64::from(budget);
        *amount = (num / total) as u32;
        spare -= *amount;
        let rank = if i >= first { i - first } else { i + n - first };
        keys[i] = ((total - num % total) << 6) | rank as u64;
    }
    if spare == 0 { return; }
    // Each residual is strictly below one, hence spare < n.
    keys[..n].select_nth_unstable(spare as usize);
    for &key in &keys[..spare as usize] {
        let ordinal = (key as usize & 63) + first;
        weights[if ordinal < n { ordinal } else { ordinal - n }] += 1;
    }
}

const END_EDGE: u16 = u16::MAX;
const _: () = assert!(ECO_HABITATS * MIG_MAX_DEG < END_EDGE as usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MigrationError {
    Shape,
    Endpoint,
    Degree,
}

/// Visits count node checks and directed edge reads, not instructions,
/// sort comparisons, or a governor price.
#[derive(Default, Debug, PartialEq, Eq)]
struct MigrationStats {
    visits: u64,
    fallback_nodes: usize,
    fallback_edges: usize,
}

/// Reuse one u16 link per route for the outbound and inbound indices.
/// Building backwards preserves input order, including zero routes.
fn migration_heads(
    edges: &[MigEdge], heads: &mut [u16; ECO_HABITATS], links: &mut [u16], outbound: bool,
) {
    heads.fill(END_EDGE);
    for (i, edge) in edges.iter().enumerate().rev() {
        let node = if outbound { edge.src } else { edge.dst };
        links[i] = std::mem::replace(&mut heads[node as usize], i as u16);
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct MigSet([u64; ECO_HABITATS / 64]);

impl MigSet {
    fn add(&mut self, i: usize) { self.0[i >> 6] |= 1 << (i & 63); }
    fn pop(&mut self) -> Option<usize> {
        let word = self.0.iter().position(|&bits| bits != 0)?;
        let i = word * 64 + self.0[word].trailing_zeros() as usize;
        self.0[word] &= self.0[word] - 1;
        Some(i)
    }
}

fn clip_routes(
    mut route: u16, links: &[u16], flows: &mut [u32], budget: u32, step: u32,
    mut debit: impl FnMut(usize, u32),
) -> usize {
    let mut weights = [0; MIG_MAX_DEG];
    let first = route;
    let mut n = 0;
    while route != END_EDGE {
        weights[n] = flows[route as usize];
        n += 1;
        route = links[route as usize];
    }
    hamilton_apportion(budget, &mut weights[..n], step);
    route = first;
    for &amount in &weights[..n] {
        let i = route as usize;
        let before = std::mem::replace(&mut flows[i], amount);
        if before > amount { debit(i, before - amount); }
        route = links[i];
    }
    n
}

fn double_hamilton_migration(
    x: &mut [u32],
    cap: &[u32],
    edges: &[MigEdge],
    step: u32,
    flows: &mut [u32],
    links: &mut [u16],
) -> Result<MigrationStats, MigrationError> {
    let (h, e) = (x.len(), edges.len());
    if h > ECO_HABITATS || cap.len() != h || flows.len() != e || links.len() < e || e > h * MIG_MAX_DEG {
        return Err(MigrationError::Shape);
    }
    // Validate before publishing anything. The exact sum at a sink
    // may reach 64 * (2^32 - 1). At the source retain min(sum, x)
    // and an overflow bit. The original weights remain intact for A.
    // Before index construction the same head words contain degrees
    // [out:8 | in:8]. Neither byte can exceed 65 before rejection.
    let mut heads = [0u16; ECO_HABITATS];
    let mut outgoing = [0u32; ECO_HABITATS];
    let mut incoming = [0u64; ECO_HABITATS];
    let mut ready = MigSet::default();
    for edge in edges {
        let (s, d) = (edge.src as usize, edge.dst as usize);
        if s >= h || d >= h { return Err(MigrationError::Endpoint); }
        heads[s] += 1 << 8;
        heads[d] += 1;
        if usize::from((heads[s] >> 8).max(heads[d] & 255)) > MIG_MAX_DEG {
            return Err(MigrationError::Degree);
        }
        incoming[d] += u64::from(edge.proposed);
        if edge.proposed > x[s] - outgoing[s] {
            outgoing[s] = x[s];
            ready.add(s);
        } else {
            outgoing[s] += edge.proposed;
        }
    }
    let mut stats = MigrationStats::default();
    for (flow, edge) in flows.iter_mut().zip(edges) { *flow = edge.proposed; }
    stats.visits += (2 * e) as u64;

    // A: each oversubscribed source clips to exactly x. Update sink
    // totals by the exact losses. No graph-wide resummation is needed.
    if ready != MigSet::default() {
        migration_heads(edges, &mut heads, links, true);
        stats.visits += e as u64;
        while let Some(s) = ready.pop() {
            let degree = clip_routes(heads[s], links, flows, x[s], step, |i, lost| {
                incoming[edges[i].dst as usize] -= u64::from(lost);
            });
            stats.visits += (1 + 2 * degree) as u64;
        }
    }

    let room = |d: usize, out: u32| cap[d].saturating_sub(x[d] - out);
    for d in 0..h {
        if incoming[d] > u64::from(room(d, outgoing[d])) { ready.add(d); }
    }
    stats.visits += h as u64;
    if ready != MigSet::default() {
        migration_heads(edges, &mut heads, links, false);
        stats.visits += e as u64;
    }

    // B: synchronous even when clipping a self-loop. Install *all*
    // overloaded destinations' budgets before debiting the first source.
    // Hamilton fills each budget exactly, so incoming now describes the
    // end of this round. Only sources losing outflow can become overloaded.
    for _ in 0..4 {
        if ready == MigSet::default() { break; }
        let mut frozen = ready;
        while let Some(d) = frozen.pop() {
            incoming[d] = u64::from(room(d, outgoing[d]));
            stats.visits += 1;
        }
        while let Some(d) = ready.pop() {
            let degree = clip_routes(heads[d], links, flows, incoming[d] as u32, step, |i, lost| {
                let s = edges[i].src as usize;
                outgoing[s] -= lost;
                if incoming[s] > u64::from(room(s, outgoing[s])) { frozen.add(s); }
            });
            stats.visits += (1 + 2 * degree) as u64;
        }
        ready = frozen;
    }

    // C: least overload closure. Until d clips, its inbound weights
    // are immutable and its available room can only decrease. Once d
    // clips to max(0, K-x), it fits even if all its outflow disappears.
    // Thus each destination clips once at most, in any queue order.
    while let Some(d) = ready.pop() {
        let budget = cap[d].saturating_sub(x[d]);
        incoming[d] = u64::from(budget); // before a possible self-loop debit
        let degree = clip_routes(heads[d], links, flows, budget, step, |i, lost| {
            let s = edges[i].src as usize;
            outgoing[s] -= lost;
            if incoming[s] > u64::from(room(s, outgoing[s])) { ready.add(s); }
        });
        stats.fallback_nodes += 1;
        stats.fallback_edges += degree;
        stats.visits += (1 + 2 * degree) as u64;
    }

    // One simultaneous net update per habitat. Even a full u32::MAX swap
    // cannot overflow an intermediate credit. Outflow <= opening by A.
    for i in 0..h {
        let result = u64::from(x[i] - outgoing[i]) + incoming[i];
        debug_assert!(result <= u64::from(cap[i].max(x[i])));
        x[i] = result as u32;
    }
    stats.visits += h as u64;
    Ok(stats)
}

/// Independent wide scanner for already-admitted inputs. Recompute every
/// sum in every round, use full sorting rather than selection, and apply
/// the final transfers edge by edge to an i64 copy of opening populations.
fn migration_scan(x: &mut [u32], cap: &[u32], edges: &[MigEdge], step: u32, flows: &mut [u32]) -> u64 {
    let (h, e) = (x.len(), edges.len());
    let mut visits = 0;
    for (i, edge) in edges.iter().enumerate() { flows[i] = edge.proposed; }
    visits += e;
    let mut out = [0u64; ECO_HABITATS];
    let mut incoming = [0u64; ECO_HABITATS];
    // Round 0 clips sources. Rounds 1..4 clip destinations. Then at
    // most H changing rounds and one quiet verification round.
    for round in 0..=h + 5 {
        out.fill(0);
        incoming.fill(0);
        for (i, edge) in edges.iter().enumerate() {
            out[edge.src as usize] += u64::from(flows[i]);
            incoming[edge.dst as usize] += u64::from(flows[i]);
        }
        visits += h + e;
        let mut changed = false;
        for d in 0..h {
            let (sum, limit) = if round == 0 {
                (out[d], u64::from(x[d]))
            } else {
                let room = (i64::from(cap[d]) - i64::from(x[d]) + out[d] as i64).max(0) as u64;
                if incoming[d] <= room { continue; }
                (incoming[d], if round <= 4 { room } else { u64::from(cap[d].saturating_sub(x[d])) })
            };
            if sum <= limit { continue; }
            let mut keys = [(0u64, 0usize, 0usize); MIG_MAX_DEG];
            let mut n = 0;
            let mut left = limit;
            for (i, edge) in edges.iter().enumerate() {
                let which = if round == 0 { edge.src } else { edge.dst };
                if which as usize != d { continue; }
                let product = u128::from(flows[i]) * u128::from(limit);
                let q = (product / u128::from(sum)) as u32;
                let r = (product % u128::from(sum)) as u64;
                flows[i] = q;
                left -= u64::from(q);
                keys[n] = (sum - r, n, i);
                n += 1;
            }
            for key in &mut keys[..n] { key.1 = (key.1 + n - (step as usize % n)) % n; }
            keys[..n].sort_unstable();
            for &(_, _, i) in &keys[..left as usize] { flows[i] += 1; }
            visits += e + n;
            changed = true;
        }
        if round != 0 && !changed { break; }
    }
    let mut before = [0i64; ECO_HABITATS];
    for i in 0..h { before[i] = i64::from(x[i]); }
    for (i, edge) in edges.iter().enumerate() {
        before[edge.src as usize] -= i64::from(flows[i]);
        before[edge.dst as usize] += i64::from(flows[i]);
    }
    for i in 0..h { x[i] = u32::try_from(before[i]).expect("admitted migration result"); }
    (visits + 2 * h + e) as u64
}

// --- W9 Component B: Safe-Rust Truly-Sparse BrickMask64 Surface Nets + MicroSuperNode16 ---

// Exact 16-bit reciprocals for c in 1..=12 (verified 0 errors across all 319,500 (c, s) pairs!).
const RECIP16: [u32; 13] = [
    0, 65535, 32768, 21845, 16384, 13107, 10922, 9362, 8192, 7281, 6553, 5957, 5461,
];

#[inline(always)]
fn div_recip16(s: u32, c: u32) -> u16 {
    let mut q = (s * RECIP16[c as usize]) >> 16;
    if s - q * c >= c {
        q += 1;
    }
    q as u16
}

/// 64-entry zero-crossing offset table in [0..=4096] (signed 3-bit magnitudes 0..7 -> Q12 lerp).
fn build_sdf_edge_lut() -> [u16; 64] {
    let mut lut = [0u16; 64];
    for a in 0..8usize {
        for b in 0..8usize {
            let da = a + 1; // positive magnitude 1..8
            let db = b + 1;
            lut[a * 8 + b] = ((da * 4096) / (da + db)) as u16;
        }
    }
    lut
}

#[inline(always)]
fn sdf_edge_t(a: i8, b: i8, lut: &[u16; 64]) -> u16 {
    let ma = ((a.unsigned_abs().min(8)).saturating_sub(1)) as usize;
    let mb = ((b.unsigned_abs().min(8)).saturating_sub(1)) as usize;
    lut[ma * 8 + mb]
}

const SN_ABSENT: [u16; 3] = [u16::MAX; 3];

/// Naive dense Surface Nets: writes 3,072 B ABSENT fill + inspects all 512 cells x 12 edges!
fn surface_nets_naive_dense(field: &[i8; 729], lut: &[u16; 64], out: &mut [[u16; 3]; 512]) -> u64 {
    out.fill(SN_ABSENT); // 3,072 B dense write!
    let mut ops = 512u64;
    for z in 0..8 {
        for y in 0..8 {
            for x in 0..8 {
                let c0 = z * 81 + y * 9 + x;
                let corners = [
                    field[c0],
                    field[c0 + 1],
                    field[c0 + 9],
                    field[c0 + 10],
                    field[c0 + 81],
                    field[c0 + 82],
                    field[c0 + 90],
                    field[c0 + 91],
                ];
                let mut mask = 0u8;
                for k in 0..8 {
                    if corners[k] < 0 {
                        mask |= 1 << k;
                    }
                }
                ops += 12;
                if mask == 0 || mask == 0xFF {
                    continue;
                }
                let mut sx = 0u32;
                let mut sy = 0u32;
                let mut sz = 0u32;
                let mut cnt = 0u32;
                // 4 X-edges
                for &(a, b, oy, oz) in &[(0, 1, 0u32, 0u32), (2, 3, 4096, 0), (4, 5, 0, 4096), (6, 7, 4096, 4096)] {
                    if (corners[a] < 0) != (corners[b] < 0) {
                        sx += sdf_edge_t(corners[a], corners[b], lut) as u32;
                        sy += oy;
                        sz += oz;
                        cnt += 1;
                    }
                }
                // 4 Y-edges
                for &(a, b, ox, oz) in &[(0, 2, 0u32, 0u32), (1, 3, 4096, 0), (4, 6, 0, 4096), (5, 7, 4096, 4096)] {
                    if (corners[a] < 0) != (corners[b] < 0) {
                        sx += ox;
                        sy += sdf_edge_t(corners[a], corners[b], lut) as u32;
                        sz += oz;
                        cnt += 1;
                    }
                }
                // 4 Z-edges
                for &(a, b, ox, oy) in &[(0, 4, 0u32, 0u32), (1, 5, 4096, 0), (2, 6, 0, 4096), (3, 7, 4096, 4096)] {
                    if (corners[a] < 0) != (corners[b] < 0) {
                        sx += ox;
                        sy += oy;
                        sz += sdf_edge_t(corners[a], corners[b], lut) as u32;
                        cnt += 1;
                    }
                }
                out[z * 64 + y * 8 + x] = [
                    (sx / cnt) as u16,
                    (sy / cnt) as u16,
                    (sz / cnt) as u16,
                ];
            }
        }
    }
    ops
}

/// Vertex index of one brick. The vertices of all bricks share one pool, in brick order.
#[derive(Clone, Copy, Default)]
struct SparseBrickVerts {
    active_mask: [u64; 8],
    slice_offsets: [u16; 8],
    first: u32,
    vtx_count: u16,
}

impl SparseBrickVerts {
    fn verts<'a>(&self, pool: &'a [[u16; 3]]) -> &'a [[u16; 3]] {
        &pool[self.first as usize..][..self.vtx_count as usize]
    }

    #[inline(always)]
    fn lookup_vertex(&self, pool: &[[u16; 3]], x: usize, y: usize, z: usize) -> Option<[u16; 3]> {
        let bit = y * 8 + x;
        let m = self.active_mask[z];
        if (m & (1u64 << bit)) == 0 {
            return None;
        }
        let rank = (m & ((1u64 << bit) - 1)).count_ones() as usize;
        Some(self.verts(pool)[self.slice_offsets[z] as usize + rank])
    }
}

/// Build BrickMask64 (`[u64; 8]`) from a 9x9x9 SDF brick (updated on carve/edit, stored in brick header).
fn build_brick_mask64(field: &[i8; 729]) -> [u64; 8] {
    let mut plane_signs = [[0u16; 9]; 9];
    for z in 0..9 {
        let z_off = z * 81;
        for y in 0..9 {
            let r_off = z_off + y * 9;
            let mut m = 0u16;
            for x in 0..9 {
                if field[r_off + x] < 0 {
                    m |= 1u16 << x;
                }
            }
            plane_signs[z][y] = m;
        }
    }
    let mut active_mask = [0u64; 8];
    for z in 0..8 {
        let mut am = 0u64;
        for y in 0..8 {
            let a0 = plane_signs[z][y];
            let a1 = plane_signs[z][y + 1];
            let b0 = plane_signs[z + 1][y];
            let b1 = plane_signs[z + 1][y + 1];
            let or_all = (a0 | (a0 >> 1) | a1 | (a1 >> 1) | b0 | (b0 >> 1) | b1 | (b1 >> 1)) & 0xFF;
            let and_all = (a0 & (a0 >> 1) & a1 & (a1 >> 1) & b0 & (b0 >> 1) & b1 & (b1 >> 1)) & 0xFF;
            am |= ((or_all & !and_all) as u64) << (y * 8);
        }
        active_mask[z] = am;
    }
    active_mask
}

/// Safe-Rust truly-sparse BrickMask64 Surface Nets (ZERO ABSENT memset, 100% safe Rust, RECIP16!).
/// Dispatches strictly over `brick_mask64` via TZCNT, touching 0 empty slices/cells.
fn surface_nets_sparse_v2(
    field: &[i8; 729],
    brick_mask64: &[u64; 8],
    lut: &[u16; 64],
    out: &mut SparseBrickVerts,
    pool: &mut Vec<[u16; 3]>,
) -> u64 {
    let mut ops = 0u64;
    out.active_mask = *brick_mask64;
    out.first = pool.len() as u32;
    let mut vtx_cursor = 0usize;
    for z in 0..8 {
        out.slice_offsets[z] = vtx_cursor as u16;
        let mut am = brick_mask64[z];
        while am != 0 {
            let cell = am.trailing_zeros() as usize;
            am &= am - 1;
            let y = cell >> 3;
            let x = cell & 7;
            let c0 = z * 81 + y * 9 + x;
            let s = &field[c0..c0 + 92];
            let f0 = s[0];
            let f1 = s[1];
            let f2 = s[9];
            let f3 = s[10];
            let f4 = s[81];
            let f5 = s[82];
            let f6 = s[90];
            let f7 = s[91];

            let mut sx = 0u32;
            let mut sy = 0u32;
            let mut sz = 0u32;
            let mut cnt = 0u32;

            // 4 X-edges
            if (f0 ^ f1) < 0 { sx += sdf_edge_t(f0, f1, lut) as u32; cnt += 1; }
            if (f2 ^ f3) < 0 { sx += sdf_edge_t(f2, f3, lut) as u32; sy += 4096; cnt += 1; }
            if (f4 ^ f5) < 0 { sx += sdf_edge_t(f4, f5, lut) as u32; sz += 4096; cnt += 1; }
            if (f6 ^ f7) < 0 { sx += sdf_edge_t(f6, f7, lut) as u32; sy += 4096; sz += 4096; cnt += 1; }
            // 4 Y-edges
            if (f0 ^ f2) < 0 { sy += sdf_edge_t(f0, f2, lut) as u32; cnt += 1; }
            if (f1 ^ f3) < 0 { sx += 4096; sy += sdf_edge_t(f1, f3, lut) as u32; cnt += 1; }
            if (f4 ^ f6) < 0 { sy += sdf_edge_t(f4, f6, lut) as u32; sz += 4096; cnt += 1; }
            if (f5 ^ f7) < 0 { sx += 4096; sy += sdf_edge_t(f5, f7, lut) as u32; sz += 4096; cnt += 1; }
            // 4 Z-edges
            if (f0 ^ f4) < 0 { sz += sdf_edge_t(f0, f4, lut) as u32; cnt += 1; }
            if (f1 ^ f5) < 0 { sx += 4096; sz += sdf_edge_t(f1, f5, lut) as u32; cnt += 1; }
            if (f2 ^ f6) < 0 { sy += 4096; sz += sdf_edge_t(f2, f6, lut) as u32; cnt += 1; }
            if (f3 ^ f7) < 0 { sx += 4096; sy += 4096; sz += sdf_edge_t(f3, f7, lut) as u32; cnt += 1; }

            pool.push([
                div_recip16(sx, cnt),
                div_recip16(sy, cnt),
                div_recip16(sz, cnt),
            ]);
            vtx_cursor += 1;
            ops += 12;
        }
    }
    out.vtx_count = vtx_cursor as u16;
    ops
}

/// Keyed MicroSuperNode16 lookup with 26-neighbor diagonal hash fallback (fixes BS-03!).
#[inline(always)]
fn pack_supernode_key(realm: u8, sx: i16, sy: i16, sz: i16) -> u32 {
    ((realm as u32 & 0xF) << 28)
        | (((sx as u32) & 0x3FF) << 18)
        | (((sy as u32) & 0xFF) << 10)
        | ((sz as u32) & 0x3FF)
}

fn lookup_micro_supernode(nodes: &[MicroSuperNode16], hash_dir: &[u16; 256], key: u32) -> Option<usize> {
    let mut h = ((key.wrapping_mul(0x9E37_79B9) >> 24) as usize) & 255;
    for _ in 0..256 {
        let idx = hash_dir[h];
        if idx == u16::MAX {
            return None;
        }
        if nodes[idx as usize].key_packed == key {
            return Some(idx as usize);
        }
        h = (h + 1) & 255;
    }
    None
}

pub fn run_w9_biosphere_lefkovitch_sdf() -> KernelReport {
    let mut rng = SplitMix64::new(0xD280_0009);

    // 1. Drought die-off is monotonic in all four guilds, and full occupancy is exactly Q16.
    let guild = |r: u64, m: u64| {
        EcoRates::cook(r as u32, m as u32, r.max(m).max(Q16 / 8) as u32, (Q16 / 4) as u32).expect("a guild row in its bounds")
    };
    let web = [
        guild(Q16 / 3, Q16 / 16),
        guild(Q16 / 8, Q16 / 8),
        guild(Q16 / 16, Q16 / 8),
        guild(Q16 / 32, Q16 / 16),
    ];
    let mut drought_monotonic = true;
    for g in &web {
        let (mut a, mut j) = (4 * (Q16 as u32), (Q16 as u32) / 2);
        for _ in 0..64 {
            let (na, nj) = beverton_holt_stage_step(a, j, Q16 as u32, g, 0, 0);
            drought_monotonic &= na + nj < a + j || na + nj <= Q16 as u32;
            (a, j) = (na, nj);
        }
    }

    // 2. Verify swap-safe Double-Hamilton migration on full-capacity cyclic swap A <-> B + competing inflows!
    let mut swap_x = [1000u32, 1000u32, 500u32, 400u32];
    let swap_k = [1000u32, 1000u32, 600u32, 1000u32];
    let swap_edges = [
        MigEdge { src: 0, dst: 1, proposed: 200 }, // Full-capacity cycle A -> B
        MigEdge { src: 1, dst: 0, proposed: 200 }, // Full-capacity cycle B -> A
        MigEdge { src: 0, dst: 2, proposed: 150 }, // Competing inflow into C (room=100)
        MigEdge { src: 3, dst: 2, proposed: 150 }, // Equal competing inflow into C
    ];
    let mut swap_flows = [0u32; 4];
    let mut swap_links = [0u16; 4];
    let mass_before: u32 = swap_x.iter().sum();
    double_hamilton_migration(&mut swap_x, &swap_k, &swap_edges, 0, &mut swap_flows, &mut swap_links)
        .expect("admitted swap");
    let mass_after: u32 = swap_x.iter().sum();
    let mig_zero_drift = mass_before == mass_after;
    let cyclic_swap_ok = swap_flows[0] == 200 && swap_flows[1] == 200 && swap_flows[2] == 50 && swap_flows[3] == 50;

    // 3. Verify MicroSuperNode16 6-face packed links + 26-neighbor diagonal cave hash fallback!
    let mut sn0 = MicroSuperNode16::new_empty_faces(pack_supernode_key(0, 10, 5, 10), 0x01, 1, 0);
    let sn_face_px = MicroSuperNode16::new_empty_faces(pack_supernode_key(0, 11, 5, 10), 0x02, 1, 4);
    let sn_diag = MicroSuperNode16::new_empty_faces(pack_supernode_key(0, 11, 6, 11), 0x80, 1, 8);
    sn0.set_face_link(0, 1); // +X -> sn_face_px (index 1); +Y/+Z remain SUPERNODE_FACE_EMPTY (0x3FF)
    let sn_nodes = [sn0, sn_face_px, sn_diag];
    let mut sn_hash = [u16::MAX; 256];
    for (i, n) in sn_nodes.iter().enumerate() {
        let mut h = ((n.key_packed.wrapping_mul(0x9E37_79B9) >> 24) as usize) & 255;
        while sn_hash[h] != u16::MAX {
            h = (h + 1) & 255;
        }
        sn_hash[h] = i as u16;
    }
    let diag_26_ok = sn_nodes[0].face_link(0) == 1
        && sn_nodes[0].face_link(2) == SUPERNODE_FACE_EMPTY
        && sn_nodes[0].face_link(4) == SUPERNODE_FACE_EMPTY
        && lookup_micro_supernode(&sn_nodes, &sn_hash, pack_supernode_key(0, 11, 6, 11)) == Some(2)
        && lookup_micro_supernode(&sn_nodes, &sn_hash, pack_supernode_key(0, 10, 6, 10)).is_none();

    // 4. Benchmark setup: 256 habitats (16 active multi-trophic, 16 producer-only, 224 quiescent) + 32 SDF bricks
    // Quiescent rows are a true fixed point: zero rates, no juveniles, mass <= K.
    let mut adult_init = [[(Q16 as u32) * 2; ECO_HABITATS]; ECO_GUILDS];
    let mut juv_init = [[0u32; ECO_HABITATS]; ECO_GUILDS];
    let mut cap_k = [[(Q16 as u32) * 4; ECO_HABITATS]; ECO_GUILDS];
    let mut active_mask = [0u64; 4];
    let mut multi_mask = [0u64; 4];
    for h in 0..32 {
        let idx = h * 8;
        active_mask[idx >> 6] |= 1u64 << (idx & 63);
        let guilds = if h < 16 { ECO_GUILDS } else { 1 };
        if h < 16 {
            multi_mask[idx >> 6] |= 1u64 << (idx & 63);
        }
        for g in 0..ECO_GUILDS {
            cap_k[g][idx] = (Q16 as u32) * (3 + ((h as u32) & 3));
            adult_init[g][idx] = if g < guilds { (Q16 as u32) * 2 } else { 0 };
            juv_init[g][idx] = if g < guilds { (Q16 as u32) / 2 } else { 0 };
        }
    }
    let still = EcoRates::default();
    // One guild-row step on either side. `rates` are the row's cooked rates.
    let step_web = |adult: &mut [[u32; ECO_HABITATS]; ECO_GUILDS],
                    juv: &mut [[u32; ECO_HABITATS]; ECO_GUILDS],
                    h: usize,
                    rates: &[EcoRates; ECO_GUILDS],
                    shift: u32| {
        let state = HabitatStage {
            adult: std::array::from_fn(|g| adult[g][h]),
            juvenile: std::array::from_fn(|g| juv[g][h]),
        };
        let next = state.advance(std::array::from_fn(|g| cap_k[g][h]), rates, shift)
            .expect("cooked rates cover the current occupancy");
        for g in 0..ECO_GUILDS {
            adult[g][h] = next.adult[g];
            juv[g][h] = next.juvenile[g];
        }
    };
    let mut adult_naive = adult_init;
    let mut juv_naive = juv_init;
    let mut adult_v2 = adult_init;
    let mut juv_v2 = juv_init;

    // 32 SDF bricks (9x9x9 planar narrow-band surfaces -> exact 64 active vertices/brick vs 512!)
    const SDF_BRICKS: usize = 32;
    let sdf_lut = build_sdf_edge_lut();
    let mut sdf_bricks = vec![[0i8; 729]; SDF_BRICKS];
    for b in 0..SDF_BRICKS {
        let plane_z = 2 + (b % 5) as i32;
        for z in 0..9 {
            for y in 0..9 {
                for x in 0..9 {
                    let d = (z as i32 - plane_z) * 2 + 1;
                    let jitter = if d == 1 || d == -1 { (((x + y + b) & 3) as i32) + 1 } else { d.abs() };
                    let v = if d < 0 { -(jitter.min(8) as i8) } else { jitter.min(8) as i8 };
                    sdf_bricks[b][z * 81 + y * 9 + x] = v;
                }
            }
        }
    }
    let mut sdf_masks: Vec<[u64; 8]> = sdf_bricks.iter().map(|b| build_brick_mask64(b)).collect();
    let mut naive_sn_out = vec![[SN_ABSENT; 512]; SDF_BRICKS];
    let mut sparse_sn_out = vec![SparseBrickVerts::default(); SDF_BRICKS];
    let mut vert_pool: Vec<[u16; 3]> = Vec::with_capacity(64 * SDF_BRICKS);

    // Verify 100% bit-exact Surface Nets vertex parity between dense oracle and safe-Rust sparse v2!
    let mut sn_exact = true;
    let mut total_sparse_verts = 0u64;
    for b in 0..SDF_BRICKS {
        let _ = surface_nets_naive_dense(&sdf_bricks[b], &sdf_lut, &mut naive_sn_out[b]);
        let _ = surface_nets_sparse_v2(&sdf_bricks[b], &sdf_masks[b], &sdf_lut, &mut sparse_sn_out[b], &mut vert_pool);
        total_sparse_verts += sparse_sn_out[b].vtx_count as u64;
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    let dense_v = naive_sn_out[b][z * 64 + y * 8 + x];
                    let sparse_v = sparse_sn_out[b].lookup_vertex(&vert_pool, x, y, z);
                    if dense_v == SN_ABSENT {
                        if sparse_v.is_some() {
                            sn_exact = false;
                        }
                    } else if sparse_v != Some(dense_v) {
                        sn_exact = false;
                    }
                }
            }
        }
    }

    // 32 migration edges between active habitats (an edge endpoint is always awake).
    let bench_edges: Vec<MigEdge> = (0..32u32)
        .map(|i| MigEdge {
            src: (i * 8) as u16,
            dst: (((i + 1) & 31) * 8) as u16,
            proposed: 500 + (rng.next_u32() & 255),
        })
        .collect();
    let mut bench_flows = vec![0u32; 32];
    let mut control_flows = vec![0u32; 32];
    let mut bench_links = vec![0u16; 32];
    const CENSUSES: u32 = 64;
    let finish = |adult: &[[u32; ECO_HABITATS]; ECO_GUILDS], juv: &[[u32; ECO_HABITATS]; ECO_GUILDS]| -> u64 {
        let mut h = 0u64;
        for g in 0..ECO_GUILDS {
            for i in 0..ECO_HABITATS {
                h = mix_u64(h, ((adult[g][i] as u64) << 32) | juv[g][i] as u64);
            }
        }
        h
    };

    // Baseline: every habitat every census with the same exact step, the same migration, dense
    // Surface Nets. v2: only habitats whose active bit is set, masks rebuilt from the bricks.
    let mut base_work = 0u64;
    let (base_us, base_digest) = measure_us(2, 6, || {
        adult_naive = adult_init;
        juv_naive = juv_init;
        let mut w = 0u64;
        for _ in 0..CENSUSES {
            for h in 0..ECO_HABITATS {
                let bit = 1u64 << (h & 63);
                let (rates, shift) = if multi_mask[h >> 6] & bit != 0 {
                    (web, 4)
                } else if active_mask[h >> 6] & bit != 0 {
                    ([web[0], still, still, still], 4)
                } else {
                    ([still; ECO_GUILDS], 62)
                };
                step_web(&mut adult_naive, &mut juv_naive, h, &rates, shift);
                w += 2 * ECO_GUILDS as u64;
            }
        }
        // Juveniles stay in place. Subtract their occupancy before
        // assigning the remaining capacity to migrating adults.
        let adult_room: [u32; ECO_HABITATS] = std::array::from_fn(|i| cap_k[0][i] - juv_naive[0][i]);
        w += ECO_HABITATS as u64 + migration_scan(
            &mut adult_naive[0], &adult_room, &bench_edges, CENSUSES, &mut control_flows,
        );
        for b in 0..SDF_BRICKS {
            w += surface_nets_naive_dense(&sdf_bricks[b], &sdf_lut, &mut naive_sn_out[b]);
        }
        base_work = w;
        let mut h = finish(&adult_naive, &juv_naive);
        for b in 0..SDF_BRICKS {
            let verts = naive_sn_out[b].iter().filter(|v| **v != SN_ABSENT);
            let mut n = 0u64;
            for v in verts {
                h = mix_u64(h, ((v[0] as u64) << 32) | ((v[1] as u64) << 16) | (v[2] as u64));
                n += 1;
            }
            h = mix_u64(h, n);
        }
        black_box_u64(h)
    });

    let mut v2_work = 0u64;
    let (v2_us, v2_digest) = measure_us(2, 6, || {
        adult_v2 = adult_init;
        juv_v2 = juv_init;
        let mut w = 0u64;
        for _ in 0..CENSUSES {
            for word in 0..4 {
                let mut am = active_mask[word];
                let mm = multi_mask[word];
                while am != 0 {
                    let bit = am.trailing_zeros() as usize;
                    am &= am - 1;
                    let h = (word << 6) + bit;
                    if (mm & (1u64 << bit)) == 0 {
                        let (a, j) =
                            beverton_holt_stage_step(adult_v2[0][h], juv_v2[0][h], cap_k[0][h], &web[0], 0, 0);
                        adult_v2[0][h] = a;
                        juv_v2[0][h] = j;
                        w += 2;
                    } else {
                        step_web(&mut adult_v2, &mut juv_v2, h, &web, 4);
                        w += 2 * ECO_GUILDS as u64;
                    }
                }
            }
        }
        let adult_room: [u32; ECO_HABITATS] = std::array::from_fn(|i| cap_k[0][i] - juv_v2[0][i]);
        w += ECO_HABITATS as u64 + double_hamilton_migration(
            &mut adult_v2[0],
            &adult_room,
            &bench_edges,
            CENSUSES,
            &mut bench_flows,
            &mut bench_links,
        ).expect("admitted routes").visits;
        vert_pool.clear();
        for b in 0..SDF_BRICKS {
            sdf_masks[b] = build_brick_mask64(&sdf_bricks[b]);
            w += 729 + surface_nets_sparse_v2(&sdf_bricks[b], &sdf_masks[b], &sdf_lut, &mut sparse_sn_out[b], &mut vert_pool);
        }
        v2_work = w;
        let mut h = finish(&adult_v2, &juv_v2);
        for b in 0..SDF_BRICKS {
            let verts = sparse_sn_out[b].verts(&vert_pool);
            for v in verts {
                h = mix_u64(h, ((v[0] as u64) << 32) | ((v[1] as u64) << 16) | (v[2] as u64));
            }
            h = mix_u64(h, verts.len() as u64);
        }
        black_box_u64(h)
    });
    let eco_parity = base_digest == v2_digest && adult_naive == adult_v2 && juv_naive == juv_v2
        && control_flows == bench_flows
        && (0..ECO_HABITATS).all(|h| adult_v2[0][h] <= cap_k[0][h] - juv_v2[0][h]);

    let invariant_ok = eco_parity && drought_monotonic && mig_zero_drift && cyclic_swap_ok && diag_26_ok && sn_exact;

    // Both sides hold adult, juvenile and capacity columns (12,288 B). The baseline adds a dense
    // 512-vertex buffer per brick, v2 the shared vertex pool, one index per brick, masks and habitat bits.
    // Charge logical migration arrays, including worst clipping scratch,
    // on both arms. This is payload, not a claim about compiled stack frames.
    let eco_bytes = (size_of_val(&adult_v2) + size_of_val(&juv_v2) + size_of_val(&cap_k)
        + size_of_val(&bench_edges[..]) + size_of_val(&bench_flows[..])
        + size_of::<[u32; ECO_HABITATS]>() + size_of::<[u64; ECO_HABITATS]>()) as u64;
    let scan_scratch = size_of::<[i64; ECO_HABITATS]>()
        + size_of::<[u64; ECO_HABITATS]>() + size_of::<[(u64, usize, usize); MIG_MAX_DEG]>();
    let index_scratch = size_of_val(&bench_links[..])
        + size_of::<[u32; ECO_HABITATS]>() + size_of::<[u16; ECO_HABITATS]>()
        + 2 * size_of::<MigSet>() + size_of::<[u32; MIG_MAX_DEG]>() + size_of::<[u64; MIG_MAX_DEG]>();
    let base_bytes = size_of_val(&naive_sn_out[..]) as u64 + eco_bytes + scan_scratch as u64;
    let v2_bytes: u64 = (vert_pool.capacity() * size_of::<[u16; 3]>()) as u64
        + size_of_val(&sparse_sn_out[..]) as u64
        + size_of_val(&sdf_masks[..]) as u64
        + (size_of_val(&active_mask) + size_of_val(&multi_mask)) as u64
        + eco_bytes + index_scratch as u64;

    KernelReport {
        id: "W9",
        name: "biosphere_lefkovitch_sdf_v2",
        subsystem: "D28 BS1/BS2",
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
        invariant_ok,
        notes: format!(
            "drought_mono={} eco_parity={} swap_cycle={} diag26={} sn_exact={} sparse_vtx={}/{}",
            drought_monotonic,
            eco_parity,
            cyclic_swap_ok && mig_zero_drift,
            diag_26_ok,
            sn_exact,
            total_sparse_verts,
            SDF_BRICKS * 512
        ),
    }
}

// ============================================================================
// Unit Tests (>= 12 tests covering every fixed W5–W9 bug & negative control)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn rates(r: u64, m: u64, crowd: u64, mat: u64) -> EcoRates {
        // Arithmetic controls intentionally range outside the cooked
        // profiles, e.g. isolate denominator precision with crowd=0.
        assert!(r.max(m).max(crowd) <= 1 << 20 && mat <= Q16);
        EcoRates { r_birth: r as u32, m_base: m as u32, crowd_coeff: crowd as u32, mat_rate_q16: mat as u32 }
    }

    #[test]
    fn w9_d28_cook_and_occupancy_refuse_insufficient_crowding() {
        let q = Q16 as u32;
        for (r, m) in [(0, 0), (0, 1), (q, 0), (q / 8, 2 * q), (16 * q, q)] {
            let minimum = r.max(m).max(q / 8);
            assert!(EcoRates::cook(r, m, minimum - 1, q).is_none());
            assert!(EcoRates::cook(r, m, minimum, q).is_some());
        }
        let state = HabitatStage { adult: [q; 4], juvenile: [q; 4] };
        let neutral = [EcoRates::cook(0, 0, q / 8, 0).unwrap(); 4];
        let still = [EcoRates::default(); 4];
        // Interactions vanish at shift 62. The last lane alone crosses.
        assert_eq!(state.advance([2 * q; 4], &neutral, 62), Some(state));
        assert_eq!(state.advance([2 * q; 4], &still, 62), Some(state));
        let caps = [2 * q, 2 * q, 2 * q, 2 * q - 1];
        assert_eq!(state.advance(caps, &still, 62), None);
        let down = state.advance(caps, &neutral, 62).unwrap();
        assert!(down.adult[3] + down.juvenile[3] < caps[3]);
        for shift in [0, 63, u32::MAX] { assert_eq!(state.advance(caps, &neutral, shift), None); }
    }

    #[test]
    fn w9_orchard_v1_matches_every_authored_signed_lane() {
        // Independently mirror the signed legacy reciprocal and two
        // floor operations, including negative sub-unit gain.
        const Q: i64 = 65_536;
        const K: i64 = 8 * Q;
        let inv = (1_i64 << 32) / K;
        let mut cases = 0;
        for x in 0..=K {
            let occ = (x * inv).div_euclid(Q);
            for r in [-Q, 0, Q] {
                let delta = r - (r * occ).div_euclid(Q);
                let old = (x + (x * delta).div_euclid(Q)).clamp(0, K);
                assert_eq!(orchard_bloom_v1(x as u32, K as u32, r as i32), Some(old as u32));
                cases += 1;
            }
        }
        assert_eq!(cases, 1_572_867);
        let k = K as u32;
        for (x, cap, rate) in [(k + 1, k, 0), (0, k + 1, 0), (k, 0, 0), (0, k, -1), (k, k, i32::MAX)] {
            assert_eq!(orchard_bloom_v1(x, cap, rate), None);
        }
    }

    #[test]
    fn w9_d28_even_maximum_mortality_cannot_reproduce_untreated_orchard() {
        let q = Q16 as u32;
        let k = 8 * q;
        let mut moth = 4 * q;
        for expected in [131_072, 32_768, 2048, 8, 0] {
            moth = orchard_bloom_v1(moth, k, -(q as i32)).unwrap();
            assert_eq!(moth, expected);
        }
        // At x=2048 the maximum admissible denominator is 17Q+4096.
        // No interaction, migration, harvest, or stocking. Juvenile births
        // cannot reduce the adult lower bound.
        let worst = EcoRates::cook(0, 16 * q, 16 * q, 0).unwrap();
        let (a, j) = beverton_holt_stage_step(2048, 0, k, &worst, 0, 0);
        assert_eq!(2048 * Q16 / (17 * Q16 + 4096), 120);
        assert_eq!((a, j), (120, 0));
        assert!(a > orchard_bloom_v1(2048, k, -(q as i32)).unwrap());
    }

    #[test]
    fn w9_cook_refuses_rates_above_their_bounds() {
        let q = Q16 as u32;
        // Everybody matures at a rate of exactly 1.0.
        let one = EcoRates::cook(0, 0, 0, q).unwrap();
        assert_eq!(beverton_holt_stage_step(0, 2 * q, 1000 * q, &one, 0, 0), (2 * q, 0));
        assert_eq!(EcoRates::cook(0, 0, 0, q + 1), None);
        assert!(EcoRates::cook(1 << 20, 1 << 20, 1 << 20, q).is_some());
        for k in 0..3 {
            let [r, m, crowd] = [0, 1, 2].map(|i| (1 << 20) + u32::from(i == k));
            assert_eq!(EcoRates::cook(r, m, crowd, q), None, "field {k}");
        }
        // Control: past the cook check, more juveniles would mature than survived, and the rest underflows.
        let juv_surv = 2 * Q16;
        assert_eq!(juv_surv.checked_sub((juv_surv * Q16) >> 16), Some(0));
        assert_eq!(juv_surv.checked_sub((juv_surv * (Q16 + 1)) >> 16), None);
    }

    #[test]
    fn w9_exact_division_matches_the_d28_formulas_and_large_denominators() {
        // D13-043: x = 200 Q, den = 78,643 gives 10,922,694, where the reciprocal table gave 10,923,000.
        let k = 1000 * (Q16 as u32);
        let (a, _) = beverton_holt_stage_step(200 * (Q16 as u32), 0, k, &rates(0, 78_643 - Q16, 0, 0), 0, 0);
        assert_eq!(a, 10_922_694);
        // K11-053: den far above 2^20 keeps full precision.
        let (a, _) = beverton_holt_stage_step(u32::MAX, 0, u32::MAX, &rates(0, 0, 0, 0), 0, 1 << 31);
        assert_eq!(a as u64, ((u32::MAX as u64) << 16) / (Q16 + (1 << 31)));
        let mut rng = SplitMix64::new(0x9_D28);
        for _ in 0..100_000 {
            let (ad, ju, cap) = (rng.next_u32(), rng.next_u32(), rng.next_u32() >> (rng.next_u32() & 31));
            let e = rates(
                (rng.next_u32() & 0xF_FFFF) as u64,
                (rng.next_u32() & 0xF_FFFF) as u64,
                (rng.next_u32() & 0xF_FFFF) as u64,
                (rng.next_u32() % 65_537) as u64,
            );
            let (gain, loss) = ((rng.next_u32() >> 1) as u64, (rng.next_u32() >> 1) as u64);
            let (a, j) = beverton_holt_stage_step(ad, ju, cap, &e, gain, loss);
            // Oracle: the same formulas in u128 from D28 "Strictly nonnegative semi-implicit".
            let (q, x, y, c) = (1u128 << 16, ad as u128, ju as u128, cap as u128);
            let den = q + e.m_base as u128 + loss as u128 + ((e.crowd_coeff as u128 * ((x + y) * q / c.max(1))) >> 16);
            let js = y * q / den;
            let m = (js * e.mat_rate_q16 as u128) >> 16;
            let an = ((x * q / den).min(c) + m).min(c);
            let jn = ((js - m) + x * (e.r_birth as u128 + gain as u128) / den).min(c - an);
            assert_eq!((a as u128, j as u128), (an, jn));
            assert!(a as u64 + j as u64 <= cap as u64);
        }
        assert_eq!(beverton_holt_stage_step(9, 9, 0, &rates(1, 1, 1, 1), 0, 0), (0, 0));
        assert_eq!(beverton_holt_stage_step(7, 0, 9, &EcoRates::default(), 0, 0), (7, 0));
    }

    #[test]
    fn w9_hamilton_ties_rotate_with_the_census_step() {
        for n in 1..=7usize {
            let mut got = [0u32; 7];
            for step in 0..(n as u32 * 10) {
                let mut out = [5u32; 7];
                hamilton_apportion(1, &mut out[..n], step);
                assert_eq!(out[..n].iter().sum::<u32>(), 1);
                for i in 0..n {
                    got[i] += out[i];
                }
            }
            assert!(got[..n].iter().all(|&g| g == 10), "{n}: {got:?}");
        }
        let mut out = [1u32, 2, 4];
        hamilton_apportion(3, &mut out, 1); // unequal remainders ignore the step
        assert_eq!(out, [0, 1, 2]);
    }

    // Same directed-home fixture generator as tools/residents/resident.rs.
    fn owner_at(home: usize, rank: usize) -> u32 {
        let h = (((home as u64) << 32).div_ceil(RMAP_M as u64) + 1 + rank as u64) as u32;
        let id = (h ^ (h >> 16)).wrapping_mul(0x144c_bc89);
        assert_eq!(rmap_home(rmap_hash(id)), home);
        assert!(!matches!(id, 0 | u32::MAX));
        id
    }

    #[test]
    fn w5_fifo_scalar_liability_wrap_and_admission() {
        let mut links = vec![u16::MAX; RMAP_CAP];
        let mut packed = vec![255; RMAP_BYTES];
        let mut mc = vec![255; 2 * RMAP_M];
        let mut scalar = vec![0; RMAP_BYTES];
        let mut rng = SplitMix64::new(0x5d24);
        for n in [0, 1, 19, 256, 7_200, 25_000] {
            for trial in 0..16 {
                let mut ids = Vec::new();
                for i in 0..n {
                    // Include occupancy gaps, a wrap where the chosen cut
                    // splits a group, many separated hot homes and dense chains.
                    let home = match trial % 4 {
                        0 if i < 160 => (RMAP_M - 3 + i % 7) % RMAP_M,
                        1 if i < 600 => (i * 173) % 125,
                        _ => rng.next_u32() as usize % RMAP_M,
                    };
                    ids.push(if trial & 4 != 0 && i % 3 == 0 { 0 } else { owner_at(home, i) });
                }
                let rows: Vec<_> = ids.iter().map(|&id| NaiveHotRow16 { id, ..Default::default() }).collect();
                let p = rmap_build_naive_aos(&rows, &mut scalar);
                let b = rmap_rebuild::<18>(&ids, &mut packed, &mut links, p).unwrap();
                assert_eq!(p, b.probes);
                assert_eq!(packed, scalar);
                assert_eq!(rmap_rebuild::<16>(&ids, &mut mc, &mut links, p), Ok(b));
                for h in 0..RMAP_M {
                    let word = u16::from_le_bytes([mc[2*h], mc[2*h+1]]);
                    let code = rmap_get18(&scalar, h);
                    assert_eq!((word & 32767, word >> 15), (code as u16, (code >> 17) as u16));
                }
                if p <= 2 * n as u64 {
                    let mut direct_mc = vec![255; 2 * RMAP_M];
                    assert_eq!(rmap_restore::<16>(&ids, &mut direct_mc, &mut [], p).unwrap().probes, p);
                    assert_eq!(mc, direct_mc);
                }
                if p > 0 {
                    assert_eq!(rmap_rebuild::<18>(&ids, &mut packed, &mut links, p - 1), Err("map_liability"));
                }
            }
        }
        for (ids, err) in [([7, 0, 7], "duplicate_id"), ([u32::MAX, 7, 8], "poison_id")] {
            assert_eq!(rmap_rebuild::<18>(&ids, &mut packed, &mut links, 99), Err(err));
        }
        assert_eq!(rmap_restore::<18>(&[1, 1], &mut packed, &mut [], 4), Err("duplicate_id"));
        assert_eq!(rmap_rebuild::<18>(&[1], &mut packed, &mut [], 1), Err("map_extent"));
        assert_eq!(rmap_rebuild::<16>(&[1], &mut packed, &mut links, 1), Err("map_extent"));
    }

    #[test]
    fn w5_fifo_maximum_collision_and_sort_escape() {
        let mut ids: Vec<_> = (0..RMAP_CAP).map(|i| owner_at(RMAP_M - 1, i)).collect();
        ids.sort_unstable();
        let mut links = vec![0; RMAP_CAP];
        let mut out = vec![0; RMAP_BYTES];
        for reversed in [false, true] {
            if reversed { ids.reverse(); }
            let b = rmap_rebuild::<18>(&ids, &mut out, &mut links, 312_512_500).unwrap();
            assert_eq!((b.probes, b.sorted), (312_512_500, reversed));
            for i in 0..RMAP_M {
                let got = rmap_get18(&out, (RMAP_M - 1 + i) % RMAP_M);
                let want = if i < RMAP_CAP {
                    let slot = if reversed { RMAP_CAP - i - 1 } else { i };
                    rmap_code(slot, rmap_hash(ids[slot]))
                } else { 0 };
                assert_eq!(got, want);
            }
        }
        ids[1] = ids[0];
        assert_eq!(rmap_rebuild::<18>(&ids, &mut out, &mut links, u64::MAX), Err("duplicate_id"));
    }

    #[test]
    fn w5_fifo_profile_sparse_and_dense_controls() {
        // Timings are observations only. Include a cheap near-injective
        // stream and a dense nonmonotone stream, not just colliding owners.
        for (n, dense) in [(7_200, false), (25_000, false), (25_000, true)] {
            let ids: Vec<u32> = (1..=n).map(|i| if dense { (i as u32).wrapping_mul(0x3bac_913d) } else { i as u32 }).collect();
            let rows: Vec<_> = ids.iter().map(|&id| NaiveHotRow16 { id, ..Default::default() }).collect();
            let mut links = vec![0; n];
            let mut packed = vec![0; RMAP_BYTES];
            let mut scalar = vec![0; RMAP_BYTES];
            let (a, p) = measure_us(1, 4, || {
                let p = rmap_build_naive_aos(&rows, &mut scalar);
                std::hint::black_box(&scalar);
                p
            });
            let (b, q) = measure_us(1, 4, || {
                let b = rmap_rebuild::<18>(&ids, &mut packed, &mut links, u64::MAX).unwrap();
                std::hint::black_box(&packed);
                b.probes
            });
            assert_eq!(scalar, packed);
            assert_eq!(p, q);
            let cap = 2 * n as u64;
            assert!(p <= cap);
            let (c, r) = measure_us(1, 4, || {
                let build = rmap_restore::<18>(&ids, &mut packed, &mut [], cap).unwrap();
                std::hint::black_box(&packed);
                build.probes
            });
            assert_eq!(p, r);
            assert_eq!(scalar, packed);
            assert_eq!(rmap_restore::<18>(&ids, &mut packed, &mut [], p-1), Err("map_liability"));
            println!("W5 n={n} scrambled={dense} P={p} direct={a:.3} fifo={b:.3} capped={c:.3} us");
        }
    }

    #[test]
    fn w5_route_partial_row_reopening_and_last_first_edge() {
        let (mut heap, mut nodes) = (CompactRadixHeapV2::new(), [RadixNode12::default(); 3]);
        let (mut queued, mut settled) = ([0], [0]);
        let mut edges = vec![TransitEdge { to: 1, weight: u32::MAX }; 16_384];
        edges[0].weight = 0;
        edges[16_383] = TransitEdge { to: 2, weight: 0 };
        let mut closed = [!0u64; 256];
        closed[255] >>= 1;
        let rows = [0, 16_384, 16_384, 16_384];
        let old = TransitCsr::bind(&rows, &edges, &closed, 1).unwrap();
        let mut r = RadixRoute::start(old, 0, &mut heap, &mut nodes, &mut queued, &mut settled).unwrap();
        let s = r.advance(1).unwrap();
        assert_eq!((s.pops, s.inspections, r.row), (1, 1_800, Some((0, 1_800))));
        assert!(r.publish(1).is_none());
        assert_eq!(r.advance(2).unwrap_err(), "stale_route");
        assert_eq!(r.advance(1).unwrap_err(), "stale_route");
        closed[0] &= !1;
        let graph = TransitCsr::bind(&rows, &edges, &closed, 2).unwrap();
        let mut r = RadixRoute::start(graph, 0, &mut heap, &mut nodes, &mut queued, &mut settled).unwrap();
        let mut inspections = 0;
        for _ in 0..10 { inspections += r.advance(2).unwrap().inspections; }
        assert_eq!(inspections, 16_384);
        assert!(r.publish(1).is_none());
        let n = r.publish(2).unwrap();
        assert_eq!((n[1].dist(), n[1].first_edge()), (0, 0));
        assert_eq!((n[2].dist(), n[2].first_edge()), (0, 16_383));
    }

    #[test]
    fn w5_route_extreme_path_tie_repair_and_malformed_input() {
        let mut heap = CompactRadixHeapV2::new();
        let mut nodes = vec![RadixNode12::new_unreachable(); 4096];
        let (mut q, mut s) = ([0; 64], [0; 64]);
        let mut rows: Vec<usize> = (0..=4095).collect();
        rows.push(4095);
        let edges: Vec<_> = (1..=4095).map(|to| TransitEdge { to, weight: u32::MAX }).collect();
        dijkstra_radix_v2(4096, &rows, &edges, 0, &mut heap, &mut nodes, &mut q, &mut s);
        assert_eq!((nodes[4095].dist(), nodes[4095].hops()), (4095 * u32::MAX as u64, 4095));
        let edges = [2, 1, 3, 3].map(|to| TransitEdge { to, weight: 0 });
        dijkstra_radix_v2(5, &[0, 2, 3, 4, 4, 4], &edges, 0, &mut heap, &mut nodes, &mut q, &mut s);
        assert_eq!((nodes[3].dist(), nodes[3].hops(), nodes[3].first_edge()), (0, 2, 0));
        assert_eq!(nodes[4].dist(), RADIX_UNREACH_DIST);
        assert!(TransitCsr::bind(&[0, 4], &edges, &[], 0).is_err());
        assert!(TransitCsr::bind(&[0, 2, 1, 4, 4], &edges, &[], 0).is_err());
        assert!(TransitCsr::bind(&[0, 2, 3, 4, 4], &edges, &[0, 0], 0).is_err());
        assert!(TransitCsr::bind(&[0; 4098], &[], &[], 0).is_err());
        let graph = TransitCsr::bind(&[0, 2, 3, 4, 4], &edges, &[], 0).unwrap();
        let before = nodes.clone();
        assert!(RadixRoute::start(graph, 4, &mut heap, &mut nodes, &mut q, &mut s).is_err());
        assert!(RadixRoute::start(graph, 0, &mut heap, &mut nodes, &mut q, &mut []).is_err());
        assert_eq!(nodes, before);
    }

    #[test]
    fn w5_rmap_selector_fixes_50pct_pop_and_n_under_30pct_collision_trap() {
        // 50%-populated sequential array: trailing zeros past live_count MUST NOT break sequential detection!
        let mut ids = vec![0u32; 1000];
        for i in 0..500 {
            ids[i] = 10_000 + i as u32;
        }
        let (is_seq, _) = rmap_selector_v2(&ids, 500);
        assert!(is_seq, "50%-pop sequential slice must be detected strictly within 0..live_count");

        // Adversarial colliding keys at n = 256 (< 30% of CAP): must still detect collisions!
        let mut colliding = Vec::with_capacity(256);
        let target_home = 777usize;
        let mut cand = 1u32;
        while colliding.len() < 256 {
            if rmap_home(rmap_hash(cand)) == target_home {
                colliding.push(cand);
            }
            cand += 1;
        }
        let (is_seq2, cols) = rmap_selector_v2(&colliding, 256);
        assert!(!is_seq2);
        assert!(cols > 100, "256-entry prefix collision probe must fire even for n < 30% CAP");
    }

    #[test]
    fn w5_rmap_tropical_monoid_bit_exact_w1_w2_w4_vs_scalar_robin_hood() {
        let mut rng = SplitMix64::new(0x5555_0001);
        let n = 4_096usize;
        let mut rows = vec![NaiveHotRow16::default(); n];
        let mut ids = vec![0u32; n];
        for i in 0..n {
            // Mix sequential + wraparound-heavy high-home IDs
            let id = ((i as u32) + 1).wrapping_mul(2654435761) ^ (rng.next_u32() & 0xF);
            let id = if id == 0 { (i as u32) + 1 } else { id };
            rows[i].id = id;
            ids[i] = id;
        }
        let mut buf_scalar = vec![0u8; RMAP_BYTES];
        let mut buf_w1 = vec![0u8; RMAP_BYTES];
        let mut buf_w2 = vec![0u8; RMAP_BYTES];
        let mut buf_w4 = vec![0u8; RMAP_BYTES];
        let mut scratch = RmapV2Scratch::new(n);

        rmap_build_naive_aos(&rows, &mut buf_scalar);
        rmap_build_monoid_soa(&ids, &mut buf_w1, &mut scratch, 1);
        rmap_build_monoid_soa(&ids, &mut buf_w2, &mut scratch, 2);
        rmap_build_monoid_soa(&ids, &mut buf_w4, &mut scratch, 4);

        assert_eq!(buf_scalar, buf_w1, "W=1 monoid must be memcmp==0 with scalar Robin Hood");
        assert_eq!(buf_w1, buf_w2, "W=2 monoid must be bit-identical to W=1");
        assert_eq!(buf_w1, buf_w4, "W=4 monoid must be bit-identical to W=1");
    }

    #[test]
    fn w5_radix_heap_v2_handles_node0_u44_weights_and_zero_cost_cycles() {
        // Construct graph with node 0 as origin, zero-cost cycles, and u32::MAX weights (dist > 2^32!)
        let n = 64usize;
        let mut row_ptr = vec![0usize];
        let mut edges = Vec::new();
        for u in 0..n {
            // Zero-cost cycle across nodes 0..16
            if u < 16 {
                edges.push(TransitEdge { to: ((u + 1) % 16) as u16, weight: 0 });
            }
            // Huge weight > 2^31 (would crash legacy 32-bucket radix heap!)
            edges.push(TransitEdge { to: ((u + 1) % n) as u16, weight: u32::MAX });
            // Shorter detour causing O(1) doubly-linked decrease_key
            edges.push(TransitEdge { to: ((u + 3) % n) as u16, weight: 1_000_000_000 });
            row_ptr.push(edges.len());
        }
        let mut nd = vec![0u64; n];
        let mut nh = vec![0u16; n];
        let mut nf = vec![0u16; n];
        let mut ns = vec![false; n];
        dijkstra_binary_heap(&mut RouterQueue::new(), n, &row_ptr, &edges, 0, &mut nd, &mut nh, &mut nf, &mut ns);

        let mut heap = CompactRadixHeapV2::new();
        let mut nodes = vec![RadixNode12::new_unreachable(); n];
        let mut in_heap = vec![0u64; 1];
        let mut settled = vec![0u64; 1];
        dijkstra_radix_v2(n, &row_ptr, &edges, 0, &mut heap, &mut nodes, &mut in_heap, &mut settled);

        assert!(nd[n - 1] > (u32::MAX as u64), "Path must exceed 32-bit distance");
        for u in 0..n {
            assert_eq!(nodes[u].dist(), nd[u], "dist mismatch at node {}", u);
            assert_eq!(nodes[u].hops(), nh[u], "hops mismatch at node {}", u);
            assert_eq!(nodes[u].first_edge(), nf[u], "first_edge mismatch at node {}", u);
        }
    }

    #[test]
    fn w5_radix_heap_v2_monotonicity_guard_and_nonmonotone_rebucket_parity() {
        let mut heap = CompactRadixHeapV2::new();
        let n = 16usize;
        let mut nodes = vec![RadixNode12::new_unreachable(); n];
        let mut in_heap = vec![0u64; 1];
        let mut ops = 0u64;

        // Populate initial nodes: 0@50, 1@100, 2@250, 3@1000
        let init = [(0u16, 50u64, 1u16), (1, 100, 2), (2, 250, 3), (3, 1000, 4)];
        for &(u, dist, fe) in &init {
            let k = (dist << 12) | 1;
            nodes[u as usize].set_dist_hops_first(dist, 1, fe);
            assert!(!heap.insert_or_decrease_checked(&mut nodes, &mut in_heap, u, u64::MAX, k));
        }

        // Pop min (0 @ 50), advancing last_min_key to (50 << 12) | 1.
        assert_eq!(heap.pop_min(&mut nodes, &mut in_heap, &mut ops), Some(0));
        // Pop min (1 @ 100), advancing last_min_key to (100 << 12) | 1.
        assert_eq!(heap.pop_min(&mut nodes, &mut in_heap, &mut ops), Some(1));
        assert!(heap.last_min_key > (99u64 << 12));

        // Direct checked lookup MUST reject non-monotone keys (< last_min_key) and >=57-bit keys!
        assert_eq!(heap.try_bucket_for((20u64 << 12) | 1), None);
        assert_eq!(heap.try_bucket_for(heap.last_min_key ^ (1u64 << 56)), None);
        assert!(heap.try_bucket_for(heap.last_min_key).is_some());

        // Non-monotone decrease of an ALREADY RESIDENT node (3: 1000 -> 10) + brand new node (4: -> 30):
        let old3 = nodes[3].key();
        let new3 = (10u64 << 12) | 1;
        nodes[3].set_dist_hops_first(10, 1, 4);
        assert!(
            heap.insert_or_decrease_checked(&mut nodes, &mut in_heap, 3, old3, new3),
            "decreasing resident key below last_min_key must trigger safe fallback re-bucket"
        );
        assert_eq!(heap.last_min_key, new3);

        // New non-monotone insert above new3 (10) -> normal path, then another decrease below 10 (5: -> 5)!
        let k4 = (30u64 << 12) | 2;
        nodes[4].set_dist_hops_first(30, 2, 1);
        assert!(!heap.insert_or_decrease_checked(&mut nodes, &mut in_heap, 4, u64::MAX, k4));

        let k5 = (5u64 << 12) | 1;
        nodes[5].set_dist_hops_first(5, 1, 0);
        assert!(heap.insert_or_decrease_checked(&mut nodes, &mut in_heap, 5, u64::MAX, k5));

        // Pop order MUST strictly match sorted keys: 5(5) -> 3(10) -> 4(30) -> 2(250)!
        let popped = [
            heap.pop_min(&mut nodes, &mut in_heap, &mut ops),
            heap.pop_min(&mut nodes, &mut in_heap, &mut ops),
            heap.pop_min(&mut nodes, &mut in_heap, &mut ops),
            heap.pop_min(&mut nodes, &mut in_heap, &mut ops),
            heap.pop_min(&mut nodes, &mut in_heap, &mut ops),
        ];
        assert_eq!(popped, [Some(5), Some(3), Some(4), Some(2), None]);
    }

    #[test]
    fn w5_sieve_v2_exact_scalar_parity_with_interleaved_revisits() {
        let mut rng = SplitMix64::new(0x51E7_0005);
        let mut ev = vec![0u64; SIEVE_WORDS];
        let mut vis = vec![0u64; SIEVE_WORDS];
        for w in 0..SIEVE_WORDS {
            if (w % 7) == 0 {
                let m = rng.next_u64() & 0x0F0F_0F0F_0F0F_0F0F;
                ev[w] = m;
                vis[w] = m; // All visited initially -> triggers O(1) epoch lazy-clear!
            }
        }
        let mut naive_ev = ev.clone();
        let mut naive_vis = vis.clone();
        let mut naive_hand = 0usize;
        let mut v2 = Ws5SieveV2::new(&ev, &vis);
        let mut dummy = 0u64;

        for step in 0..48 {
            // Re-visit a random stranger between evictions to stress lazy materialization
            let rev_w = (step * 29) % SIEVE_WORDS;
            if naive_ev[rev_w] != 0 {
                let b = naive_ev[rev_w].trailing_zeros() as usize;
                let slot = (rev_w << 6) + b;
                naive_vis[rev_w] |= 1u64 << b;
                v2.mark_visited(slot);
            }
            let a = sieve_naive_evict(&mut naive_ev, &mut naive_vis, &mut naive_hand, &mut dummy);
            let b = v2.evict_one(&mut dummy);
            assert_eq!(a, b, "SIEVE victim diverged at step {}", step);
        }
    }

    #[test]
    fn w5_sieve_word_bounds_and_scalar_parity_with_eligibility_changes() {
        for (words, all_max, max) in [(SIEVE_WORDS, 28, 52), (391, 10, 16)] {
            sieve_bounds_and_parity(words, all_max, max);
        }
    }

    fn sieve_bounds_and_parity(words: usize, all_max: u64, max: u64) {
        let cost = |ev: &[u64], vis: &[u64], hand: (u32, u32)| {
            let mut s = Ws5SieveV2::new(ev, vis);
            (s.ctrl.hand_word, s.ctrl.hand_bit) = hand;
            let mut t = 0;
            let v = s.evict_one(&mut t);
            (v, t, (s.ctrl.hand_word, s.ctrl.hand_bit))
        };
        let full = vec![!0u64; words];
        let none = vec![0u64; words];
        let mut last = none.clone();
        last[words - 1] = 1;
        let (mut a, mut b, mut c) = (0, 0, 0);
        for w in 0..words as u32 {
            for hb in [0u32, 1, 63] {
                a = a.max(cost(&full, &full, (w, hb)).1);
                let m = cost(&none, &none, (w, hb));
                assert_eq!((m.0, m.2), (None, (w, hb)));
                b = b.max(m.1);
                c = c.max(cost(&last, &last, (w, hb)).1);
            }
        }
        assert!(a <= all_max && b <= max && c <= max, "all visited {a}, none {b}, one {c}");
        let mut rng = SplitMix64::new(0x51E7_0006);
        let mut misses = 0;
        for density in 0..6u32 {
            let mut ev = vec![0u64; words];
            let mut vis = vec![0u64; words];
            for w in 0..words {
                let mut m = rng.next_u64();
                for _ in 0..density * 3 { m &= rng.next_u64(); }
                ev[w] = m;
                vis[w] = m & (rng.next_u64() | rng.next_u64());
            }
            let mut v2 = Ws5SieveV2::new(&ev, &vis);
            let (mut hand, mut t) = (0usize, 0u64);
            for _ in 0..6_000 {
                let slot = rng.next_u64() as usize % (words * 64);
                let (w, bit) = (slot >> 6, 1u64 << (slot & 63));
                match rng.next_u64() % 4 {
                    0 => { vis[w] |= bit & ev[w]; if ev[w] & bit != 0 { v2.mark_visited(slot) } }
                    1 => { let on = rng.next_u64() & 1 != 0; vis[w] &= !bit; if on { ev[w] |= bit } else { ev[w] &= !bit } v2.set_evictable(slot, on) }
                    _ => {
                        let from = hand;
                        let got = sieve_naive_evict(&mut ev, &mut vis, &mut hand, &mut t);
                        if got.is_none() { assert_eq!(from, hand); misses += 1 }
                        assert_eq!(got, v2.evict_one(&mut t));
                    }
                }
            }
        }
        assert!(misses > 0);
    }

    /// The bucket lists are derived state: labels, queued bits and `last_min_key` rebuild the same drain.
    #[test]
    fn w5_radix_restore_in_the_middle_of_a_drain() {
        let (rp, edges) = build_w5_transit_graph(1_024, 0xD240_5757);
        for cut in [0usize, 1, 7, 300, 1_000] {
            let mut heap = CompactRadixHeapV2::new();
            let mut nodes = vec![RadixNode12::new_unreachable(); 1_024];
            let mut ih = vec![0u64; 16];
            let mut done = vec![0u64; 16];
            nodes[0].set_dist_hops_first(0, 0, 0);
            heap.insert_or_decrease(&mut nodes, &mut ih, 0, 0, 0);
            let drain = |heap: &mut CompactRadixHeapV2, nodes: &mut [RadixNode12], ih: &mut [u64], done: &mut [u64], max: usize| {
                let mut order = Vec::new();
                while order.len() < max {
                    let Some(u) = heap.pop_min(nodes, ih, &mut 0) else { break };
                    done[u as usize >> 6] |= 1 << (u & 63);
                    order.push(u);
                    let from = nodes[u as usize];
                    for i in rp[u as usize]..rp[u as usize + 1] {
                        let v = edges[i].to as usize;
                        if done[v >> 6] >> (v & 63) & 1 != 0 { continue }
                        let (d, h) = (from.dist() + edges[i].weight as u64, from.hops() + 1);
                        let fe = if u == 0 { i as u16 } else { from.first_edge() };
                        let (new, old) = (d << 12 | h as u64, nodes[v].key());
                        if new < old || (new == old && fe < nodes[v].first_edge()) {
                            nodes[v].set_dist_hops_first(d, h, fe);
                            heap.insert_or_decrease(nodes, ih, v as u16, old, new);
                        }
                    }
                }
                order
            };
            drain(&mut heap, &mut nodes, &mut ih, &mut done, cut);
            let mut restored = CompactRadixHeapV2::new();
            restored.last_min_key = heap.last_min_key;
            let mut nodes2 = nodes.clone();
            let (saved, mut ih2, mut done2) = (ih.clone(), vec![0u64; 16], done.clone());
            for u in (0..1_024u16).filter(|u| saved[*u as usize >> 6] >> (u & 63) & 1 != 0) {
                let key = nodes2[u as usize].key();
                nodes2[u as usize].set_prev(RADIX_NULL);
                nodes2[u as usize].set_next(RADIX_NULL);
                restored.insert_or_decrease(&mut nodes2, &mut ih2, u, key, key);
            }
            let a = drain(&mut heap, &mut nodes, &mut ih, &mut done, usize::MAX);
            let b = drain(&mut restored, &mut nodes2, &mut ih2, &mut done2, usize::MAX);
            assert_eq!(a, b, "cut {cut}");
            assert_eq!(a.len() + cut, 1_024);
            let label = |n: &RadixNode12| (n.key(), n.first_edge());
            assert!(nodes.iter().map(label).eq(nodes2.iter().map(label)));
        }
    }

    /// Final labels equal the binary heap, and the work stays in its limits.
    #[test]
    fn w5_radix_bucket0_fan_bounds_and_parity() {
        let run = |n: usize, row_ptr: &[usize], edges: &[TransitEdge]| {
            let (mut nd, mut nh, mut nf, mut ns) = (vec![0u64; n], vec![0u16; n], vec![0u16; n], vec![false; n]);
            dijkstra_binary_heap(&mut RouterQueue::new(), n, row_ptr, edges, 0, &mut nd, &mut nh, &mut nf, &mut ns);
            let mut heap = CompactRadixHeapV2::new();
            let mut nodes = vec![RadixNode12::new_unreachable(); n];
            let mut ih = vec![0u64; n.div_ceil(64)];
            let mut st = vec![0u64; n.div_ceil(64)];
            let ops = dijkstra_radix_v2(n, row_ptr, edges, 0, &mut heap, &mut nodes, &mut ih, &mut st);
            for u in 0..n {
                if ns[u] { assert_eq!((nodes[u].dist(), nodes[u].hops(), nodes[u].first_edge()), (nd[u], nh[u], nf[u])); }
            }
            ops
        };
        for kinds in [1u32, 8, 4095] {
            let n = 4096usize;
            let edges: Vec<TransitEdge> = (1..n).map(|v| TransitEdge { to: v as u16, weight: 60 + (v as u32 * 7) % kinds }).collect();
            let mut rp = vec![edges.len(); n + 1];
            rp[0] = 0;
            let ops = run(n, &rp, &edges);
            println!("fan kinds {kinds}: ops {ops}");
            assert!(ops <= 4096 * 2 * 56 + 2 * 4096 + edges.len() as u64);
        }
        let mut rng = SplitMix64::new(77);
        for _ in 0..200 {
            let n = 2 + rng.next_u64() as usize % 400;
            let (mut rp, mut edges) = (vec![0usize], Vec::new());
            for _ in 0..n {
                for _ in 0..rng.next_u64() % 6 {
                    let weight = match rng.next_u64() % 4 { 0 => 0, 1 => 1, 2 => 60, _ => rng.next_u32() };
                    edges.push(TransitEdge { to: (rng.next_u64() as usize % n) as u16, weight });
                }
                rp.push(edges.len());
            }
            run(n, &rp, &edges);
        }
    }

    #[test]
    fn w6_saturated_masks_vacant_leases_and_wide_lane_order() {
        let mut packet = Mode5Packet::new();
        for mask in 0..=255u8 {
            let mut image = [0; 512];
            for (i, v) in image.iter_mut().enumerate() {
                *v = if mask & (1 << (i & 7)) != 0 { 255 }
                    else { [0, 127, 128, 254][(i / 8) % 4] };
            }
            let occupied = |i: usize| i % 3 != 0;
            let got = packet.prepare_forward(0, 1, occupied, &image).unwrap();
            assert_eq!(got, image.iter().filter(|&&v| v == 255).count());
            let want: Vec<_> = (0..512).filter(|&i| occupied(i) && image[i] == 255)
                .map(|i| i as u32).collect();
            assert_eq!(packet.list(), want);
        }
        // More than 1,024 *vacant* saturated bytes require the raw lease
        // even though the occupied list is short enough for Mode 5.
        let mut ids = vec![0u32; 102_400];
        ids[..195 * 512].fill(1);
        let mut base = vec![0; ids.len()];
        base[..195 * 512].fill(127);
        for i in 0..1_025 {
            ids[i * 5] = 0;
            base[i * 5] = 255;
        }
        for i in [65_535, 65_536, 78_990, 99_839] { base[i] = 255; }
        base[65_534] = 254;
        let age = DenseAge::bind(7, &ids, &base).unwrap();
        let lease = 195 * 518;
        assert_eq!(age.reserve(true), lease);
        let mut short = Vec::with_capacity(lease - 1);
        short.extend([1, 2]);
        let mut work = vec![99; ids.len()];
        assert_eq!(age.encode(true, &mut work, &mut short), Err("age_capacity"));
        assert_eq!(short, [1, 2]);
        assert!(work.iter().all(|&v| v == 99));
        let mut bytes = Vec::with_capacity(lease);
        age.encode(true, &mut work, &mut bytes).unwrap();
        assert_eq!(bytes, mode5_bytes(200, 4, &[65_535, 65_536, 78_990, 99_839]));
        for i in 0..work.len() {
            assert_eq!(work[i], base[i].saturating_add(u8::from(ids[i] != 0)));
        }
        age.undo_mode5(&bytes, &mut work).unwrap();
        assert_eq!(work, base);
    }

    #[test]
    fn w6_interleaved_leaves_and_replacement_marks_match_scalar_for_all_mask_sizes() {
        let mut rng = SplitMix64::new(0x25_31_06);
        let world: Vec<_> = (0..W6_WORDS).map(|_| rng.next_u32()).collect();
        let mut actual = DirtyStripeTrackerV3Da::new();
        let mut reference = DirtyStripeTrackerV3Da::new();
        for count in 0..=64 {
            let mask = (0..count).fold(0u64, |m, j| m | (1 << ((j * 37 + 63) % 64)));
            let mut expected = LtHashSim256::zero();
            expected.add_entry(7, 8);
            let mut got = expected;
            let mut old = world.clone();
            for (p, row) in world.chunks_exact(256).enumerate() {
                if mask & (1 << p) == 0 { continue; }
                expected.add_entry(p, leaf_hash(row));
                if p & 1 != 0 { old[p * 256] ^= 1; }
                if p & 2 != 0 { old[p * 256 + 255] ^= 2; }
            }
            add_leaves(&mut got, &world, mask);
            assert_eq!(got, expected);
            actual.mark_stripe(65_535);
            reference.mark_stripe(65_535);
            reference.clear_rollback_only();
            for (s, row) in world.chunks_exact(128).enumerate() {
                if row != &old[s * 128..(s + 1) * 128] {
                    reference.mark_stripe(s as u32);
                }
            }
            assert_eq!(mark_rows(&mut actual, &old, &world, mask), 2 * count);
            assert_eq!(actual.rb_exact_l0, reference.rb_exact_l0);
            assert_eq!(actual.rb_l1_summary, reference.rb_l1_summary);
            assert_eq!(actual.exact_mark_count, reference.exact_mark_count);
            assert_eq!(actual.high_rb_len, 0);
            assert_eq!(actual.coarse_save_8k, reference.coarse_save_8k);
        }
    }

    #[test]
    fn w6_projection_add_remove_contact_and_barrier_order() {
        let base = vec![0; W6_WORDS];
        let mut predicted = vec![0; W6_WORDS];
        let mut replacement = vec![0; W6_WORDS];
        let mut full = vec![0; W6_WORDS];
        let mut scratch = ReplayProjection::default();
        for (threshold, delta) in [(1_013_904_224, 1), (1_013_904_223, u32::MAX)] {
            let mut graph = ReplayGraph::default();
            graph.gates[1] = Some(Crossing { src: 0, dst: 63, lane: 0, threshold });
            graph.reads[2][5] = 1 << 63;
            let epoch = ReplayEpoch::record(&graph, &base, &mut predicted).unwrap();
            let late = Correction { tick: 0, parts: 1, delta };
            let (root, stats) = epoch.correct(late, &mut replacement, &mut scratch).unwrap();
            replay_every_row(&graph, &base, late, &mut full);
            assert_eq!(stats.changed_gates, 2);
            assert_eq!(stats.affected, 1 | (1 << 63) | (1 << 5));
            assert_eq!(full, replacement);
            assert_eq!(root, full_fold(&full));
            // The same correction a tick later cannot affect that gate.
            let (_, stats) = epoch.correct(Correction { tick: 1, ..late }, &mut replacement, &mut scratch).unwrap();
            assert_eq!(stats.changed_gates, 0);
            // A still-open contact conservatively couples its two ends
            // even though this input arrives too late to cross it.
            assert_eq!(stats.affected, 1 | (u64::from(threshold <= 1_013_904_223) << 63));
            replay_every_row(&graph, &base, Correction { tick: 1, ..late }, &mut full);
            assert_eq!(full, replacement);
            // Reuse the dirty packet and destination for an exact no-op.
            let (root, stats) = epoch.correct(Correction::default(), &mut replacement, &mut scratch).unwrap();
            assert_eq!((stats.affected, stats.changed_gates, root), (0, 0, epoch.root));
            assert_eq!(replacement, epoch.predicted);
        }
        // Union closure must traverse these contacts in reverse tick order.
        let mut graph = ReplayGraph::default();
        for t in 0..8 {
            graph.gates[t] = Some(Crossing { src: t as u8, dst: t as u8 + 1, lane: 0, threshold: 0 });
        }
        let epoch = ReplayEpoch::record(&graph, &base, &mut predicted).unwrap();
        let late = Correction { tick: 7, parts: 1 << 8, delta: u32::MAX };
        let (_, stats) = epoch.correct(late, &mut replacement, &mut scratch).unwrap();
        assert_eq!(stats.affected, 511);
        assert_eq!(replacement[..8 * 256], epoch.predicted[..8 * 256]);
    }

    #[test]
    fn w6_every_projected_boundary_matches_wide_oracle() {
        let mut rng = SplitMix64::new(0x506_1f0d);
        let mut predicted = vec![0; W6_WORDS];
        let mut destination = vec![0; W6_WORDS];
        let mut a = ReplayProjection::default();
        for run in 0..128 {
            let base: Vec<u32> = (0..W6_WORDS).map(|_| rng.next_u32()).collect();
            let mut graph = ReplayGraph::default();
            for t in 0..8 {
                for p in 0..64 {
                    let mut mask = rng.next_u64();
                    for _ in 0..(run % 9) { mask &= rng.next_u64(); }
                    graph.reads[t][p] = mask;
                }
                graph.gates[t] = Some(Crossing {
                    src: (rng.next_u32() % 64) as u8,
                    dst: (rng.next_u32() % 64) as u8,
                    lane: 0, threshold: rng.next_u32(),
                });
            }
            let epoch = ReplayEpoch::record(&graph, &base, &mut predicted).unwrap();
            let correction = Correction { tick: run % 8, parts: 1 << (run % 64), delta: rng.next_u32() };
            let (root, _) = epoch.correct(correction, &mut destination, &mut a).unwrap();
            // Wide sums, independent out-of-place tick loop, inspect every
            // generated coefficient even on dense fallback.
            let mut old = base.clone();
            let mut next = vec![0; W6_WORDS];
            for (t, gate) in graph.gates.iter().enumerate() {
                let g = gate.unwrap();
                for p in 0..64 {
                    let mut sum = 1_013_904_223u64;
                    for j in 0..64 {
                        if (graph.reads[t][p] >> j) & 1 != 0 ||
                            (p == g.dst as usize && j == g.src as usize && old[j * 256] >= g.threshold)
                        {
                            sum += old[j * 256] as u64;
                        }
                    }
                    if t == correction.tick && correction.parts & (1 << p) != 0 { sum += correction.delta as u64; }
                    assert_eq!(a.add[t][p], sum as u32);
                    for i in p*256..(p+1)*256 {
                        next[i] = (1_664_525 * old[i] as u64 + sum) as u32 ^ (t as u64 * 0x9E37_79B9) as u32;
                    }
                }
                std::mem::swap(&mut old, &mut next);
            }
            assert_eq!(old, destination);
            assert_eq!(root, full_fold(&old));
        }
    }

    #[test]
    fn w6_variable_gate_fallback_admission_and_save_marks() {
        let mut graph = ReplayGraph::default();
        let base = vec![u32::MAX; W6_WORDS];
        let mut pred = vec![23; W6_WORDS];
        let mut private = vec![99; W6_WORDS];
        let mut a = ReplayProjection::default();
        let mut gate = Crossing { src: 64, dst: 0, lane: 255, threshold: 1_012_239_700 };
        graph.gates[1] = Some(gate);
        assert!(ReplayEpoch::record(&graph, &base, &mut pred).is_err());
        assert!(pred.iter().all(|&v| v == 23));
        gate.src = 63;
        graph.gates[1] = Some(gate);
        let epoch = ReplayEpoch::record(&graph, &base, &mut pred).unwrap();
        let late = Correction { tick: 0, parts: 1 << 63, delta: 9 };
        assert!(epoch.correct(Correction { tick: 8, ..late }, &mut private, &mut a).is_err());
        assert!(epoch.correct(late, &mut private[..W6_WORDS-1], &mut a).is_err());
        assert!(private.iter().all(|&v| v == 99));
        let (root, stats) = epoch.correct(late, &mut private, &mut a).unwrap();
        assert!(stats.full);
        assert_eq!(root, full_fold(&private));
        assert_ne!(private[0], epoch.predicted[0]);
        assert_eq!(epoch.root, full_fold(epoch.predicted));
        let mut tracker = DirtyStripeTrackerV3Da::new();
        tracker.mark_stripe(65_535);
        mark_replacement(&mut tracker, epoch.predicted, &private);
        assert_eq!(tracker.rb_exact_l0[..2], [3, 3 << 62]);
        assert_eq!(tracker.exact_mark_count, 4);
        mark_replacement(&mut tracker, epoch.predicted, epoch.predicted);
        assert_eq!(tracker.exact_mark_count, 0);
        assert_eq!(tracker.count_save_dirty(), 3);
    }

    #[test]
    fn w6_profile_sparse_dense_and_nonleader() {
        let base = vec![7; W6_WORDS];
        let mut pred = vec![0; W6_WORDS];
        let mut private = vec![0; W6_WORDS];
        let mut full = vec![0; W6_WORDS];
        let mut a = ReplayProjection::default();
        for (n, lane) in [(1, 0), (5, 0), (32, 0), (33, 0), (64, 0), (1, 1)] {
            let mut graph = ReplayGraph::default();
            graph.gates[5] = Some(Crossing { src: 0, dst: 0, lane, threshold: 11 });
            let epoch = ReplayEpoch::record(&graph, &base, &mut pred).unwrap();
            let late = Correction { tick: 0, parts: u64::MAX >> (64 - n), delta: 1 };
            let (before, x) = measure_us(2, 8, || {
                replay_every_row(&graph, &base, late, &mut full);
                full_fold(&full).digest()
            });
            let (after, y) = measure_us(2, 8, || {
                let (h, s) = epoch.correct(late, &mut private, &mut a).unwrap();
                assert_eq!(s.full, n > 32 || lane != 0);
                h.digest()
            });
            assert_eq!(x, y);
            assert_eq!(full, private);
            println!("W6 n={n} lane={lane} full={before:.3} candidate={after:.3} us");
        }
    }

    #[test]
    fn w6_dense_age_target_raw_fallback_and_atomic_capacity() {
        let mut ids = vec![0; 25_600];
        ids[..48*512].fill(1);
        let mut base = vec![0; ids.len()];
        base[..48*512].fill(254);
        // Codec-only stress, beyond the gameplay overflow-owner limit.
        // 1,025 exceptions spread across stripes, preserving dense eligibility.
        for i in 0..1_025 { base[5*i] = 255; }
        let mut entries = Vec::with_capacity(48 * 518);
        let mut work = vec![11; base.len()];
        assert!(DenseAge::bind(u32::MAX - 48, &ids, &base).is_err());
        let age = DenseAge::bind(u32::MAX - 49, &ids, &base).unwrap();
        assert_eq!(age.reserve(true), 48 * 518);
        let mut short = Vec::with_capacity(48 * 518 - 1);
        assert!(age.encode(true, &mut work, &mut short).is_err());
        assert!(short.is_empty() && work.iter().all(|&v| v == 11));
        age.encode(true, &mut work, &mut entries).unwrap();
        assert_eq!(entries.len(), 48 * 518);
        for (i, chunk) in entries.chunks_exact(518).enumerate() {
            assert_eq!(&chunk[..4], &(age.first + i as u32).to_le_bytes());
            for (j, &x) in chunk.iter().skip(6).enumerate() {
                assert_eq!(work[512*i + j], 255);
                assert_eq!(work[512*i + j] ^ x, base[512*i + j]);
            }
        }
        base[0] = 254;
        let age = DenseAge::bind(55, &ids, &base).unwrap();
        assert_eq!(age.reserve(true), 4106);
        let mut entries = Vec::with_capacity(4106);
        age.encode(true, &mut work, &mut entries).unwrap();
        assert_eq!(entries.len(), 4_106);
        entries[0] ^= 1;
        assert!(age.undo_mode5(&entries, &mut work).is_err());
        assert!(work[..48*512].iter().all(|&v| v == 255));
        assert!(work[48*512..].iter().all(|&v| v == 0));
        entries[0] ^= 1;
        age.undo_mode5(&entries, &mut work).unwrap();
        assert_eq!(work, base);
        assert!(DenseAge::bind(1, &ids, &[255; 25_600]).is_err());
        assert!(DenseAge::bind(1, &[0; 25_600], &[0; 25_600]).is_err());
        ids[25_000] = 1;
        assert!(matches!(DenseAge::bind(1, &ids, &base), Err("age_padding")));
        assert!(DenseAge::bind(1, &ids[..8192], &base[..8192]).is_err());
        let mut ring = ColumnarReceiptRingV2::new_mc_96k();
        assert!(ring.try_push_peak_tick(1, 1, 1, 1));
        assert!(!ring.try_push_peak_tick(0, 0, 0, usize::MAX));
        assert_eq!((ring.cue_used, ring.combat_used, ring.foley_used, ring.meta_used), (1, 1, 1, 1));
    }

    /// A segment of `stripes` stripes that starts with `head` and is empty behind it.
    fn age_segment(stripes: usize, head: &[u8]) -> Vec<u8> {
        let mut ages = vec![0u8; stripes * 512];
        ages[..head.len()].copy_from_slice(head);
        ages
    }

    /// Entry bytes with any header field and list.
    fn mode5_bytes(run_len: u8, field: u16, list: &[u32]) -> Vec<u8> {
        let mut out = vec![7, 0, 0, 0, 0x00, 0xC0, 0x05, run_len];
        out.extend(field.to_le_bytes());
        out.extend(list.iter().flat_map(|lane| lane.to_le_bytes()));
        out
    }

    #[test]
    fn w6_mode5_preserves_unoccupied_zero_and_reverses_254_vs_255_immortals() {
        let ids = [0u32, 10, 11, 12, 0, 13, 14, 0]; // the lanes past the ids are not occupied
        let orig = age_segment(1, &[0, 0, 254, 255, 0, 100, 255, 0]);
        let mut lanes = orig.clone();
        let mut pkt = Mode5Packet::new();
        let sz = pkt.encode_and_apply_forward(7, 1, resident(&ids), &mut lanes).unwrap();
        assert_eq!(sz, 10 + 2 * 4, "10 B header + two u32 lanes");
        let mut bytes = Vec::new();
        pkt.write(&mut bytes);
        // The layout of D25. A sub-op of 0x04 would be a zero run.
        assert_eq!(bytes, [7, 0, 0, 0, 0x00, 0xC0, 0x05, 1, 2, 0, 3, 0, 0, 0, 6, 0, 0, 0]);
        let after = age_segment(1, &[0, 1, 255, 255, 0, 101, 255, 0]);
        assert_eq!(lanes, after, "empty lanes stay 0 and 255 does not wrap");

        // Both images, from the bytes, in both directions: 254 comes back as 254, and 255 stays 255.
        let (read, used) = Mode5Packet::read(&bytes, 1).unwrap();
        assert_eq!((used, &read.exceptions), (sz, &pkt.exceptions));
        read.apply(true, resident(&ids), &mut lanes).unwrap();
        assert_eq!(lanes, orig);
        read.apply(false, resident(&ids), &mut lanes).unwrap();
        assert_eq!(lanes, after);
        // Bit 15 turns the entry into a -1, and undoing that is a +1.
        bytes[9] |= 0x80;
        let (minus, _) = Mode5Packet::read(&bytes, 1).unwrap();
        minus.apply(false, resident(&ids), &mut lanes).unwrap();
        assert_eq!(lanes, orig);
        minus.apply(true, resident(&ids), &mut lanes).unwrap();
        assert_eq!(lanes, after);
    }

    #[test]
    fn w6_mode5_entries_of_0_1_and_1024_exceptions_leave_the_next_entry() {
        for count in [0usize, 1, 1_024] {
            let ids = vec![9u32; 3 * 512];
            let orig: Vec<u8> = (0..3 * 512).map(|i| if i < count { 255 } else { (i % 255) as u8 }).collect();
            let mut lanes = orig.clone();
            let mut pkt = Mode5Packet::new();
            let len = pkt.encode_and_apply_forward(7, 3, resident(&ids), &mut lanes).unwrap();
            assert_eq!(len, 10 + 4 * count);
            let after = lanes.clone();
            let mut bytes = Vec::new();
            pkt.write(&mut bytes);
            let next = mode5_bytes(3, 0, &[]);
            bytes.extend(&next);
            let (read, used) = Mode5Packet::read(&bytes, 3).unwrap();
            assert_eq!((used, &bytes[used..]), (len, &next[..]));
            read.apply(true, resident(&ids), &mut lanes).unwrap();
            assert_eq!(lanes, orig);
            read.apply(false, resident(&ids), &mut lanes).unwrap();
            assert_eq!(lanes, after);
            // Every cut before the end of the entry is refused.
            for cut in (0..10).chain((10..len).step_by(41)).chain((len > 10).then_some(len - 1)) {
                assert!(Mode5Packet::read(&bytes[..cut], 3).is_err(), "{count} exceptions cut to {cut} B");
            }
        }
        // One lane at 255 more than the list holds: fallback, and nothing changes.
        let ids = vec![1u32; 3 * 512];
        let mut lanes = age_segment(3, &[255; 1_025]);
        let before = lanes.clone();
        let full = Mode5Packet::new().encode_and_apply_forward(0, 3, resident(&ids), &mut lanes);
        assert_eq!((full, lanes), (Err("mode5_exception_cap_exceeded_fallback"), before));
    }

    #[test]
    fn w6_mode5_refuses_a_bad_entry_and_changes_nothing() {
        let ids = [0u32, 10, 11, 12, 13, 14];
        let orig = age_segment(1, &[0, 0, 255, 255, 254, 100]);
        let after = age_segment(1, &[0, 1, 255, 255, 255, 101]);
        let refused = |bytes: &[u8], undo: bool, ids: &[u32], start: &[u8]| {
            let mut lanes = start.to_vec();
            let err = Mode5Packet::read(bytes, 1)
                .and_then(|(pkt, _)| pkt.apply(undo, resident(ids), &mut lanes))
                .expect_err("a bad entry");
            assert_eq!(lanes, start, "{err}");
            err
        };
        let good = mode5_bytes(1, 2, &[2, 3]);

        // Header: count, reserved bits, code, sub-op and run length.
        let many: Vec<u32> = (0..2_047).collect();
        for count in [1_025u16, 2_047] {
            let bytes = mode5_bytes(1, count, &many[..count as usize]);
            assert_eq!(refused(&bytes, true, &ids, &after), "mode5_exception_count_out_of_range");
        }
        for bit in 11..15 {
            let bytes = mode5_bytes(1, 2 | 1 << bit, &[2, 3]);
            assert_eq!(refused(&bytes, true, &ids, &after), "mode5_reserved_bits_set");
        }
        for (at, bad) in [(4, 1), (5, 0x80), (6, 0x04), (6, 0x06), (7, 0)] {
            let mut bytes = good.clone();
            bytes[at] = bad;
            assert_eq!(refused(&bytes, true, &ids, &after), "mode5_not_a_mode5_entry");
        }
        assert_eq!(refused(&mode5_bytes(2, 2, &[2, 3]), true, &ids, &after), "mode5_segment_length_mismatch");
        assert_eq!(refused(&good[..17], true, &ids, &after), "mode5_exception_list_cut");
        assert_eq!(refused(&mode5_bytes(1, 3, &[2, 3]), true, &ids, &after), "mode5_exception_list_cut");
        assert_eq!(refused(&good[..9], true, &ids, &after), "mode5_header_cut");

        // List: order, a lane at the end of the run, and lanes that cannot be exceptions.
        for list in [[3, 2], [2, 2], [2, 512], [2, u32::MAX]] {
            assert_eq!(refused(&mode5_bytes(1, 2, &list), true, &ids, &after), "mode5_exceptions_not_ascending_lanes");
        }
        for list in [[0, 3], [1, 3], [2, 5], [2, 6]] {
            // An empty lane, lanes that are not at 255, and a lane past the ids.
            assert_eq!(refused(&mode5_bytes(1, 2, &list), true, &ids, &after), "mode5_listed_lane_is_not_at_255");
        }
        // Undo of an occupied lane at 0, and +1 of an unlisted lane at 255.
        let mut zero = after.clone();
        zero[5] = 0;
        assert_eq!(refused(&good, true, &ids, &zero), "mode5_age_out_of_range");
        assert_eq!(refused(&good, false, &ids, &after), "mode5_age_out_of_range");
        assert_eq!(refused(&good, true, &ids[..3], &after), "mode5_listed_lane_is_not_at_255");
        for lanes in [&after[..511], &after[..5]] {
            assert_eq!(refused(&good, true, &ids, lanes), "mode5_segment_length_mismatch");
        }
        let mut short = orig[..511].to_vec();
        let mut pkt = Mode5Packet::new();
        for run_len in [0, 1, 2] {
            assert!(pkt.encode_and_apply_forward(0, run_len, resident(&ids), &mut short).is_err());
        }
        assert_eq!(short, orig[..511]);

        // Every flipped bit is refused or is another entry that undoes exactly.
        for bit in 0..8 * good.len() {
            let mut bytes = good.clone();
            bytes[bit >> 3] ^= 1 << (bit & 7);
            let Ok((pkt, used)) = Mode5Packet::read(&bytes, 1) else { continue };
            let mut again = Vec::new();
            pkt.write(&mut again);
            assert_eq!(again, bytes[..used], "bit {bit}");
            let mut lanes = after.clone();
            if pkt.apply(true, resident(&ids), &mut lanes).is_ok() {
                pkt.apply(false, resident(&ids), &mut lanes).unwrap();
            }
            assert_eq!(lanes, after, "bit {bit}");
        }
        let mut lanes = after;
        let (pkt, _) = Mode5Packet::read(&good, 1).unwrap();
        assert_eq!((pkt.apply(true, resident(&ids), &mut lanes), lanes), (Ok(()), orig));
    }

    #[test]
    fn w6_mode5_handles_lanes_past_65535_and_the_nonresident_segment() {
        // DA: 200 stripes. A u16 lane index would cut these.
        let mut ids = vec![0u32; 70_005];
        let mut orig = vec![0u8; 200 * 512];
        for (lane, age) in [(12, 254), (70_000, 255), (70_001, 254)] {
            (ids[lane], orig[lane]) = (lane as u32 + 1, age);
        }
        let mut lanes = orig.clone();
        let mut pkt = Mode5Packet::new();
        assert_eq!(pkt.encode_and_apply_forward(0, 200, resident(&ids), &mut lanes), Ok(10 + 4));
        assert_eq!((pkt.exceptions[0], lanes[70_000], lanes[70_001]), (70_000, 255, 255));
        pkt.apply(true, resident(&ids), &mut lanes).unwrap();
        assert_eq!(lanes, orig);

        // MobileHigh100k: 150 stripes in Pool 3 with 75,000 live nonresident citizens and 1,800 empty lanes.
        // No lane has a resident row, so the occupancy is the list of the living.
        const LIVE: usize = 75_000;
        let alive = |lane: usize| lane < LIVE;
        let orig: Vec<u8> = (0..150 * 512)
            .map(|i| if i >= LIVE { 0 } else if i % 750 == 0 { 255 } else { (i % 255) as u8 })
            .collect();
        let mut lanes = orig.clone();
        let len = pkt.encode_and_apply_forward(50, 150, alive, &mut lanes).unwrap();
        assert_eq!((len, 16 + len), (410, 426), "100 exceptions, and the frame with its 16 B header");
        let after = lanes.clone();
        assert!((0..LIVE).all(|i| after[i] == orig[i].saturating_add(1)) && after[LIVE..] == orig[LIVE..]);
        let mut bytes = Vec::new();
        pkt.write(&mut bytes);
        let (read, _) = Mode5Packet::read(&bytes, 150).unwrap();
        read.apply(true, alive, &mut lanes).unwrap();
        assert_eq!(lanes, orig);
        read.apply(false, alive, &mut lanes).unwrap();
        assert_eq!(lanes, after);
        // With the resident rule the listed lanes are empty.
        assert_eq!(read.apply(true, resident(&[]), &mut lanes), Err("mode5_listed_lane_is_not_at_255"));
        assert_eq!(lanes, after);
    }

    #[test]
    fn w6_dirty_stripe_v3_covers_32mib_clears_cleanly_and_receipt_ring_v2_symmetric() {
        let mut tr = DirtyStripeTrackerV3Da::new();
        assert_eq!(size_of::<DirtyStripeTrackerV3Da>(), 4096);
        assert_eq!(size_of::<DirtyStripeTrackerV3Ml>(), 1024);
        // Mark stripe 65,535 (final 512 B stripe of 32 MiB DA+UC!) + low stripes
        tr.mark_stripe(65_535);
        assert!(tr.is_coarse_dirty(65_535));
        assert!(!tr.is_coarse_dirty(0));
        tr.mark_stripe(5);
        tr.mark_stripe(6);
        assert_eq!(tr.count_exact_rb_stripes(), 3, "Must track low L0 stripes AND high 65,535 stripe!");

        // Verify clear_sparse() leaves ZERO stuck dirty bits (including stripe 65,535!)
        tr.clear_sparse();
        assert!(!tr.is_coarse_dirty(65_535), "clear_sparse must clear coarse_save_8k bit for stripe 65,535");
        assert!(!tr.is_coarse_dirty(5));
        assert_eq!(tr.count_exact_rb_stripes(), 0);
    }

    #[test]
    fn w6_dirty_stripe_v3_rollback_clear_preserves_save_dirty_bits() {
        // Regression: per-tick NW2 rollback clear MUST NEVER wipe persistent
        // multi-tick NW4 save dirty bits in coarse_save_8k!
        let mut tr = DirtyStripeTrackerV3Da::new();

        // Tick 1: mutate low L0 stripe 17 and high UC/Slice-26 stripe 65,535.
        tr.mark_stripe(17);
        tr.mark_stripe(65_535);
        assert_eq!(tr.count_exact_rb_stripes(), 2);
        assert!(tr.is_coarse_dirty(17));
        assert!(tr.is_coarse_dirty(65_535));

        // End of tick 1: rollback consumer clears ONLY rollback state.
        tr.clear_rollback_only();
        assert_eq!(tr.count_exact_rb_stripes(), 0);
        assert_eq!(tr.high_rb_len, 0);
        assert_eq!(tr.high_rb_overflow, 0);
        assert_eq!(tr.exact_mark_count, 0);
        assert!(tr.is_coarse_dirty(17), "tick 1 save bit 17 must survive clear_rollback_only()");
        assert!(tr.is_coarse_dirty(65_535), "tick 1 save bit 65,535 must survive clear_rollback_only()");

        // Tick 2: mutate stripe 12,345, then clear rollback again.
        tr.mark_stripe(12_345);
        assert_eq!(tr.count_exact_rb_stripes(), 1);
        tr.clear_rollback_only();
        assert_eq!(tr.count_exact_rb_stripes(), 0);
        assert!(tr.is_coarse_dirty(17), "tick 1 save bit 17 must persist across tick 2");
        assert!(tr.is_coarse_dirty(12_345), "tick 2 save bit 12,345 must persist after rollback clear");
        assert!(tr.is_coarse_dirty(65_535), "tick 1 high save bit 65,535 must persist across tick 2");

        // Tick 3: mark a new rollback stripe 99, then cut the save. The cut moves the dirty pages out and
        // keeps tick 3's exact rollback bit.
        tr.mark_stripe(99);
        let mut cap = [0u64; 64];
        tr.cut_save(&mut cap);
        assert!(!tr.is_coarse_dirty(17));
        assert!(!tr.is_coarse_dirty(12_345));
        assert!(!tr.is_coarse_dirty(65_535));
        assert!(!tr.is_coarse_dirty(99));
        assert_eq!(tr.count_save_dirty(), 0);
        assert_eq!(tr.count_exact_rb_stripes(), 1, "the save cut must not disturb rollback bits");
    }

    #[test]
    fn w6_tracker_reports_overflow_and_keeps_pages_written_after_the_save_cut() {
        let mut tr = DirtyStripeTrackerV3Da::new();
        let first_high = DirtyStripeTrackerV3Da::L0_STRIPES as u32;
        for s in 0..32 {
            tr.mark_stripe(first_high + s * 16);
            tr.mark_stripe(first_high + s * 16);
        }
        assert_eq!((tr.high_rb_overflow, tr.count_exact_rb_stripes()), (0, 32));
        for s in 32..40 {
            tr.mark_stripe(first_high + s * 16);
        }
        // The rollback list is not exact any more and says so. No save page is lost.
        assert_eq!((tr.high_rb_overflow, tr.save_overflow, tr.count_save_dirty()), (1, 0, 40));
        tr.clear_rollback_only();
        assert_eq!((tr.high_rb_overflow, tr.count_save_dirty()), (0, 40));
        let mut ml = DirtyStripeTrackerV3Ml::new();
        for s in 0..9 {
            ml.mark_stripe(DirtyStripeTrackerV3Ml::L0_STRIPES as u32 + s);
        }
        assert_eq!((ml.high_rb_overflow, ml.count_exact_rb_stripes()), (1, 8));

        // A stripe outside the pool marks no other page and forces a full save.
        let mut out = DirtyStripeTrackerV3Da::new();
        out.mark_stripe(DirtyStripeTrackerV3Da::STRIPES as u32);
        assert_eq!((out.high_rb_overflow, out.save_overflow, out.count_save_dirty()), (1, 1, 0));

        // Page 3 is written before the cut and again after it, page 9 only after it.
        let mut sv = DirtyStripeTrackerV3Da::new();
        let mut captured = [0u64; 64];
        sv.mark_stripe(3 * 16);
        sv.mark_stripe(4 * 16);
        assert!(!sv.cut_save(&mut captured));
        sv.mark_stripe(3 * 16 + 1);
        sv.mark_stripe(9 * 16);
        // Acknowledged: the captured buffer is dropped and the new writes stay dirty.
        let acked = sv;
        assert!(acked.is_coarse_dirty(3 * 16) && acked.is_coarse_dirty(9 * 16) && !acked.is_coarse_dirty(4 * 16));
        // Failed: the captured pages come back as well.
        sv.restore_save(&captured, false);
        assert_eq!(sv.count_save_dirty(), 3);
        assert!(!sv.cut_save(&mut captured));
        assert_eq!(captured[0], 1 << 3 | 1 << 4 | 1 << 9);
        assert!(out.cut_save(&mut captured) && !out.cut_save(&mut captured), "full save once");
    }

    #[test]
    fn w6_receipt_ring_v2_symmetric_peak_bursts() {
        // Symmetric MC 4-tick peak burst: identical (13_856, 576, 512, 5_120) workload on legacy vs v2
        let mut legacy_mc = ColumnarReceiptRingV2::new_legacy_mc_33k();
        assert!(legacy_mc.try_push_peak_tick(13_856, 576, 512, 5_120));
        assert!(!legacy_mc.try_push_peak_tick(13_856, 576, 512, 5_120), "legacy 33K MC overflows on tick 1");
        let mut v2_mc = ColumnarReceiptRingV2::new_mc_96k();
        for tick in 0..4 {
            assert!(v2_mc.try_push_peak_tick(13_856, 576, 512, 5_120), "v2 96K MC must hold tick {}", tick);
        }

        // Symmetric DA 4-tick peak burst: identical (13_856, 4_608, 512, 5_120) workload on legacy vs v2
        let mut legacy_da = ColumnarReceiptRingV2::new_legacy_da_98k();
        assert!(legacy_da.try_push_peak_tick(13_856, 4_608, 512, 5_120));
        assert!(legacy_da.try_push_peak_tick(13_856, 4_608, 512, 5_120));
        assert!(legacy_da.try_push_peak_tick(13_856, 4_608, 512, 5_120));
        assert!(!legacy_da.try_push_peak_tick(13_856, 4_608, 512, 5_120), "legacy 98K DA overflows on tick 3");
        let mut v2_da = ColumnarReceiptRingV2::new_da_128k();
        for tick in 0..4 {
            assert!(v2_da.try_push_peak_tick(13_856, 4_608, 512, 5_120), "v2 128K DA must hold tick {}", tick);
        }
    }

    #[test]
    fn w7_fd1_cross_tile_seam_advection_opposite_sign_and_antisymmetry() {
        // Place +127 right on the East/South seam corner (7,7) of tile 0 -> must advect into tiles 1 & 4!
        let mut pyra = PyraTileField::new(32);
        let slot0 = pyra.ensure_tile_active(0, 0).unwrap();
        pyra.tiles[slot0].cells[7 * 8 + 7] = 127;
        // Also place opposite-sign pair (-100 next to +127) in plane 1 to prove cancellation isn't blocked!
        let slot1 = pyra.ensure_tile_active(1, 0).unwrap();
        pyra.tiles[slot1].cells[3 * 8 + 3] = -100;
        pyra.tiles[slot1].cells[3 * 8 + 4] = 127;

        let m0_p0 = pyra.total_plane_mass(0);
        let m0_p1 = pyra.total_plane_mass(1);
        for _ in 0..16 {
            pyra.step_conservative(64, 64).unwrap();
        }
        assert_eq!(pyra.total_plane_mass(0), m0_p0, "Cross-tile advection must preserve exact 0 mass drift");
        assert_eq!(pyra.total_plane_mass(1), m0_p1, "Opposite-sign advection must preserve exact 0 mass drift");
        // Neighbor tiles (east=1, south=4) MUST have received positive advected mass across tile seams!
        let east_mass: i64 = (0..64).map(|i| pyra.cell_value(0, 1, i) as i64).sum();
        let south_mass: i64 = (0..64).map(|i| pyra.cell_value(0, 4, i) as i64).sum();
        assert!(east_mass > 0 && south_mass > 0, "Plume must cross east ({}) & south ({}) seams!", east_mass, south_mass);
        // Opposite-sign cell +127 must have decreased via cancellation with -100!
        assert!(pyra.cell_value(1, 0, 3 * 8 + 4) < 127, "Opposite-sign flux into +127 must not be blocked");
    }

    fn fd1_dense_of(f: &PyraTileField, plane: usize) -> Vec<i8> {
        let mut out = vec![0i8; 1024];
        for i in 0..1024 {
            out[fd1_plane_cell(i >> 6, i & 63)] = f.cell_value(plane, i >> 6, i & 63) as i8;
        }
        out
    }

    fn fd1_calm() -> FaceWind {
        FaceWind { east: vec![0; FD1_TOTAL_CELLS], south: vec![0; FD1_TOTAL_CELLS] }
    }

    #[test]
    fn w7_fd1_weather_sleeps_and_late_refusal_is_atomic() {
        let mut seeded = PyraTileField::new(1);
        seeded.init_sparse(&[(15, 15, -128)]);
        assert_eq!(seeded.cell_value(15, 15, 27), -127);
        let mut wind = fd1_calm();
        let mut f = PyraTileField::new(88);
        f.init_sparse(&[]);
        let start = f.clone();
        assert_eq!(f.step(&wind), Ok(0), "128 steady weather tiles need zero payload slots");
        assert_eq!(f, start);

        // Vary x speed by row and y speed by column. Opposite faces still balance.
        for i in 0..1024 {
            wind.east[4 * 1024 + i] = if i & 32 == 0 { -128 } else { 127 };
            wind.south[4 * 1024 + i] = if i & 1 == 0 { -64 } else { 64 };
        }
        assert_eq!(f.step(&wind), Ok(0));
        assert_eq!(f, start);

        // A full receiver or a sub-quantum donor stays asleep in divergent wind.
        wind.east[4 * 1024] = 0;
        for c in [-127i8, -124, -1, 1, 124, 127] {
            let mut steady = PyraTileField::new(0);
            for t in 0..16 {
                steady.set_desc(4, t, 1, c as u8 as u16);
            }
            let before = steady.clone();
            assert_eq!(steady.step(&wind), Ok(0));
            assert_eq!(steady, before);
        }

        // One interior pulse and one wrapping pulse in far-apart planes.
        let mut wind = fd1_calm();
        wind.east[4 * 1024 + 37] = 64;
        wind.south[11 * 1024 + 1023] = 64; // wraps into a second tile
        let mut short = PyraTileField::new(2);
        short.init_sparse(&[]);
        short.tiles[0].cells.fill(-71); // even an unused slot must remain untouched
        let before = short.clone();
        assert_eq!(short.step(&wind), Err(Fd1PoolFull));
        assert_eq!(short, before);
        wind.south[11 * 1024 + 1023] = 0;
        short.step(&wind).unwrap();
        assert_eq!((short.used, short.peak, short.plane_active_mask), (1, 1, 1 << 4));
        assert_eq!(&fd1_dense_of(&short, 4)[37..39], &[6, 18]);
        assert_eq!(fd1_dense_of(&short, 11), vec![12; 1024]);

        let mut f = PyraTileField::new(2);
        let s = f.ensure_tile_active(15, 15).unwrap();
        f.tiles[s].cells[63] = 127;
        let before = f.clone();
        assert_eq!(f.step_conservative(64, 64), Err(Fd1PoolFull));
        assert_eq!(f, before, "second seam cannot consume the first seam's reservation");
        f.step_conservative(64, 0).unwrap();
        assert_eq!(f.cell_value(15, 12, 56), 31);
    }

    #[test]
    fn w7_fd1_opening_slots_are_not_spent_twice() {
        // One resident becomes uniform while one weather tile needs its first slot.
        let setup = |n| {
            let mut f = PyraTileField::new(n);
            f.init_sparse(&[]);
            let s = f.ensure_tile_active(0, 0).unwrap();
            f.tiles[s].cells.fill(2);
            f.tiles[s].cells[27..29].copy_from_slice(&[3, 1]);
            f
        };
        let mut wind = fd1_calm();
        wind.east[3 * 32 + 3] = 64;
        wind.east[11 * 1024 + 1] = 64;
        let mut short = setup(1);
        assert_eq!(short.step(&wind), Err(Fd1PoolFull));
        assert_eq!(short, setup(1));
        let mut f = setup(2);
        f.step(&wind).unwrap();
        assert_eq!((f.used, f.peak, f.plane_active_mask), (1, 2, 1 << 11));
        assert_eq!((f.free[0], f.constant(0, 0)), (1, 2));
        assert_eq!(f.descs[11 * 16].slot_or_const, 1);
        assert_eq!(f.ensure_tile_active(0, 0), Ok(0));
        assert_eq!(f.tiles[0].cells, [2; 64]);
    }

    #[test]
    fn w7_fd1_balanced_corners_stay_asleep_in_all_four_directions() {
        for (c, a, b, bad) in [(0i8, 120, -120, -60), (12, 4, 20, 18), (-12, -4, -20, -18)] {
            for n in [0usize, 15] {
                for (vx, x) in [(64, 0), (-64, 7)] {
                    for (vy, y) in [(64, 0), (-64, 7)] {
                        let mut f = PyraTileField::new(2);
                        for t in 0..16 {
                            f.set_desc(0, t, (c != 0) as u16, c as u8 as u16);
                        }
                        let h = f.ensure_tile_active(0, fd1_neighbor(n, (x == 0) as usize)).unwrap();
                        let v = f.ensure_tile_active(0, fd1_neighbor(n, 2 + (y == 0) as usize)).unwrap();
                        f.tiles[h].cells[y * 8 + (7 - x)] = a;
                        f.tiles[v].cells[(7 - y) * 8 + x] = b;
                        let mut dense = fd1_dense_of(&f, 0);
                        fd1_step_dense_plane(&UniformWind(vx, vy), 0, &mut dense, &mut [0; 1024]);
                        let mut short = f.clone();
                        f.step_conservative(vx as i8, vy as i8).unwrap();
                        assert_eq!(fd1_dense_of(&f, 0), dense);
                        assert_eq!(f.tile_active_mask[0] >> n & 1, 0);
                        // One unit of residual flux must instead wake the tile.
                        short.tiles[v].cells[(7 - y) * 8 + x] = bad;
                        let before = short.clone();
                        assert_eq!(short.step_conservative(vx as i8, vy as i8), Err(Fd1PoolFull));
                        assert_eq!(short, before);
                    }
                }
            }
        }
    }

    #[test]
    fn w7_fd1_uniform_results_can_change_in_place_and_then_exchange() {
        for q in [-32i8, 32] {
            let mut f = PyraTileField::new(0);
            for t in 0..16 {
                f.set_desc(0, t, 1, q as u8 as u16);
            }
            // Eastward flux ramps from 1 to 8, then 7 to 0. Entire tiles change by one.
            let mut wind = fd1_calm();
            for i in 0..1024 {
                wind.east[i] = 4 * (8 - ((i & 31) as i8 - 7).abs()).max(0);
            }
            let mut dense = fd1_dense_of(&f, 0);
            fd1_step_dense_plane(&wind, 0, &mut dense, &mut [0; 1024]);
            f.step(&wind).unwrap();
            assert_eq!(fd1_dense_of(&f, 0), dense);
            assert_eq!((dense[0], dense[8]), (q - q.signum(), q + q.signum()));
            assert_eq!((f.used, f.peak, f.plane_active_mask), (0, 0, 0));
            let before = f.clone();
            f.step_conservative(0, 0).unwrap();
            assert_eq!(f, before);
            assert_eq!(f.step_conservative(64, 0), Err(Fd1PoolFull));
            assert_eq!(f, before, "unlike inline values exchange even with no active plane");
        }
    }

    /// Independent donor pass. Orient all four faces away from each cell, scale
    /// its requests together, then debit and credit the frozen signed quantities.
    fn fd1_donor_oracle(wind: &FaceWind, p: usize, src: &[i8]) -> Vec<i8> {
        let mut out: Vec<i32> = src.iter().map(|&q| i32::from(q)).collect();
        for (i, &value) in src.iter().enumerate() {
            let row = i / 32 * 32;
            let (e, w, s, n) = (row + (i + 1) % 32, row + (i + 31) % 32, (i + 32) % 1024, (i + 992) % 1024);
            let q = i32::from(value);
            let speed = [wind.east(p, i), -wind.east(p, w), wind.south(p, i), -wind.south(p, n)];
            let requests = speed.map(|v| q.abs() * i32::from(v.max(0)) / 128);
            let total: i32 = requests.iter().sum();
            for (j, mut m) in [e, w, s, n].into_iter().zip(requests) {
                if total > q.abs() {
                    m = m * q.abs() / total;
                }
                let room = 127 - q.signum() * i32::from(src[j]);
                let flux = q.signum() * m.min(room / 4);
                out[i] -= flux;
                out[j] += flux;
            }
        }
        out.into_iter().map(|v| i8::try_from(v).unwrap()).collect()
    }

    #[test]
    fn w7_fd1_mixed_constants_reserve_exactly_the_dense_nonuniform_results() {
        let mut rng = SplitMix64::new(0xF1_7E57);
        let mut wind = fd1_calm();
        let p = 15;
        for case in 0..32 {
            let mut tiles = [[0i8; 64]; 16];
            for (t, tile) in tiles.iter_mut().enumerate() {
                tile.fill([-127, -33, 0, 1, 12, 127][rng.next_u32() as usize % 6]);
                if t % 5 == 0 {
                    tile[0] = 113;
                    tile[63] = -97;
                }
            }
            let setup = |n| {
                let mut f = PyraTileField::new(n);
                for (t, tile) in tiles.iter().enumerate() {
                    if tile[0] == tile[63] {
                        f.set_desc(p, t, (tile[0] != 0) as u16, tile[0] as u8 as u16);
                    } else {
                        let s = f.ensure_tile_active(p, t).unwrap();
                        f.tiles[s].cells = *tile;
                    }
                }
                f
            };
            for axis in [&mut wind.east, &mut wind.south] {
                let speed = rng.next_u32() as i8;
                for v in &mut axis[p * 1024..] {
                    *v = if case % 2 == 0 { speed } else { rng.next_u32() as i8 };
                }
            }
            let opening = setup(16);
            let mut dense = fd1_dense_of(&opening, p);
            let independent = fd1_donor_oracle(&wind, p, &dense);
            fd1_step_dense_plane(&wind, p, &mut dense, &mut [0; 1024]);
            assert_eq!(dense, independent, "independent donor pass, case {case}");
            let mut mask = 0u16;
            for t in 0..16 {
                if (1..64).any(|k| dense[fd1_plane_cell(t, k)] != dense[fd1_plane_cell(t, 0)]) {
                    mask |= 1 << t;
                }
            }
            let need = (mask | opening.tile_active_mask[p]).count_ones() as usize;
            if need > opening.used {
                let mut short = setup(need - 1);
                assert_eq!(short.step(&wind), Err(Fd1PoolFull));
                assert_eq!(short, setup(need - 1));
            }
            let mut exact = setup(need);
            exact.step(&wind).unwrap();
            assert_eq!(fd1_dense_of(&exact, p), dense, "case {case}");
            assert_eq!(exact.total_plane_mass(p), opening.total_plane_mass(p));
            assert_eq!((exact.tile_active_mask[p], exact.used, exact.peak), (mask, mask.count_ones() as usize, need));
            for (i, d) in exact.descs.iter().enumerate() {
                assert_eq!(d.key_realm_ch_tile as usize >> 6, i);
            }
        }
    }

    #[test]
    fn w7_fd1_macro_gust_reaches_a_diagonal_and_changes_a_threshold() {
        // Each cell of the 16x16 macro grid covers 2x2 samples. Average frozen endpoint speeds.
        let weather = |macro_at: &dyn Fn(usize, usize) -> (i16, i16)| {
            let mut w = fd1_calm();
            for i in 0..1024 {
                let (x, y) = (i & 31, i >> 5);
                let (u, v) = macro_at(x / 2, y / 2);
                w.east[i] = ((u + macro_at(((x + 1) & 31) / 2, y / 2).0) >> 1).clamp(-64, 64) as i8;
                w.south[i] = ((v + macro_at(x / 2, ((y + 1) & 31) / 2).1) >> 1).clamp(-64, 64) as i8;
            }
            w
        };
        let mut f = PyraTileField::new(16);
        for t in 0..16 {
            f.set_desc(0, t, 1, 40);
        }
        let w = weather(&|x, y| if (x, y) == (0, 0) { (-127, 64) } else { (64, 64) });
        let mut dense = fd1_dense_of(&f, 0);
        fd1_step_dense_plane(&w, 0, &mut dense, &mut [0; 1024]);
        f.step(&w).unwrap();
        assert_eq!(fd1_dense_of(&f, 0), dense);
        assert_eq!(dense[2 * 32 + 2], 36, "diagonal sample sees the donor limit");

        for (gust, expected) in [(0, 127), (44, 128)] {
            let mut f = PyraTileField::new(16);
            let s = f.ensure_tile_active(0, 0).unwrap();
            f.tiles[s].cells[0] = 82;
            f.tiles[s].cells[10] = 59;
            let mut dense = fd1_dense_of(&f, 0);
            for vx in [gust, 0, 0] {
                let w = weather(&|x, y| match (x, y) {
                    (0, 0) => (vx, 64),
                    (0, 1) => (0, -64),
                    _ => (0, 0),
                });
                fd1_step_dense_plane(&w, 0, &mut dense, &mut [0; 1024]);
                f.step(&w).unwrap();
                assert_eq!(fd1_dense_of(&f, 0), dense);
            }
            assert_eq!(dense[32..35].iter().map(|&q| q as i16).sum::<i16>(), expected);
        }
    }

    #[test]
    fn w7_fd1_per_face_wind_limits_each_donor_and_equals_the_dense_step() {
        let mut rng = SplitMix64::new(0xFD1_2026);
        let mut delta = [0i16; 1024];
        // One cell with four faces outward at 64: without the donor limit it loses 2q and turns negative.
        let mut wind = FaceWind { east: vec![0; FD1_TOTAL_CELLS], south: vec![0; FD1_TOTAL_CELLS] };
        let c = 5 * 32 + 5;
        (wind.east[c], wind.east[c - 1], wind.south[c], wind.south[c - 32]) = (64, -64, 64, -64);
        for q in [1i8, 2, 3, 100, 127, -127] {
            let mut cells = vec![0i8; 1024];
            cells[c] = q;
            fd1_step_dense_plane(&wind, 0, &mut cells, &mut delta);
            assert_eq!(cells.iter().map(|&v| v as i64).sum::<i64>(), q as i64);
            assert!(cells.iter().all(|&v| v == 0 || (v > 0) == (q > 0)), "{q} changed sign: {}", cells[c]);
        }
        for case in 0..24u32 {
            for s in wind.east.iter_mut().chain(&mut wind.south) {
                *s = ((rng.next_u32() % 129) as i32 - 64) as i8;
            }
            let mut f = PyraTileField::new(256);
            f.clear();
            f.set_desc(1, 6, 1, 12); // a constant tile must move too
            for t in [0usize, 5, 9] {
                let slot = f.ensure_tile_active(0, t).unwrap();
                for v in f.tiles[slot].cells.iter_mut() {
                    let q = (rng.next_u32() % 255) as i32 - 127;
                    *v = if case & 1 == 0 { q.abs() } else { q } as i8;
                }
            }
            let mut neg = PyraTileField::new(256);
            neg.clear();
            for t in [0usize, 5, 9] {
                let slot = neg.ensure_tile_active(0, t).unwrap();
                neg.tiles[slot].cells = std::array::from_fn(|i| -(f.cell_value(0, t, i) as i8));
            }
            let mass = [f.total_plane_mass(0), f.total_plane_mass(1)];
            let mut dense = [fd1_dense_of(&f, 0), fd1_dense_of(&f, 1)];
            for _ in 0..40 {
                f.step(&wind).unwrap();
                neg.step(&wind).unwrap();
                for p in 0..2 {
                    fd1_step_dense_plane(&wind, p, &mut dense[p], &mut delta);
                    assert_eq!(fd1_dense_of(&f, p), dense[p]);
                    assert_eq!(f.total_plane_mass(p), mass[p]);
                    assert!(dense[p].iter().all(|&v| v != -128));
                }
                assert!(fd1_dense_of(&neg, 0).iter().zip(&dense[0]).all(|(a, b)| *a == -*b), "step(-g) == -step(g)");
                assert!(case & 1 == 1 || dense[0].iter().all(|&v| v >= 0), "a field without negative cells stays so");
            }
        }
    }

    #[test]
    fn w7_fd1_frees_uniform_tiles_and_a_full_pool_is_an_error() {
        // Key: realm 1 (3 bits), channel 2 (3), ty 3 (2), tx 1 (2), state 2 (2), sub_dirty_hi 0 (4), from the top bit down.
        let mut key = PyraTileField::new(1);
        key.set_desc(8 + 2, 3 * 4 + 1, 2, 0);
        assert_eq!(key.descs[10 * 16 + 13].key_realm_ch_tile, 0b001_010_11_01_10_0000);
        // Zero tiles that got a slot give it back in the next step; the plume keeps its own.
        let mut f = PyraTileField::new(32);
        f.init_sparse(&[(0, 0, 112)]);
        for t in [3, 6, 9, 12] {
            f.ensure_tile_active(2, t).unwrap();
        }
        assert_eq!((f.used, f.peak), (5, 5));
        f.step_conservative(0, 0).unwrap();
        assert_eq!((f.used, f.peak, f.plane_active_mask), (1, 5, 1));
        assert_eq!(f.free.iter().map(|w| w.count_ones()).sum::<u32>(), 31);
        assert_eq!(f.ensure_tile_active(2, 3), Ok(1), "the lowest free slot is used again");

        // Work is one unit per flux: 4 calm seams x 8 cells x (own cell, constant), 112 inner faces, 32 seam faces.
        let mut calm = PyraTileField::new(4);
        calm.init_sparse(&[(0, 0, 112)]);
        assert_eq!(calm.step_conservative(0, 0), Ok(64 + 112 + 32));

        // A disturbed constant plane: seams to constant tiles, wakes and releases equal the dense step.
        let mut delta = [0i16; 1024];
        let mut woken = 0;
        for (vx, vy) in [(64i8, 64i8), (-40, 20), (0, -64), (33, 0)] {
            let mut f = PyraTileField::new(32);
            f.init_sparse(&[]);
            let slot = f.ensure_tile_active(5, 10).unwrap();
            f.tiles[slot].cells[0] = 100;
            f.tiles[slot].cells[63] = -100;
            let (mass, mut dense) = (f.total_plane_mass(5), fd1_dense_of(&f, 5));
            for _ in 0..200 {
                f.step_conservative(vx, vy).unwrap();
                fd1_step_dense_plane(&UniformWind(vx as i16, vy as i16), 5, &mut dense, &mut delta);
                assert_eq!(fd1_dense_of(&f, 5), dense);
                assert_eq!(f.total_plane_mass(5), mass);
                assert_eq!(f.used, f.tile_active_mask[5].count_ones() as usize);
                woken = woken.max(f.used);
            }
        }
        assert!(woken > 1);

        // Full pool: the flux into tile 1 has no slot. The step reports it and changes no cell.
        let mut f = PyraTileField::new(1);
        let slot = f.ensure_tile_active(0, 0).unwrap();
        f.tiles[slot].cells[7] = 127;
        let before = fd1_dense_of(&f, 0);
        assert_eq!(f.step_conservative(64, 0), Err(Fd1PoolFull));
        assert_eq!(fd1_dense_of(&f, 0), before);
    }

    #[test]
    fn w8_iceberg_v2_stash_contains_and_remove_with_zero_backyard_ovf() {
        let mut ice = Iceberg16V2::new();
        let target_key = 999_999u64;
        let (g1, g2, bg1, bg2, _) = ice_hash(target_key);
        // Force target_key directly into stash by filling g1, g2, bg1, bg2 with unrelated synthetic keys
        for s in 0..ICE_SLOTS {
            ice.fg_tags[g1][s] = 0x81;
            ice.fg_keys[g1][s] = 10_000 + s as u64;
            ice.fg_tags[g2][s] = 0x82;
            ice.fg_keys[g2][s] = 20_000 + s as u64;
            ice.bg_tags[bg1][s] = 0x83;
            ice.bg_keys[bg1][s] = 30_000 + s as u64;
            ice.bg_tags[bg2][s] = 0x84;
            ice.bg_keys[bg2][s] = 40_000 + s as u64;
        }
        ice.fg_cnt[g1] = ICE_SLOTS as u8;
        ice.fg_cnt[g2] = ICE_SLOTS as u8;
        ice.bg_cnt[bg1] = ICE_SLOTS as u8;
        ice.bg_cnt[bg2] = ICE_SLOTS as u8;
        // Note ovf_cnt(g1) == 0 && ovf_cnt(g2) == 0 before inserting target_key!
        assert_eq!(ice.get_ovf(g1), 0);
        assert_eq!(ice.get_ovf(g2), 0);

        ice.insert(target_key, false).unwrap();
        assert_eq!(ice.stash.len(), 1);
        assert_eq!(ice.get_ovf(g1), 1);
        assert_eq!(ice.get_ovf(g2), 1);
        let mut probes = 0u64;
        assert!(ice.contains(target_key, &mut probes), "Stashed key MUST be found by contains()!");
        assert!(ice.remove(target_key, true), "Stashed key MUST be removable!");
        assert!(!ice.contains(target_key, &mut probes));
        assert_eq!(ice.get_ovf(g1), 0);
        assert_eq!(ice.get_ovf(g2), 0);
    }

    #[test]
    fn w8_origin_integrity_round_trips_zero_to_one() {
        let mut o = OriginNode16 { origin_flags: 0x8000, ..Default::default() };
        for (v, stored) in [(0u32, 0u16), (1, 0), (65_535, 65_534), (65_536, 65_535)] {
            assert!(o.set_integrity(v));
            assert_eq!((o.integrity(), o.issuer_integrity_q16, o.origin_flags), (Some(v), stored, 0x8000 | (v == 0) as u16));
        }
        let before = o;
        assert!(!o.set_integrity(65_537));
        assert_eq!(o, before);
        (o.origin_flags, o.issuer_integrity_q16) = (ORIGIN_NO_INTEGRITY, 5);
        assert_eq!(o.integrity(), None);
    }

    #[test]
    fn w8_stasis_year_in_one_step_equals_single_ticks() {
        // A year in ticks of one second, at a rate the retired 1/(60 * 65,536) s grid cannot hold.
        const YEAR: u64 = 365 * 86_400;
        for (rate, period) in [(7u64, 1_000_003u64), (1, 86_400 * 3), (999_983, (1 << 56) - 5)] {
            let (mut one, mut many, mut units) = (11u64, 11u64, 0u128);
            let total = stasis_carry(&mut one, YEAR, rate, period);
            for _ in 0..YEAR {
                units += stasis_carry(&mut many, 1, rate, period);
            }
            assert_eq!((units, many), (total, one));
            assert_eq!(total * period as u128 + one as u128, 11 + YEAR as u128 * rate as u128);
        }
    }

    fn order(id: u16, price_tick: u8, qty: u16, is_bid: bool) -> MarketOrder {
        MarketOrder { id, account: id, price_tick, qty, is_bid }
    }

    fn clear(ref_price: i32, cap: i32, orders: &[MarketOrder]) -> ((i32, u32, u8), Vec<u32>) {
        let mut book = MicroCdaLadder256::new(ref_price, cap);
        for &o in orders {
            book.submit(o).unwrap();
        }
        let (got, cross) = book.clear_bitmask_cda(&mut 0);
        let mut fills = vec![0; orders.len()];
        if got.1 > 0 {
            book.fill_orders(cross, orders, &mut fills, &mut [0; 255], &mut 0).unwrap();
        }
        (got, fills.into_iter().map(u32::from).collect())
    }

    #[test]
    fn w8_submit_refuses_zero_and_overflow() {
        let mut book = MicroCdaLadder256::new(65_536, i32::MAX);
        assert_eq!(book.submit(order(0, 16, 0, true)), Err(OrderRefused::Invalid));
        assert_eq!(book.submit(order(0, 32, 1, true)), Err(OrderRefused::Invalid));
        assert_eq!(book.bid_mask, 0);
        assert_eq!(book.submit(order(1, 16, 40_000, true)), Ok(()));
        for id in 2..4 {
            assert_eq!(book.submit(order(id, 16, 40_000, true)), Err(OrderRefused::TickFull));
        }
        assert_eq!((book.bid_qty[16], book.bid_orders[16]), (40_000, 1), "a refused order is not in the book");
        for id in 0..255 {
            book.submit(order(id, 3, 1, false)).unwrap();
        }
        assert_eq!(book.submit(order(255, 3, 1, false)), Err(OrderRefused::TickFull), "the order count is a u8");
    }

    #[test]
    fn w8_price_cap_comes_before_the_choice_and_high_prices_do_not_wrap() {
        // Tick 16 trades 10 units, tick 28 would trade 60,010. The cap lies between them.
        let book = [order(0, 28, 60_010, true), order(1, 16, 10, false), order(2, 28, 60_000, false)];
        assert_eq!(clear(65_536, i32::MAX, &book).0, ((65_536 * 44) >> 5, 60_010, 28));
        let ((price, vol, tick), fills) = clear(65_536, 70_000, &book);
        assert_eq!((price, vol, tick), (65_536, 10, 16));
        assert_eq!(fills, [10, 10, 0], "an ask above the cap never trades");
        assert_eq!(clear(65_536, 70_000, &book[..1]).0 .1, 0);
        // The tick price is above i32::MAX here, so it is above every cap.
        let high = [order(0, 31, 5, true), order(1, 31, 5, false)];
        assert_eq!(clear(1_500_000_000, i32::MAX, &high).0 .1, 0);
        assert_eq!(clear(1_400_000_000, i32::MAX, &high).0, (2_056_250_000, 5, 31));
    }

    #[test]
    fn w8_better_prices_fill_first_and_the_margin_is_split_by_remainder() {
        // Seven units on offer. The early bid sits at the clearing tick, the later one is better.
        let ((_, vol, tick), fills) = clear(65_536, i32::MAX, &[order(0, 16, 5, true), order(1, 20, 5, true), order(2, 16, 7, false)]);
        assert_eq!((vol, tick), (7, 16));
        assert_eq!(fills, [2, 5, 7]);
        // Supply limits the volume at every tick, so the better bids are the ones that are split.
        let ((_, vol, tick), fills) = clear(65_536, i32::MAX, &[order(0, 20, 5, true), order(1, 20, 3, true), order(2, 16, 4, false), order(3, 17, 9, true)]);
        assert_eq!((vol, tick), (4, 16));
        assert_eq!(fills, [3, 1, 4, 0]);
        // Three equal bids for four units: 1 each, and the spare unit goes to the lowest id in every input order.
        let bids = [order(10, 16, 3, true), order(11, 16, 3, true), order(12, 16, 3, true)];
        for p in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let book = [bids[p[0]], bids[p[1]], bids[p[2]], order(20, 16, 4, false)];
            let fills = clear(65_536, i32::MAX, &book).1;
            for (o, f) in book[..3].iter().zip(&fills) {
                assert_eq!(*f, if o.id == 10 { 2 } else { 1 });
            }
        }
        // Random books: both sides sum to the volume, no order gets more than it asked for.
        let mut rng = SplitMix64::new(0xCDA_2026);
        for _ in 0..400 {
            let n = 2 + rng.next_u32() as u16 % 120;
            let book: Vec<MarketOrder> = (0..n)
                .map(|id| order(id, (rng.next_u32() % 32) as u8, 1 + (rng.next_u32() % 90) as u16, rng.next_u32() & 1 == 0))
                .collect();
            let ((_, vol, _), fills) = clear(65_536, i32::MAX, &book);
            for side in [true, false] {
                assert_eq!(book.iter().zip(&fills).filter(|(o, _)| o.is_bid == side).map(|(_, f)| f).sum::<u32>(), vol);
            }
            for (o, f) in book.iter().zip(&fills) {
                assert!(*f <= o.qty as u32);
                // Nobody trades at a price while a better one on the same side still waits.
                let waits = |b: &MarketOrder, bf: u32| b.is_bid == o.is_bid && bf < b.qty as u32
                    && (if o.is_bid { b.price_tick > o.price_tick } else { b.price_tick < o.price_tick });
                assert!(*f == 0 || !book.iter().zip(&fills).any(|(b, bf)| waits(b, *bf)));
            }
        }
    }

    #[test]
    fn w8_fill_work_counts_ticks_orders_and_sort_comparisons() {
        let work = |orders: &[MarketOrder]| {
            let mut book = MicroCdaLadder256::new(65_536, i32::MAX);
            for &o in orders {
                book.submit(o).unwrap();
            }
            let mut w = 0;
            let (_, cross) = book.clear_bitmask_cda(&mut w);
            book.fill_orders(cross, orders, &mut vec![0; orders.len()], &mut [0; 255], &mut w).unwrap();
            w
        };
        // Two crossings at two bin selections each, three order
        // visits and one marginal order. The old fill alone took 54.
        assert_eq!(work(&[order(0, 16, 5, true), order(1, 20, 5, true), order(2, 16, 7, false)]), 4 + 3 + 1);
        // One crossing, four orders, two marginal orders, one
        // comparison, one spare unit. The old fill alone took 55.
        assert_eq!(work(&[order(0, 20, 5, true), order(1, 20, 3, true), order(2, 16, 4, false), order(3, 17, 9, true)]), 2 + 4 + 2 + 1 + 1);
    }

    #[test]
    fn w8_crossing_interval_matches_every_tick_on_small_books() {
        // Six independently empty, single or double lots across three
        // price levels. Include the exact cap, just under it, rounded
        // zero prices and prices whose Q16 value exceeds i32::MAX.
        for desc in 0..729 {
            let mut n = desc;
            let mut book = MicroCdaLadder256::new(0, 0);
            for id in 0..6 {
                let qty = n % 3;
                n /= 3;
                if qty != 0 {
                    book.submit(order(id, [0, 16, 31][id as usize % 3], qty, id < 3)).unwrap();
                }
            }
            for price in [1, 2, 65_536, 1_400_000_000, i32::MAX] {
                book.ref_price_q16 = price;
                for cap in [0, 1, 2, price - 1, price, i32::MAX] {
                    book.cap_price_q16 = cap;
                    let mut best = (price, 0, 16u8);
                    for tick in 0..32usize {
                        let p = i64::from(price) * (16 + tick as i64) / 32;
                        if p == 0 || p > i64::from(cap) { continue; }
                        let buy: u32 = book.bid_qty[tick..].iter().copied().map(u32::from).sum();
                        let sell: u32 = book.ask_qty[..=tick].iter().copied().map(u32::from).sum();
                        let q = buy.min(sell);
                        if q > best.1 || q == best.1 && tick.abs_diff(16) < best.2.abs_diff(16) as usize {
                            best = (p as i32, q, tick as u8);
                        }
                    }
                    let mut work = 0;
                    let (result, cross) = book.clear_bitmask_cda(&mut work);
                    assert_eq!(result, best, "book={desc} ref={price} cap={cap}");
                    assert!(cross.bid_left == 0 || cross.ask_left == 0);
                    assert!(work <= 128);
                }
            }
        }
    }

    #[test]
    fn w8_largest_margin_and_scratch_refusal_preserve_order_identity() {
        for side in [false, true] {
            let mut rows = Vec::new();
            let mut book = MicroCdaLadder256::new(65_536, 65_536);
            // 255 lots of 257 units exactly fill the u16 bin. Reverse
            // ID order so ties must be resolved by ID, never slot.
            for id in (0..255).rev() { rows.push(order(id, 16, 257, side)); }
            rows.push(order(999, 16, 65_534, !side));
            for &o in &rows { book.submit(o).unwrap(); }
            let ((_, v, _), cross) = book.clear_bitmask_cda(&mut 0);
            assert_eq!(v, 65_534);
            let mut fills = [99; 256];
            let mut scratch = [99; 255];
            assert_eq!(book.fill_orders(cross, &rows, &mut fills, &mut scratch[..254], &mut 0), None);
            assert_eq!((fills, scratch), ([99; 256], [99; 255]));
            book.fill_orders(cross, &rows, &mut fills, &mut scratch, &mut 0).unwrap();
            assert_eq!(fills[0], 256);
            assert_eq!(fills[1..255], [257; 254]);
            assert_eq!(fills[255], 65_534);
        }
    }

    #[test]
    fn w8_two_mints_in_one_district_are_two_markets() {
        let mut dir = [u16::MAX; 512];
        let meta = [market_meta(3, 9, 1), market_meta(3, 9, 2) | 0xAB00_0000_1234_5678];
        for row in 0..meta.len() {
            market_dir_insert(&mut dir, &meta, row as u16).unwrap();
        }
        assert_eq!(market_key(3, 9, 2), 0x03_09_02);
        assert_eq!(market_hash_lookup(&meta, &dir, market_key(3, 9, 1)), Some(0));
        assert_eq!(market_hash_lookup(&meta, &dir, market_key(3, 9, 2)), Some(1), "step, generation and flags are not identity");
        assert_eq!(market_hash_lookup(&meta, &dir, market_key(3, 9, 3)), None);
        assert_eq!(market_hash_lookup(&meta, &dir, market_key(9, 3, 1)), None);
        // Orders routed by that key clear each currency at its own price.
        let mut books = [MicroCdaLadder256::new(65_536, i32::MAX); 2];
        for (mint, tick) in [(1u8, 12u8), (2, 24)] {
            let row = market_hash_lookup(&meta, &dir, market_key(3, 9, mint)).unwrap();
            books[row].submit(order(0, tick, 4, true)).unwrap();
            books[row].submit(order(1, tick, 4, false)).unwrap();
        }
        let prices = books.map(|mut b| b.clear_bitmask_cda(&mut 0).0.0);
        assert_eq!(prices, [(65_536 * 28) >> 5, (65_536 * 40) >> 5]);
    }

    #[test]
    fn w9_biosphere_joint_cap_immortal_maturation_and_6node_blocked_chain() {
        // 1. Joint carrying-capacity clamp: adult + juv must NEVER exceed k_i (no 2x k_i overflow!)
        let k_cap = 2 * (Q16 as u32);
        let (a_hi, j_hi) = beverton_holt_stage_step(k_cap, k_cap, k_cap, &rates(Q16, 0, Q16 / 8, Q16 / 2), Q16, 0);
        assert!(
            (a_hi as u64) + (j_hi as u64) <= k_cap as u64,
            "adult({}) + juv({}) must never exceed k_i({})",
            a_hi,
            j_hi,
            k_cap
        );

        // 2. Drought mortality on juvenile-only cohort (mat_rate = 1.0): NO immortal maturation!
        let juv_drought = 4 * (Q16 as u32);
        let (a_d, j_d) = beverton_holt_stage_step(0, juv_drought, Q16 as u32, &rates(0, Q16 / 4, Q16 / 2, Q16), 0, 0);
        assert!((a_d as u64) + (j_d as u64) <= Q16, "Drought must clamp total <= K_drought");
        assert!(a_d < juv_drought / 2, "Juveniles maturing under severe drought must suffer mortality first (got {})", a_d);

        // 3. 6-node blocked chain A->B->C->D->E->F all at full capacity: post-pass-4 conservative fallback prevents overflow!
        let mut cx = [1000u32; 6];
        let ck = [1000u32; 6];
        let c_edges = [
            MigEdge { src: 0, dst: 1, proposed: 200 },
            MigEdge { src: 1, dst: 2, proposed: 200 },
            MigEdge { src: 2, dst: 3, proposed: 200 },
            MigEdge { src: 3, dst: 4, proposed: 200 },
            MigEdge { src: 4, dst: 5, proposed: 200 },
        ];
        let mut cf = [0u32; 5];
        let mut links = [0u16; 5];
        let sum_before: u32 = cx.iter().sum();
        double_hamilton_migration(&mut cx, &ck, &c_edges, 0, &mut cf, &mut links).unwrap();
        let sum_after: u32 = cx.iter().sum();
        assert_eq!(sum_before, sum_after, "6-node blocked chain must conserve exact mass");
        for i in 0..6 {
            assert!(cx[i] <= ck[i], "Node {} exceeded cap_k ({} > {}) on 6-node blocked chain!", i, cx[i], ck[i]);
        }

        // 4. MicroSuperNode16 6-face packed bitfield round-trip across all 6 3D directions (+X,-X,+Y,-Y,+Z,-Z)
        let mut sn = MicroSuperNode16::new_empty_faces(pack_supernode_key(1, 2, 3, 4), 0xFF, 0, 16);
        for dir in 0..6 {
            assert_eq!(sn.face_link(dir), SUPERNODE_FACE_EMPTY);
            sn.set_face_link(dir, (100 + dir * 137) as u16);
        }
        for dir in 0..6 {
            assert_eq!(sn.face_link(dir), (100 + dir * 137) as u16);
        }
    }

    #[test]
    fn w7_fd1_proves_legacy_mass_explosion_and_v2_exact_zero_drift() {
        // Negative control: legacy round-half-up turns single +127 into > 5,000 mass & annihilates -127!
        let mut a = vec![0i8; FD1_TOTAL_CELLS];
        let mut b = vec![0i8; FD1_TOTAL_CELLS];
        a[0] = 127;
        a[1024] = -127;
        for _ in 0..32 {
            fd1_step_naive_round_half_up(&a, &mut b, 64, 64);
            std::mem::swap(&mut a, &mut b);
        }
        let legacy_pos_mass: i64 = a[0..1024].iter().map(|&v| v as i64).sum();
        let legacy_neg_mass: i64 = a[1024..2048].iter().map(|&v| v as i64).sum();
        assert!(legacy_pos_mass > 1000, "Legacy FD1 explodes +127 mass (got {})", legacy_pos_mass);
        assert_eq!(legacy_neg_mass, 0, "Legacy FD1 annihilates -127 to 0");

        // v2 PyraTileField: EXACT 0 mass drift over 64 ticks!
        let mut pyra = PyraTileField::new(32);
        pyra.init_sparse(&[(0, 0, 127), (1, 0, -127)]);
        let m0 = pyra.total_active_mass();
        for _ in 0..64 {
            pyra.step_conservative(64, 64).unwrap();
        }
        assert_eq!(pyra.total_active_mass(), m0, "v2 FD1 must have exact 0 mass drift");
    }

    #[test]
    fn w7_fd2_oil_zero_drift_and_multi_anchor_key_isolation() {
        // Multi-anchor co-op ground (anchor 0) vs sky island (anchor 1) at identical local offset
        let g = BrickKey32V2::pack(2, 0, 4, 10, -3);
        let s = BrickKey32V2::pack(2, 1, 4, 10, -3);
        assert_ne!(g, s, "BrickKey32V2 must isolate co-op focal anchors");

        let mut hdr = Fd2BrickHeader32V2::default();
        hdr.layer_slot = [FD2_NONE; 4];
        let mut f = Fd2Sparse::new(vec![hdr], vec![[FD2_NONE; 6]], 4);
        f.write_cell(0, 5, 1, 200);
        f.write_cell(0, 6, 1, 40);
        f.write_cell(0, 21, 1, 80);
        let rom = fd2_rom(FD2_ALPHA_MAX);
        let mut sink = 0u64;
        for _ in 0..32 {
            f.step(&rom, &mut sink);
        }
        let mass: u64 = (0..64).map(|c| f.cell(0, c).1 as u64).sum();
        assert_eq!((mass, sink), (320, 0), "FD2 oil (evap=0) must have exact 0 mass drift");
    }

    fn fd2_rom(alpha: u16) -> Fd2Rom {
        let mut rom = Fd2Rom { evap: [0; 256], alpha_q15: [0; 256] };
        rom.evap[2] = 1;
        for m in 1..=3 {
            rom.alpha_q15[m] = alpha;
        }
        rom
    }

    fn fd2_floor(w: usize, h: usize, pool: usize) -> Fd2Sparse {
        let mut hdr = Fd2BrickHeader32V2::default();
        hdr.layer_slot = [FD2_NONE; 4];
        Fd2Sparse::new(vec![hdr; w * h], fd2_grid_links(w, h), pool)
    }

    fn fd2_mass(f: &Fd2Sparse, m: u8) -> u64 {
        (0..f.headers.len() * 64).map(|i| f.cell(i >> 6, i & 63)).filter(|c| c.0 == m).map(|c| c.1 as u64).sum()
    }

    #[test]
    fn w7_fd2_unchanged_bricks_must_continue_through_flow() {
        let rom = fd2_rom(4_096);
        for (mat, width) in [(1, 3), (2, 2)] {
            let mut f = fd2_floor(width, 1, 4 * width);
            let mut a = vec![[0u8; 3]; 64 * width];
            for (i, cell) in a.iter_mut().enumerate() {
                let x = (4 * (i / 64) + (i & 3)) as u8;
                // Oil carries one unit per face through the middle brick. Water
                // carries one extra unit per face, exactly replacing evaporation.
                let g = if mat == 1 { 10 * (x + 1) } else { 10 + 4 * x * (x + 1) };
                f.write_cell(i / 64, i & 63, mat, g);
                *cell = [mat, g, 0];
            }
            let (mut b, mut eff) = (a.clone(), vec![0; a.len()]);
            let (mut s0, mut s1) = (0, 0);
            for t in 0..16 {
                fd2_step_naive_dense_aos(&f.links, &a, &mut b, &mut eff, &rom, &mut s0);
                std::mem::swap(&mut a, &mut b);
                f.step(&rom, &mut s1);
                assert_eq!(s0, s1);
                for (i, &[m, g, _]) in a.iter().enumerate() {
                    assert_eq!(f.cell(i / 64, i & 63), (m, g), "material {mat} step {t} cell {i}");
                }
            }
        }
    }

    #[test]
    fn w7_fd2_boundary_edit_changes_the_winner_on_other_faces() {
        let mut rom = fd2_rom(FD2_ALPHA_MAX);
        rom.evap[2] = 0;
        rom.alpha_q15[2] = 0;
        rom.alpha_q15[3] = 0;
        for corner in [false, true] {
            let mut f = fd2_floor(2, 2, 16);
            // A non-diffusing competitor holds the dry corner (brick 0, cell 15)
            // against an oil donor, either in the same brick or across a second seam.
            let (donor, k) = if corner { (2, 3) } else { (0, 14) };
            for i in 0..256 {
                let (b, c) = (i / 64, i & 63);
                if (b, c) != (0, 15) && (!corner || b != 0) {
                    f.write_cell(b, c, 3, 10);
                }
            }
            f.write_cell(donor, k, 1, 100);
            f.write_cell(1, 12, 2, 200);
            f.step(&rom, &mut 0);
            assert_eq!(f.dirty, [0; 4]);
            f.write_cell(1, 12, 1, 100);
            let a: Vec<_> = (0..256).map(|i| {
                let (m, g) = f.cell(i / 64, i & 63);
                [m, g, 0]
            }).collect();
            let mut b = a.clone();
            fd2_step_naive_dense_aos(&f.links, &a, &mut b, &mut [0; 256], &rom, &mut 0);
            f.step(&rom, &mut 0);
            assert_eq!(f.cell(0, 15), (1, 32), "both donors must send 16");
            for (i, &[m, g, _]) in b.iter().enumerate() {
                assert_eq!(f.cell(i / 64, i & 63), (m, g), "corner {corner} cell {i}");
            }
        }
    }

    #[test]
    fn w7_fd2_materials_never_mix_and_film_crosses_brick_faces() {
        let rom = fd2_rom(4_096);
        // Oil beside water in one brick: oil keeps all 1,600 units (it was 84 after 600 steps).
        let mut f = fd2_floor(1, 1, 4);
        for z in 0..4 {
            for (x, m) in [(0, 1u8), (1, 1), (2, 2), (3, 2)] {
                f.write_cell(0, z * 4 + x, m, 200);
            }
        }
        let mut sink = 0;
        for _ in 0..600 {
            f.step(&rom, &mut sink);
        }
        assert_eq!((fd2_mass(&f, 1), fd2_mass(&f, 2) + sink), (1_600, 1_600));
        // A wet brick wets its dry neighbour and an empty upper layer.
        let mut f = fd2_floor(2, 1, 8);
        for c in 0..16 {
            f.write_cell(0, c, 1, 200);
        }
        for _ in 0..100 {
            f.step(&rom, &mut sink);
        }
        assert_eq!(fd2_mass(&f, 1), 3_200);
        assert!(f.cell(1, 0).1 > 0 && f.cell(0, 16).1 > 0);
        // The clean receiver sorts before its donor but gets the second scratch row.
        // A stale material there would suppress the water sink or change the film.
        let mut f = fd2_floor(2, 1, 8);
        f.write_cell(1, 0, 2, 200);
        f.row(1);
        let stale = f.row(0);
        f.eff[stale].fill(3);
        let mut sink = 0;
        f.step(&rom, &mut sink);
        assert_eq!(f.cell(0, 3), (2, 24));
        assert_eq!(fd2_mass(&f, 2) + sink, 200);
        // A centre and all six neighbours, including cross-brick layer edges.
        // Exercise every subset of occupied bricks, ties, empty layers and ID 255.
        let mut links = vec![[FD2_NONE; 6]; 7];
        for dir in 0..6 {
            links[0][dir] = (dir + 1) as u16;
            links[dir + 1][dir ^ 1] = 0;
        }
        let mut rng = SplitMix64::new(0xFD2_6147);
        for occupied in 0..128 {
            let mut f = fd2_floor(7, 1, 28);
            f.links.clone_from(&links);
            for b in 0..7 {
                if occupied >> b & 1 == 0 {
                    continue;
                }
                for _ in 0..24 {
                    let c = rng.next_u32() as usize % 64;
                    let m = [1, 2, 128, 255][rng.next_u32() as usize % 4];
                    let g = [1, 127, 255][rng.next_u32() as usize % 3];
                    f.write_cell(b, c, m, g);
                }
            }
            for b in 0..7 {
                let get = |bb, cc| f.cell(bb, cc);
                let want = std::array::from_fn(|c| fd2_effective_mat(&links, b, c, &get));
                assert_eq!(f.effective_row(b), want, "mask {occupied} brick {b}");
            }
        }
        // An empty cell between two materials takes the fuller one only; equal gauges: lower id.
        for (ga, gb, want) in [(200u8, 100u8, 2u8), (100, 200, 1), (150, 150, 1)] {
            let mut f = fd2_floor(1, 1, 4);
            f.write_cell(0, 4, 2, ga);
            f.write_cell(0, 6, 1, gb);
            f.step(&fd2_rom(4_096), &mut 0);
            assert_eq!(f.cell(0, 5).0, want);
        }
    }

    #[test]
    fn w7_fd2_sparse_equals_dense_oracle_on_random_floors_and_full_pool_keeps_mass() {
        let mut rng = SplitMix64::new(0xFD2_2026);
        for case in 0..60 {
            let (w, h) = (1 + case % 4, 1 + (case / 4) % 3);
            let n = w * h * 64;
            let mut f = fd2_floor(w, h, w * h * 4);
            let mut a = vec![[0u8; 3]; n];
            for _ in 0..(rng.next_u32() % 40) {
                let i = rng.next_u32() as usize % n;
                let (m, g) = (1 + (rng.next_u32() % 3) as u8, 1 + (rng.next_u32() % 255) as u8);
                f.write_cell(i >> 6, i & 63, m, g);
                a[i] = [m, g, 0];
            }
            let rom = fd2_rom([FD2_ALPHA_MAX, 4_096, 700][case % 3]);
            let (mut b, mut eff) = (a.clone(), vec![0u8; n]);
            let (mut s0, mut s1) = (0u64, 0u64);
            for t in 0..40 {
                fd2_step_naive_dense_aos(&f.links.clone(), &a, &mut b, &mut eff, &rom, &mut s0);
                std::mem::swap(&mut a, &mut b);
                f.step(&rom, &mut s1);
                for i in 0..n {
                    assert_eq!(f.cell(i >> 6, i & 63), (a[i][0], a[i][1]), "case {case} step {t} cell {i}");
                }
                assert_eq!(s0, s1);
            }
        }
        // Three free layers for a floor that wants more: refused layers cost no mass.
        let mut f = fd2_floor(3, 1, 3);
        for c in 0..16 {
            f.write_cell(1, c, 1, 250);
        }
        let mut sink = 0;
        for _ in 0..200 {
            f.step(&fd2_rom(FD2_ALPHA_MAX), &mut sink);
            assert_eq!(fd2_mass(&f, 1), 4_000);
        }
        assert!(f.denied > 0);
    }

    #[test]
    fn w8_iceberg_cluster_exhausts_fixed_stash_without_mutation() {
        let mut ice = Iceberg16V2::new();
        let empty = ice.clone();
        for bad in [0, 1 << 48, u64::MAX] {
            assert_eq!(ice.insert(bad, true), Err(IcebergError::BadId));
            assert_eq!(ice, empty);
        }
        // Both home groups in the first 16. Every rescue stays there,
        // so at most 16×16 + 32×16 + 64 keys can fit. Use descending IDs
        // to exercise sorted insertion and deletion away from the tail.
        let mut admitted = Vec::new();
        let first_reject = (1..=2_000_000u64).rev().find(|&k| {
            let (a, b, ..) = ice_hash(k);
            if a.max(b) >= 16 { return false; }
            match ice.insert(k, true) {
                Ok(()) => { admitted.push(k); false }
                Err(IcebergError::StashFull) => true,
                other => panic!("unexpected error {other:?}"),
            }
        }).unwrap();
        assert!(admitted.len() <= 832);
        assert_eq!(ice.stash.len(), 64);
        assert!(ice.stash.windows(2).all(|p| p[0] < p[1]));
        assert!(admitted.iter().all(|&k| ice.contains(k, &mut 0)));
        let before = ice.clone();
        assert_eq!(ice.insert(first_reject, true), Err(IcebergError::StashFull));
        for duplicate in [admitted[0], ice.stash[0]] {
            assert_eq!(ice.insert(duplicate, true), Err(IcebergError::Duplicate));
        }
        assert_eq!(ice, before);
        let old = ice.stash[5];
        assert!(ice.remove(old, true));
        ice.insert(first_reject, true).unwrap();
        assert!(!ice.contains(old, &mut 0));
        assert!(ice.contains(first_reject, &mut 0));
        assert!(ice.stash.windows(2).all(|p| p[0] < p[1]));
        assert_eq!(ice.max_stash, 64);
    }

    #[test]
    fn w8_iceberg_v2_zero_stash_spills_vs_legacy_explosion_at_94pct_load() {
        let mut rng_leg = SplitMix64::new(0x1CEB_E001);
        let mut rng_v2 = SplitMix64::new(0x1CEB_E001);
        const N: usize = 8_192; // Full 94.12% load (8,192 / 8,704)
        let mut keys_leg = Vec::with_capacity(N);
        let mut keys_v2 = Vec::with_capacity(N);
        let mut leg = Iceberg16::<N>::new();
        let mut v2 = Iceberg16V2::new();
        for k in 1..=(N as u64) {
            keys_leg.push(k);
            keys_v2.push(k);
            leg.insert(k, false).unwrap(); // Legacy: NO 1-hop frontyard rescue
            v2.insert(k, true).unwrap();   // v2: 1-hop frontyard rescue
        }
        let mut nk_leg = (N as u64) + 1;
        let mut nk_v2 = (N as u64) + 1;
        for _ in 0..100_000 {
            let i1 = (rng_leg.next_u32() as usize) % N;
            leg.remove(keys_leg[i1], false);
            keys_leg[i1] = nk_leg;
            leg.insert(nk_leg, false).unwrap();
            nk_leg += 1;

            let i2 = (rng_v2.next_u32() as usize) % N;
            v2.remove(keys_v2[i2], true);
            keys_v2[i2] = nk_v2;
            v2.insert(nk_v2, true).unwrap();
            nk_v2 += 1;
        }
        assert!(leg.max_stash > 64, "Legacy unrescued Iceberg-16 must overflow 64-slot stash (got {})", leg.max_stash);
        assert_eq!(v2.max_stash, 0, "Iceberg-16 v2 must achieve 0/64 stash spills over 100k churn at 94.12% load!");
    }

    #[test]
    fn w8_malformed_or_unfunded_postings_are_atomic() {
        use Consideration::{Free, Paid};
        let rows = [AccountRow16 {
            balance_q16: 65_536, fee_carry_q16: 65_535, mint_id: 4, flags_and_nonce: 987,
        }; 3];
        let paid = Paid { unit_q16: 65_536, fee_rate_q16: 1 };
        let mut accounts = rows;
        let refuse = |a: &mut [AccountRow16; 3], roles: [usize; 3], qty, terms, error| {
            let saved = *a;
            let [b, s, t] = roles;
            assert_eq!(settle_trade_v2(a, b, s, t, qty, terms), Err(error));
            assert_eq!(*a, saved);
        };
        for ids in [[0, 0, 2], [0, 1, 0], [0, 1, 1], [usize::MAX, 1, 2], [0, 3, 2], [0, 1, 3]] {
            refuse(&mut accounts, ids, 1, paid, PostingError::Party);
        }
        let ids = [0, 1, 2];
        refuse(&mut accounts, ids, 0, Free, PostingError::Terms);
        for (price, rate) in [(0, 0), (0, 1), (-1, 0), (i32::MIN, 0), (1, 65_537)] {
            refuse(&mut accounts, ids, 1, Paid { unit_q16: price, fee_rate_q16: rate }, PostingError::Terms);
        }
        // The one-unit fee is enough to overdraw. Carry must not advance.
        refuse(&mut accounts, ids, 1, paid, PostingError::Funds);
        accounts[0].balance_q16 = 0;
        refuse(&mut accounts, ids, 1, Paid { unit_q16: 65_536, fee_rate_q16: 0 }, PostingError::Funds);
        let saved = accounts;
        settle_trade_v2(&mut accounts, 0, 1, 2, 1, Free).unwrap();
        assert_eq!(accounts, saved);
        accounts[0].balance_q16 = i64::MAX;
        refuse(&mut accounts, ids, u32::MAX, Paid { unit_q16: i32::MAX, fee_rate_q16: 65_536 },
            PostingError::Overflow);
        for k in [1, 2] {
            accounts[k].balance_q16 = i64::MAX;
            refuse(&mut accounts, ids, 1, paid, PostingError::Overflow);
            accounts[k] = rows[k];
            accounts[k].mint_id += 1;
            refuse(&mut accounts, ids, 1, paid, PostingError::Mint);
            accounts[k] = rows[k];
        }
    }

    #[test]
    fn w8_exact_partial_postings_match_independent_wide_totals() {
        let mut accounts = [AccountRow16::default(); 3];
        accounts[0].balance_q16 = 1 << 60;
        accounts[0].fee_carry_q16 = 91;
        let mut rng = SplitMix64::new(0x8000_2026);
        let (mut goods, mut fees) = (0i128, 91i128);
        for _ in 0..10_000 {
            let unit_q16 = 1 + (rng.next_u32() % 1_000_000) as i32;
            let qty = 1 + (rng.next_u32() & 65_535);
            let fee_rate_q16 = rng.next_u32() % 65_537;
            settle_trade_v2(&mut accounts, 0, 1, 2, qty,
                Consideration::Paid { unit_q16, fee_rate_q16 }).unwrap();
            let amount = i128::from(unit_q16) * i128::from(qty);
            goods += amount;
            fees += amount * i128::from(fee_rate_q16);
            assert_eq!(i128::from(accounts[0].balance_q16), (1i128 << 60) - goods - fees / 65_536);
            assert_eq!(i128::from(accounts[0].fee_carry_q16), fees % 65_536);
            assert_eq!(i128::from(accounts[1].balance_q16), goods);
            assert_eq!(i128::from(accounts[2].balance_q16), fees / 65_536);
        }
    }

    #[test]
    fn w8_empty_reclear_drops_stale_price_and_invalid_directory_is_bounded() {
        let mut book = MicroCdaLadder256::new(65_536, i32::MAX);
        for reason in 0..3 {
            book.reset_book();
            book.submit(order(1, 24, 9, true)).unwrap();
            book.submit(order(2, 24, 9, false)).unwrap();
            assert_eq!(book.clear_bitmask_cda(&mut 0).0, (81_920, 9, 24));
            book.reset_book();
            if reason > 0 {
                book.submit(order(1, if reason == 1 { 23 } else { 24 }, 9, true)).unwrap();
                book.submit(order(2, 24, 9, false)).unwrap();
            }
            if reason == 2 { book.cap_price_q16 = 1; }
            assert_eq!(book.clear_bitmask_cda(&mut 0).0, (65_536, 0, 16));
            assert_eq!((book.clear_price_q16, book.clear_vol), (65_536, 0));
        }
        let orders = [order(0, 0, 1, false), order(1, 0, 1, true)];
        for price in [i32::MIN, -1, 0, 1] {
            assert_eq!(clear(price, 0, &orders).0, (price, 0, 16));
        }
        let mut dir = [0u16; 512];
        let meta = [market_meta(3, 9, 1), market_meta(3, 9, 2)];
        assert_eq!(market_dir_insert(&mut dir, &meta, 1), None);
        assert_eq!(market_dir_insert(&mut dir, &meta, 0), None);
        assert_eq!(dir, [0; 512]);
        dir.fill(257);
        assert_eq!(market_hash_lookup(&meta, &dir, market_key(3, 9, 1)), None);
        assert_eq!(market_dir_insert(&mut dir, &meta, 1), None);
    }

    #[test]
    fn w8_scalar_sweep_matches_every_fill_and_uniform_price_under_caps() {
        let mut rng = SplitMix64::new(0xcda0_f111);
        for round in 0..1024 {
            let price = [1, 65_536, i32::MAX, 1_400_000_000][round % 4];
            let cap = if round % 5 == 0 { i32::MAX } else { (rng.next_u32() >> 1) as i32 };
            let orders: [MarketOrder; 128] = std::array::from_fn(|i| {
                let t = if round % 17 == 0 { 16 } else { rng.next_u32() as u8 & 31 };
                order((i as u16).wrapping_mul(4093), t, 1 + (rng.next_u32() % 1000) as u16, i < 64)
            });
            let mut reference = [0; 128];
            let expected = sorted_cda_128(&orders, price, cap, &mut reference, &mut 0);
            let (actual, fills) = clear(price, cap, &orders);
            assert_eq!(expected, actual, "round {round}");
            assert_eq!(reference.map(u32::from)[..], fills, "round {round}");
        }
    }

    #[test]
    fn w8_per_account_q32_fee_carry_zero_leak_and_m2_conservation() {
        let mut solo = [AccountRow16 { balance_q16: 50_000_000, fee_carry_q16: 0, mint_id: 1, flags_and_nonce: 0 }; 4];
        let mut inter = solo;
        let fee_rate = 21_845u32; // 33.33%
        for step in 0..10_000 {
            let p = 100 + (step % 17);
            settle_trade_v2(&mut solo, 0, 2, 3, 1, Consideration::Paid { unit_q16: p, fee_rate_q16: fee_rate }).unwrap();
            settle_trade_v2(&mut inter, 0, 2, 3, 1, Consideration::Paid { unit_q16: p, fee_rate_q16: fee_rate }).unwrap();
            settle_trade_v2(&mut inter, 1, 2, 3, 3, Consideration::Paid { unit_q16: p + 5, fee_rate_q16: fee_rate }).unwrap();
        }
        assert_eq!(solo[0].balance_q16, inter[0].balance_q16, "Interleaving buyer B must not alter buyer A fee!");
        assert_eq!(solo[0].fee_carry_q16, inter[0].fee_carry_q16);
        let m2_sum: i64 = inter.iter().map(|a| a.balance_q16).sum();
        assert_eq!(m2_sum, 4 * 50_000_000, "M2 must be strictly conserved to 0 sub-minor drift");
    }

    #[test]
    fn w9_biosphere_drought_sign_safety_and_cyclic_swap_migration() {
        // Drought die-off must be strictly monotonic (never +75% sign-inverted growth!)
        let (a_next, j_next) = beverton_holt_stage_step(4 * (Q16 as u32), 0, Q16 as u32, &rates(0, Q16 / 4, Q16 / 2, Q16 / 4), 0, 0);
        assert!((a_next + j_next) < 4 * (Q16 as u32));

        // Full-capacity cyclic swap A <-> B succeeds 100% with 0 mass drift
        let mut x = [500u32, 500u32];
        let k = [500u32, 500u32];
        let edges = [
            MigEdge { src: 0, dst: 1, proposed: 120 },
            MigEdge { src: 1, dst: 0, proposed: 120 },
        ];
        let mut flows = [0u32; 2];
        let mut links = [0u16; 2];
        double_hamilton_migration(&mut x, &k, &edges, 0, &mut flows, &mut links).unwrap();
        assert_eq!(flows, [120, 120], "Cyclic A<->B swap must not deadlock");
        assert_eq!(x, [500, 500], "Cyclic swap conserves exact mass");
    }

    #[test]
    fn w9_migration_fallback_ends_and_keeps_every_node_under_its_bound() {
        // A blocked chain of 256 full habitats needs the fallback at every node.
        let n = 256usize;
        let chain: Vec<MigEdge> = (0..n as u16 - 1).map(|i| MigEdge { src: i, dst: i + 1, proposed: 200 }).collect();
        let mut x = vec![1_000u32; n];
        let (k, mut f, mut links) = (vec![1_000u32; n], vec![0; chain.len()], vec![0; chain.len()]);
        let mut reference = x.clone();
        let mut expected = f.clone();
        let dense = migration_scan(&mut reference, &k, &chain, 0, &mut expected);
        let stats = double_hamilton_migration(&mut x, &k, &chain, 0, &mut f, &mut links).unwrap();
        assert_eq!(x, reference);
        assert_eq!(f, expected);
        assert_eq!((stats.fallback_nodes, stats.fallback_edges), (251, 251));
        assert_eq!((dense, stats.visits), (197_629, 2046));
        let mut bench = |indexed: bool| {
            measure_us(2, 5, || {
                x.fill(1_000);
                if indexed {
                    double_hamilton_migration(&mut x, &k, &chain, 0, &mut f, &mut links).unwrap();
                } else {
                    migration_scan(&mut x, &k, &chain, 0, &mut f);
                }
                x.iter().chain(&f).fold(0, |h, &v| mix_u64(h, u64::from(v)))
            })
        };
        let (scan_us, a) = bench(false);
        let (index_us, b) = bench(true);
        assert_eq!(a, b);
        println!("256 habitat path: dense visits {dense}, indexed {stats:?}, scan_us={scan_us}, index_us={index_us}");
        assert!(x.iter().all(|&v| v == 1_000));

        let mut rng = SplitMix64::new(0x09_2026);
        for step in 0..300u32 {
            let n = 2 + rng.next_u32() as usize % 40;
            let k: Vec<u32> = (0..n).map(|_| rng.next_u32() % 1_000).collect();
            // Some habitats open above their capacity, as after a drought.
            let x0: Vec<u32> = k.iter().map(|&k| if rng.next_u32() % 4 == 0 { k + rng.next_u32() % 300 } else { k - k / 8 }).collect();
            let edges: Vec<MigEdge> = (0..rng.next_u32() as usize % 120)
                .map(|_| {
                    let src = rng.next_u32() as usize % n;
                    MigEdge { src: src as u16, dst: ((src + 1 + rng.next_u32() as usize % (n - 1)) % n) as u16, proposed: rng.next_u32() % 400 }
                })
                .collect();
            let (mut x, mut f, mut links) = (x0.clone(), vec![0; edges.len()], vec![0; edges.len()]);
            let mut reference = x0.clone();
            let mut expected = f.clone();
            double_hamilton_migration(&mut x, &k, &edges, step, &mut f, &mut links).unwrap();
            migration_scan(&mut reference, &k, &edges, step, &mut expected);
            assert_eq!(x, reference);
            assert_eq!(f, expected);
            assert_eq!(x.iter().sum::<u32>(), x0.iter().sum::<u32>());
            for d in 0..n {
                assert!(x[d] <= k[d].max(x0[d]), "node {d}: {} over {}", x[d], k[d].max(x0[d]));
            }
        }
    }

    fn check_migration(x: &[u32], k: &[u32], edges: &[MigEdge], step: u32) -> Vec<u32> {
        let mut expected = x.to_vec();
        let mut actual = x.to_vec();
        let mut ref_flows = vec![0; edges.len()];
        let mut flows = vec![0xabad_1dea; edges.len()];
        let mut links = vec![0; edges.len()];
        migration_scan(&mut expected, k, edges, step, &mut ref_flows);
        let work = double_hamilton_migration(&mut actual, k, edges, step, &mut flows, &mut links).unwrap();
        assert_eq!((actual.as_slice(), &flows), (expected.as_slice(), &ref_flows));
        assert!(work.fallback_nodes <= x.len() && work.fallback_edges <= edges.len());
        let mut balance: Vec<i64> = x.iter().map(|&v| i64::from(v)).collect();
        for (edge, &amount) in edges.iter().zip(&flows) {
            assert!(amount <= edge.proposed);
            balance[edge.src as usize] -= i64::from(amount);
            balance[edge.dst as usize] += i64::from(amount);
        }
        for i in 0..x.len() {
            assert_eq!(i64::from(actual[i]), balance[i]);
            assert!(actual[i] <= k[i].max(x[i]));
        }
        flows
    }

    #[test]
    fn w9_wide_fan_and_full_swaps_preserve_every_edge() {
        let m = u32::MAX;
        let swap = [MigEdge { src: 0, dst: 1, proposed: m }, MigEdge { src: 1, dst: 0, proposed: m }];
        assert_eq!(check_migration(&[m; 2], &[m; 2], &swap, 1), [m, m]);
        for n in [3, 64] {
            let mut fan = Vec::new();
            for s in 0..n {
                fan.push(MigEdge { src: s, dst: n, proposed: if n == 3 { m / 2 } else { m } });
            }
            let mut x = vec![m; usize::from(n) + 1];
            x[usize::from(n)] = 0;
            let k = vec![m; x.len()];
            let inwards = check_migration(&x, &k, &fan, m);
            assert_eq!(inwards.iter().map(|&v| u64::from(v)).sum::<u64>(), u64::from(m));
            assert!(check_migration(&x, &vec![0; x.len()], &fan, 0).iter().all(|&f| f == 0));
            for edge in &mut fan { std::mem::swap(&mut edge.src, &mut edge.dst); }
            x.fill(0);
            x[usize::from(n)] = m;
            assert_eq!(check_migration(&x, &k, &fan, m), inwards);
        }
        // Freeze the existing ordinal rotation, including zero routes.
        // A tied subset need not split evenly across the full period.
        let mut credits = [0; 4];
        for step in 0..4 {
            let mut parts = [1, 1, 0, 0];
            hamilton_apportion(1, &mut parts, step);
            for i in 0..4 { credits[i] += parts[i]; }
        }
        assert_eq!(credits, [3, 1, 0, 0]);
    }

    #[test]
    fn w9_malformed_migration_refuses_before_any_writes() {
        let mut x = [1_000; 3];
        let mut flows = [0xabad_1dea; 65];
        let mut links = [0x1234; 65];
        let mut edges = [MigEdge { src: 0, dst: 1, proposed: 1 }; 65];
        for incoming in [true, false] {
            for (i, edge) in edges.iter_mut().enumerate() {
                let alternate = (i % 2) as u16;
                (edge.src, edge.dst) = if incoming { (alternate, 2) } else { (2, alternate) };
            }
            assert_eq!(double_hamilton_migration(&mut x, &[1; 3], &edges, 0, &mut flows, &mut links),
                Err(MigrationError::Degree));
        }
        for (src, dst) in [(3, 0), (0, u16::MAX)] {
            edges[0] = MigEdge { src, dst, proposed: 100 };
            assert_eq!(double_hamilton_migration(&mut x, &[1; 3], &edges, 0, &mut flows, &mut links),
                Err(MigrationError::Endpoint));
        }
        assert_eq!(double_hamilton_migration(&mut x, &[1; 3], &edges, 0, &mut flows, &mut links[..64]),
            Err(MigrationError::Shape));
        assert_eq!(x, [1_000; 3]);
        assert_eq!(flows, [0xabad_1dea; 65]);
        assert_eq!(links, [0x1234; 65]);
    }

    #[test]
    fn w9_migration_exhaustive_small_loops_and_adversarial_closure() {
        // All binary proposals, capacities and opening populations on
        // two vertices, including self-loops and completely empty rows.
        for mask in 0..256u32 {
            let v = |b: u32| (mask >> b) & 1;
            let edges: [MigEdge; 4] = std::array::from_fn(|i| MigEdge {
                src: (i >> 1) as u16, dst: (i & 1) as u16, proposed: v(i as u32),
            });
            for step in 0..2 {
                check_migration(&[v(4), v(5)], &[v(6), v(7)], &edges, step);
            }
        }

        // Large values, duplicate directed routes, zero weights, self loops,
        // branches and dense SCCs exercise the whole closure, not only chains.
        let mut rng = SplitMix64::new(0xa991_0009);
        for _ in 0..3000 {
            let n = (8 + rng.next_u32() % 24) as usize;
            let mut x = vec![0; n];
            let mut k = vec![0; n];
            let mut edges = Vec::new();
            for i in 0..n {
                x[i] = rng.next_u32();
                k[i] = x[i].saturating_add(rng.next_u32() % 257);
                for _ in 0..(1 + rng.next_u32() % 5) {
                    let v = rng.next_u32();
                    edges.push(MigEdge { src: i as u16, dst: (v as usize % n) as u16,
                        proposed: if v & 7 == 0 { 0 } else { rng.next_u32() } });
                }
            }
            check_migration(&x, &k, &edges, rng.next_u32());
        }
    }

    #[test]
    fn w9_recip16_exhaustive_zero_error_and_sparse_surface_nets_parity() {
        // Exhaustive proof across ALL legal (c, s) pairs for c in 1..=12, s in 0..=4096*c!
        for c in 1u32..=12 {
            for s in 0u32..=(4096 * c) {
                assert_eq!(
                    div_recip16(s, c),
                    (s / c) as u16,
                    "RECIP16 mismatch at s={}, c={}",
                    s,
                    c
                );
            }
        }
        // Diagonal sphere SDF brick: sparse BrickMask64 Surface Nets == dense oracle bit-for-bit!
        let lut = build_sdf_edge_lut();
        let mut field = [0i8; 729];
        for z in 0..9i32 {
            for y in 0..9i32 {
                for x in 0..9i32 {
                    let dx = x - 4;
                    let dy = y - 4;
                    let dz = z - 4;
                    let d = (dx * dx + dy * dy + dz * dz) - 10;
                    let v = if d == 0 { 1 } else { d.clamp(-8, 8) as i8 };
                    field[(z * 81 + y * 9 + x) as usize] = v;
                }
            }
        }
        let mut dense = [SN_ABSENT; 512];
        let mut sparse = SparseBrickVerts::default();
        let mut pool = Vec::new();
        let mask64 = build_brick_mask64(&field);
        surface_nets_naive_dense(&field, &lut, &mut dense);
        surface_nets_sparse_v2(&field, &mask64, &lut, &mut sparse, &mut pool);
        assert!(sparse.vtx_count > 0 && sparse.vtx_count < 200);
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    let d = dense[z * 64 + y * 8 + x];
                    let s = sparse.lookup_vertex(&pool, x, y, z);
                    if d == SN_ABSENT {
                        assert!(s.is_none());
                    } else {
                        assert_eq!(s, Some(d));
                    }
                }
            }
        }
    }
}

